//! Route jobs at the control plane: a job whose label is a SuperCI label with `/route` after it (`superci/route`, as
//! `.github/workflows/route.yml` gives it) routes the jobs of its run that its `jobs` input lists. The control plane
//! registers a just-in-time runner for it, takes the job as that runner (see `crate::route`), decides where each job
//! goes by the order, as it would its own job, one after another (the room each takes, on your computers or at a
//! runner service, is not there for the next), and ends the route with each job's label in its `runs-on` output:
//! a runner service's own label (GitHub's `ubuntu-24.04`, a vendor's), so that it starts there directly with no
//! carrier; or SuperCI's label, for a machine the control plane starts.
use super::*;
use crate::route;
use serde_json::Value;

/// A route job as the control plane keeps it (`route:<job id>`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Route {
    pub job_id: u64,
    #[serde(default)] pub run_id: u64,
    pub repo: String,
    pub installation_id: u64,
    #[serde(default)] pub app_id: Option<u64>,
    #[serde(default)] pub public: bool,
    /// Its own label (`superci/route`), its runner's.
    pub label: String,
    #[serde(default)] pub name: String,
    #[serde(default)] pub workflow: String,
    /// queued, taking, routed, refused (its label can never run), failed.
    pub state: String,
    /// How many times it was taken (again, by the sweep, when an earlier try never ended).
    #[serde(default, skip_serializing_if = "is_zero")] pub tries: u32,
    pub at_ms: u64,
    /// When GitHub made the job, and when the route ended it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub queued_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub ended_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub runner_id: Option<u64>,
    /// Each job it routed, leg by leg.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub routes: Vec<Routed>,
    /// Why it failed when a job's label can never run; else what GitHub said of it along the way.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub error: Option<String>,
    /// Each step's time (ms from `at_ms`), for how long a route takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub steps: Vec<(String, u64)>,
}

/// A job a route routed: its key in the route's list (and its leg, from 0, when it lists a matrix's legs), the label
/// asked for, the one it gave, the row that will run it, and why, when that is not plain.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Routed {
    pub job: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub leg: Option<u32>,
    pub asked: String,
    pub routed: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub place: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub note: Option<String>,
}

fn is_zero(n: &u32) -> bool { *n == 0 }

/// One job of a route's `jobs` list: its key, its label, and how many legs, when it lists a matrix's.
#[derive(Debug, PartialEq)]
pub struct Listed { pub job: String, pub label: String, pub count: Option<u32> }

/// The most legs a matrix has (GitHub's limit).
const MOST_LEGS: u32 = 256;

/// A route's `jobs` list, as written: YAML, a line per job, its label (`build: superci`), or for a matrix's legs
/// `e2e: { runs-on: superci/cpu=4, count: 3 }`.
pub fn listed(text: &str) -> std::result::Result<Vec<Listed>, String> {
    let none = "the route job lists no job: give it `jobs:`, a line per job, such as `build: superci`".to_string();
    if text.trim().is_empty() { return Err(none) }
    let node = crate::workflow::parse(text).map_err(|e| format!("its jobs are not YAML ({})", e.trim_start_matches("the workflow file is not YAML: ")))?;
    let crate::workflow::Node::Map { pairs, .. } = &node else { return Err(none) };
    let mut out: Vec<Listed> = vec![];
    for (k, v) in pairs {
        let job = k.text().unwrap_or_default().trim().to_string();
        if job.is_empty() { return Err(none) }
        if out.iter().any(|l| l.job == job) { return Err(format!("{job} is listed twice")) }
        let shape = || format!("{job}: a label (`{job}: superci`), or a matrix's legs (`{job}: {{ runs-on: superci, count: 3 }}`)");
        let (label, count) = match v {
            crate::workflow::Node::Scalar { text, .. } => (text.clone(), None),
            crate::workflow::Node::Map { pairs, .. } => {
                if let Some(other) = pairs.iter().filter_map(|(k, _)| k.text()).find(|k| !["runs-on", "count"].contains(k)) { return Err(format!("{job}: {other} is not one of runs-on and count")) }
                let label = v.get("runs-on").and_then(|l| l.text()).ok_or_else(shape)?.to_string();
                let count = match v.get("count") {
                    None => None,
                    Some(c) => Some(c.text().and_then(|c| c.trim().parse::<u32>().ok()).filter(|c| (1..=MOST_LEGS).contains(c))
                        .ok_or_else(|| format!("{job}: count is how many legs its matrix has, from 1 to {MOST_LEGS}"))?),
                };
                (label, count)
            }
            _ => return Err(shape()),
        };
        let label = label.trim().to_ascii_lowercase();
        if label.is_empty() { return Err(shape()) }
        out.push(Listed { job, label, count });
    }
    if out.is_empty() { return Err(none) }
    Ok(out)
}

