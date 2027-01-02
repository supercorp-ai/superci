//! Gitea (gitea.com, for any Gitea) as the control plane and the CLI find it, for the repository `acme/app` that a
//! connection's token is an administrator of. Its API's answers and events are in the shape Gitea's source gives them
//! (1.26.2 to 29.0.0: `services/convert/action.go`, `routers/api/v1/repo/action.go`, `modules/structs`), times that
//! have not come as the year one and a runner that has not come as 0 among them. The test plays Gitea's side of a job
//! (`queue`, `take`, `finish`): its state here, and the event its repository's webhook sends, signed with the
//! webhook's secret.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use superci_core::io::{Request, Response};

pub const URL: &str = "https://gitea.com";
pub const PATH: &str = "acme/app";
pub const TOKEN: &str = "gitea-token-for-tests";
pub const HOOK_SECRET: &str = "gitea-hook-secret-for-tests";
/// What registers any number of runners for the repository, until it is reset: never given to a machine.
pub const REGISTRATION: &str = "gitea-registration-token-for-tests";
const REPO_ID: u64 = 7;
const NO_TIME: &str = "0001-01-01T00:00:00Z";

/// A runner registered here: its name, labels, and whether it is for one job.
#[derive(Clone, Debug)]
pub struct Runner { pub id: u64, pub name: String, pub labels: Vec<String>, pub ephemeral: bool }

struct Lab {
    version: String,
    jobs: BTreeMap<u64, Value>,
    runs: BTreeMap<u64, Value>,
    pulls: BTreeMap<u64, Value>,
    logs: BTreeMap<u64, String>,
    runners: BTreeMap<u64, Runner>,
    hooks: BTreeMap<u64, Value>,
    next: u64,
    /// Calls answered with an error (`fail`): the method, a part of the address, the status.
    failing: Vec<(String, String, u16)>,
    /// Runners are registered for any number of jobs, whatever was asked (`keeps_runners`).
    keeps_runners: bool,
    revoked: bool,
    /// The token's person is an administrator of no repository.
    administers_none: bool,
}

impl Default for Lab {
    fn default() -> Lab {
        Lab { version: "29.0.0".into(), jobs: BTreeMap::new(), runs: BTreeMap::new(), pulls: BTreeMap::new(), logs: BTreeMap::new(), runners: BTreeMap::new(), hooks: BTreeMap::new(), next: 0, failing: vec![], keeps_runners: false, revoked: false, administers_none: false }
    }
}

#[derive(Clone, Default)]
pub struct Gitea { lab: Arc<Mutex<Lab>>, /** Whoever has an account there. */ pub people: Arc<Mutex<crate::people::People>>, pub asked: Arc<Mutex<Vec<String>>> }

impl Gitea {
    /// The connection as the CLI keeps it in the control plane's settings (`GITEA`).
    pub fn connection() -> Value { json!({ "url": URL, "token": TOKEN, "hook_secret": HOOK_SECRET }) }

    /// Its version from now on (29.0.0 otherwise).
    pub fn version(&self, version: &str) { self.lab.lock().unwrap().version = version.into() }

    /// A call (its method, and a part of its address) answered with this status from now on; `fail_none` clears them.
    pub fn fail(&self, method: &str, part: &str, status: u16) { self.lab.lock().unwrap().failing.push((method.into(), part.into(), status)) }

    pub fn fail_none(&self) { self.lab.lock().unwrap().failing.clear() }

    /// The connection's token revoked: Gitea refuses it from now on.
    pub fn revoke(&self) { self.lab.lock().unwrap().revoked = true }

    /// From now on each runner registered is for any number of jobs, as a Gitea before 1.24 makes them.
    pub fn keeps_runners(&self) { self.lab.lock().unwrap().keeps_runners = true }

    /// The token's person is an administrator of no repository from now on.
    pub fn administers_none(&self) { self.lab.lock().unwrap().administers_none = true }

    pub fn job(&self, id: u64) -> Value { self.lab.lock().unwrap().jobs.get(&id).cloned().unwrap_or_default() }

