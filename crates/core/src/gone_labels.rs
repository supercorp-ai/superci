//! Jobs that name a label this control plane answers to no more. GitHub and GitLab hold such a job for a runner that
//! never comes, and tell of it as of any other: it was dropped as somebody else's, and every page said that all was well
//! while it waited. So the labels answered to are kept, and a job that names one taken out since is kept a day (GitHub
//! gives it up then), said in the status while it waits, and started once its label is back.
//! (A submodule of `plane`: it uses the control plane's own.)

use super::*;

/// The labels this control plane has answered to, each with when another's runner took a job of it last (0: none has).
pub(super) const KNOWN: &str = "labels-known";
/// A job that names one taken out, while it waits: `gone-label:<job>`, a GitLab job's `gone-label:gl<job>`.
const GONE: &str = "gone-label:";
/// How long a code host holds a job no runner takes.
const HELD_MS: u64 = 86_400_000;
/// How long one waits before it is said: a label can be taken out because another SuperCI has it, which takes the job.
const SAID_AFTER_MS: u64 = 60_000;
/// The same once another's runner is known to take that label's jobs: it may have to start a machine, or be full.
const ANOTHERS_MS: u64 = 600_000;
/// How many are started in one sweep, where each is started in it: the others in the next, a second later.
const AT_ONCE: usize = 10;

/// A job kept so: its label as written, and what its code host said of it, to be taken as if said now.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Gone { label: String, repo: String, link: String, at_ms: u64, #[serde(default)] app_id: Option<u64>, #[serde(default)] github: Option<serde_json::Value>, #[serde(default)] gitlab: Option<(String, gitlab::JobEvent)> }

/// What a label begins with: the one of this CI's it is a size or a queue of.
pub(super) fn base(label: &str) -> String { label.split('/').next().unwrap_or_default().to_ascii_lowercase() }

/// Whether that can be one of this CI's labels at all.
pub(super) fn can_be(base: &str) -> bool { base == "superci" || crate::spec::valid_label(base).is_ok() }

/// Whether a label is a route job's (see `route_jobs`): a CI's with `/route` after it, and nothing else.
pub(super) fn of_a_route(label: &str) -> bool { label.split_once('/').is_some_and(|(_, asked)| asked.eq_ignore_ascii_case("route")) }

/// What is needed of a GitHub job's event to take the job later as it would have been taken.
fn said(payload: &serde_json::Value) -> serde_json::Value {
    let of = |at: &serde_json::Value, keys: &[&str]| serde_json::Value::Object(keys.iter().map(|k| (k.to_string(), at[*k].clone())).collect());
    serde_json::json!({ "action": "queued", "installation": of(&payload["installation"], &["id"]), "repository": of(&payload["repository"], &["id", "full_name", "private", "default_branch"]),
        "workflow_job": of(&payload["workflow_job"], &["id", "run_id", "run_attempt", "created_at", "labels", "name", "workflow_name", "head_branch"]) })
}

impl<'a> ControlPlane<'a> {
    /// The labels answered to so far. From before they were kept: those the newest jobs were run under.
    async fn known_labels(&self) -> Result<BTreeMap<String, u64>> {
        if let Some(known) = get_json(self.store, KNOWN).await? { return Ok(known) }
        // (A job at a provider with runners of its own has that provider's label.)
        let ran = self.newest_jobs(50).await?.into_iter().filter(|j| !j.there).map(|j| base(&j.label));
        Ok(ran.filter(|l| can_be(l)).map(|l| (l, 0)).collect())
    }

    /// From the sweep: those answered to now, kept among them.
    pub(super) async fn keep_labels(&self) -> Result<()> {
        let was = self.known_labels().await?;
        let mut known = was.clone();
        self.config.labels().into_iter().for_each(|l| { known.entry(l).or_default(); });
        if known == was && self.store.get(KNOWN).await?.is_some() { return Ok(()) }
        put_json(self.store, KNOWN, &known).await
    }

    /// The same when the status is read, where one is new since the last sweep (five minutes ago, in an idle control
    /// plane): it could be taken out again before the next, and its jobs would be nobody's.
    pub(super) async fn keep_new_label(&self, known: Option<&str>) {
        let known: BTreeMap<String, u64> = known.and_then(|k| serde_json::from_str(k).ok()).unwrap_or_default();
        if self.config.labels().iter().any(|l| !known.contains_key(l)) { let _ = self.keep_labels().await; }
    }