/// How long the route job's runner waits for GitHub to hand it a job, and how many times it asks at most.
const ROUTE_WAIT_MS: u64 = 20_000;
const ROUTE_ASKS: u32 = 10;
/// How long a route is kept once it ended; how long one not ended may be before the sweep takes it again (queued: its
/// later work never came; taking: it stopped part way), and how many tries it gets.
const ROUTE_KEPT_MS: u64 = 7 * 86_400_000;
const ROUTE_QUEUED_MS: u64 = 60_000;
const ROUTE_TAKING_MS: u64 = 180_000;
const ROUTE_TRIES: u32 = 3;
/// How long the latest runner version is kept, once read.
const VERSION_KEPT_MS: u64 = 6 * 3_600_000;

impl<'a> ControlPlane<'a> {
    /// Whether a label is one of this control plane's route labels: one of its labels, then `/route`.
    pub(super) fn is_route(&self, label: &str) -> bool {
        let l = label.to_ascii_lowercase();
        l.strip_suffix("/route").is_some_and(|asked| self.config.labels().iter().any(|b| asked == b.as_str()))
    }

    pub(super) async fn route_queued(&self, ev: &github::JobEvent, app: &App) -> Result<()> {
        let key = format!("route:{}", ev.job_id);
        let r = Route { job_id: ev.job_id, run_id: ev.run_id, repo: ev.repo.clone(), installation_id: ev.installation_id, app_id: Some(app.id), public: ev.public,
            label: ev.label.clone(), name: ev.name.clone(), workflow: ev.workflow.clone(), state: "queued".into(), at_ms: self.clock.now_ms(), queued_ms: ev.created_ms, ..Default::default() };
        // (Once, however many deliveries of the event come; marked live for the sweep until it ends.)
        if !self.store.put_if_absent(&key, crate::io::json(&r)).await? { return Ok(()) }
        self.store.put_until(&format!("route-live:{}", ev.job_id), String::new(), r.at_ms + ROUTE_KEPT_MS).await?;
        if self.timer.later(&format!("route {}", ev.job_id)) { return Ok(()) }
        self.take_route(&key).await
    }

    pub(super) async fn route_completed(&self, ev: &github::JobEvent) -> Result<()> {
        let key = format!("route:{}", ev.job_id);
        let Some(mut r) = get_json::<Route>(self.store, &key).await? else { return Ok(()) };
        // (A route job cancelled before its runner took it: its runner is taken out.)
        if r.state == "queued" || r.state == "taking" {
            r.state = "failed".into();
            r.error.get_or_insert_with(|| format!("ended at GitHub ({}) before SuperCI took it", ev.conclusion.as_deref().unwrap_or("cancelled")));
            self.route_end(&key, &mut r).await?;
        }
        Ok(())
    }

    /// A route that ended: kept a week, no longer live.
    async fn route_end(&self, key: &str, r: &mut Route) -> Result<()> {
        let now = self.clock.now_ms();
        r.ended_ms = Some(now);
        self.store.put_until(key, crate::io::json(&*r), now + ROUTE_KEPT_MS).await?;
        self.store.delete(&format!("route-live:{}", r.job_id)).await
    }

