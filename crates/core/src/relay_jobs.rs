//! Relay jobs at the control plane: a job whose label is a SuperCI label with `/relay` after it (`superci/cpu=8/relay`,
//! as `.github/workflows/relay.yml` gives it from its `runs-on` input) routes the job after it. The control plane
//! registers a just-in-time runner for it, takes the job as that runner (see `crate::relay`), decides where the routed
//! job goes by the order, as it would its own job, and ends the relay with the label in its `runner` output:
//! a runner service's own label (GitHub's `ubuntu-24.04`, a vendor's), so that it starts there directly with no
//! carrier; or SuperCI's label, for a machine the control plane starts.
use super::*;
use crate::relay;
use serde_json::Value;

/// A relay job as the control plane keeps it (`relay:<job id>`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Relay {
    pub job_id: u64,
    #[serde(default)] pub run_id: u64,
    pub repo: String,
    pub installation_id: u64,
    #[serde(default)] pub app_id: Option<u64>,
    #[serde(default)] pub public: bool,
    /// Its own label (`superci/relay`), its runner's.
    pub label: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub workflow: String,
    /// queued, taking, routed, refused (its label can never run), failed.
    pub state: String,
    /// How many times it was taken (again, by the sweep, when an earlier try never ended).
    #[serde(default, skip_serializing_if = "is_zero")] pub tries: u32,
    pub at_ms: u64,
    /// When GitHub made the job, and when the relay ended it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub queued_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub ended_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub runner_id: Option<u64>,
    /// What it routed: the label asked for (`SUPERCI_RUNS_ON`), the one it gave, the row that will run it, and why
    /// it gave the label asked for when no row took it here.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub asked: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub routed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub place: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub error: Option<String>,
    /// Each step's time (ms from `at_ms`), for how long a relay takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub steps: Vec<(String, u64)>,
}

fn is_zero(n: &u32) -> bool { *n == 0 }

/// How long the relay's runner waits for GitHub to hand it a job, and how many times it asks at most.
const RELAY_WAIT_MS: u64 = 20_000;
const RELAY_ASKS: u32 = 10;
/// How long a relay is kept once it ended; how long one not ended may be before the sweep takes it again (queued: its
/// later work never came; taking: it stopped part way), and how many tries it gets.
const RELAY_KEPT_MS: u64 = 7 * 86_400_000;
const RELAY_QUEUED_MS: u64 = 60_000;
const RELAY_TAKING_MS: u64 = 180_000;
const RELAY_TRIES: u32 = 3;
/// How long the latest runner version is kept, once read.
const VERSION_KEPT_MS: u64 = 6 * 3_600_000;

impl<'a> ControlPlane<'a> {
    /// Whether a label is one of this control plane's relay labels: one of its labels, then `/relay`.
    pub(super) fn is_relay(&self, label: &str) -> bool { self.relayed(label).is_some() }

    /// The label a relay label routes (`superci/cpu=8` of `superci/cpu=8/relay`).
    pub(super) fn relayed(&self, label: &str) -> Option<String> {
        let l = label.to_ascii_lowercase();
        let asked = l.strip_suffix("/relay")?;
        self.config.labels().iter().any(|b| asked == b.as_str() || asked.starts_with(&format!("{b}/"))).then(|| asked.to_string())
    }

    pub(super) async fn relay_queued(&self, ev: &github::JobEvent, app: &App) -> Result<()> {
        let key = format!("relay:{}", ev.job_id);
        let r = Relay { job_id: ev.job_id, run_id: ev.run_id, repo: ev.repo.clone(), installation_id: ev.installation_id, app_id: Some(app.id), public: ev.public,
            label: ev.label.clone(), name: ev.name.clone(), workflow: ev.workflow.clone(), state: "queued".into(), at_ms: self.clock.now_ms(), queued_ms: ev.created_ms, ..Default::default() };
        // (Once, however many deliveries of the event come; marked live for the sweep until it ends.)
        if !self.store.put_if_absent(&key, crate::io::json(&r)).await? { return Ok(()) }
        self.store.put_until(&format!("relay-live:{}", ev.job_id), String::new(), r.at_ms + RELAY_KEPT_MS).await?;
        if self.timer.later(&format!("relay {}", ev.job_id)) { return Ok(()) }
        self.relay(&key).await
    }