    /// Those of them answered to no more.
    async fn gone_labels(&self) -> Result<Vec<String>> {
        let now = self.config.labels();
        Ok(self.known_labels().await?.into_keys().filter(|l| !now.contains(l)).collect())
    }

    /// A GitHub job's event with none of this control plane's labels: kept while the job waits for one taken out. Given
    /// back when the job was taken before that: it is this control plane's to its end.
    pub(super) async fn gone_job(&self, payload: &serde_json::Value, app: &App) -> Result<Option<github::JobEvent>> {
        // (Most jobs beside SuperCI's name one of GitHub's own machines: no need to read what was answered to.)
        let own = |l: &str| ["ubuntu-", "windows-", "macos-"].iter().any(|o| l.to_ascii_lowercase().starts_with(o));
        if payload["workflow_job"]["labels"].as_array().is_none_or(|l| l.iter().filter_map(|l| l.as_str()).all(own)) { return Ok(None) }
        let Some(ev) = github::our_job_among(payload, &self.gone_labels().await?, &app.owner) else { return Ok(None) };
        if self.store.get_many(&[format!("job:{}", ev.job_id), format!("route:{}", ev.job_id)]).await?.iter().any(Option::is_some) { return Ok(Some(ev)) }
        let key = format!("{GONE}{}", ev.job_id);
        if ev.action == "queued" {
            let link = format!("{}/{}/actions/runs/{}", github::web_base(app.host.as_deref()), ev.repo, ev.run_id);
            self.keep_gone(&key, Gone { label: ev.label, repo: ev.repo, link, at_ms: self.clock.now_ms(), app_id: Some(app.id), github: Some(said(payload)), gitlab: None }).await?;
            return Ok(None)
        }
        if ev.action == "in_progress" {
            let mut known = self.known_labels().await?;
            known.insert(base(&ev.label), self.clock.now_ms());
            put_json(self.store, KNOWN, &known).await?;
        }
        self.store.delete(&key).await?;
        Ok(None)
    }

    /// A GitLab job that waits, with none of this control plane's labels among its tags.
    pub(super) async fn gone_gitlab_job(&self, gl: &GitLab, ev: &gitlab::JobEvent, tags: &[String]) -> Result<()> {
        let gone = self.gone_labels().await?;
        let Some(label) = tags.iter().find(|t| Spec::parse_among(t, &gone).is_some()) else { return Ok(()) };
        let link = format!("{}/{}/-/pipelines/{}", gl.url.trim_end_matches('/'), ev.project, ev.pipeline_id);
        let kept = Gone { label: label.clone(), repo: ev.project.clone(), link, at_ms: self.clock.now_ms(), app_id: None, github: None, gitlab: Some((gl.id.clone(), ev.clone())) };
        self.keep_gone(&format!("{GONE}gl{}", gitlab::local(&gl.id, ev.job_id)), kept).await
    }

    /// One of GitLab's that waits no more.
    pub(super) async fn gone_gitlab_over(&self, gl: &GitLab, ev: &gitlab::JobEvent) -> Result<()> { self.store.delete(&format!("{GONE}gl{}", gitlab::local(&gl.id, ev.job_id))).await }

    /// (Told of again, by a second delivery or found by asking GitLab: since when it waits is as it was.)
    async fn keep_gone(&self, key: &str, job: Gone) -> Result<()> {
        if self.store.get(key).await?.is_some() { return Ok(()) }
        self.store.put_until(key, crate::io::json(&job), job.at_ms + HELD_MS).await
    }

    async fn kept_gone(&self) -> Result<Vec<(String, Gone)>> {
        Ok(self.store.list(GONE).await?.into_iter().filter_map(|(k, v)| Some((k, serde_json::from_str::<Gone>(&v).ok()?))).filter(|(_, g)| self.clock.now_ms().saturating_sub(g.at_ms) < HELD_MS).collect())
    }