    /// From the sweep: each route not ended. One whose later work never came is taken now; one stopped part way
    /// has its runner taken out and is taken again, a few times at most.
    pub(super) async fn routes_left(&self) -> Result<()> {
        let now = self.clock.now_ms();
        for (live, _) in self.store.list("route-live:").await? {
            let key = format!("route:{}", live.trim_start_matches("route-live:"));
            let Some(mut r) = get_json::<Route>(self.store, &key).await? else { self.store.delete(&live).await?; continue };
            let since = now.saturating_sub(r.at_ms);
            match r.state.as_str() {
                "queued" if since >= ROUTE_QUEUED_MS => self.take_route(&key).await?,
                "taking" if since >= ROUTE_TAKING_MS => {
                    self.route_unregister(&r).await;
                    r.runner_id = None;
                    if r.tries + 1 >= ROUTE_TRIES {
                        r.state = "failed".into();
                        r.error = Some(format!("stopped part way {} times", r.tries + 1));
                        self.route_end(&key, &mut r).await?;
                    } else {
                        (r.state, r.tries, r.at_ms) = ("queued".into(), r.tries + 1, now);
                        put_json(self.store, &key, &r).await?;
                        self.take_route(&key).await?;
                    }
                }
                "queued" | "taking" => {}
                _ => self.store.delete(&live).await?,
            }
        }
        Ok(())
    }

    /// Takes a route's runner out at GitHub (it keeps an idle just-in-time runner registered).
    async fn route_unregister(&self, r: &Route) {
        let (Some(id), Some(app)) = (r.runner_id, self.app_by_id(r.app_id)) else { return };
        // (Not taken out, it is gone with GitHub's own sweep of idle just-in-time runners.)
        let _: Result<()> = async { github::delete_runner(self.http, &app.api(), &self.installation_token(app, r.installation_id).await?, &Self::owner_of(app), &r.repo, id).await }.await;
    }

    fn route_step(&self, r: &mut Route, what: &str) { r.steps.push((what.to_string(), self.clock.now_ms().saturating_sub(r.at_ms))) }

    /// Takes a route job and routes it (see the module's note).
    pub(super) async fn take_route(&self, key: &str) -> Result<()> {
        let Some(mut r) = get_json::<Route>(self.store, key).await? else { return Ok(()) };
        if r.state != "queued" { return Ok(()) }
        r.state = "taking".into();
        put_json(self.store, key, &r).await?;
        let Some(app) = self.app_by_id(r.app_id) else { return Ok(()) };
        let owner = Self::owner_of(app);
        let taken: Result<()> = async {
            let token = self.installation_token(app, r.installation_id).await?;
            let name = format!("{}-route-{}", runner_prefix(self.config.name(), &self.config.plane_id), r.job_id);
            let (jit, runner_id) = github::jit_config(self.http, &app.api(), &token, &owner, &r.repo, &name, &[&r.label], "/home/runner/work").await?;
            r.runner_id = Some(runner_id);
            self.route_step(&mut r, "registered");
            self.route_take(&jit, &mut r, app, &token).await
        }.await;
        if let Err(e) = taken {
            r.state = "failed".into();
            r.error = Some(e);
            // (Its runner, if it took no job, is taken out.)
            self.route_unregister(&r).await;
        }
        self.route_end(key, &mut r).await
    }

    async fn runner_version(&self, api: &str) -> String {
        let now = self.clock.now_ms();
        if let Ok(Some((v, at))) = get_json::<(String, u64)>(self.store, "route_version").await { if now.saturating_sub(at) < VERSION_KEPT_MS { return v } }
        match route::latest_version(self.http, api).await {
            Some(v) => { let _ = put_json(self.store, "route_version", &(v.clone(), now)).await; v }
            None => route::RUNNER_VERSION.to_string(),
        }
    }