    pub(super) async fn relay_completed(&self, ev: &github::JobEvent) -> Result<()> {
        let key = format!("relay:{}", ev.job_id);
        let Some(mut r) = get_json::<Relay>(self.store, &key).await? else { return Ok(()) };
        // (A relay job cancelled before its runner took it: its runner is taken out.)
        if r.state == "queued" || r.state == "taking" {
            r.state = "failed".into();
            r.error.get_or_insert_with(|| format!("ended at GitHub ({}) before the relay took it", ev.conclusion.as_deref().unwrap_or("cancelled")));
            self.relay_end(&key, &mut r).await?;
        }
        Ok(())
    }

    /// A relay that ended: kept a week, no longer live.
    async fn relay_end(&self, key: &str, r: &mut Relay) -> Result<()> {
        let now = self.clock.now_ms();
        r.ended_ms = Some(now);
        self.store.put_until(key, crate::io::json(&*r), now + RELAY_KEPT_MS).await?;
        self.store.delete(&format!("relay-live:{}", r.job_id)).await
    }

    /// From the sweep: each relay not ended. One whose later work never came is taken now; one stopped part way
    /// has its runner taken out and is taken again, a few times at most.
    pub(super) async fn relays_left(&self) -> Result<()> {
        let now = self.clock.now_ms();
        for (live, _) in self.store.list("relay-live:").await? {
            let key = format!("relay:{}", live.trim_start_matches("relay-live:"));
            let Some(mut r) = get_json::<Relay>(self.store, &key).await? else { self.store.delete(&live).await?; continue };
            let since = now.saturating_sub(r.at_ms);
            match r.state.as_str() {
                "queued" if since >= RELAY_QUEUED_MS => self.relay(&key).await?,
                "taking" if since >= RELAY_TAKING_MS => {
                    self.relay_unregister(&r).await;
                    r.runner_id = None;
                    if r.tries + 1 >= RELAY_TRIES {
                        r.state = "failed".into();
                        r.error = Some(format!("stopped part way {} times", r.tries + 1));
                        self.relay_end(&key, &mut r).await?;
                    } else {
                        (r.state, r.tries, r.at_ms) = ("queued".into(), r.tries + 1, now);
                        put_json(self.store, &key, &r).await?;
                        self.relay(&key).await?;
                    }
                }
                "queued" | "taking" => {}
                _ => self.store.delete(&live).await?,
            }
        }
        Ok(())
    }

    /// Takes a relay's runner out at GitHub (it keeps an idle just-in-time runner registered).
    async fn relay_unregister(&self, r: &Relay) {
        let (Some(id), Some(app)) = (r.runner_id, r.app_id.and_then(|id| self.config.apps().find(|a| a.id == id)).or(self.config.app.as_ref())) else { return };
        if let Ok(token) = self.installation_token(app, r.installation_id).await { let _ = github::delete_runner(self.http, &app.api(), &token, &Self::owner_of(app), &r.repo, id).await; }
    }

    fn relay_step(&self, r: &mut Relay, what: &str) { r.steps.push((what.to_string(), self.clock.now_ms().saturating_sub(r.at_ms))) }

