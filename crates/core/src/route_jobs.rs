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
    /// queued, taking, routed, refused (its label can never run), failed (with `waits` while GitHub still has it queued).
    pub state: String,
    /// How many times it was taken again, and how many of those because the try before stopped part way.
    #[serde(default, skip_serializing_if = "is_zero")] pub tries: u32,
    #[serde(default, skip_serializing_if = "is_zero")] pub stops: u32,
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
    /// GitHub still has it queued, for it gave the job to no runner here: why.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub waits: Option<Waits>,
    /// Each step's time (ms from `at_ms`), for how long a route takes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub steps: Vec<(String, u64)>,
}

/// Why a route job got no runner, while it stays queued at GitHub (its run's other jobs wait for it, unseen: GitHub
/// tells of them only once the route has ended).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Waits {
    pub why: String,
    /// GitHub's page where that is changed, when it is the organization's runner group.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub page: Option<String>,
    /// The group does not let the repository in, as GitHub says: the job is taken again once it does, not before.
    #[serde(default)] pub shut: bool,
    /// When this was last looked at.
    pub at_ms: u64,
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

/// One job of a route's `jobs` list: its key, its label, how many legs, when it lists a matrix's, and GitHub's label
/// (`or`) for one with an image of its repository's, which GitHub's runners make in the job's first step.
#[derive(Debug, PartialEq)]
pub struct Listed { pub job: String, pub label: String, pub count: Option<u32>, pub or: Option<&'static str> }

/// The most legs a matrix has (GitHub's limit).
const MOST_LEGS: u32 = 256;

/// A route's `jobs` list, as written: YAML, a line per job, its label (`build: superci`), or for a matrix's legs
/// `e2e: { runs-on: superci/cpu=4, count: 3 }`; and where GitHub's runners may take one with an image of its own,
/// `ios: { runs-on: superci/os=macos/image=ios, or: macos-26 }`.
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
        let (label, count, or) = match v {
            crate::workflow::Node::Scalar { text, .. } => (text.clone(), None, None),
            crate::workflow::Node::Map { pairs, .. } => {
                if let Some(other) = pairs.iter().filter_map(|(k, _)| k.text()).find(|k| !["runs-on", "count", "or"].contains(k)) { return Err(format!("{job}: {other} is not one of runs-on, count and or")) }
                let label = v.get("runs-on").and_then(|l| l.text()).ok_or_else(shape)?.to_string();
                let count = match v.get("count") {
                    None => None,
                    Some(c) => Some(c.text().and_then(|c| c.trim().parse::<u32>().ok()).filter(|c| (1..=MOST_LEGS).contains(c))
                        .ok_or_else(|| format!("{job}: count is how many legs its matrix has, from 1 to {MOST_LEGS}"))?),
                };
                let or = match v.get("or") {
                    None => None,
                    Some(l) => Some(github_has(l.text().unwrap_or_default()).ok_or_else(|| format!("{job}: `or` is a label of GitHub's own runners, such as macos-26 or ubuntu-26.04"))?),
                };
                (label, count, or)
            }
            _ => return Err(shape()),
        };
        let label = label.trim().to_ascii_lowercase();
        if label.is_empty() { return Err(shape()) }
        out.push(Listed { job, label, count, or });
    }
    if out.is_empty() { return Err(none) }
    Ok(out)
}

/// One of GitHub's own labels, for one of its standard machines, as the registry has it.
fn github_has(label: &str) -> Option<&'static str> { crate::vendors::of_label(&label.trim().to_ascii_lowercase()).filter(|(v, _)| v.word == "github").map(|(_, m)| m.label) }

/// What GitHub's page of the run says of a job that went to a runner service's machine: why not to a Mac of one's own
/// (`lacks`: the Xcode it has not, and that in words), and which Xcode it starts with there, where that is another than
/// the one it names. None: nothing to say.
fn said_there(job: &str, spec: &Spec, v: &crate::vendors::Vendor, m: &crate::vendors::Machine, lacks: Option<&(String, String)>) -> Option<String> {
    let other = crate::vendors::other_xcode(spec, m).zip(crate::xcodes::of(spec));
    if lacks.is_none() && other.is_none() { return None }
    let mut said = format!("{job} runs on {} ({}){}.", v.name, m.label, lacks.map(|(_, said)| format!(", as {said}")).unwrap_or_default());
    if let Some((starts, wants)) = other { said.push_str(&format!(" Jobs there start with Xcode {starts}: choose {wants} in a step, with xcode-select.")) }
    if let Some((version, _)) = lacks { said.push_str(&format!(" To run it on your own Mac: {}", crate::xcodes::page(version))) }
    Some(said)
}