    /// For the status: the jobs that wait for a label taken out, by label and repository, with the newest one's run.
    pub(super) async fn labels_gone(&self) -> Result<Vec<serde_json::Value>> {
        let mut kept: Vec<Gone> = self.kept_gone().await?.into_iter().map(|(_, g)| g).collect();
        if kept.is_empty() { return Ok(vec![]) }
        kept.sort_by_key(|g| g.at_ms);
        let (labels, known, now) = (self.config.labels(), self.known_labels().await?, self.clock.now_ms());
        // (Back: asked for right after the change, as a page waits for it to be taken. Those that wait are started now,
        // or by the next sweep where that cannot be asked for.)
        if kept.iter().any(|g| labels.contains(&base(&g.label))) { let _ = self.timer.wake_in(1_000).await; }
        let mut out: Vec<(String, String, u64, String)> = vec![];
        kept.into_iter().for_each(|g| {
            let label = base(&g.label);
            let after = if known.get(&label).is_some_and(|at| *at > 0) { ANOTHERS_MS } else { SAID_AFTER_MS };
            if labels.contains(&label) || now.saturating_sub(g.at_ms) < after { return }
            match out.iter_mut().find(|o| (&o.0, &o.1) == (&label, &g.repo)) { Some(o) => (o.2, o.3) = (o.2 + 1, g.link), None => out.push((label, g.repo, 1, g.link)) }
        });
        Ok(out.into_iter().map(|(label, repo, jobs, link)| serde_json::json!({ "label": label, "repo": repo, "jobs": jobs, "link": link })).collect())
    }

    /// For the status: the labels taken out whose jobs are looked for, of those kept as it was read.
    pub(super) fn labels_removed(&self, known: Option<String>) -> Vec<String> {
        let now = self.config.labels();
        known.and_then(|k| serde_json::from_str::<BTreeMap<String, u64>>(&k).ok()).unwrap_or_default().into_keys().filter(|l| !now.contains(l)).collect()
    }

    /// `POST /labels/ignore`: another's runners serve a label taken out, somebody says. Its jobs are nobody's here from
    /// now on, as those of a label it never had, until it has had the label again.
    pub(super) async fn ignore_label(&self, req: &Request) -> Result<Response> {
        let label = base(serde_json::from_slice::<serde_json::Value>(&req.body).unwrap_or_default()["label"].as_str().unwrap_or_default());
        if self.config.labels().contains(&label) { return Ok(Response::text(409, &format!("{label} is one of this CI's labels: remove it first"))) }
        let mut known = self.known_labels().await?;
        if known.remove(&label).is_some() { put_json(self.store, KNOWN, &known).await? }
        for (key, _) in self.kept_gone().await?.into_iter().filter(|(_, g)| base(&g.label) == label) { self.store.delete(&key).await? }
        Ok(Response::json(&serde_json::json!({ "ok": true, "label": label })))
    }

    /// From the sweep: those whose label is back are started, each once the request is answered where the runtime can.
    pub(super) async fn labels_back(&self, plane_url: &str) -> Result<()> {
        let labels = self.config.labels();
        let back: Vec<String> = self.kept_gone().await?.into_iter().filter(|(_, g)| labels.contains(&base(&g.label))).map(|(k, _)| k).collect();
        for key in back.iter().take(AT_ONCE) {
            if self.timer.later(&format!("label {key}")) { continue }
            // (One that could not be asked after now is, in the next sweep.)
            let _ = self.label_back(plane_url, key).await;
        }
        if back.len() > AT_ONCE { self.timer.wake_in(1_000).await? }
        Ok(())
    }

    /// One of them, taken as its code host told of it, when that still holds it.
    pub(super) async fn label_back(&self, plane_url: &str, key: &str) -> Result<()> {
        let Some(g) = get_json::<Gone>(self.store, key).await? else { return Ok(()) };
        if let Some((id, ev)) = g.gitlab {
            // (It asks GitLab itself whether the job still waits.)
            if let Some(gl) = self.config.gitlabs().find(|gl| gl.id == id) { self.gitlab_job_event(gl, ev, plane_url).await?; }
        } else if let Some((app, ev)) = self.app_by_id(g.app_id).and_then(|app| Some((app, github::our_job_among(g.github.as_ref()?, &self.config.labels(), &app.owner)?))) {
            let token = self.installation_token(app, ev.installation_id).await?;
            if github::job_status(self.http, &app.api(), &token, &ev.repo, ev.job_id).await? == "queued" {
                if of_a_route(&ev.label) { self.route_queued(&ev, app).await? } else { self.launch(plane_url, &ev, app).await? }
            }
        }
        self.store.delete(key).await
    }
}