    /// Takes a relay job and routes it (see the module's note).
    pub(super) async fn relay(&self, key: &str) -> Result<()> {
        let Some(mut r) = get_json::<Relay>(self.store, key).await? else { return Ok(()) };
        if r.state != "queued" { return Ok(()) }
        r.state = "taking".into();
        put_json(self.store, key, &r).await?;
        let app = match r.app_id.and_then(|id| self.config.apps().find(|a| a.id == id)).or(self.config.app.as_ref()) { Some(a) => a, None => return Ok(()) };
        let owner = Self::owner_of(app);
        let taken: Result<()> = async {
            let token = self.installation_token(app, r.installation_id).await?;
            let name = format!("{}-relay-{}", runner_prefix(self.config.name(), &self.config.plane_id), r.job_id);
            let (jit, runner_id) = github::jit_config(self.http, &app.api(), &token, &owner, &r.repo, &name, &[&r.label], "/home/runner/work").await?;
            r.runner_id = Some(runner_id);
            self.relay_step(&mut r, "registered");
            self.relay_take(&jit, &mut r, &app.api()).await
        }.await;
        if let Err(e) = taken {
            r.state = "failed".into();
            r.error = Some(e);
            // (Its runner, if it took no job, is taken out.)
            self.relay_unregister(&r).await;
        }
        self.relay_end(key, &mut r).await
    }

    async fn runner_version(&self, api: &str) -> String {
        let now = self.clock.now_ms();
        if let Ok(Some((v, at))) = get_json::<(String, u64)>(self.store, "relay_version").await { if now.saturating_sub(at) < VERSION_KEPT_MS { return v } }
        match relay::latest_version(self.http, api).await {
            Some(v) => { let _ = put_json(self.store, "relay_version", &(v.clone(), now)).await; v }
            None => relay::RUNNER_VERSION.to_string(),
        }
    }

    async fn relay_take(&self, encoded: &str, r: &mut Relay, api: &str) -> Result<()> {
        let jit = relay::decode(encoded)?;
        let version = self.runner_version(api).await;
        let token = relay::token(self.http, &jit, self.clock.now_ms() / 1000).await?;
        self.relay_step(r, "token");
        let mut broker = jit.broker.clone();
        let session = relay::session(self.http, &jit, &token, &version).await?;
        self.relay_step(r, "session");
        let done: Result<()> = async {
            let until = self.clock.now_ms() + RELAY_WAIT_MS;
            let mut asks = 0;
            let req = loop {
                if let Some(req) = relay::message(self.http, &mut broker, &token, &session, &version).await? { break req }
                asks += 1;
                if self.clock.now_ms() >= until || asks >= RELAY_ASKS { return Err(format!("GitHub handed the relay's runner no job in {} s", RELAY_WAIT_MS / 1000)) }
            };
            self.relay_step(r, "message");
            if let Err(e) = relay::acknowledge(self.http, &broker, &token, &session, &version, &req).await { r.note = Some(format!("acknowledge: {e}")) }
            let job = relay::acquire(self.http, &token, &req).await?;
            self.relay_step(r, "acquired");
            // (GitHub may hand the runner another relay job with the same label: the one it got is routed, by its own
            // repository and env.)
            let github = relay::plain(&job["contextData"]["github"]);
            let repo = github["repository"].as_str().map(str::to_string).unwrap_or_else(|| r.repo.clone());
            let public = match &github["event"]["repository"]["private"] { Value::Bool(p) => !p, _ => r.public };
            let run_id = github["run_id"].as_str().and_then(|i| i.parse().ok()).unwrap_or(r.run_id);
            // (The run it is part of, as a job's record says it, for its queue's rules.)
            let run = Job { repo, run_id, public, installation_id: r.installation_id, app_id: r.app_id, ..Default::default() };
            let route = self.relay_route(&r.label.clone(), &run).await;
            relay::complete(self.http, &req, &job, &[("runner", &route.routed)], route.fails.as_deref()).await?;
            self.relay_step(r, "completed");
            r.state = if route.fails.is_some() { "refused" } else { "routed" }.into();
            (r.asked, r.routed, r.place, r.note) = (Some(route.asked), Some(route.routed), route.place, route.fails.or(route.note).or(r.note.take()));
            Ok(())
        }.await;
        let _ = relay::end_session(self.http, &broker, &token, &session).await;
        done
    }