    /// The runners registered now.
    pub fn runners(&self) -> Vec<Runner> { self.lab.lock().unwrap().runners.values().cloned().collect() }

    /// The repository's webhooks: where each sends, and its secret.
    pub fn hooks(&self) -> Vec<(String, String)> {
        self.lab.lock().unwrap().hooks.values().map(|h| (h["config"]["url"].as_str().unwrap_or_default().to_string(), h["secret"].as_str().unwrap_or_default().to_string())).collect()
    }

    /// The event Gitea sends of a job as it stands now, and its signature.
    pub fn event(&self, id: u64) -> (Vec<u8>, String) {
        let job = self.job(id);
        let action = job["status"].clone();
        let body = json!({ "action": action, "workflow_job": job, "repository": { "id": REPO_ID, "name": "app", "full_name": PATH, "private": true, "html_url": format!("{URL}/{PATH}") },
            "sender": { "id": 1, "login": "mona", "username": "mona" } }).to_string().into_bytes();
        // (By the secret its webhook was made with, which one connected on a page has of its own.)
        let secret = self.hooks().into_iter().next().map_or(HOOK_SECRET.to_string(), |(_, s)| s);
        let signature = superci_core::crypto::hex(&superci_core::crypto::hmac_sha256(secret.as_bytes(), &body));
        (body, signature)
    }

    /// A job of a push to `main` waiting for a runner with these labels, in a run of its own: its id, and the event.
    pub fn queue(&self, name: &str, labels: &[&str], now_ms: u64) -> (u64, (Vec<u8>, String)) {
        let run = self.run("push", "ci.yml@refs/heads/main");
        self.queue_in(run, name, labels, now_ms)
    }

    /// A run of a workflow: what began it, and its file with its ref as Gitea says them.
    pub fn run(&self, event: &str, path: &str) -> u64 {
        let mut lab = self.lab.lock().unwrap();
        lab.next += 1;
        let number = lab.next;
        let id = 4_000 + number;
        lab.runs.insert(id, json!({ "id": id, "url": format!("{URL}/api/v1/repos/{PATH}/actions/runs/{id}"), "html_url": format!("{URL}/{PATH}/actions/runs/{number}"), "display_title": "Fix the build", "path": path, "event": event,
            "run_attempt": 1, "run_number": number, "head_sha": "8fdbaa4eb1f1c5a2e0f7f0d59c3e9a5d3f2a1b0c", "head_branch": "main", "status": "queued" }));
        id
    }

    /// A pull request, from another repository (`fork`) or this one's own branch.
    pub fn pull(&self, number: u64, branch: &str, fork: bool) {
        self.lab.lock().unwrap().pulls.insert(number, json!({ "number": number, "head": { "ref": branch, "label": branch, "repo_id": if fork { 99 } else { REPO_ID } }, "base": { "ref": "main", "repo_id": REPO_ID } }));
    }

    /// A job of that run waiting for a runner with these labels: its id, and the event.
    pub fn queue_in(&self, run: u64, name: &str, labels: &[&str], now_ms: u64) -> (u64, (Vec<u8>, String)) {
        let id = {
            let mut lab = self.lab.lock().unwrap();
            lab.next += 1;
            let id = 90_000 + lab.next;
            let page = lab.runs[&run]["html_url"].as_str().unwrap().to_string();
            lab.jobs.insert(id, json!({ "id": id, "url": format!("{URL}/api/v1/repos/{PATH}/actions/jobs/{id}"), "html_url": format!("{page}/jobs/{id}"), "run_id": run, "run_url": format!("{URL}/api/v1/repos/{PATH}/actions/runs/{run}"),
                "name": name, "labels": labels, "run_attempt": 1, "head_sha": "8fdbaa4eb1f1c5a2e0f7f0d59c3e9a5d3f2a1b0c", "head_branch": "main", "status": "queued", "conclusion": "", "runner_id": 0, "runner_name": "", "steps": [],
                "created_at": crate::github::iso(now_ms), "started_at": NO_TIME, "completed_at": NO_TIME }));
            id
        };
        (id, self.event(id))
    }