    async fn route_take(&self, encoded: &str, r: &mut Route, app: &App, gh: &str) -> Result<()> {
        let api = app.api();
        let api = api.as_str();
        let jit = route::decode(encoded)?;
        let version = self.runner_version(api).await;
        let token = route::token(self.http, &jit, self.clock.now_ms() / 1000).await?;
        self.route_step(r, "token");
        let mut broker = jit.broker.clone();
        let session = route::session(self.http, &jit, &token, &version).await?;
        self.route_step(r, "session");
        let done: Result<()> = async {
            let until = self.clock.now_ms() + ROUTE_WAIT_MS;
            let mut asks = 0;
            let req = loop {
                if let Some(req) = route::message(self.http, &mut broker, &token, &session, &version).await? { break req }
                asks += 1;
                if self.clock.now_ms() >= until || asks >= ROUTE_ASKS { return Err(format!("GitHub handed the route job's runner no job in {} s", ROUTE_WAIT_MS / 1000)) }
            };
            self.route_step(r, "message");
            if let Err(e) = route::acknowledge(self.http, &broker, &token, &session, &version, &req).await { r.note = Some(format!("acknowledge: {e}")) }
            let job = route::acquire(self.http, &token, &req).await?;
            self.route_step(r, "acquired");
            // (GitHub may hand the runner another route job with the same label: the one it got is routed, by its own
            // repository and env.)
            let github = route::plain(&job["contextData"]["github"]);
            let repo = github["repository"].as_str().map(str::to_string).unwrap_or_else(|| r.repo.clone());
            let public = match &github["event"]["repository"]["private"] { Value::Bool(p) => !p, _ => r.public };
            let run_id = github["run_id"].as_str().and_then(|i| i.parse().ok()).unwrap_or(r.run_id);
            // (The run it is part of, as a job's record says it, for its queue's rules.)
            // (Its workflow by name, as GitHub's job events say it: what its jobs' estimates are kept under.)
            let workflow = github["workflow"].as_str().unwrap_or_default().to_string();
            let run = Job { repo, run_id, public, workflow, installation_id: r.installation_id, app_id: r.app_id, ..Default::default() };
            let inputs = route::plain(&job["contextData"]["inputs"]);
            let (routes, out, fails) = match listed(inputs["jobs"].as_str().unwrap_or_default()) {
                Ok(list) => self.route_placed(&list, &run, app, gh).await,
                Err(e) => (vec![], serde_json::json!({}), Some(e)),
            };
            route::complete(self.http, &req, &job, &[("runs-on", &out.to_string())], fails.as_deref()).await?;
            self.route_step(r, "completed");
            r.state = if fails.is_some() { "refused" } else { "routed" }.into();
            r.routes = routes;
            r.note = fails.or(r.note.take());
            Ok(())
        }.await;
        route::end_session(self.http, &broker, &token, &session).await;
        done
    }