    /// Where the job a relay routes goes (see `Route`).
    async fn relay_route(&self, relay_label: &str, run: &Job) -> Route {
        let (repo, public) = (run.repo.as_str(), run.public);
        let asked = self.relayed(relay_label).unwrap_or_else(|| self.config.label.clone());
        // (Given back as asked: SuperCI's own path then runs it, or says why not.)
        let same = |note: String| Route { asked: asked.clone(), routed: asked.clone(), place: None, note: Some(note), fails: None };
        // (A label that can never run: the relay fails, saying why, and the job after it is skipped.)
        let fails = |why: String| Route { asked: asked.clone(), routed: asked.clone(), place: None, note: None, fails: Some(why) };
        let spec = match self.config.parse(&asked) {
            Some(Ok(s)) => self.config.machine_for(&s),
            Some(Err(e)) => return fails(e),
            None => return fails(format!("{asked} is not this control plane's label")),
        };
        // A public repository's run from outside it (a fork's pull request, pull_request_target): never your own
        // machines, GitHub's own, as the fork check in a plain `runs-on` line gives it. In doubt, GitHub's too.
        if public {
            let outside = match self.github_for(run).await {
                Some((app, token)) => github::run_from_outside(self.http, &app.api(), &token, repo, run.run_id).await.unwrap_or_else(|e| Some(format!("not known to be from the repository itself ({e})"))),
                None => Some("not known to be from the repository itself (GitHub is not connected)".into()),
            };
            if let Some(why) = outside {
                let own = crate::vendors::vendor("github").and_then(|v| v.carrier_machine(&spec, true)).map_or("ubuntu-latest".to_string(), |m| m.label.to_string());
                return Route { asked: asked.clone(), routed: own, place: Some("github".into()), note: Some(format!("{why}: GitHub's own runner")), fails: None };
            }
        }
        let queue = match self.config.queue_for(spec.queue.as_deref()) { Ok(q) => q, Err(e) => return fails(e) };
        // (Its queue's rules, checked here as for any job (a repository pinned to another queue; a run its rules do
        // not take): refused, the label is given back, and SuperCI's own path says why.)
        if let Some(why) = self.config.pinned_elsewhere(&queue.name, repo) { return same(why) }
        if let Some(why) = self.queue_refuses(&queue, run).await { return same(why) }
        let places = match self.place(&queue, &spec, false, false, &SpotOut::default(), false, &[], Some((repo, public)), Some(public), true).await {
            Ok(Placement::Run(p, _)) => p,
            Ok(Placement::Wait(w)) => return same(w),
            Ok(Placement::Fail(f)) => return fails(f),
            Err(e) => return same(e),
        };
        // (A public repository not allowed on your own machines: only a runner service's row can take it.)
        let refused = public && !self.config.routing.allows_public(repo);
        let now = self.clock.now_ms();
        let mut full = None;
        for (i, (row, runner, _)) in places.iter().enumerate() {
            if refused && !matches!(runner, Runner::Carrier(..)) { continue }
            // (Computers with no room now: the next row, unless they are the last, where the job waits for one.)
            if let Runner::Hosts(_) = runner {
                let hosts = crate::hosts::of_runner(self.store, row).await.unwrap_or_default();
                if i + 1 < places.len() && !crate::hosts::has_room(&hosts, &spec, now, Some(public)) { full.get_or_insert(format!("{row} had no room")); continue }
            }
            let routed = match runner { Runner::Carrier(_, m) => m.label.to_string(), _ => asked.clone() };
            return Route { asked: asked.clone(), routed, place: Some(row.clone()), note: full, fails: None };
        }
        if refused { return fails(format!("{repo} is a public repository: allow it in the dashboard (Settings) for its jobs to run on your clouds and computers, or put a runner service (GitHub, Blacksmith) in the job's queue")) }
        same(full.unwrap_or_default())
    }
}

/// Where a relay sends its job: the label asked for, the label given, the row that takes it, a note of why when the
/// label asked for is given back, and why the relay fails when the label can never run.
struct Route { asked: String, routed: String, place: Option<String>, note: Option<String>, fails: Option<String> }
