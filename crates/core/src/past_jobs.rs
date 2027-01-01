//! A repository's workflows as GitHub ran them lately, for moving its jobs here (the dashboard's Move your jobs): each
//! file, and the jobs of its last run with the label each asked for and how long it took. Needs Actions: read, as a job's
//! own page does; no file of the repository is ever read. Each job is said with what it would become here.

use super::*;
use crate::route_lines;
use futures::future::{join3, join_all};
use serde_json::{json, Value};

/// How many workflow files' last runs are read, and for how many a run older than the repository's last hundred is looked
/// for: each is a request to GitHub or two, and a control plane at Cloudflare may make only so many for one answer.
const FILES: usize = 12;
const OLDER: usize = 4;
const KEPT_MS: u64 = 600_000;

/// A job name's word that says it puts something out: such a job is asked about before it is moved.
const PUTS_OUT: [&str; 4] = ["deploy", "release", "publish", "sign"];

/// A job's name without its matrix leg ("test (20, linux)" is `test`).
fn without_leg(name: &str) -> &str { match name.split_once(" (") { Some((n, rest)) if rest.ends_with(')') && !n.is_empty() => n, _ => name } }

/// Whether a job's name, or its file's, says it puts something out, by a word of it.
fn puts_out(name: &str) -> bool {
    name.to_ascii_lowercase().split(|c: char| !c.is_ascii_alphanumeric()).any(|w| PUTS_OUT.contains(&w))
}

/// One of a job's times, by GitHub.
fn at_ms(time: &Value) -> Option<u64> { time.as_str().and_then(crate::aws::parse_iso_ms) }

/// How long a job ran, by GitHub's times.
fn took_ms(j: &Value) -> u64 { at_ms(&j["completed_at"]).unwrap_or(0).saturating_sub(at_ms(&j["started_at"]).unwrap_or(0)) }

/// A run's jobs, one for each name (a matrix's legs together, the longest's time): name, labels, legs, time, whether all
/// of it was skipped, and when GitHub made it (one that needs others is made once they are done).
fn jobs_of(run: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for j in run["jobs"].as_array().into_iter().flatten() {
        let name = without_leg(j["name"].as_str().unwrap_or_default());
        let (ms, skipped) = (took_ms(j), j["conclusion"] == "skipped");
        match out.iter_mut().find(|o| o["name"] == name && o["labels"] == j["labels"]) {
            Some(o) => { o["legs"] = (o["legs"].as_u64().unwrap_or(1) + 1).into(); o["ms"] = o["ms"].as_u64().unwrap_or(0).max(ms).into(); o["skipped"] = (o["skipped"] == true && skipped).into(); }
            None => out.push(json!({ "name": name, "labels": j["labels"], "legs": 1, "ms": ms, "skipped": skipped, "made_at": j["created_at"] })),
        }
    }
    out
}