    /// Where each job of a route's list goes, leg by leg (see the module's note); the `runs-on` output, each job's
    /// label (a list of them, one per leg, for a matrix's); and why the route fails, when a job's label can never run.
    async fn route_placed(&self, list: &[Listed], run: &Job, app: &App, gh: &str) -> (Vec<Routed>, Value, Option<String>) {
        let (repo, public) = (run.repo.as_str(), run.public);
        // A public repository's run from outside it (a fork's pull request, pull_request_target): never your own
        // machines, GitHub's own, as the fork check in a plain `runs-on` line gives it. In doubt, GitHub's too.
        let outside = if !public { None } else {
            github::run_from_outside(self.http, &app.api(), gh, repo, run.run_id).await.unwrap_or_else(|e| Some(format!("not known to be from the repository itself ({e})")))
        };
        let (mut bases, mut room) = (std::collections::BTreeMap::<String, Base>::new(), Room::default());
        let (mut routes, mut out, mut fails) = (vec![], serde_json::Map::new(), vec![]);
        // (A list is never empty, a job's legs never none, nor a label's rows: each loop ends through its own path.)
        let mut each = list.iter();
        loop {
            let Some(l) = each.next() else { break };
            if !bases.contains_key(&l.label) { let b = self.route_base(&l.label, run, outside.as_deref()).await; bases.insert(l.label.clone(), b); }
            let base = &bases[&l.label];
            // (Auto, in its queue: its rows ranked for this job, by its key as its name.)
            let (auto, said) = match base {
                // (Its queue read as `route_base` read it: there is one.)
                Base::Places(spec, places) => {
                    // (By the name GitHub gave it in an earlier run, where its key told it apart: see `keep_record`.)
                    let name = self.store.get(&format!("{ROUTE_NAME}{}", crate::estimate::job_key(&run.repo, &run.workflow, &l.job))).await.ok().flatten().unwrap_or_else(|| l.job.clone());
                    let (queue, job) = (self.config.queue_for(spec.queue.as_deref()).unwrap_or_default(), Job { label: l.label.clone(), name, ..run.clone() });
                    let (auto, said, _) = self.auto_order(&queue, &job, spec, places.iter().collect(), |(row, _)| row.as_str()).await;
                    (auto, said)
                }
                _ => (vec![], None),
            };
            let (mut legs, mut why) = (vec![], None);
            let mut legs_left = 0..l.count.unwrap_or(1);
            loop {
                let Some(leg) = legs_left.next() else { break };
                let to = match base {
                    Base::Fails(w) => { why.get_or_insert_with(|| w.clone()); (l.label.clone(), None, None) }
                    Base::Given(label, place, note) => (label.clone(), place.clone(), note.clone()),
                    Base::Places(spec, _) => match self.route_pick(&l.label, spec, &auto, run, &mut room).await {
                        Ok((label, place, note)) => (label, Some(place), Some([said.clone(), note].into_iter().flatten().collect::<Vec<_>>().join("; ")).filter(|n| !n.is_empty())),
                        Err(w) => { why.get_or_insert(w); (l.label.clone(), None, None) }
                    },
                };
                legs.push(Value::String(to.0.clone()));
                // (Kept for the run's jobs as they end: which key a label was given to, for its name. A route job is
                // always of a run.)
                let _ = self.store.put_until(&format!("{ROUTED}{}:{}:{}", run.run_id, crate::estimate::key_part(&to.0), crate::estimate::key_part(&l.job)), l.job.clone(), self.clock.now_ms() + crate::estimate::KEPT_MS).await;
                routes.push(Routed { job: l.job.clone(), leg: l.count.map(|_| leg), asked: l.label.clone(), routed: to.0, place: to.1, note: to.2 });
            }
            // (Why a job's label can never run: said once for the job, whatever its legs.)
            fails.extend(why.map(|w| format!("{}: {w}", l.job)));
            out.insert(l.job.clone(), if l.count.is_some() { Value::Array(legs) } else { legs.pop().unwrap_or_default() });
        }
        (routes, Value::Object(out), (!fails.is_empty()).then(|| fails.join("; ")))
    }

    /// What a label of a route's list comes to before its jobs are placed one by one: the rows that may run it, or a
    /// label given as it is (GitHub's own for a run from outside; the label asked for, when a queue's rule refuses the
    /// run, SuperCI's own path then saying why), or why it can never run.
    async fn route_base(&self, asked: &str, run: &Job, outside: Option<&str>) -> Base {
        let (repo, public) = (run.repo.as_str(), run.public);
        let spec = match self.config.parse(asked) {
            Some(Ok(s)) => self.config.machine_for(&s),
            Some(Err(e)) => return Base::Fails(e),
            None => return Base::Fails(format!("{asked} is not this control plane's label")),
        };
        if let Some(why) = outside {
            let (github, now) = (crate::vendors::vendor("github").expect("GitHub is a row"), self.clock.now_ms());
            // (One GitHub has not: for Linux its `ubuntu-latest`; for another system its standard machine of that system,
            // never one of another.)
            let given = github.carrier_machine(&spec, true, now).map(|m| (m.label, "GitHub's own runner"))
                .or_else(|| (spec.os() == "linux").then_some(("ubuntu-latest", "GitHub's own runner")))
                .or_else(|| github.machine(&Spec { os: spec.os.clone(), arch: spec.arch.clone(), ..Default::default() }, false, now).map(|m| (m.label, "GitHub's own runner of its system, as GitHub has none of its size")));
            let Some((label, which)) = given else { return Base::Fails(format!("{why}: not run on your own machines, and GitHub has no {} runner on {} here", crate::spec::OS_NAMES.iter().find(|(o, _)| *o == spec.os()).map_or("such", |o| o.1), spec.arch())) };
            return Base::Given(label.to_string(), Some("github".into()), Some(format!("{why}: {which}")));
        }
        let same = |note: String| Base::Given(asked.to_string(), None, Some(note));
        let queue = match self.config.queue_for(spec.queue.as_deref()) { Ok(q) => q, Err(e) => return Base::Fails(e) };
        if let Some(why) = self.config.pinned_elsewhere(&queue.name, repo) { return same(why) }
        if let Some(why) = self.queue_refuses(&queue, run).await { return same(why) }
        match self.place(&queue, &spec, false, false, &SpotOut::default(), false, &[], Some((repo, public)), Some(public), true).await {
            Ok(Placement::Run(p, _)) => Base::Places(Box::new(spec), p.into_iter().map(|(row, runner, _)| (row, runner)).collect()),
            Ok(Placement::Wait(w)) => same(w),
            Ok(Placement::Fail(f)) => Base::Fails(f),
            Err(e) => same(e),
        }
    }

