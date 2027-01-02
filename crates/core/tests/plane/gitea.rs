//! Gitea's jobs where something comes late, twice, or not at all: what its events say of jobs that are over, of runners
//! made for others, of records that are gone; what the upkeep asks it; a connection taken out with jobs still going;
//! a move, and leaving. Each test is run again with each call and each store operation failing (see `ALL`, and the
//! sweep at the end of `plane.rs`). A job's whole life, from the program: `crates/cli/tests/gitea.rs`.
use std::cell::Cell;

use serde_json::{json as j, Value};
use superci_core::gitea::Gitea;
use superci_core::plane::{standard_queue, Account, Queue, Records, RunnerRecord};

use super::*;

const AT: &str = "https://git.acme.example";
const SECRET: &str = "hook-secret-0123456789";
const KEY: &str = "dashboard-session-key-1";
const T: u64 = 1_790_000_000_000;
const MINUTE: u64 = 60_000;

/// A Gitea with the repository `acme/app`, as the control plane asks it: what it has, and what it answers instead (`says`:
/// a method, a part of the address, the status). Every other address is the fake clouds'.
#[derive(Default)]
struct Lab { jobs: RefCell<BTreeMap<u64, Value>>, runs: RefCell<BTreeMap<u64, Value>>, runners: RefCell<Vec<u64>>, made: Cell<u64>, busy: Cell<bool>, hooks: RefCell<Vec<(u64, String)>>, says: RefCell<Vec<(&'static str, &'static str, u16)>>, clouds: FakeClouds }

#[async_trait(?Send)]
impl Http for Lab {
    async fn send(&self, r: Request) -> io::Result<Response> {
        let (_outer, failed) = faults::call(&r); if let Some(f) = failed { return f }
        if r.url == "https://moved.acme.example/gitea/webhook" { self.clouds.headers.borrow_mut().push((r.url, r.headers)); return Ok(Response::text(200, "taken")) }
        let Some(path) = r.url.strip_prefix(AT) else { return self.clouds.send(r).await };
        let body = String::from_utf8_lossy(&r.body).to_string();
        let answer = self.answer(&r.method, path, &body);
        self.clouds.calls.borrow_mut().push((r.method.clone(), r.url.clone(), body));
        Ok(answer)
    }
}