impl<'a> ControlPlane<'a> {
    /// `GET /workflows/past?repo=OWNER/NAME`: `{ repo, files: [{ path, name, ran_at, jobs: [{ name, labels, legs, ms,
    /// skipped, state, label, why }] }] }`. `state`: `moves` (as `label`), `asks` (it would, and it puts something out),
    /// `stays` (with why), `here` (it asks for a runner of SuperCI's already, or its route job sent it). `connected`:
    /// whether any provider is. A file `unread`: past those read.
    pub(super) async fn past_jobs(&self, url: &url::Url) -> Result<Response> {
        let repo = url.query_pairs().find(|(k, _)| k == "repo").map(|(_, v)| v.into_owned()).unwrap_or_default();
        let now = self.clock.now_ms();
        let key = format!("pastjobs:{repo}");
        let kept = self.store.get(&key).await.ok().flatten().and_then(|k| serde_json::from_str::<(u64, Value)>(&k).ok()).filter(|(until, _)| before(now, *until)).map(|(_, v)| v);
        let mut read = match kept {
            Some(v) => v,
            None => {
                let v = self.past_read(&repo).await?;
                let _ = self.store.put_until(&key, serde_json::to_string(&(now + KEPT_MS, &v)).unwrap_or_default(), now + KEPT_MS).await;
                v
            }
        };
        let public = read["public"] == true;
        let base = self.config.label.clone();
        let mut said = std::collections::BTreeMap::<String, Option<String>>::new();
        for f in read["files"].as_array_mut().into_iter().flatten() {
            let jobs: Vec<Value> = f["jobs"].as_array().cloned().unwrap_or_default();
            // A job a route job sent has the label it was given (GitHub's own, Blacksmith's), not SuperCI's. It is made once
            // the route job is done, as one that needs it, and has a label the route gave, while that is kept (a week).
            let route = f["route"].take();
            let ours = route["label"].as_str().is_some_and(|l| self.is_route(l));
            let kept = match route["id"].as_u64().filter(|_| ours) { Some(id) => get_json::<super::route_jobs::Route>(self.store, &format!("route:{id}")).await?.filter(|r| !r.routes.is_empty()), None => None };
            let given = |l: &str| kept.as_ref().is_none_or(|r| r.routes.iter().any(|to| to.routed == l));
            // (`publish.yml`: its builds are what it puts out.)
            let releases = puts_out(f["path"].as_str().unwrap_or_default().rsplit('/').next().unwrap_or_default());
            let mut out = vec![];
            for mut j in jobs {
                let labels: Vec<String> = j["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(str::to_string)).collect();
                // (The route job itself is no job of the repository's.)
                if labels.iter().any(|l| l.ends_with("/route")) { continue }
                let routed = at_ms(&route["done_at"]).zip(at_ms(&j["made_at"].take())).is_some_and(|(done, made)| made >= done);
                let (state, label, why) = match labels.as_slice() {
                    [] => ("stays", None, Some("GitHub does not say what it runs on".to_string())),
                    _ if labels.iter().any(|l| matches!(self.config.parse(l), Some(Ok(_)))) => ("here", None, None),
                    [l] if routed && ours && given(l) => ("here", None, None),
                    _ if routed && !ours => ("stays", None, Some("another SuperCI's route job sends it".into())),
                    [l] => match (route_lines::from_github(l, &base), crate::vendors::of_label(l)) {
                        (Some(mut label), _) => {
                            // (Only arm64 computers, a Mac's Linux VMs: the label says so, as a job without it asks for x64.)
                            for arch in ["", "/arch=arm64"] {
                                let with = format!("{label}{arch}");
                                if !said.contains_key(&with) { let why = self.never_runs(&with, &repo, public).await; said.insert(with.clone(), why); }
                                if said[&with].is_none() { label = with; break }
                                if label.contains("/arch=") || label.contains("/os=") { break }
                            }
                            match said[&label].clone() { Some(why) => ("stays", Some(label), Some(why)), None if releases || puts_out(j["name"].as_str().unwrap_or_default()) => ("asks", Some(label), None), None => ("moves", Some(label), None) }
                        }
                        (None, Some((v, _))) => ("stays", None, Some(format!("asks for {}'s runner by its own label", v.name))),
                        (None, None) if ["windows-", "macos-"].iter().any(|s| l.starts_with(s)) => ("stays", None, Some("asks for a processor or a size SuperCI has no label for".into())),
                        (None, None) => ("stays", None, Some("asks for a runner that is not GitHub's".into())),
                    },
                    _ => ("stays", None, Some("asks for a runner of your own".into())),
                };
                (j["state"], j["label"], j["why"]) = (state.into(), label.into(), why.into());
                out.push(j);
            }
            f["jobs"] = out.into();
        }
        read["connected"] = self.connected().await.into();
        Ok(Response::json(&read))
    }

    /// What GitHub has of a repository's workflows and their last runs.
    async fn past_read(&self, repo: &str) -> Result<Value> {
        let (app, gh) = self.app_for(repo).await?;
        let api = app.api();
        let get = |path: String| { let (api, gh) = (api.clone(), gh.clone()); async move { github::gh(self.http, &api, "GET", &path, &gh, None).await } };
        // (Side by side: one after another they took a repository with many workflows ten seconds and more.)
        let (about, files, runs) = join3(github::repository(self.http, &api, &gh, repo), github::workflows(self.http, &api, &gh, repo),
            get(format!("/repos/{repo}/actions/runs?status=completed&exclude_pull_requests=true&per_page=100"))).await;
        let (public, files, runs) = (about?["private"] == false, files?, runs?);
        // (A run's `path` may carry the ref it was called with.)
        let of = |path: &str| {
            let all: Vec<(usize, &Value)> = runs["workflow_runs"].as_array().into_iter().flatten().enumerate().filter(|(_, r)| r["path"].as_str().is_some_and(|p| p.split('@').next() == Some(path))).collect();
            all.iter().find(|(_, r)| r["conclusion"] == "success").or(all.first()).map(|(_, r)| (all[0].0, (*r).clone()))
        };
        // The files run last first (GitHub lists the newest run first); then those with no run among these.
        let mut found: Vec<(String, String, Option<(usize, Value)>)> = files.into_iter().map(|(path, name)| { let run = of(&path); (path, name, run) }).collect();
        found.sort_by_key(|(_, _, run)| run.as_ref().map_or(usize::MAX, |(at, _)| *at));
        let older = found.iter().filter(|(_, _, run)| run.is_none()).take(OLDER).map(|(path, _, _)| {
            let last = get(format!("/repos/{repo}/actions/workflows/{}/runs?status=completed&per_page=1", path.rsplit('/').next().unwrap_or_default()));
            async move { last.await.ok().and_then(|r| r["workflow_runs"].get(0).cloned()) }
        });
        let mut older = join_all(older).await.into_iter();
        let runs: Vec<Option<Value>> = found.iter_mut().map(|(_, _, run)| match run.take() { Some((_, r)) => Some(r), None => older.next().flatten() }).collect();
        let read = join_all(runs.iter().flatten().take(FILES).map(|run| get(format!("/repos/{repo}/actions/runs/{}/jobs?per_page=100", run["id"])))).await;
        let mut read = read.into_iter();
        let out: Vec<Value> = found.into_iter().zip(runs).map(|((path, name, _), run)| {
            let mut f = json!({ "path": path, "name": name, "ran_at": null, "jobs": [] });
            if let Some(run) = run {
                f["ran_at"] = run["run_started_at"].clone();
                match read.next() {
                    Some(Ok(jobs)) => {
                        f["jobs"] = jobs_of(&jobs).into();
                        // (Its route job, by its label: what it sent is asked of here, not kept with this.)
                        if let Some(r) = jobs["jobs"].as_array().into_iter().flatten().find(|j| j["labels"][0].as_str().is_some_and(|l| l.ends_with("/route"))) { f["route"] = json!({ "id": r["id"], "label": r["labels"][0], "done_at": r["completed_at"] }) }
                    }
                    Some(Err(_)) => {}
                    None => f["unread"] = true.into(),
                }
            }
            f
        }).collect();
        Ok(json!({ "repo": repo, "public": public, "files": out }))
    }

    /// `GET /labels/check?label=…&label=…[&repo=OWNER/NAME]`: for each label, why a job with it can never run here, or null;
    /// and whether any provider is connected.
    pub(super) async fn labels_checked(&self, url: &url::Url) -> Result<Response> {
        let asked = |key: &str| url.query_pairs().filter(|(k, _)| k == key).map(|(_, v)| v.into_owned()).take(50).collect::<Vec<_>>();
        let repo = asked("repo").pop().unwrap_or_default();
        let mut out = serde_json::Map::new();
        for l in asked("label") { let why = self.never_runs(&l, &repo, false).await; out.insert(l, why.into()); }
        Ok(Response::json(&json!({ "never": out, "connected": self.connected().await })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_runs_jobs_are_one_for_each_name_with_its_legs() {
        let job = |name: &str, label: &str, to: &str, how: &str| json!({ "name": name, "labels": [label], "created_at": "2026-12-30T09:59:58Z", "started_at": "2026-12-30T10:00:00Z", "completed_at": format!("2026-12-30T10:{to}Z"), "conclusion": how });
        let jobs = jobs_of(&json!({ "jobs": [job("test (1)", "ubuntu-latest", "02:00", "success"), job("test (2)", "ubuntu-latest", "05:00", "skipped"), job("(odd)", "macos-15", "00:30", "skipped")] }));
        assert_eq!(jobs, [json!({ "name": "test", "labels": ["ubuntu-latest"], "legs": 2, "ms": 300_000, "skipped": false, "made_at": "2026-12-30T09:59:58Z" }), json!({ "name": "(odd)", "labels": ["macos-15"], "legs": 1, "ms": 30_000, "skipped": true, "made_at": "2026-12-30T09:59:58Z" })]);
        // (The same name on another system is another job; skipped only where every leg was; a name that ends in no leg.)
        let jobs = jobs_of(&json!({ "jobs": [job("test (linux)", "ubuntu-latest", "02:00", "success"), job("test (mac)", "macos-15", "03:00", "success"), job("nightly (1)", "ubuntu-latest", "00:00", "skipped"), job("nightly (2)", "ubuntu-latest", "00:00", "skipped"), job("nightly (3)", "ubuntu-latest", "01:00", "success")] }));
        assert_eq!(jobs.iter().map(|j| format!("{} {} {} {}", j["name"].as_str().unwrap(), j["labels"][0].as_str().unwrap(), j["legs"], j["skipped"])).collect::<Vec<_>>(), ["test ubuntu-latest 1 false", "test macos-15 1 false", "nightly ubuntu-latest 3 false"]);
        assert_eq!(["lint (quick) again", " (1)", "test (1)"].map(without_leg), ["lint (quick) again", " (1)", "test"]);
        assert_eq!(jobs_of(&json!({})), Vec::<Value>::new());
        assert_eq!(took_ms(&json!({ "started_at": null })), 0);
        assert_eq!(["deploy-web", "Sign and publish", "build / release", "design", "test"].map(puts_out), [true, true, true, false, false]);
    }
}