    /// The row one job takes, the first in order with room for it now, counting what the route gave the jobs before
    /// it: its label, the row, and a note of the rows full. With every row full, it waits at the first.
    async fn route_pick(&self, asked: &str, spec: &Spec, places: &[&(String, Runner)], run: &Job, room: &mut Room) -> std::result::Result<(String, String, Option<String>), String> {
        let (repo, public) = (run.repo.as_str(), run.public);
        // (A public repository not allowed on your own machines: only a runner service's row can take it.)
        let refused = public && !self.config.routing.allows_public(repo);
        let now = self.clock.now_ms();
        let label = |runner: &Runner| match runner { Runner::Carrier(_, m) => m.label.to_string(), _ => asked.to_string() };
        let (mut full, mut first) = (vec![], None);
        let mut each = places.iter();
        loop {
            let Some((row, runner)) = each.next() else { break };
            if refused && !matches!(runner, Runner::Carrier(..)) { continue }
            first.get_or_insert((row, runner));
            match runner {
                // (Your computers: the room the jobs before it took is not there for it.)
                Runner::Hosts(_) => {
                    if !room.hosts.contains_key(row) { room.hosts.insert(row.clone(), crate::hosts::of_runner(self.store, row).await.unwrap_or_default()); }
                    if !crate::hosts::promise(room.hosts.get_mut(row).expect("just read"), spec, now, Some(public)) { full.push(format!("{row} had no room")); continue }
                }
                // (A runner service: the jobs it runs at once, as GitHub tells of them, and those the route gave it.)
                Runner::Carrier(v, _) => {
                    let given = room.given.get(row).copied().unwrap_or(0);
                    if let Some(max) = self.config.routing.pool(row).and_then(|p| p.max_jobs) {
                        if self.vendor_running(repo, v).await.unwrap_or(0) + given >= max { full.push(format!("{} runs {max} at once", v.name)); continue }
                    }
                    room.given.insert(row.clone(), given + 1);
                }
                _ => {}
            }
            return Ok((label(runner), row.clone(), (!full.is_empty()).then(|| full.join(", "))));
        }
        match first {
            Some((row, runner)) => Ok((label(runner), row.clone(), Some(format!("{}: it waits at {row}", full.join(", "))))),
            None => Err(format!("{repo} is a public repository: allow it in the dashboard (Settings) for its jobs to run on your clouds and computers, or put a runner service (GitHub, Blacksmith) in the job's queue")),
        }
    }
}

/// A route's job by its label in a run (`routed:<run>:<label>:<key>`), and the name GitHub gave a key's job
/// (`routename:<repo>/<workflow>/<key>`), both kept as long as estimates are.
pub const ROUTED: &str = "routed:";
pub const ROUTE_NAME: &str = "routename:";

/// What a label of a route's list comes to (see `route_base`).
enum Base { Places(Box<Spec>, Vec<(String, Runner)>), Given(String, Option<String>, Option<String>), Fails(String) }

/// What a route gave the jobs before the one it routes: room on your computers, by row, and jobs at runner services.
#[derive(Default)]
struct Room { hosts: std::collections::HashMap<String, Vec<crate::hosts::Host>>, given: std::collections::HashMap<String, u32> }