    /// A field of a job set as given (`status`, "waiting"), as Gitea would have it: its event.
    pub fn set(&self, id: u64, field: &str, value: Value) -> (Vec<u8>, String) { self.lab.lock().unwrap().jobs.get_mut(&id).unwrap()[field] = value; self.event(id) }

    /// A runner asks for a job, and takes the oldest that waits whose labels are all among its own, as Gitea gives it: the
    /// job's id and event. None: there is none for it.
    pub fn take(&self, runner: u64, now_ms: u64) -> Option<(u64, (Vec<u8>, String))> {
        let id = {
            let mut lab = self.lab.lock().unwrap();
            let r = lab.runners.get(&runner)?.clone();
            let (id, job) = lab.jobs.iter_mut().find(|(_, j)| j["status"] == "queued" && j["labels"].as_array().is_some_and(|l| l.iter().all(|l| r.labels.iter().any(|o| l == o.as_str()))))?;
            (job["status"], job["runner_id"], job["runner_name"], job["started_at"]) = (json!("in_progress"), json!(runner), json!(r.name), json!(crate::github::iso(now_ms)));
            *id
        };
        Some((id, self.event(id)))
    }

    /// It ended (`success`, `failure`, `cancelled`), with its log; a runner made for one job is taken out with it.
    pub fn finish(&self, id: u64, conclusion: &str, log: &str, now_ms: u64) -> (Vec<u8>, String) {
        {
            let mut lab = self.lab.lock().unwrap();
            let job = lab.jobs.get_mut(&id).unwrap();
            (job["status"], job["conclusion"], job["completed_at"]) = (json!("completed"), json!(conclusion), json!(crate::github::iso(now_ms)));
            let runner = job["runner_id"].as_u64().unwrap_or_default();
            lab.logs.insert(id, log.to_string());
            if lab.runners.get(&runner).is_some_and(|r| r.ephemeral) { lab.runners.remove(&runner); }
        }
        self.event(id)
    }

    /// Someone runs the job again there: it waits again, under the id it had.
    pub fn again(&self, id: u64) -> (Vec<u8>, String) { rerun(&mut self.lab.lock().unwrap(), id); self.event(id) }