/// How long the route job's runner waits for GitHub to hand it a job, and how many times it asks at most.
const ROUTE_WAIT_MS: u64 = 20_000;
const ROUTE_ASKS: u32 = 10;
/// How long a route is kept once it ended; how long one not ended may be before the sweep takes it again (queued: its
/// later work never came; taking: it stopped part way), and how many times it may stop so.
const ROUTE_KEPT_MS: u64 = 7 * 86_400_000;
const ROUTE_QUEUED_MS: u64 = 60_000;
const ROUTE_TAKING_MS: u64 = 180_000;
const ROUTE_TRIES: u32 = 3;
/// How long one GitHub gave to no runner is left before it is looked at again, twice as long after each try, up to an
/// hour (after a change to a runner group GitHub can go on as before for that long); and how long in all: GitHub ends a
/// job left queued for a day.
const ROUTE_AGAIN_MS: u64 = 120_000;
const ROUTE_AGAIN_MOST_MS: u64 = 3_600_000;
const ROUTE_WAITS_MS: u64 = 86_400_000;
/// How long the latest runner version is kept, once read.
const VERSION_KEPT_MS: u64 = 6 * 3_600_000;

/// How long one no runner got is left alone, taken again so many times already. One its runner group does not let in is
/// only asked about.
fn route_pause(w: &Waits, tries: u32) -> u64 { if w.shut { ROUTE_AGAIN_MS } else { (ROUTE_AGAIN_MS << tries.min(5)).min(ROUTE_AGAIN_MOST_MS) } }

/// What a route says when GitHub handed its runner no job in time.
fn none_handed() -> String { format!("GitHub handed the route job's runner no job in {} s", ROUTE_WAIT_MS / 1000) }