impl Lab {
    fn answer(&self, method: &str, path: &str, body: &str) -> Response {
        let ok = |v: Value| Response::new(200, "application/json", v.to_string());
        let not = |status: u16| Response::new(status, "application/json", r#"{"message":"no"}"#);
        if let Some((.., status)) = self.says.borrow().iter().find(|(m, part, _)| *m == method && path.contains(part)) { return not(*status) }
        if path.ends_with("RunnerService/Register") {
            let id = 301 + self.made.get();
            self.made.set(self.made.get() + 1);
            self.runners.borrow_mut().push(id);
            return ok(j!({ "runner": { "id": id.to_string(), "uuid": "u", "token": "own", "ephemeral": true } }))
        }
        let (path, query) = path.split_once('?').unwrap_or((path, ""));
        let number = |s: &str| s.parse::<u64>().unwrap_or_default();
        let listed = |of: &dyn Fn(&Value) -> bool| ok(j!({ "jobs": self.jobs.borrow().values().filter(|j| of(j)).collect::<Vec<_>>() }));
        match (method, path.trim_start_matches("/api/v1/repos/acme/app/").split('/').collect::<Vec<_>>().as_slice()) {
            ("POST", ["actions", "runners", "registration-token"]) => ok(j!({ "token": "registers" })),
            ("DELETE", ["actions", "runners", id]) => { self.runners.borrow_mut().retain(|r| *r != number(id)); Response::new(204, "text/plain", "") }
            ("GET", ["actions", "runners", _]) => ok(j!({ "busy": self.busy.get() })),
            ("GET", ["actions", "jobs"]) => listed(&|j| query.contains(&format!("status={}", j["status"].as_str().unwrap()))),
            ("GET", ["actions", "jobs", id]) => self.jobs.borrow().get(&number(id)).map_or(not(404), |j| ok(j.clone())),
            ("GET", ["actions", "runs", run, "jobs"]) => listed(&|j| j["run_id"] == number(run)),
            ("GET", ["actions", "runs", run]) => ok(self.runs.borrow().get(&number(run)).cloned().unwrap_or_else(|| run_of(number(run), "main", "completed"))),
            ("GET", ["actions", "runs"]) => ok(j!({ "workflow_runs": self.runs.borrow().values().collect::<Vec<_>>() })),
            ("POST", ["actions", "runs", _, "cancel"] | ["actions", "runs", _, "jobs", _, "rerun"]) => Response::new(201, "text/plain", ""),
            ("GET", ["", "api", "v1", "user", "repos"]) => ok(j!([{ "full_name": "acme/app", "permissions": { "admin": true } }])),
            ("GET", ["hooks"]) => ok(self.hooks.borrow().iter().map(|(id, url)| j!({ "id": id, "config": { "url": url } })).collect()),
            ("POST", ["hooks"]) => {
                let id = self.hooks.borrow().iter().map(|h| h.0).max().unwrap_or(7) + 1;
                self.hooks.borrow_mut().push((id, serde_json::from_str::<Value>(body).unwrap()["config"]["url"].as_str().unwrap().to_string()));
                ok(j!({ "id": id }))
            }
            ("DELETE", ["hooks", id]) => { self.hooks.borrow_mut().retain(|h| h.0 != number(id)); Response::new(204, "text/plain", "") }
            _ => not(404),
        }
    }

    /// A job of run 3 as Gitea has it from now on, `but` for what is said: the event it sends of it.
    fn job(&self, id: u64, but: Value) -> Request {
        let mut job = self.jobs.borrow().get(&id).cloned().unwrap_or_else(|| j!({ "id": id, "run_id": 3, "name": "tests", "labels": ["superci"], "status": "queued", "conclusion": "", "runner_id": 0, "html_url": format!("{AT}/acme/app/actions/runs/1/jobs/{id}") }));
        for (k, v) in but.as_object().unwrap() { job[k] = v.clone() }
        self.jobs.borrow_mut().insert(id, job.clone());
        event(&job)
    }
    fn queued(&self, id: u64) -> Request { self.job(id, j!({ "status": "queued", "conclusion": "", "runner_id": 0 })) }
    fn begun(&self, id: u64, runner: u64) -> Request { self.job(id, j!({ "status": "in_progress", "runner_id": runner })) }
    fn ended(&self, id: u64, conclusion: &str) -> Request { self.job(id, j!({ "status": "completed", "conclusion": conclusion })) }
    fn asked(&self, method: &str, end: &str) -> usize { self.clouds.calls.borrow().iter().filter(|c| c.0 == method && c.1.starts_with(AT) && c.1.ends_with(end)).count() }
}

fn run_of(id: u64, branch: &str, status: &str) -> Value { j!({ "id": id, "event": "push", "path": format!("ci.yml@refs/heads/{branch}"), "head_sha": "abc", "status": status, "conclusion": if status == "completed" { "failure" } else { "" } }) }

fn event(job: &Value) -> Request { event_signed(job, SECRET) }
fn event_signed(job: &Value, secret: &str) -> Request {
    let body = j!({ "action": job["status"], "workflow_job": job, "repository": { "full_name": "acme/app" } }).to_string();
    let signature = hex(&hmac_sha256(secret.as_bytes(), body.as_bytes()));
    Request::new("POST", &format!("{PLANE_URL}/gitea/webhook")).with_header("x-gitea-event", "workflow_job").with_header("x-gitea-signature", &signature).with_body(body)
}

fn connection(id: &str) -> Gitea { Gitea { url: AT.into(), token: "gitea-token".into(), hook_secret: if id.is_empty() { SECRET.into() } else { format!("{SECRET}-{id}") }, id: id.into() } }

/// A control plane with a Gitea, its jobs on AWS machines.
fn config() -> Config {
    let mut c = Config::new(PLANE_ID.into());
    (c.aws_own, c.aws_own_creds) = own_aws();
    c.routing.order = vec![Pool::of("aws-on-demand")];
    c.giteas = vec![connection("")];
    c.device_keys = vec![(u64::MAX, KEY.into())];
    c.move_token = Some("move-token-0123456789".into());
    c
}
/// The same, its Gitea disconnected.
fn without(c: &Config) -> Config { Config { giteas: vec![], ..c.clone() } }

struct World { store: Mem, lab: Lab, wakes: Wakes, cache: Cell<&'static Cache>, clock: MovingClock }
impl World {
    fn new() -> World { World { store: Mem::default(), lab: Lab::default(), wakes: Wakes::default(), cache: Cell::new(Box::leak(Box::default())), clock: MovingClock(Cell::new(T)) } }
    /// Another process from here on: it reads what is kept anew.
    fn restarted(&self) { self.cache.set(Box::leak(Box::default())) }
    fn plane<'a>(&'a self, config: &'a Config) -> ControlPlane<'a> { ControlPlane { store: &self.store, http: &self.lab, clock: &self.clock, timer: &self.wakes, config, cache: self.cache.get(), containers: None } }
    fn send(&self, c: &Config, r: Request) -> Response { block_on(self.plane(c).handle(r)) }
    /// An event, taken.
    fn told(&self, c: &Config, r: Request) -> String { let r = self.send(c, r); assert_eq!(r.status, 200, "{}", r.body_text()); r.body_text() }
    fn ask(&self, c: &Config, method: &str, path: &str, body: Value) -> Response { self.send(c, Request::new(method, &format!("{PLANE_URL}{path}")).with_header("authorization", &format!("Bearer {KEY}")).with_body(body.to_string())) }
    /// So much later, the upkeep.
    fn upkeep(&self, c: &Config, after: u64) { self.clock.0.set(self.clock.0.get() + after); block_on(self.plane(c).alarm()).unwrap() }
    fn kept(&self, key: &str) -> Value { self.store.0.borrow().get(key).map(|v| serde_json::from_str(v).unwrap()).unwrap_or_default() }
    fn record(&self, which: impl std::fmt::Display) -> Value { self.kept(&format!("job:gt{which}")) }
    fn has(&self, key: &str) -> bool { self.store.0.borrow().contains_key(key) }
    fn keep(&self, key: &str, v: Value) { self.store.0.borrow_mut().insert(key.into(), v.to_string()); }
    /// A job's record, in this state, `but` for what is said.
    fn job(&self, which: impl std::fmt::Display, id: u64, state: &str, but: Value) {
        let mut v = j!({ "job_id": id, "run_id": 3, "repo": "acme/app", "name": "tests", "state": state, "at_ms": T - MINUTE, "installation_id": 0, "cloud": "aws-on-demand", "label": "superci", "provider": "gitea", "queue": "standard", "seen_in_progress": false });
        for (k, x) in but.as_object().unwrap() { v[k] = x.clone() }
        self.keep(&format!("job:gt{which}"), v)
    }
    /// A runner registered for the job of that record.
    fn runner(&self, id: u64, which: impl std::fmt::Display) { self.lab.runners.borrow_mut().push(id); self.keep(&format!("gtrunner:{id}"), j!({ "id": id, "job": format!("job:gt{which}"), "gitea": "", "repo": "acme/app", "at_ms": T - MINUTE })) }
}

#[test]
fn what_is_told_of_a_runner_or_a_job_that_is_over_or_gone_changes_nothing() {
    let (w, c) = (World::new(), config());
    // Begun on a runner that is none of this control plane's.
    assert_eq!(w.told(&c, w.lab.begun(1, 999)), "not on a runner of ours");
    // On one whose job's record is gone: nothing to change, and the runner is taken out at the end all the same.
    w.runner(311, 2);
    assert_eq!(w.told(&c, w.lab.begun(2, 311)), "ok");
    assert_eq!(w.told(&c, w.lab.ended(2, "success")), "ok");
    assert!(w.record(2).is_null() && !w.has("gtrunner:311") && !w.lab.runners.borrow().contains(&311));
    // The start, told after the end.
    w.job(3, 3, "done", j!({ "conclusion": "success" }));
    w.runner(312, 3);
    w.told(&c, w.lab.begun(3, 312));
    assert_eq!(w.record(3)["state"], "done");
    // Its end told once it is known to be over: how it ended is kept, its state stays.
    w.told(&c, w.lab.ended(3, "cancelled"));
    assert!(w.record(3)["state"] == "done" && w.record(3)["conclusion"] == "cancelled", "{}", w.record(3));
    // Ended with no word of how: cancelled. (And with no time it began at.)
    w.job(4, 4, "running", j!({ "seen_in_progress": true, "runner_id": 313 }));
    w.runner(313, 4);
    w.lab.begun(4, 313);
    w.told(&c, w.lab.ended(4, ""));
    let four = w.record(4);
    assert!(four["state"] == "cancelled" && four["conclusion"] == "cancelled" && four["started_ms"].is_null() && four["ended_ms"] == T, "{four}");
}

/// A machine lost while it ran a job: what that means goes by how Gitea says the job ended.
#[test]
fn a_job_whose_machine_was_lost_is_run_again_only_if_it_failed_and_once() {
    let (w, c) = (World::new(), config());
    let lost = |id: u64, runner: u64, but: Value| {
        let mut all = j!({ "seen_in_progress": true, "interrupted": true, "runner_id": runner });
        for (k, v) in but.as_object().unwrap() { all[k] = v.clone() }
        w.job(id, id, "running", all);
        w.runner(runner, id);
        w.lab.begun(id, runner);
    };
    // It ended well all the same, just before.
    lost(1, 311, j!({}));
    w.told(&c, w.lab.ended(1, "success"));
    assert!(w.record(1)["state"] == "done" && w.record(1)["rerun"].is_null(), "{}", w.record(1));
    lost(2, 312, j!({}));
    w.told(&c, w.lab.ended(2, "failure"));
    assert!(w.record(2)["state"] == "failed" && w.record(2)["rerun"]["state"] == "pending" && w.record(2)["error"].as_str().unwrap().contains("once its run has finished"), "{}", w.record(2));
    // Said before: as it was.
    lost(3, 313, j!({ "rerun": { "job_id": 3, "run_id": 3, "repo": "acme/app", "name": "tests", "state": "asked", "at_ms": T } }));
    w.told(&c, w.lab.ended(3, "failure"));
    assert_eq!(w.record(3)["rerun"]["state"], "asked");
}

#[test]
fn a_job_over_before_a_runner_took_it_is_over_here_wherever_it_was() {
    let (w, c) = (World::new(), config());
    // Waiting for room; its machine being asked for; its machine up, and nobody's now.
    for (id, was, is) in [(1, "waiting", "cancelled"), (2, "launching", "cancelled"), (3, "launched", "orphan")] {
        w.job(id, id, was, j!({ "fail_pending": "why" }));
        w.told(&c, w.lab.ended(id, "cancelled"));
        let it = w.record(id);
        assert!(it["state"] == is && it["conclusion"] == "cancelled" && it["fail_pending"].is_null(), "{was}: {it}");
    }
    assert!(w.record(2)["began"] == true);
    // One that began already, its runner not known any more: as it is.
    w.job(4, 4, "launched", j!({ "seen_in_progress": true }));
    w.told(&c, w.lab.ended(4, "success"));
    assert!(w.record(4)["state"] == "launched" && w.record(4)["conclusion"] == "success", "{}", w.record(4));
    // Not known here at all: noted, so that its start, a moment behind, starts nothing; not when a runner elsewhere had it.
    w.told(&c, w.lab.ended(5, "cancelled"));
    w.lab.begun(6, 999);
    w.told(&c, w.lab.ended(6, "success"));
    assert!(w.has("gone:gt5") && !w.has("gone:gt6"));
    // It ran on the runner of another job: its own machine is for that one now, or for nobody, when that one is gone.
    for (id, runner, other) in [(7, 311, Some(8)), (9, 312, None)] {
        w.job(id, id, "launched", j!({}));
        if let Some(o) = other { w.job(o, o, "running", j!({ "seen_in_progress": true })) }
        w.runner(runner, other.unwrap_or(99));
        w.lab.begun(id, runner);
        w.told(&c, w.lab.ended(id, "success"));
        let its = w.record(id);
        assert!(its["over"] == true && its["state"] == "launched" && its["for_job"].as_u64() == other, "{its}");
    }
    assert!(w.record(8)["gitea_ran"] == 7 && w.record(8)["state"] == "done" && w.record(8)["conclusion"].is_null(), "{}", w.record(8));
}

/// A job Gitea says is queued whose own machine ran another job to its end: it gets a machine, unless one comes for it.
#[test]
fn a_job_whose_machine_ran_another_gets_one_of_its_own_unless_one_comes() {
    let (w, mut c) = (World::new(), config());
    c.giteas.push(connection("other"));
    w.job(1, 1, "done", j!({ "gitea_ran": 2 }));
    // GitHub's, another Gitea's, one for no other, and one that is over: none of them comes for it.
    w.keep("job:77", j!({ "job_id": 77, "run_id": 3, "repo": "acme/app", "state": "running", "at_ms": T, "installation_id": 42, "for_job": 1, "cloud": "aws-on-demand", "seen_in_progress": true }));
    w.job("other--5", 5, "launched", j!({ "gitea": "other", "for_job": 1 }));
    w.job(4, 4, "launched", j!({}));
    w.job(3, 3, "failed", j!({ "for_job": 1, "rerun": { "job_id": 3, "run_id": 3, "repo": "acme/app", "name": "tests", "state": "pending", "at_ms": T } }));
    // The machine of the job that ran on its runner does.
    w.job(2, 2, "launched", j!({ "over": true, "for_job": 1 }));
    assert_eq!(w.told(&c, w.lab.queued(1)), "known");
    assert!(w.record("1-r1").is_null());
    // That one ended: it gets another.
    w.job(2, 2, "swept", j!({ "over": true, "for_job": 1 }));
    w.restarted();
    assert_eq!(w.told(&c, w.lab.queued(1)), "ok");
    let again = w.record("1-r1");
    assert!(again["state"] == "launched" && again["gitea_again"] == 1 && w.record(1)["state"] == "done", "{again}");
}

#[test]
fn a_job_changed_or_claimed_as_gitea_is_asked_of_it_is_left_alone() {
    let (w, c) = (World::new(), config());
    // Its labels others by now.
    let told = w.lab.queued(1);
    w.lab.job(1, j!({ "labels": ["ubuntu-latest"] }));
    assert_eq!(w.told(&c, told), "not queued");
    // Claimed by another request meanwhile.
    w.store.meddling(|op, k, m| if op == "put_if_absent" && k == "job:gt2" { m.insert(k.to_string(), "{}".into()); });
    assert_eq!(w.told(&c, w.lab.queued(2)), "known");
    w.store.meddling(|_, _, _| {});
    assert!(w.record(1).is_null() && w.lab.runners.borrow().is_empty());
}

/// A runner given another job than the one it was made for, which then has no machine: asked for, when it waits still.
#[test]
fn a_job_whose_runner_was_given_another_is_asked_after_and_gets_a_machine_if_it_waits() {
    // Given one not known here; the job waits, is over, or asks for another machine by now.
    for (now, gets) in [(j!({}), true), (j!({ "status": "completed", "conclusion": "cancelled" }), false), (j!({ "labels": ["superci", "x"] }), false)] {
        let (w, c) = (World::new(), config());
        w.told(&c, w.lab.queued(1));
        assert_eq!(w.record(1)["runner_id"], 301);
        w.lab.job(1, now);
        w.told(&c, w.lab.begun(2, 301));
        let (was, again) = (w.record(1), w.record("1-r1"));
        assert!(was["state"] == "running" && was["gitea_ran"] == 2 && was["error"].as_str().unwrap().contains("another job (tests)") && (again["state"] == "launched") == gets, "{was} {again}");
    }
    // One that waits for room here: the machine it gets is for the other now. One that began before: none comes.
    for (state, but, gets) in [("waiting", j!({}), false), ("launched", j!({ "seen_in_progress": true }), true)] {
        let (w, c) = (World::new(), config());
        w.told(&c, w.lab.queued(1));
        w.job(2, 2, state, but);
        w.told(&c, w.lab.begun(2, 301));
        assert!((w.record(2)["for_job"] == 1) != gets && (w.record("1-r1")["state"] == "launched") == gets, "{state}: {} {}", w.record(2), w.record("1-r1"));
    }
}

/// A job that lost its machine, its run over: run again, or why not.
#[test]
fn a_lost_job_is_run_again_once_its_run_is_over_or_it_is_said_why_not() {
    let after = |at: u64, connected: bool, set: &dyn Fn(&Lab)| {
        let (w, c) = (World::new(), config());
        let c = if connected { c } else { without(&c) };
        set(&w.lab);
        w.lab.ended(1, "failure");
        w.job(1, 1, "failed", j!({ "cloud": "aws", "interrupted": true, "ended_ms": T, "rerun": { "job_id": 1, "run_id": 3, "repo": "acme/app", "name": "tests", "state": "pending", "at_ms": at } }));
        w.upkeep(&c, MINUTE);
        (w, c)
    };
    let said = |at: u64, connected: bool, set: &dyn Fn(&Lab)| { let (w, _) = after(at, connected, set); let j = w.record(1); (j["rerun"]["state"].as_str().unwrap().to_string(), j["error"].as_str().unwrap_or_default().to_string(), w.has("rerun:gitea::acme/app:3:tests")) };
    let not = |why: &str, (state, error, noted): (String, String, bool)| assert!(state.contains(why) && error.contains(why) && error.starts_with("AWS took back its spot machine; ") && !noted, "{why}: {state} {error} {noted}");
    not("still going six hours later", said(T - 7 * 3_600_000, true, &|_| {}));
    not("its Gitea is not connected any more", said(T, false, &|_| {}));
    not("its run passed without it", said(T, true, &|l| { l.runs.borrow_mut().insert(3, j!({ "status": "completed", "conclusion": "success", "path": "ci.yml@refs/heads/main" })); }));
    // (A newer run of another workflow, or one that is over, is nobody's.)
    not("its branch has a newer run of its workflow (6)", said(T, true, &|l| { l.runs.borrow_mut().extend([(3, run_of(3, "main", "completed")), (4, run_of(4, "other", "in_progress")), (5, run_of(5, "main", "completed")), (6, run_of(6, "main", "in_progress"))]) }));
    not("its run is gone", said(T, true, &|l| l.says.borrow_mut().push(("GET", "/actions/runs/3", 404))));
    not("not run again: Gitea POST /repos/acme/app/actions/runs/3/jobs/1/rerun: 403", said(T, true, &|l| l.says.borrow_mut().push(("POST", "/rerun", 403))));
    // (Six hours to the moment are not over yet.)
    assert_eq!(said(T + MINUTE - 6 * 3_600_000, true, &|_| {}).0, "asked");
    // Gitea not answering, either time: asked again the next minute.
    for (method, part) in [("GET", "/actions/runs/3"), ("POST", "/rerun")] {
        let (w, _) = after(T, true, &|l| l.says.borrow_mut().push((method, part, 500)));
        assert_eq!(w.wakes.0.borrow().last(), Some(&MINUTE), "{part}");
        assert_eq!(said(T, true, &|l| l.says.borrow_mut().push((method, part, 500))), ("pending".into(), String::new(), false), "{part}");
    }
    // Asked: queued again, it is not put on a spot machine this time, and the note of it is gone.
    let (w, c) = after(T, true, &|_| {});
    assert!(w.record(1)["rerun"]["state"] == "asked" && w.record(1)["error"].as_str().unwrap().contains("SuperCI ran the job again by itself") && w.has("rerun:gitea::acme/app:3:tests"), "{}", w.record(1));
    w.keep("job:gt1", { let mut j = w.record(1); j["conclusion"] = "failure".into(); j });
    w.told(&c, w.lab.queued(1));
    let again = w.record("1-r1");
    assert!(again["state"] == "launched" && again["after_reclaim"] == true && !w.has("rerun:gitea::acme/app:3:tests"), "{again}");
}

/// Its machine says that AWS takes it back, and how its start went, by its own job's links.
#[test]
fn a_gitea_machine_speaks_for_its_own_job_alone() {
    let (w, mut c) = (World::new(), config());
    c.routing.order = vec![Pool::of("aws")];
    w.told(&c, w.lab.queued(1));
    let its = w.record(1);
    let (notice, hello) = (its["notice"].as_str().unwrap(), its["hello"].as_str().unwrap());
    let script = user_data_of(&launches(&w.lab.clouds)[0]);
    assert!(script.contains(&format!("{PLANE_URL}/interrupted?gt=1&t={notice}")) && script.contains(&format!("{PLANE_URL}/hello?gt=1&t={hello}")), "{script}");
    let post = |path: String| w.send(&c, Request::new("POST", &format!("{PLANE_URL}{path}")));
    assert_eq!(post(format!("/hello?gt=1&t={hello}&ready=1789999999000")).status, 200);
    w.told(&c, w.lab.begun(1, 301));
    for gt in ["", "AB", "1_", &"1".repeat(61), "2"] {
        for (path, token) in [("interrupted", notice), ("hello", hello)] { assert_eq!(post(format!("/{path}?gt={gt}&t={token}")).status, 404, "{path} {gt}") }
    }
    assert_eq!(post("/interrupted?gt=1&t=wrong-wrong-wrong-wrong".into()).status, 404);
    // (The reason is in the job's own log at GitHub alone.)
    let told = post(format!("/interrupted?gt=1&t={notice}"));
    assert!(told.status == 200 && told.body.is_empty() && w.record(1)["interrupted"] == true, "{} {}", told.body_text(), w.record(1));
}

/// A machine that began nothing in its time: Gitea is asked what its job does, and it is ended, kept or given to another.
#[test]
fn a_machine_that_began_nothing_goes_by_what_gitea_says_of_its_job() {
    let at = |later: u64, set: &dyn Fn(&World)| {
        let (w, c) = (World::new(), config());
        w.told(&c, w.lab.queued(1));
        // (Right away, its job is not asked after: its events may be on their way.)
        let told = w.lab.asked("GET", "/actions/jobs/1");
        w.upkeep(&c, 1_000);
        assert_eq!((w.record(1)["state"].as_str(), w.lab.asked("GET", "/actions/jobs/1")), (Some("launched"), told));
        set(&w);
        w.upkeep(&c, later);
        w
    };
    let after = |set: &dyn Fn(&World)| at(20 * MINUTE, set);
    let stopped = |w: &World| w.lab.clouds.calls.borrow().iter().any(|c| c.2.contains("Action=TerminateInstances"));
    // Still waiting: another machine.
    let w = after(&|_| {});
    assert!(stopped(&w) && w.record(1)["retries"] == 1, "{}", w.record(1));
    // (The third that did not come up: none comes for it, and it does not wait on at Gitea.)
    let w = after(&|w| { let mut j = w.record(1); j["retries"] = 2.into(); w.keep("job:gt1", j); w.restarted(); });
    assert!(w.record(1)["state"] == "failed" && w.record(1)["error"].as_str().unwrap().ends_with("three times; its run was cancelled at Gitea"), "{}", w.record(1));
    // Over, with no word of it: cancelled, its machine nobody's.
    let w = after(&|w| { w.lab.ended(1, "cancelled"); });
    assert_eq!(w.record(1)["conclusion"], "cancelled");
    // Running elsewhere: its runner taken out first, and its machine ended.
    let w = after(&|w| { w.lab.begun(1, 999); });
    assert!(stopped(&w) && w.record(1)["state"] == "swept" && !w.lab.runners.borrow().contains(&301), "{}", w.record(1));
    // (Its runner not to be taken out: its machine is ended all the same, this late.)
    let w = after(&|w| { w.lab.begun(1, 999); w.lab.says.borrow_mut().push(("DELETE", "/actions/runners/", 500)); });
    assert!(stopped(&w) && w.record(1)["state"] == "swept" && w.has("gtrunner:301"), "{}", w.record(1));
    // Running elsewhere, and its runner busy: with a job Gitea has not said, which is left to run.
    let w = after(&|w| { w.lab.begun(1, 999); w.lab.busy.set(true); });
    assert!(!stopped(&w) && w.record(1)["state"] == "running", "{}", w.record(1));
    // With no runner known: nothing to take out.
    let w = after(&|w| { w.lab.begun(1, 999); let mut j = w.record(1); j["runner_id"] = Value::Null; w.keep("job:gt1", j); w.restarted(); });
    assert_eq!(w.record(1)["state"], "swept");
    // Running on the runner of another job here: that one's machine is known to be busy, and this one is for that job.
    // (However late that is found out.)
    for later in [4 * MINUTE, 20 * MINUTE] {
        let w = at(later, &|w| { w.job(2, 2, "launched", j!({ "runner_id": 311, "at_ms": T })); w.runner(311, 2); w.lab.queued(2); w.lab.begun(1, 311); w.restarted(); });
        assert!(w.record(2)["gitea_ran"] == 1 && w.record(1)["for_job"] == 2 && w.record(1)["state"] == "launched", "{} {}", w.record(1), w.record(2));
    }
    // Waiting for another job at Gitea, which is no word of its machine.
    let w = after(&|w| { w.lab.job(1, j!({ "status": "waiting" })); });
    assert!(!w.record(1).is_null());
    // For another job, which is over, or runs elsewhere.
    for status in ["completed", "in_progress"] {
        let w = after(&|w| { w.lab.job(2, j!({ "status": status, "conclusion": "success", "runner_id": 999 })); let mut j = w.record(1); j["for_job"] = 2.into(); w.keep("job:gt1", j); w.restarted(); });
        assert!(stopped(&w) && w.record(1)["state"] == "done", "{status}: {}", w.record(1));
    }
    // Its own job over already: for nobody. (Asked after before its machine had time to come up: left to come up.)
    let w = at(MINUTE, &|w| { w.lab.ended(1, "success"); let mut j = w.record(1); j["over"] = true.into(); w.keep("job:gt1", j); w.restarted(); });
    assert!(!stopped(&w) && w.record(1)["state"] == "launched", "{}", w.record(1));
    let w = after(&|w| { w.lab.ended(1, "success"); let mut j = w.record(1); j["over"] = true.into(); w.keep("job:gt1", j); w.restarted(); });
    assert!(stopped(&w) && w.record(1)["state"] == "done", "{}", w.record(1));
    // Its runner has a job, this one or another: begun, as if told.
    for id in [1, 2] {
        let w = after(&|w| { w.lab.begun(id, 301); });
        assert!(!stopped(&w) && w.record(1)["state"] == "running" && w.record(1)["seen_in_progress"] == true, "{id}: {}", w.record(1));
        assert_eq!(w.wakes.0.borrow().last(), Some(&MINUTE), "its machine runs: looked after each minute");
    }
    // Its Gitea disconnected: not known, and the upkeep goes on.
    let (w, c) = (World::new(), config());
    w.told(&c, w.lab.queued(1));
    w.upkeep(&without(&c), 20 * MINUTE);
    assert!(!w.record(1).is_null());
    // A machine whose end was missed: a job that ran is asked after, and the one its runner was given.
    for (ran, gitea_ran) in [(1, Value::Null), (2, 2.into())] {
        let (w, c) = (World::new(), config());
        w.job(1, 1, "running", j!({ "seen_in_progress": true, "runner_id": 311, "gitea_ran": gitea_ran }));
        w.runner(311, 1);
        w.lab.begun(ran, 311);
        w.upkeep(&c, MINUTE);
        assert_eq!(w.record(1)["state"], "running");
        w.lab.ended(ran, "success");
        w.upkeep(&c, 4 * MINUTE);
        assert!(w.record(1)["state"] == "done" && !w.has("gtrunner:311"), "{ran}: {}", w.record(1));
    }
}

/// A computer that did not run it, three times: failed, and its run cancelled at Gitea.
#[test]
fn a_gitea_job_no_computer_runs_fails_there_too() {
    let (w, mut c) = (World::new(), config());
    c.records = Records { accounts: vec![Account { name: "office".into(), provider: superci_core::hosts::PROVIDER.into(), cloud_id: None }], runners: vec![RunnerRecord { name: "office".into(), account: "office".into(), gone: false, on_demand: false, function: false }], ..Default::default() };
    c.routing.order = vec![Pool::of("office")];
    w.job(1, 1, "launched", j!({ "cloud": "office", "machine_id": "h1/superci-1", "retries": 2, "launched_ms": T - MINUTE }));
    w.lab.queued(1);
    w.upkeep(&c, MINUTE);
    let its = w.record(1);
    assert!(its["state"] == "failed" && its["error"].as_str().unwrap().contains("its computer stopped answering, three times; its run was cancelled at Gitea") && w.lab.asked("POST", "/runs/3/cancel") == 1, "{its}");
}

/// Whether the job a runner took may run, as its machine asks before Docker: by the queue as it is now.
#[test]
fn a_machine_is_told_whether_its_job_may_run_by_the_queue_as_it_is_now() {
    let (w, mut c) = (World::new(), config());
    let mut q = standard_queue(&c.routing, &Default::default());
    q.allow.branches = vec!["main".into()];
    c.records.queues = vec![q.clone()];
    w.told(&c, w.lab.queued(1));
    let check = format!("/gitea/check?gt=1&t={}", w.record(1)["check"].as_str().unwrap());
    let says = |c: &Config| { let r = w.send(c, Request::new("POST", &format!("{PLANE_URL}{check}"))); assert_eq!(r.status, 200); r.body_text() };
    assert!(says(&c).starts_with("not known yet: Gitea does not say which job"));
    w.lab.begun(1, 301);
    assert_eq!(says(&c), "ok");
    for other in ["gt=1", "gt=work--1&t=x", "gt=No!&t=x"] { assert_eq!(w.send(&c, Request::new("POST", &format!("{PLANE_URL}/gitea/check?{other}"))).status, 404, "{other}") }
    // (What no record of a Gitea's job is called leads to none, whatever there is of that name.)
    let long = "a".repeat(61);
    for (name, leads) in [("work--1", true), (&long[1..], true), (&long, false), ("", false), ("No", false), ("a%2Fb", false)] {
        w.job(name.replace("%2F", "/"), 1, "launched", j!({ "check": "x", "runner_id": 301 }));
        assert_eq!(w.send(&c, Request::new("POST", &format!("{PLANE_URL}/gitea/check?gt={name}&t=x"))).status == 200, leads, "{name}");
        w.store.0.borrow_mut().remove(&format!("job:gt{}", name.replace("%2F", "/")));
    }
    // Disconnected since; its queue gone since; its repository pinned to another queue since.
    assert_eq!(says(&without(&c)), "no: its Gitea is not connected any more");
    let with = |queues: Vec<Queue>| { let mut c = c.clone(); c.records.queues = queues; c };
    assert!(says(&with(vec![Queue { name: "other".into(), ..q.clone() }])).starts_with("no: queue=standard is no queue"));
    assert!(says(&with(vec![q.clone(), Queue { name: "apps".into(), pins: vec!["acme/app".into()], ..q.clone() }])).starts_with("no: acme/app runs only in apps"));
    assert!(w.record(1)["refused"].as_str().unwrap().contains("runs only in apps"));
    // Its runner was given one that is not known here, of a branch the queue takes no jobs of.
    w.lab.queued(1);
    w.lab.runs.borrow_mut().insert(5, run_of(5, "other", "in_progress"));
    w.lab.job(50, j!({ "run_id": 5, "status": "in_progress", "runner_id": 301 }));
    assert!(says(&c).starts_with("no: ") && w.record(50).is_null());
    // Gitea not saying what the run is for: not known.
    w.lab.says.borrow_mut().push(("GET", "/actions/runs/5", 500));
    assert!(says(&c).starts_with("not known yet: Gitea GET /repos/acme/app/actions/runs/5: 500"));
}

/// Jobs that run nowhere here: refused before any machine is asked for, or given up on, their run cancelled if Gitea can.
#[test]
fn a_gitea_job_that_runs_nowhere_here_is_given_up_on_and_said() {
    // Its repository pinned to another queue; a rule that keeps it off every place.
    let (w, c) = (World::new(), config());
    let mut pinned = c.clone();
    let q = standard_queue(&c.routing, &Default::default());
    pinned.records.queues = vec![q.clone(), Queue { name: "apps".into(), pins: vec!["acme/app".into()], ..q }];
    w.told(&pinned, w.lab.queued(1));
    let mut ruled = c.clone();
    ruled.rules = std::sync::Arc::new(House { no_place: vec![("*", "aws")], ..House::default() });
    w.lab.ended(1, "cancelled");
    w.told(&ruled, w.lab.queued(2));
    for (id, why) in [(1, "acme/app runs only in apps"), (2, "a rule keeps it off aws")] {
        let its = w.record(id);
        assert!(its["state"] == "failed" && its["error"].as_str().unwrap().contains(why) && its["error"].as_str().unwrap().ends_with("its run was cancelled at Gitea") && its["fail_pending"].is_null(), "{its}");
    }
    // (Kept off by a rule that is for its repository alone: the same.)
    ruled.rules = std::sync::Arc::new(Nowhere(true));
    w.told(&ruled, w.lab.queued(4));
    assert!(w.record(4)["state"] == "failed" && w.record(4)["error"].as_str().unwrap().contains("a rule keeps it off aws"), "{}", w.record(4));
    w.lab.ended(4, "cancelled");
    // A queue that takes no fork's runs, and has no other rule: Gitea is asked whose it is.
    let mut own = c.clone();
    own.records.queues = vec![{ let mut q = standard_queue(&c.routing, &Default::default()); q.allow.forks = false; q }];
    w.lab.ended(2, "cancelled");
    w.told(&own, w.lab.queued(3));
    assert!(w.record(3)["state"] == "launched" && w.record(3)["check"].is_string(), "{}", w.record(3));
    // Its run not cancelled yet: asked again each minute, for six hours; over there by then, nothing more is said.
    let waits = |said: Option<u16>, ended: bool, connected: bool, after: u64| {
        let (w, c) = (World::new(), config());
        let c = if connected { c } else { without(&c) };
        w.lab.queued(1);
        if ended { w.lab.ended(1, "cancelled"); }
        w.lab.says.borrow_mut().extend(said.map(|s| ("POST", "/cancel", s)));
        w.job(1, 1, "failed", j!({ "error": "no machine; its run is cancelled at Gitea once nothing else of it runs", "fail_pending": "no machine", "ended_ms": T }));
        w.upkeep(&c, after);
        let j = w.record(1);
        assert_eq!(w.wakes.0.borrow().last(), Some(&if j["fail_pending"].is_string() { MINUTE } else { 5 * MINUTE }), "{j}");
        (j["fail_pending"].is_string(), j["error"].as_str().unwrap().to_string())
    };
    let later = "no machine; its run is cancelled at Gitea once nothing else of it runs";
    assert_eq!(waits(None, false, true, MINUTE), (false, "no machine; its run was cancelled at Gitea".into()));
    assert_eq!(waits(Some(500), false, true, MINUTE), (true, later.into()));
    assert_eq!(waits(None, true, true, MINUTE), (false, "no machine".into()));
    assert_eq!(waits(None, false, false, MINUTE), (true, later.into()));
    assert_eq!(waits(Some(500), false, true, 6 * 3_600_000), (true, later.into()));
    assert_eq!(waits(Some(500), false, true, 6 * 3_600_000 + 1), (false, later.into()));
}

/// A job still to get its machine as its Gitea is disconnected: none is started for it, and that is said.
#[test]
fn a_job_of_a_gitea_disconnected_meanwhile_gets_no_machine() {
    for ruled in [false, true] {
        let (w, mut c) = (World::new(), config());
        if ruled { let mut q = standard_queue(&c.routing, &Default::default()); q.allow.branches = vec!["main".into()]; c.records.queues = vec![q] }
        w.job(1, 1, "waiting", j!({ "error": "waiting for room" }));
        w.upkeep(&without(&c), MINUTE);
        let its = w.record(1);
        assert!(its["error"].as_str().unwrap().contains("its Gitea is not connected any more") && launches(&w.lab.clouds).is_empty(), "{its}");
    }
    // (Its log neither.)
    let (w, c) = (World::new(), config());
    w.job(1, 1, "done", j!({}));
    w.lab.ended(1, "success");
    let log = |c: &Config, q: &str| { let r = w.ask(c, "GET", &format!("/job/log?id=1{q}"), j!({})); (r.status, r.body_text()) };
    assert!(log(&without(&c), "&gt=").1.contains("its Gitea is no longer connected"));
    assert_eq!(log(&c, "&gt=NO!").0, 400);
    assert!(log(&c, "&gt=work").1.contains("no such job"));
}

/// The jobs listed, from a job on, whichever code host each is from.
/// Of two connections, each job's record says whose it is, by which name and what it waits for, from its first moment on;
/// and a job that was never queued again has no count of it.
#[test]
fn a_gitea_jobs_record_says_whose_it_is_from_the_first() {
    let (w, mut c) = (World::new(), config());
    c.giteas.push(connection("work"));
    let first = std::rc::Rc::new(RefCell::new(None));
    let seen = first.clone();
    w.store.meddling(move |_, _, map| { if let Some(j) = map.get("job:gtwork-1") { seen.borrow_mut().get_or_insert_with(|| serde_json::from_str::<Value>(j).unwrap()); } });
    w.lab.queued(1);
    let its = || w.lab.jobs.borrow()[&1].clone();
    w.told(&c, event_signed(&its(), &format!("{SECRET}-work")));
    let at_first = first.borrow().clone().unwrap();
    assert!(at_first.get("gitea_again").is_none(), "{at_first}");
    assert_eq!((at_first["state"].as_str(), at_first["gitea"].as_str(), at_first["name"].as_str()), (Some("launching"), Some("work"), Some("tests")), "{at_first}");
    assert!(w.record("work-1")["state"] == "launched" && !w.has("gitea:tries:work-1") && w.record(1).is_null(), "{}", w.record("work-1"));
    // (Its machine starts with no cache of SuperCI's: a Gitea's jobs have Gitea's own.)
    assert!(!w.lab.clouds.calls.borrow().iter().any(|c| c.0 == "HEAD" && c.1.contains(".amazonaws.com/")));
    w.lab.ended(1, "failure");
    w.told(&c, event_signed(&its(), &format!("{SECRET}-work")));
    w.lab.queued(1);
    w.told(&c, event_signed(&its(), &format!("{SECRET}-work")));
    assert!(w.has("gitea:tries:work-1") && w.record("work-1-r1")["gitea"] == "work", "{}", w.record("work-1-r1"));
    // The first connection is the one with no name, whatever its setting says.
    let mut read = Config::new(PLANE_ID.into());
    read.read_settings(&[("GITEA".into(), serde_json::to_string(&connection("odd")).unwrap())]);
    assert_eq!(read.giteas[0].id, "");
}

/// A job whose runner was registered and whose machine did not start: that runner is taken out before it gets another.
#[test]
fn a_runner_whose_machine_never_started_is_taken_out_before_the_next() {
    let (w, c) = (World::new(), config());
    w.lab.queued(1);
    w.job(1, 1, "waiting", j!({ "runner_id": 311 }));
    w.runner(311, 1);
    w.upkeep(&c, MINUTE);
    assert!(w.record(1)["state"] == "launched" && w.record(1)["runner_id"] == 301, "{}", w.record(1));
    assert_eq!((w.lab.asked("DELETE", "/actions/runners/311"), w.has("gtrunner:311")), (1, false));
}

/// What events did not say is asked for every three minutes, not at each look (jobs that wait bring one every 20 seconds).
#[test]
fn gitea_is_asked_every_three_minutes_what_its_events_did_not_say() {
    let (w, mut c) = (World::new(), config());
    w.told(&c, w.lab.queued(1));
    let on = w.ask(&c, "POST", "/gitea/repos", j!({ "gitea": "", "repo": "acme/app", "on": true }));
    assert_eq!(on.status, 200, "{}", on.body_text());
    c.app = Some(app());
    // (A job of GitHub's beside it.)
    w.keep("job:77", j!({ "job_id": 77, "run_id": 3, "repo": "acme/app", "state": "running", "at_ms": T - 10 * MINUTE, "installation_id": 42, "cloud": "aws-on-demand", "seen_in_progress": true }));
    w.restarted();
    let asks = || w.lab.clouds.calls.borrow().iter().filter(|c| c.0 == "GET" && c.1.starts_with(AT) && c.1.contains("/actions/jobs?")).count();
    w.upkeep(&c, MINUTE);
    let first = asks();
    assert!(first > 0);
    w.upkeep(&c, 3 * MINUTE - 1);
    assert_eq!(asks(), first);
    w.upkeep(&c, 1);
    assert_eq!(asks(), 2 * first);
}

/// A label that asks for a machine with an image of its own, whichever way: said at Gitea that there is none for its jobs.
#[test]
fn a_gitea_job_that_asks_for_a_machines_image_is_told_to_name_a_container() {
    let (w, mut c) = (World::new(), config());
    c.routing.images = [("rust-ci".to_string(), RunnerImage { reference: "ghcr.io/acme/ci:1".into(), modal_secret: None })].into_iter().collect();
    for (id, image, runs) in [(1, "ubuntu-slim", false), (2, "ubuntu-24.04", false), (3, "rust-ci", false), (4, "ubuntu24", true)] {
        w.told(&c, w.lab.job(id, j!({ "labels": [format!("superci/image={image}")] })));
        let its = w.record(id);
        assert!(if runs { its["state"] == "launched" } else { its["state"] == "failed" && its["error"].as_str().unwrap().contains("not on machine images of one's own") }, "{image}: {its}");
        w.lab.ended(id, "cancelled");
    }
}

/// A spot machine AWS took back: its record says where its job runs again, which for a Gitea's is not where only GitHub's do.
#[test]
fn a_gitea_job_taken_back_is_said_to_run_again_only_where_a_gitea_job_can() {
    let (w, mut c) = (World::new(), config());
    c.launchers = vec![Launcher { cloud: "modal".into(), url: "https://runners.acme.workers.dev".into() }];
    // (Where only GitHub's jobs run comes first, and is passed over.)
    c.routing.order = vec![Pool::of("modal"), Pool::of("aws"), Pool { off: true, ..Pool::of("aws-on-demand") }];
    w.told(&c, w.lab.queued(1));
    assert_eq!(w.record(1)["cloud"], "aws", "{}", w.record(1));
    let notice = w.record(1)["notice"].as_str().unwrap().to_string();
    w.told(&c, w.lab.begun(1, 301));
    assert_eq!(w.send(&c, Request::new("POST", &format!("{PLANE_URL}/interrupted?gt=1&t={notice}"))).status, 200);
    w.told(&c, w.lab.ended(1, "failure"));
    w.upkeep(&c, MINUTE);
    let j = w.record(1);
    assert!(j["rerun"]["state"] == "asked" && j["error"].as_str().unwrap().contains("on a spot machine again as nothing else in the order can run it"), "{j}");
}

#[test]
fn giteas_jobs_are_listed_among_the_others() {
    let (w, mut c) = (World::new(), config());
    c.app = Some(app());
    for (key, id, at) in [("job:7", 7, T - 3_000), ("job:8", 8, T - 4_000)] { w.keep(key, j!({ "job_id": id, "run_id": 3, "repo": "acme/app", "state": "done", "at_ms": at, "installation_id": 42, "cloud": "aws-on-demand", "seen_in_progress": true, "ran": 15 - id, "ran_by": 15 - id })) }
    w.job(1, 1, "done", j!({ "at_ms": T - 2_000 }));
    w.job("1-r1", 1, "done", j!({ "at_ms": T - 1_000, "gitea_again": 1 }));
    w.job(2, 2, "done", j!({ "at_ms": T - 5_000 }));
    w.keep("job:gl5", j!({ "job_id": 5, "run_id": 9, "repo": "acme/lab", "state": "done", "at_ms": T - 6_000, "installation_id": 0, "cloud": "aws-on-demand", "provider": "gitlab", "project_id": 7, "seen_in_progress": true }));
    // (Another code host's with the same number as one of GitHub's: none of its business.)
    w.job(8, 8, "done", j!({ "at_ms": T - 4_500 }));
    w.keep("job:gl7", j!({ "job_id": 7, "run_id": 9, "repo": "acme/lab", "name": "tests", "state": "done", "at_ms": T - 3_500, "installation_id": 0, "cloud": "aws-on-demand", "provider": "gitlab", "project_id": 7, "seen_in_progress": true }));
    w.keep("moved:1:0000000000001-a", j!({ "kind": "cache", "way": "read", "name": "deps", "bytes": 1, "ms": 1 }));
    w.upkeep(&c, 1_000);
    let ids = |q: &str, c: &Config| { let r = w.ask(c, "GET", &format!("/jobs{q}"), j!({})); assert_eq!(r.status, 200, "{}", r.body_text()); json(&r)["jobs"].as_array().unwrap().iter().map(|j| j["job_id"].as_u64().unwrap()).collect::<Vec<_>>() };
    assert_eq!(ids("", &c).len(), 8);
    let all = json(&w.ask(&c, "GET", "/jobs", j!({})));
    for g in all["jobs"].as_array().unwrap().iter().filter(|j| j["provider"].is_null()) { assert!(g["started_for"].is_u64() && g["name"].is_null(), "{g}") }
    // What GitHub's job of that number moved is not this one's, and what it would take elsewhere is not known of it.
    let log = json(&w.ask(&c, "GET", "/job/log?id=1&gt=", j!({})));
    assert_eq!((&log["moved"], &log["record"], &log["estimates"]), (&Value::Null, &Value::Null, &j!([])), "{log}");
    // (After the last time it was queued.)
    assert_eq!((ids("?after=1", &c).len(), ids("?after=2", &c), ids("?after=5", &c).len()), (7, vec![5], 0));
    assert_eq!(w.ask(&without(&c), "GET", "/jobs?after=1", j!({})).status, 404);
    assert_eq!(w.ask(&c, "GET", "/jobs?after=12", j!({})).status, 404);
    assert_eq!(w.ask(&c, "GET", "/status", j!({})).status, 200);
}

#[test]
fn runners_past_their_machines_time_are_taken_out_and_one_gitea_keeps_is_tried_again() {
    let (w, c) = (World::new(), config());
    for id in [311, 312, 313] { w.runner(id, id) }
    for (id, but) in [(311, j!({ "at_ms": T - 8 * 86_400_000 })), (312, j!({ "at_ms": T - 8 * 86_400_000, "gitea": "gone" }))] { let mut r = w.kept(&format!("gtrunner:{id}")); for (k, v) in but.as_object().unwrap() { r[k] = v.clone() } w.keep(&format!("gtrunner:{id}"), r) }
    // (As long as its machine may be there, and ten minutes.)
    for (id, past) in [(314, 0), (315, 1)] { w.runner(id, id); let mut r = w.kept(&format!("gtrunner:{id}")); r["at_ms"] = (T + past - 370 * MINUTE).into(); w.keep(&format!("gtrunner:{id}"), r) }
    w.store.0.borrow_mut().insert("gtrunner:bad".into(), "not json".into());
    w.lab.says.borrow_mut().push(("DELETE", "/actions/runners/311", 500));
    w.upkeep(&c, 0);
    let kept = || w.store.0.borrow().keys().filter(|k| k.starts_with("gtrunner:")).cloned().collect::<Vec<_>>();
    assert_eq!(kept(), ["gtrunner:311", "gtrunner:313", "gtrunner:315", "gtrunner:bad"]);
    w.lab.says.borrow_mut().clear();
    w.upkeep(&c, MINUTE);
    assert_eq!((kept(), w.lab.asked("DELETE", "/actions/runners/312")), (vec!["gtrunner:313".to_string(), "gtrunner:bad".into()], 0));
    // None connected: none is asked about.
    w.upkeep(&without(&c), 30 * 86_400_000);
    assert!(w.has("gtrunner:313"));
}

/// Repositories switched on and off, noted beside what others note at the same time; their waiting jobs asked for.
#[test]
fn repositories_are_switched_and_their_waiting_jobs_asked_for() {
    let (w, c) = (World::new(), config());
    let set = |c: &Config, v: Value| { let r = w.ask(c, "POST", "/gitea/repos", v); (r.status, r.body_text()) };
    let noted = || w.kept("gitea:repos:");
    for (body, status, why) in [(j!({ "gitea": "other" }), 409, "not connected"), (j!({ "repo": "no repository" }), 400, "which repository?"), (j!({}), 400, "which repository?")] { let (s, said) = set(&c, body); assert!(s == status && said.contains(why), "{s} {said}") }
    assert_eq!(w.ask(&c, "GET", "/gitea/repos?g=other", j!({})).status, 409);
    // (When its last event came is not known: no list that says there was none.)
    w.store.refusing("get", "gitea:last_event:", 0);
    assert_eq!(w.ask(&c, "GET", "/gitea/repos?g=", j!({})).status, 500);
    assert_eq!(serde_json::from_slice::<Value>(&w.ask(&c, "GET", "/gitea/repos?g=", j!({})).body).unwrap()["repos"], j!([{ "path": "acme/app", "enabled": false, "unread": false }]));
    // Another request notes one of its own between: both are kept.
    let mut once = true;
    w.store.meddling(move |op, k, m| if op == "swap" && k == "gitea:repos:" && std::mem::take(&mut once) { m.insert(k.to_string(), r#"["acme/other"]"#.into()); });
    assert_eq!(set(&c, j!({ "repo": "acme/app", "enabled": true })).0, 200);
    assert_eq!(noted(), j!(["acme/other", "acme/app"]));
    // One that changes each time it is written: said, not written over.
    let mut n = 0;
    w.store.meddling(move |op, k, m| if op == "swap" && k == "gitea:repos:" { n += 1; m.insert(k.to_string(), format!(r#"["acme/other","acme/app","acme/{n}"]"#)); });
    let (status, said) = set(&c, j!({ "repo": "acme/app", "enabled": false }));
    assert!(status == 500 && said.contains("kept changing"), "{status} {said}");
    w.store.meddling(|_, _, _| {});
    w.keep("gitea:repos:", j!(["acme/app"]));
    w.lab.hooks.borrow_mut().clear();
    for _ in 0..2 { assert_eq!(set(&c, j!({ "refresh": true })), (200, r#"{"changed":1}"#.into())); }
    assert_eq!(w.lab.hooks.borrow().iter().map(|h| h.1.clone()).collect::<Vec<_>>(), [format!("{PLANE_URL}/gitea/webhook")]);
    w.told(&c, w.lab.job(9, j!({ "labels": ["ubuntu-latest"] })));
    w.lab.jobs.borrow_mut().clear();
    // A job its events did not tell of: asked for, once Gitea answers.
    w.lab.queued(1);
    w.lab.says.borrow_mut().push(("GET", "/actions/jobs", 500));
    w.upkeep(&c, 0);
    assert!(w.record(1).is_null());
    w.lab.says.borrow_mut().clear();
    w.upkeep(&c, 4 * MINUTE);
    assert_eq!(w.record(1)["state"], "launched");
    assert_eq!(set(&c, j!({ "all_off": true })).0, 200);
    assert!(noted() == j!([]) && w.lab.hooks.borrow().is_empty());
}

/// A CI that moves takes its repositories along: what came before goes on to where it is now, and its records come too.
#[test]
fn giteas_repositories_and_runners_follow_a_move_and_leaving_takes_them_out() {
    let (w, c) = (World::new(), config());
    const NEW: &str = "https://new.acme.example";
    // Brought along, with what is none of its own left behind.
    let state = j!([["gtrunner:311", j!({ "id": 311, "job": "job:gt1", "gitea": "", "repo": "acme/app", "at_ms": T }).to_string()], ["gitea:repos:", r#"["acme/app"]"#], ["gitea:untold", "5"]]);
    let brought = w.send(&c, Request::new("POST", &format!("{NEW}/move/import")).with_header("authorization", &format!("Bearer {KEY}")).with_header("x-move-token", "move-token-0123456789").with_body(j!({ "state": state }).to_string()));
    assert!(brought.status == 200 && json(&brought)["taken"] == 2 && w.has("gtrunner:311") && !w.has("gitea:untold"), "{}", brought.body_text());
    w.lab.hooks.borrow_mut().push((1, format!("{PLANE_URL}/gitea/webhook")));
    let call = |path: &str, body: Value| { let r = w.send(&c, Request::new("POST", &format!("{NEW}{path}")).with_header("authorization", &format!("Bearer {KEY}")).with_body(body.to_string())); assert_eq!(r.status, 200, "{}", r.body_text()); json(&r) };
    assert_eq!(call("/move/claim", j!({ "from": PLANE_URL }))["gitea_repos"], 1);
    assert_eq!(w.lab.hooks.borrow().iter().map(|h| h.1.clone()).collect::<Vec<_>>(), [format!("{NEW}/gitea/webhook")]);
    // Leaving: its webhooks and its runners go; a runner's record that cannot be read, or of a Gitea that is gone, goes alone.
    w.lab.runners.borrow_mut().extend([311, 312]);
    w.keep("gtrunner:gone--312", j!({ "id": 312, "job": "job:gt2", "gitea": "gone", "repo": "acme/app", "at_ms": T }));
    w.store.0.borrow_mut().insert("gtrunner:bad".into(), "not json".into());
    let left = call("/leave", j!({}));
    assert!(left["gitea_repos"] == 1 && left["gitea_runners"] == 1 && w.lab.hooks.borrow().is_empty() && *w.lab.runners.borrow() == [312] && !w.store.0.borrow().keys().any(|k| k.starts_with("gtrunner:")), "{left}");
    // (Again: nothing is left to take out.)
    assert_eq!(call("/leave", j!({}))["gitea_repos"], 0);
    assert_eq!(call("/move/claim", j!({ "from": PLANE_URL }))["gitea_repos"], 0);
    // An event for a control plane that moved goes on, its signature with it, and only if Gitea sent it.
    w.keep("moved_to", "https://moved.acme.example".into());
    assert_eq!(w.told(&c, w.lab.queued(1)), "taken");
    assert!(w.lab.clouds.headers.borrow().last().unwrap().1.iter().any(|(k, _)| k == "x-gitea-signature") && w.record(1).is_null());
    let mut forged = w.lab.queued(1);
    forged.body.push(b' ');
    assert_eq!(w.send(&c, forged).status, 401);
}

/// Each of these, for the sweep at the end of `plane.rs`.
pub(super) const ALL: &[Swept] = tests![
    what_is_told_of_a_runner_or_a_job_that_is_over_or_gone_changes_nothing,
    a_job_whose_machine_was_lost_is_run_again_only_if_it_failed_and_once,
    a_job_over_before_a_runner_took_it_is_over_here_wherever_it_was,
    a_job_whose_machine_ran_another_gets_one_of_its_own_unless_one_comes,
    a_job_changed_or_claimed_as_gitea_is_asked_of_it_is_left_alone,
    a_job_whose_runner_was_given_another_is_asked_after_and_gets_a_machine_if_it_waits,
    a_lost_job_is_run_again_once_its_run_is_over_or_it_is_said_why_not,
    a_gitea_machine_speaks_for_its_own_job_alone,
    a_machine_that_began_nothing_goes_by_what_gitea_says_of_its_job,
    a_gitea_job_no_computer_runs_fails_there_too,
    a_machine_is_told_whether_its_job_may_run_by_the_queue_as_it_is_now,
    a_gitea_job_that_runs_nowhere_here_is_given_up_on_and_said,
    a_job_of_a_gitea_disconnected_meanwhile_gets_no_machine,
    a_gitea_jobs_record_says_whose_it_is_from_the_first,
    a_runner_whose_machine_never_started_is_taken_out_before_the_next,
    gitea_is_asked_every_three_minutes_what_its_events_did_not_say,
    a_gitea_job_taken_back_is_said_to_run_again_only_where_a_gitea_job_can,
    a_gitea_job_that_asks_for_a_machines_image_is_told_to_name_a_container,
    giteas_jobs_are_listed_among_the_others,
    runners_past_their_machines_time_are_taken_out_and_one_gitea_keeps_is_tried_again,
    repositories_are_switched_and_their_waiting_jobs_asked_for,
    giteas_repositories_and_runners_follow_a_move_and_leaving_takes_them_out,
];