    pub(crate) fn answer(&self, r: &Request) -> Option<Response> {
        let url = url::Url::parse(&r.url).ok()?;
        if url.host_str() != Some("gitea.com") { return None }
        self.asked.lock().unwrap().push(format!("{} {}", r.method, r.url));
        let ok = |status: u16, v: Value| Some(Response::new(status, "application/json", v.to_string()));
        // (A second Gitea, as one under a path of its own is: the same jobs and repositories, for what goes by the address.)
        let at = url.path().strip_prefix("/two").unwrap_or(url.path());
        // (An id that is no number is of nothing.)
        let n = |id: &str| id.parse::<u64>().unwrap_or_default();
        let gone = || Some(Response::new(404, "application/json", json!({ "errors": null, "message": "The target couldn't be found.", "url": format!("{URL}/api/swagger") }).to_string()));
        let mut lab = self.lab.lock().unwrap();
        if let Some((_, _, status)) = lab.failing.iter().find(|(m, part, _)| *m == r.method && r.url.contains(part.as_str())) { return Some(Response::new(*status, "application/json", json!({ "message": format!("{status} refused") }).to_string())) }
        if let Some(answer) = self.of_people(r, at, &lab.version) { return Some(answer) }
        let body: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        // A runner registers (actions-proto's `RunnerService.Register`, in its JSON): a 64-bit number is text there.
        if at == "/api/actions/runner.v1.RunnerService/Register" {
            if body["token"] != REGISTRATION { return Some(Response::new(404, "application/json", json!({ "code": "not_found", "message": "runner registration token not found" }).to_string())) }
            lab.next += 1;
            let id = 300 + lab.next;
            let labels: Vec<String> = body["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(str::to_string)).collect();
            let runner = Runner { id, name: body["name"].as_str().unwrap_or_default().into(), labels: labels.clone(), ephemeral: body["ephemeral"] == true && !lab.keeps_runners };
            lab.runners.insert(id, runner.clone());
            return ok(200, json!({ "runner": { "id": id.to_string(), "uuid": format!("00000000-0000-4000-8000-{id:012}"), "token": format!("gitea-runner-token-for-tests-{id}"), "name": runner.name, "version": body["version"], "labels": labels, "ephemeral": runner.ephemeral } }))
        }
        let Some(path) = at.strip_prefix("/api/v1/").map(str::to_string) else { return gone() };
        if r.method == "GET" && path == "version" { return ok(200, json!({ "version": lab.version })) }
        if r.header("authorization") != Some(&format!("token {TOKEN}")) || lab.revoked { return Some(Response::new(401, "application/json", json!({ "message": "invalid username, password or token", "url": format!("{URL}/api/swagger") }).to_string())) }
        let q: BTreeMap<String, String> = url.query_pairs().into_owned().collect();
        let segs: Vec<&str> = path.split('/').collect();
        let listed = |all: Vec<Value>| json!({ "total_count": all.len(), "jobs": if q.get("page").is_none_or(|p| p == "1") { all } else { vec![] } });
        let in_repo = match segs.as_slice() { ["repos", "acme", "app", rest @ ..] => rest, _ => &[] };
        match (r.method.as_str(), in_repo) {
            ("GET", []) if path == "user" => ok(200, json!({ "id": 1, "login": "mona", "full_name": "Mona Lisa", "email": "mona@example.com", "is_admin": false })),
            ("GET", []) if path == "user/repos" => ok(200, json!([
                { "id": REPO_ID, "full_name": PATH, "archived": false, "permissions": { "admin": !lab.administers_none, "push": true, "pull": true } },
                { "id": 8, "full_name": "acme/docs", "archived": false, "permissions": { "admin": false, "push": true, "pull": true } }])),
            ("GET", ["hooks"]) => ok(200, Value::Array(lab.hooks.values().map(|h| { let mut h = h.clone(); h.as_object_mut().unwrap().remove("secret"); h }).collect())),
            ("POST", ["hooks"]) => {
                lab.next += 1;
                let id = lab.next;
                let hook = json!({ "id": id, "type": body["type"], "active": body["active"], "events": body["events"], "config": { "url": body["config"]["url"], "content_type": body["config"]["content_type"] }, "secret": body["config"]["secret"] });
                lab.hooks.insert(id, hook.clone());
                ok(201, hook)
            }
            ("DELETE", ["hooks", id]) => match lab.hooks.remove(&n(id)) { Some(_) => Some(Response::new(204, "text/plain", "")), None => gone() },
            ("POST", ["actions", "runners", "registration-token"]) => ok(200, json!({ "token": REGISTRATION })),
            ("GET", ["actions", "runners", id]) => {
                let Some(runner) = lab.runners.get(&n(id)) else { return gone() };
                let busy = lab.jobs.values().any(|j| j["status"] == "in_progress" && j["runner_id"] == runner.id);
                ok(200, json!({ "id": runner.id, "name": runner.name, "status": "online", "busy": busy, "ephemeral": runner.ephemeral, "labels": runner.labels.iter().map(|l| json!({ "id": 0, "name": l, "type": "custom" })).collect::<Vec<_>>() }))
            }
            ("DELETE", ["actions", "runners", id]) => match lab.runners.remove(&n(id)) { Some(_) => Some(Response::new(204, "text/plain", "")), None => gone() },
            ("GET", ["actions", "jobs"]) => ok(200, listed(lab.jobs.values().filter(|j| q.get("status").is_none_or(|s| j["status"] == s.as_str())).cloned().collect())),
            ("GET", ["actions", "jobs", id]) => match lab.jobs.get(&n(id)) { Some(j) => ok(200, j.clone()), None => gone() },
            ("GET", ["actions", "jobs", id, "logs"]) => match lab.logs.get(&n(id)) { Some(l) => Some(Response::new(200, "text/plain", l.clone())), None => gone() },
            ("GET", ["actions", "runs", run]) => match lab.run(n(run)) { Some(v) => ok(200, v), None => gone() },
            ("GET", ["actions", "runs"]) => {
                let at = q.get("branch").map(|b| format!("@refs/heads/{b}")).unwrap_or_default();
                let runs: Vec<Value> = lab.runs.keys().rev().filter_map(|id| lab.run(*id)).filter(|r| r["path"].as_str().is_some_and(|p| p.ends_with(&at))).collect();
                ok(200, json!({ "total_count": runs.len(), "workflow_runs": runs }))
            }
            ("GET", ["actions", "runs", run, "jobs"]) => { let run = n(run); ok(200, listed(lab.jobs.values().filter(|j| j["run_id"] == run).cloned().collect())) }
            // (Whole runs, and from 28.0 alone.)
            ("POST", ["actions", "runs", run, "cancel"]) => {
                if superci_core::gitea::version_of(&lab.version).is_none_or(|v| v.0 < 28) { return gone() }
                let run = n(run);
                for j in lab.jobs.values_mut().filter(|j| j["run_id"] == run && j["status"] != "completed") { (j["status"], j["conclusion"]) = (json!("completed"), json!("cancelled")) }
                ok(200, json!({}))
            }
            ("POST", ["actions", "runs", _, "jobs", id, "rerun"]) => {
                let id = n(id);
                if lab.jobs.get(&id).and_then(|j| lab.run(j["run_id"].as_u64().unwrap_or_default())).is_none_or(|r| r["status"] != "completed") { return Some(Response::new(400, "application/json", json!({ "message": "this workflow run is not done" }).to_string())) }
                rerun(&mut lab, id);
                ok(201, lab.jobs[&id].clone())
            }
            ("GET", ["pulls", pull]) => match lab.pulls.get(&n(pull)) { Some(p) => ok(200, p.clone()), None => gone() },
            _ => gone(),
        }
    }
}

impl Lab {
    /// A run as its jobs have it now.
    fn run(&self, id: u64) -> Option<Value> {
        let mut run = self.runs.get(&id)?.clone();
        let jobs: Vec<&Value> = self.jobs.values().filter(|j| j["run_id"] == id).collect();
        let all = |k: &str, of: &str| jobs.iter().all(|j| j[k] == of);
        run["status"] = json!(if all("status", "completed") { "completed" } else if all("status", "queued") { "queued" } else { "in_progress" });
        run["conclusion"] = json!(if run["status"] != "completed" { "" } else if all("conclusion", "success") { "success" } else if jobs.iter().any(|j| j["conclusion"] == "failure") { "failure" } else { "cancelled" });
        Some(run)
    }
}

fn rerun(lab: &mut Lab, id: u64) {
    let j = lab.jobs.get_mut(&id).unwrap();
    (j["status"], j["conclusion"], j["runner_id"], j["runner_name"], j["started_at"], j["completed_at"]) = (json!("queued"), json!(""), json!(0), json!(""), json!(NO_TIME), json!(NO_TIME));
    j["run_attempt"] = json!(j["run_attempt"].as_u64().unwrap_or(1) + 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(g: &Gitea, method: &str, path: &str, body: Value) -> (u16, Value) {
        let r = g.answer(&Request::new(method, &format!("{URL}{path}")).with_header("authorization", &format!("token {TOKEN}")).with_body(body.to_string())).unwrap();
        (r.status, serde_json::from_slice(&r.body).unwrap_or_default())
    }

    /// The stand-in says no where Gitea does: what it does not have, a token it does not take, a runner nobody lets in.
    #[test]
    fn it_refuses_what_gitea_refuses() {
        let g = Gitea::default();
        assert!(g.answer(&Request::new("GET", "https://git.acme.dev/api/v1/user")).is_none() && g.answer(&Request::new("GET", "no address")).is_none());
        for (method, path) in [("GET", "/"), ("GET", "/api/v1/orgs/acme"), ("GET", "/api/v1/repos/acme/app/actions/runners/1"), ("GET", "/api/v1/repos/acme/app/actions/jobs/1"), ("GET", "/api/v1/repos/acme/app/actions/jobs/1/logs"), ("GET", "/api/v1/repos/acme/app/actions/runs/x"),
            ("GET", "/api/v1/repos/acme/app/pulls/1"), ("DELETE", "/api/v1/repos/acme/app/hooks/1"), ("DELETE", "/api/v1/repos/acme/app/actions/runners/1"), ("PUT", "/api/v1/repos/acme/app/hooks"), ("GET", "/api/v1/repos/acme/other/hooks")] {
            assert_eq!(ask(&g, method, path, Value::Null).0, 404, "{method} {path}");
        }
        assert_eq!(ask(&g, "POST", "/api/v1/repos/acme/app/actions/runs/1/jobs/2/rerun", Value::Null).0, 400);
        let register = "/api/actions/runner.v1.RunnerService/Register";
        assert_eq!(ask(&g, "POST", register, json!({ "token": "another" })).0, 404);
        // A call answered with an error is that one alone.
        g.fail("GET", "/user", 500);
        assert_eq!((ask(&g, "GET", "/api/v1/user", Value::Null).0, ask(&g, "GET", "/api/v1/version", Value::Null).0, ask(&g, "POST", "/api/v1/user", Value::Null).0), (500, 200, 404));
        g.fail_none();
        // For one job, when that is asked and this Gitea makes such.
        let one = |ask_for: bool| ask(&g, "POST", register, json!({ "token": REGISTRATION, "name": "r", "labels": ["superci"], "ephemeral": ask_for })).1["runner"]["ephemeral"].clone();
        assert_eq!((one(true), one(false)), (json!(true), json!(false)));
        g.keeps_runners();
        assert_eq!(one(true), false);
        g.administers_none();
        assert_eq!(ask(&g, "GET", "/two/api/v1/user/repos", Value::Null).1[0]["permissions"]["admin"], false);
        g.revoke();
        assert_eq!(ask(&g, "GET", "/api/v1/user", Value::Null).0, 401);
    }

    #[test]
    fn a_runner_takes_what_has_its_labels_and_a_run_ends_with_its_jobs() {
        let g = Gitea::default();
        let runner = ask(&g, "POST", "/api/actions/runner.v1.RunnerService/Register", json!({ "token": REGISTRATION, "labels": ["superci"] })).1["runner"]["id"].as_str().unwrap().parse::<u64>().unwrap();
        let at = format!("/api/v1/repos/acme/app/actions/runners/{runner}");
        let (other, _) = g.queue("docs", &["ubuntu-latest"], 0);
        assert!(g.take(runner, 0).is_none() && g.take(1, 0).is_none() && ask(&g, "GET", &at, Value::Null).1["busy"] == false);
        let (id, _) = g.queue("tests", &["superci"], 0);
        assert!(g.take(runner, 0).unwrap().0 == id && g.take(runner, 0).is_none() && ask(&g, "GET", &at, Value::Null).1["busy"] == true);
        // (Another of its runners has none.)
        let free = ask(&g, "POST", "/api/actions/runner.v1.RunnerService/Register", json!({ "token": REGISTRATION, "labels": ["superci"] })).1["runner"]["id"].as_str().unwrap().to_string();
        assert!(ask(&g, "GET", &format!("/api/v1/repos/acme/app/actions/runners/{free}"), Value::Null).1["busy"] == false);
        // Its run cancelled: its jobs that are not over, and no other run's.
        let run = g.job(id)["run_id"].as_u64().unwrap();
        for _ in 0..2 { assert_eq!(ask(&g, "POST", &format!("/api/v1/repos/acme/app/actions/runs/{run}/cancel"), Value::Null).0, 200) }
        assert!(g.job(id)["conclusion"] == "cancelled" && g.job(other)["status"] == "queued");
        // (Not run again while its run goes on; then it is.)
        let again = |id: u64| ask(&g, "POST", &format!("/api/v1/repos/acme/app/actions/runs/1/jobs/{id}/rerun"), Value::Null).0;
        assert_eq!((again(other), again(id)), (400, 201));
        assert!(g.job(id)["status"] == "queued" && g.job(id)["run_attempt"] == 2);
    }
}