/// Why GitHub gave a repository's route job to no runner, going by the organization's default runner group as GitHub
/// has it for the repository (see `github::default_group_of`; none: a personal account, which has no groups).
fn group_waits(app: &App, r: &Route, group: Option<&Result<Option<Value>>>, at_ms: u64) -> Waits {
    let owner = &app.owner;
    let none = format!("GitHub gave it to no runner in {} s", ROUTE_WAIT_MS / 1000);
    let shut = |what: &str| (format!("{owner}'s Default runner group does not {what}."), true, true);
    let (why, page, shut) = match group {
        None => (format!("{none}."), false, false),
        Some(Ok(None)) => shut("include the repository"),
        Some(Ok(Some(g))) if r.public && g["allows_public_repositories"] == false => shut("allow public repositories"),
        Some(Ok(Some(g))) if g["restricted_to_workflows"] == true => (format!("{none}. Likely {owner}'s Default runner group takes chosen workflows only."), true, false),
        Some(Ok(Some(_))) => (format!("{none}, though {owner}'s Default runner group includes the repository: GitHub can take a while to apply a change to it."), false, false),
        Some(Err(_)) => (format!("{none}. Likely {owner}'s Default runner group does not include the repository."), true, false),
    };
    Waits { why, page: page.then(|| github::default_group_page_of(app)), shut, at_ms }
}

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
        } else if r.waits.take().is_some() {
            // (One no runner got, cancelled, or taken by another route's runner: it waits no more.)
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
        // (The runner groups read in this sweep, by repository; and whether GitHub handed a runner nothing again:
        // each such try takes 20 s, so one a sweep.)
        let (mut groups, mut nothing) = (HashMap::new(), false);
        for (live, _) in self.store.list("route-live:").await? {
            let key = format!("route:{}", live.trim_start_matches("route-live:"));
            let Some(mut r) = get_json::<Route>(self.store, &key).await? else { self.store.delete(&live).await?; continue };
            let since = now.saturating_sub(r.at_ms);
            match r.state.as_str() {
                "queued" if since >= ROUTE_QUEUED_MS => self.take_route(&key).await?,
                "taking" if since >= ROUTE_TAKING_MS => {
                    self.route_unregister(&r).await;
                    r.runner_id = None;
                    if r.stops + 1 >= ROUTE_TRIES {
                        r.state = "failed".into();
                        r.error = Some(format!("stopped part way {} times", r.stops + 1));
                        self.route_end(&key, &mut r).await?;
                    } else {
                        (r.state, r.tries, r.stops, r.at_ms) = ("queued".into(), r.tries + 1, r.stops + 1, now);
                        put_json(self.store, &key, &r).await?;
                        self.take_route(&key).await?;
                    }
                }
                "queued" | "taking" => {}
                _ if r.waits.is_some() => if !nothing { nothing = self.route_again(&key, r, now, &mut groups).await? },
                _ => self.store.delete(&live).await?,
            }
        }
        Ok(())
    }

    /// A route job GitHub gave to no runner, looked at again: ended once GitHub has given it up; left as it is while the
    /// runner group does not let its repository in; else taken again, less and less often. Whether GitHub gave it to no
    /// runner again.
    async fn route_again(&self, key: &str, mut r: Route, now: u64, groups: &mut HashMap<String, Result<Option<Value>>>) -> Result<bool> {
        let w = r.waits.take().unwrap_or_default();
        let since = *r.queued_ms.get_or_insert(r.at_ms);
        if now.saturating_sub(since) >= ROUTE_WAITS_MS { self.route_end(key, &mut r).await?; return Ok(false) }
        let Some(app) = self.app_by_id(r.app_id) else { return Ok(false) };
        if now.saturating_sub(w.at_ms) < route_pause(&w, r.tries) { return Ok(false) }
        if w.shut {
            if !groups.contains_key(&r.repo) { let g = self.route_group(app, &r).await; groups.insert(r.repo.clone(), g); }
            let group = &groups[&r.repo];
            // (Not read just now: as it was.)
            let still = if group.is_err() { Waits { at_ms: now, ..w } } else { group_waits(app, &r, Some(group), now) };
            if still.shut {
                r.waits = Some(still);
                self.route_kept(key, &r).await?;
                return Ok(false)
            }
        }
        (r.state, r.tries, r.at_ms, r.runner_id, r.error, r.steps) = ("queued".into(), r.tries + 1, now, None, None, vec![]);
        put_json(self.store, key, &r).await?;
        self.take_route(key).await?;
        Ok(get_json::<Route>(self.store, key).await?.is_some_and(|r| r.waits.is_some()))
    }

    /// The default runner group for a route's repository (see `github::default_group_of`).
    async fn route_group(&self, app: &App, r: &Route) -> Result<Option<Value>> {
        let token = self.installation_token(app, r.installation_id).await?;
        github::default_group_of(self.http, &app.api(), &token, &app.owner, &r.repo).await
    }

    /// A route kept as it stands, a week at most.
    async fn route_kept(&self, key: &str, r: &Route) -> Result<()> { self.store.put_until(key, crate::io::json(r), self.clock.now_ms() + ROUTE_KEPT_MS).await }

    /// The route jobs GitHub gave to no runner and still has queued, for the status: by repository and reason, with
    /// their runs, what comes next, and the page to go to.
    pub(super) async fn routes_waiting(&self) -> Result<Value> {
        let mut out: Vec<(String, String, Option<String>, Vec<u64>, String)> = vec![];
        for (live, _) in self.store.list("route-live:").await? {
            let Some(r) = get_json::<Route>(self.store, &format!("route:{}", live.trim_start_matches("route-live:"))).await? else { continue };
            let Some(w) = r.waits else { continue };
            let next = if w.shut { "Once changed, SuperCI takes the job by itself." } else { "SuperCI keeps trying." };
            let why = format!("{} {next}", w.why);
            match out.iter_mut().find(|o| (&o.0, &o.1) == (&r.repo, &why)) { Some(o) => o.3.push(r.run_id), None => out.push((r.repo, why, w.page, vec![r.run_id], github::web_base(self.app_by_id(r.app_id).and_then(|a| a.host.as_deref())))) }
        }
        Ok(out.into_iter().map(|(repo, why, page, mut runs, web)| {
            runs.sort_unstable();
            runs.dedup();
            let link = format!("{web}/{repo}/actions/runs/{}", runs[runs.len() - 1]);
            serde_json::json!({ "repo": repo, "runs": runs, "why": why, "page": page, "link": link })
        }).collect())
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
        let taken: Result<bool> = async {
            let token = self.installation_token(app, r.installation_id).await?;
            let name = format!("{}-route-{}", runner_prefix(self.config.name(), &self.config.plane_id), r.job_id);
            let (jit, runner_id) = github::jit_config(self.http, &app.api(), &token, &owner, &r.repo, &name, &[&r.label], "/home/runner/work").await?;
            r.runner_id = Some(runner_id);
            self.route_step(&mut r, "registered");
            let run = self.route_take(&jit, &mut r, app, &token).await?;
            // (Another run's: whether its own is left with no runner.)
            Ok(run != r.run_id && github::job_status(self.http, &app.api(), &token, &r.repo, r.job_id).await.is_ok_and(|s| s == "queued"))
        }.await;
        if taken == Ok(true) {
            (r.state, r.tries, r.at_ms, r.runner_id, r.note, r.routes, r.steps) = ("queued".into(), r.tries + 1, self.clock.now_ms(), None, None, vec![], vec![]);
            put_json(self.store, key, &r).await?;
            if self.timer.later(&format!("route {}", r.job_id)) { return Ok(()) }
            return self.timer.wake_in(ROUTE_QUEUED_MS).await
        }
        if let Err(e) = taken {
            r.state = "failed".into();
            // (Its runner, if it took no job, is taken out.)
            self.route_unregister(&r).await;
            // (No job handed to it: GitHub still has the job queued, unless it ended there meanwhile.)
            let handed = r.steps.iter().any(|(step, _)| step == "message");
            let over = get_json::<Route>(self.store, key).await?.is_some_and(|k| k.ended_ms.is_some());
            if !handed && !over {
                let now = self.clock.now_ms();
                r.waits = Some(if e != none_handed() { Waits { why: format!("SuperCI could not take it: {}.", e.trim_end_matches('.')), at_ms: now, ..Default::default() } }
                    else {
                    let group = if app.owner_is_org { Some(self.route_group(app, &r).await) } else { None };
                    group_waits(app, &r, group.as_ref(), now)
                });
            }
            r.error = Some(e);
        }
        let Some(pause) = r.waits.as_ref().map(|w| route_pause(w, r.tries)) else { return self.route_end(key, &mut r).await };
        self.route_kept(key, &r).await?;
        self.timer.wake_in(pause).await
    }

    async fn runner_version(&self, api: &str) -> String {
        let now = self.clock.now_ms();
        if let Ok(Some((v, at))) = get_json::<(String, u64)>(self.store, "route_version").await { if now.saturating_sub(at) < VERSION_KEPT_MS { return v } }
        match route::latest_version(self.http, api).await {
            Some(v) => { let _ = put_json(self.store, "route_version", &(v.clone(), now)).await; v }
            None => route::RUNNER_VERSION.to_string(),
        }
    }

    /// Takes the job GitHub hands its runner, and routes it. The run it is part of.
    async fn route_take(&self, encoded: &str, r: &mut Route, app: &App, gh: &str) -> Result<u64> {
        let api = app.api();
        let api = api.as_str();
        let jit = route::decode(encoded)?;
        let version = self.runner_version(api).await;
        let me = route::Me::route(&version);
        let token = route::token(self.http, &jit, &me, self.clock.now_ms() / 1000).await?;
        self.route_step(r, "token");
        let mut broker = jit.broker.clone();
        let session = route::session(self.http, &jit, &token, &me).await?;
        self.route_step(r, "session");
        let done: Result<u64> = async {
            let until = self.clock.now_ms() + ROUTE_WAIT_MS;
            let mut asks = 0;
            let req = loop {
                if let Some(req) = route::message(self.http, &mut broker, &token, &session, &me).await? { break req }
                asks += 1;
                if self.clock.now_ms() >= until || asks >= ROUTE_ASKS { return Err(none_handed()) }
            };
            self.route_step(r, "message");
            if let Err(e) = route::acknowledge(self.http, &broker, &token, &session, &me, &req).await { r.note = Some(format!("acknowledge: {e}")) }
            let job = route::acquire(self.http, &token, &me, &req).await?;
            self.route_step(r, "acquired");
            // (GitHub may hand the runner another route job with the same label: the one it got is routed, by its own
            // repository and env, and its own one looked after again: see `take_route`.)
            let github = route::plain(&job["contextData"]["github"]);
            let repo = github["repository"].as_str().map(str::to_string).unwrap_or_else(|| r.repo.clone());
            let public = match &github["event"]["repository"]["private"] { Value::Bool(p) => !p, _ => r.public };
            let run_id = github["run_id"].as_str().and_then(|i| i.parse().ok()).unwrap_or(r.run_id);
            // (The run it is part of, as a job's record says it, for its queue's rules.)
            // (Its workflow by name, as GitHub's job events say it: what its jobs' estimates are kept under.)
            let workflow = github["workflow"].as_str().unwrap_or_default().to_string();
            // (The places a run started again was to leave, where its jobs waited too long: last, as those that failed it.)
            let failed_at = crate::io::get_json::<Vec<String>>(self.store, &format!("{AVOID}{run_id}")).await.ok().flatten().unwrap_or_default();
            let run = Job { repo, run_id, public, workflow, installation_id: r.installation_id, app_id: r.app_id, failed_at, ..Default::default() };
            let inputs = route::plain(&job["contextData"]["inputs"]);
            let (routes, out, fails, notices) = match listed(inputs["jobs"].as_str().unwrap_or_default()) {
                Ok(list) => self.route_placed(&list, &run, app, gh).await,
                Err(e) => (vec![], serde_json::json!({}), Some(e), vec![]),
            };
            route::complete(self.http, &req, &job, &[("runs-on", &out.to_string())], fails.as_deref(), &notices).await?;
            self.route_step(r, "completed");
            r.state = if fails.is_some() { "refused" } else { "routed" }.into();
            r.routes = routes;
            r.note = fails.or(r.note.take());
            Ok(run_id)
        }.await;
        route::end_session(self.http, &broker, &token, &session).await;
        done
    }

    /// Where each job of a route's list goes, leg by leg (see the module's note); the `runs-on` output, each job's
    /// label (a list of them, one per leg, for a matrix's); and why the route fails, when a job's label can never run.
    async fn route_placed(&self, list: &[Listed], run: &Job, app: &App, gh: &str) -> (Vec<Routed>, Value, Option<String>, Vec<String>) {
        let (repo, public) = (run.repo.as_str(), run.public);
        // A public repository's run from outside it (a fork's pull request, pull_request_target): never your own
        // machines, GitHub's own, as the fork check in a plain `runs-on` line gives it. In doubt, GitHub's too.
        let outside = if !public { None } else {
            github::run_from_outside(self.http, &app.api(), gh, repo, run.run_id).await.unwrap_or_else(|e| Some(format!("not known to be from the repository itself ({e})")))
        };
        let (mut bases, mut room) = (std::collections::BTreeMap::<(String, Option<&'static str>), Base>::new(), Room::default());
        let (mut routes, mut out, mut fails, mut notices) = (vec![], serde_json::Map::new(), vec![], vec![]);
        // (What each label it sends here was passed over for: said by its jobs, see `PASSED`.)
        let mut here = std::collections::BTreeMap::<String, String>::new();
        // (Those that went past your computers for their architecture, by what those lack; and those that wait for it.)
        let (mut past, mut waiting) = (std::collections::BTreeMap::<String, (crate::archs::Lack, u32)>::new(), std::collections::BTreeMap::<String, Vec<String>>::new());
        // (A list is never empty, a job's legs never none, nor a label's rows: each loop ends through its own path.)
        let mut each = list.iter();
        loop {
            let Some(l) = each.next() else { break };
            let at = (l.label.clone(), l.or);
            if !bases.contains_key(&at) { let b = self.route_base(&l.label, l.or, run, outside.as_deref()).await; bases.insert(at.clone(), b); }
            let base = &bases[&at];
            // (Auto, in its queue: its rows ranked for this job, by its key as its name.)
            let (auto, said) = match base {
                // (Its queue read as `route_base` read it: there is one.)
                Base::Places(spec, places, _) => {
                    // (By the name GitHub gave it in an earlier run, where its key told it apart: see `keep_record`.)
                    let name = self.store.get(&format!("{ROUTE_NAME}{}", crate::estimate::job_key(&run.repo, &run.workflow, &l.job))).await.ok().flatten().unwrap_or_else(|| l.job.clone());
                    let (queue, job) = (self.config.queue_for(spec.queue.as_deref()).unwrap_or_default(), Job { label: l.label.clone(), name, ..run.clone() });
                    let (auto, said, _) = self.auto_order(&queue, &job, spec, places.iter().collect(), |(row, _)| row.as_str()).await;
                    (auto, said)
                }
                _ => (vec![], None),
            };
            let (mut legs, mut why, mut notice) = (vec![], None, None);
            let mut legs_left = 0..l.count.unwrap_or(1);
            loop {
                let Some(leg) = legs_left.next() else { break };
                let mut lack = None;
                let to = match base {
                    Base::Fails(w) => { why.get_or_insert_with(|| w.clone()); (l.label.clone(), None, None, String::new()) }
                    Base::Given(label, place, note, over) => (label.clone(), place.clone(), Some(note.clone()), over.clone()),
                    // (GitHub says nothing of a job that waits: the run's page does, once.)
                    Base::Waits(_, note, over) => { if leg == 0 { waiting.entry(note.clone()).or_default().push(l.job.clone()) } (l.label.clone(), None, Some(note.clone()), over.clone()) }
                    Base::Places(spec, places, passed) => match self.route_pick(&l.label, spec, &auto, run, &mut room).await {
                        Ok((label, place, full, services)) => {
                            // (Gone to a runner service's machine: a job SuperCI starts a machine for says so itself.)
                            let there = places.iter().find_map(|(row, r)| match r { Runner::Carrier(v, m) if *row == place => Some((*v, m)), _ => None });
                            let lacks = passed.xcode.as_ref().filter(|_| there.is_some());
                            if let Some((version, _)) = lacks { let _ = crate::xcodes::went(self.store, version, self.clock.now_ms()).await; }
                            if let Some((v, m)) = there { notice = notice.or_else(|| said_there(&l.job, spec, v, m, lacks)) }
                            lack = passed.arch.clone().filter(|_| there.is_some());
                            if let Some(a) = &lack { past.entry(a.key()).or_insert_with(|| (a.clone(), 0)).1 += 1 }
                            let note = [said.clone(), lacks.map(|(_, said)| said.clone()), lack.as_ref().map(|a| a.said()), passed.route.clone(), full].into_iter().flatten().collect::<Vec<_>>().join("; ");
                            (label, Some(place), Some(note).filter(|n| !n.is_empty()), passed.route.clone().into_iter().chain(services).collect::<Vec<_>>().join("; "))
                        }
                        Err(w) => { why.get_or_insert(w); (l.label.clone(), None, None, String::new()) }
                    },
                };
                legs.push(Value::String(to.0.clone()));
                // (Kept for the run's jobs as they end: which key a label was given to, for its name. A route job is
                // always of a run.)
                let _ = self.store.put_until(&format!("{ROUTED}{}:{}:{}", run.run_id, crate::estimate::key_part(&to.0), crate::estimate::key_part(&l.job)), l.job.clone(), self.clock.now_ms() + crate::estimate::KEPT_MS).await;
                // (And which label it asked for, when it goes to a runner service: what its job is kept by, see `keep_there`.)
                if crate::vendors::of_label(&to.0).is_some() {
                    // (With your computers it went past, on a line after it.)
                    let asked = match &lack { Some(a) => format!("{}\n{}", l.label, crate::io::json(a)), None => l.label.clone() };
                    let _ = self.store.put_until(&format!("{SENT}{}:{}:{}", run.run_id, crate::estimate::key_part(&to.0), crate::estimate::key_part(&l.job)), asked, self.clock.now_ms() + crate::estimate::KEPT_MS).await;
                } else { here.insert(to.0.clone(), to.3); }
                routes.push(Routed { job: l.job.clone(), leg: l.count.map(|_| leg), asked: l.label.clone(), routed: to.0, place: to.1, note: to.2 });
            }
            // (Why a job's label can never run: said once for the job, whatever its legs.)
            fails.extend(why.map(|w| format!("{}: {w}", l.job)));
            notices.extend(notice);
            out.insert(l.job.clone(), if l.count.is_some() { Value::Array(legs) } else { legs.pop().unwrap_or_default() });
        }
        for (lack, jobs) in past.values() { let _ = crate::archs::went(self.store, lack, *jobs, self.clock.now_ms()).await; }
        for (why, jobs) in waiting { notices.push(format!("{}: {}", if jobs.len() == 1 { format!("{} waits", jobs[0]) } else { format!("{} and {} more wait", jobs[0], jobs.len() - 1) }, why.strip_prefix("waiting: ").unwrap_or(&why))) }
        for (label, over) in here { let _ = self.store.put_until(&passed_key(run.run_id, &label), over, self.clock.now_ms() + crate::estimate::KEPT_MS).await; }
        (routes, Value::Object(out), (!fails.is_empty()).then(|| fails.join("; ")), notices)
    }

    /// Why a job with this label can never run here, asked before any has been queued; None when it can. (`repo` and
    /// `public`: whose job it would be, when that is known. With no provider connected yet nothing can be said to never
    /// run, but a Mac's job, which few can.)
    pub(super) async fn never_runs(&self, asked: &str, repo: &str, public: bool) -> Option<String> {
        let run = Job { repo: repo.to_string(), public, ..Default::default() };
        // (A public repository not allowed on your own machines: only the providers a route job sends jobs to take its jobs.)
        let refused = public && !self.config.routing.allows_public(repo);
        let own = || Some("a public repository runs on your own runners only once Settings allows it".to_string());
        match self.route_base(asked, None, &run, None).await {
            Base::Fails(why) if why.starts_with(NOTHING_CONNECTED) => self.config.parse(asked).and_then(|s| s.ok()).filter(|s| s.os() == "macos").map(|_| "no provider with a Mac is connected yet".to_string()),
            Base::Fails(why) => Some(why),
            Base::Places(_, places, _) if refused && !places.iter().any(|(_, r)| matches!(r, Runner::Carrier(..))) => own(),
            // (As it is, for SuperCI's own path: there too it runs on no machine of yours.)
            Base::Given(..) if refused => own(),
            // (It would wait until somebody changes what a computer takes: not a label to offer.)
            Base::Waits(lack, ..) if !lack.soon => Some(lack.said()),
            _ => None,
        }
    }

    /// Whether any provider is connected, so that a job with this CI's plain label has somewhere to go.
    pub(super) async fn connected(&self) -> bool {
        !matches!(self.route_base(&self.config.label, None, &Job::default(), None).await, Base::Fails(why) if why.starts_with(NOTHING_CONNECTED))
    }

    /// What a label of a route's list comes to before its jobs are placed one by one: the rows that may run it, or a
    /// label given as it is (GitHub's own for a run from outside; the label asked for, when a queue's rule refuses the
    /// run, SuperCI's own path then saying why), or why it can never run.
    async fn route_base(&self, asked: &str, or: Option<&'static str>, run: &Job, outside: Option<&str>) -> Base {
        let (repo, public) = (run.repo.as_str(), run.public);
        let spec = match self.config.parse(asked) {
            Some(Ok(s)) => Spec { on_github: or, ..self.config.machine_for(&s) },
            Some(Err(e)) => return Base::Fails(e),
            None => return Base::Fails(format!("{asked} is not this control plane's label")),
        };
        if let Some(why) = outside {
            // (Unless a rule keeps this repository off it.)
            if let Some(no) = self.config.ruled_out(Some(repo), "github", None, None) { return Base::Fails(format!("{why}, and {no}")) }
            let (github, now) = (crate::vendors::vendor("github").expect("GitHub is a row"), self.clock.now_ms());
            // (A size GitHub has not: its standard machine of that system and architecture, of the Ubuntu named where one is,
            // never one of another. By that machine's own label, so that its job is listed and counted as GitHub's:
            // `ubuntu-latest` is no machine's own, and x64 whatever the job asks.)
            let standard = |image: Option<String>| github.machine(&Spec { os: spec.os.clone(), arch: spec.arch.clone(), image, ..Default::default() }, false, now);
            let given = or.map(|l| (l, "GitHub's own runner, as the route job names it"))
                .or_else(|| github.carrier_machine(&spec, true, now).map(|m| (m.label, "GitHub's own runner")))
                .or_else(|| standard(spec.image.clone()).or_else(|| standard(None)).map(|m| (m.label, "GitHub's own runner of its system, as GitHub has none of its size")));
            let Some((label, which)) = given else { return Base::Fails(format!("{why}: not run on your own machines, and GitHub has no {} runner on {} here", crate::spec::OS_NAMES.iter().find(|(o, _)| *o == spec.os()).map_or("such", |o| o.1), spec.arch())) };
            return Base::Given(label.to_string(), Some("github".into()), format!("{why}: {which}"), String::new());
        }
        let same = |note: String| Base::Given(asked.to_string(), None, note, String::new());
        let queue = match self.config.queue_for(spec.queue.as_deref()) { Ok(q) => q, Err(e) => return Base::Fails(e) };
        if let Some(why) = self.config.pinned_elsewhere(&queue.name, repo) { return same(why) }
        if let Some(why) = self.queue_refuses(&queue, run).await { return same(why) }
        match self.place(Some(repo), &queue, &spec, false, false, &SpotOut::default(), false, &run.failed_at, Some((repo, public)), Some(public), Comes::Route).await {
            Ok(Placement::Run(p, passed)) => Base::Places(Box::new(spec), p.into_iter().map(|(row, runner, _)| (row, runner)).collect(), passed),
            // (It waits here: said with why not at a runner service.)
            Ok(Placement::Wait(w, Passed { arch: Some(lack), route, .. })) if !public || self.config.routing.allows_public(repo) => Base::Waits(lack, route.iter().chain([&w]).cloned().collect::<Vec<_>>().join("; "), route.unwrap_or_default()),
            Ok(Placement::Wait(w, passed)) => Base::Given(asked.to_string(), None, passed.route.iter().chain([&w]).cloned().collect::<Vec<_>>().join("; "), passed.route.unwrap_or_default()),
            Ok(Placement::Fail(f) | Placement::Refused(f)) => Base::Fails(f),
            Err(e) => same(e),
        }
    }

    /// The row one job takes, the first in order with room for it now, counting what the route gave the jobs before
    /// it: its label, the row, a note of the rows full, and that of each runner service among those. With every row full,
    /// it waits at the first.
    async fn route_pick(&self, asked: &str, spec: &Spec, places: &[&(String, Runner)], run: &Job, room: &mut Room) -> std::result::Result<(String, String, Option<String>, Vec<String>), String> {
        let (repo, public) = (run.repo.as_str(), run.public);
        // (A public repository not allowed on your own machines: only a runner service's row can take it.)
        let refused = public && !self.config.routing.allows_public(repo);
        let now = self.clock.now_ms();
        let label = |runner: &Runner| match runner { Runner::Carrier(_, m) => m.label.to_string(), _ => asked.to_string() };
        let (mut full, mut services, mut first) = (vec![], vec![], None);
        let mut each = places.iter();
        loop {
            let Some((row, runner)) = each.next() else { break };
            if refused && !matches!(runner, Runner::Carrier(..)) { continue }
            first.get_or_insert((row, runner));
            match runner {
                // (Your computers: the room the jobs before it took is not there for it.)
                Runner::Hosts(_) => {
                    if !room.hosts.contains_key(row) { room.hosts.insert(row.clone(), crate::hosts::of_runner(self.store, row).await.unwrap_or_default()); }
                    let asked = crate::hosts::asked(self.store, spec).await.unwrap_or_default();
                    if !crate::hosts::promise(room.hosts.get_mut(row).expect("just read"), spec, now, Some(public), &asked) { full.push(format!("{row} had no room")); continue }
                }
                // (A runner service: the jobs it runs at once, as GitHub tells of them, and those the route gave it.)
                Runner::Carrier(v, _) => {
                    let given = room.given.get(row).copied().unwrap_or(0);
                    if let Some(max) = self.config.routing.pool(row).and_then(|p| p.max_jobs) {
                        if self.vendor_running(repo, v).await.unwrap_or(0) + given >= max {
                            let why = format!("{} runs {max} at once", v.name);
                            services.push(why.clone());
                            full.push(why);
                            continue
                        }
                    }
                    room.given.insert(row.clone(), given + 1);
                }
                _ => {}
            }
            return Ok((label(runner), row.clone(), (!full.is_empty()).then(|| full.join(", ")), services));
        }
        match first {
            Some((row, runner)) => Ok((label(runner), row.clone(), Some(format!("{}: it waits at {row}", full.join(", "))), services)),
            None => Err(format!("{repo} is a public repository: allow it in the dashboard (Settings) for its jobs to run on your clouds and computers, or put a provider with runners of its own (GitHub, Blacksmith) in the job's queue")),
        }
    }
}

/// A route's job by its label in a run (`routed:<run>:<label>:<key>`), and the name GitHub gave a key's job
/// (`routename:<repo>/<workflow>/<key>`), both kept as long as estimates are.
pub const ROUTED: &str = "routed:";
/// The label a route's job asked for, by the runner service's label it was given (`sent:<run>:<label>:<key>`).
pub const SENT: &str = "sent:";
/// What a route said of the runner services it passed over for a label it sent here (`passed:<run>:<label>`; empty: nothing).
const PASSED: &str = "passed:";
pub(crate) fn passed_key(run: u64, label: &str) -> String { format!("{PASSED}{run}:{}", crate::estimate::key_part(label)) }
/// The places a run's jobs go to last (`avoid:<run>`), written by whoever starts a run again to have its jobs elsewhere.
pub const AVOID: &str = "avoid:";
pub const ROUTE_NAME: &str = "routename:";

/// What a label of a route's list comes to (see `route_base`).
/// (`Places`: with what was passed over before them. `Given`: with a note, and what it was passed over for.)
/// (`Waits`: here, until somebody changes what a computer takes; that, a note and the services passed over.)
enum Base { Places(Box<Spec>, Vec<(String, Runner)>, Passed), Given(String, Option<String>, String, String), Waits(crate::archs::Lack, String, String), Fails(String) }


/// What a route gave the jobs before the one it routes: room on your computers, by row, and jobs at runner services.
#[derive(Default)]
struct Room { hosts: std::collections::HashMap<String, Vec<crate::hosts::Host>>, given: std::collections::HashMap<String, u32> }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_run_says_of_a_job_at_a_service_is_why_and_which_xcode() {
        let (v, m) = crate::vendors::of_label("macos-26").unwrap();
        let of = |label: &str, lacks: Option<&(String, String)>| said_there("ios", &Spec::parse(label, "superci").unwrap().unwrap(), v, m, lacks);
        let lacks = ("26.3".to_string(), "studio has no Xcode 26.3".to_string());
        assert_eq!((of("superci/image=macos-26", None), of("superci/os=macos", None)), (None, None));
        let there = of("superci/image=xcode-26.3", None).unwrap();
        assert!(there.starts_with("ios runs on GitHub (macos-26). Jobs there start with Xcode ") && there.ends_with(": choose 26.3 in a step, with xcode-select."), "{there}");
        let both = of("superci/image=xcode-26.3", Some(&lacks)).unwrap();
        assert!(both.starts_with("ios runs on GitHub (macos-26), as studio has no Xcode 26.3. Jobs there start with") && both.ends_with(" To run it on your own Mac: https://superci.dev/xcode/26.3"), "{both}");
    }
}
