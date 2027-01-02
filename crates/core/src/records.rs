//! Jobs and runs as lists give them: one record shape each, the same for the CLI's lines and `--json`, the control
//! plane's API and the dashboard, and the fields a filter reads (see `filter`). Made from jobs as the control plane
//! keeps them (each as its status gives it), never stored: what a job is stays in the job.
use crate::filter::{Field, Kind};
use serde_json::{json, Value};

/// How a job stands, as lists say it: how the job itself ended where a machine ran it to its end (as its code host
/// said), else how far SuperCI got with it.
pub const JOB_STATUS: &[&str] = &["passed", "failed", "cancelled", "skipped", "done", "running", "waiting", "starting"];

/// How a run stands: as its jobs do together.
pub const RUN_STATUS: &[&str] = &["passed", "failed", "cancelled", "done", "running"];

/// Where a job came from.
pub const CODE_HOSTS: &[&str] = &["github", "gitlab", "gitea", "local"];

/// A job record's fields that a filter takes (its others are words for people: why, where to read more).
pub const JOB_FIELDS: &[Field] = &[
    Field { json: "id", kind: Kind::Id, about: "the job's id" },
    Field { json: "run", kind: Kind::Id, about: "its run's id" },
    Field { json: "attempt", kind: Kind::Number, about: "its run's attempt" },
    Field { json: "repo", kind: Kind::Text, about: "its repository, as owner/name" },
    Field { json: "workflow", kind: Kind::Text, about: "its workflow's name" },
    Field { json: "job", kind: Kind::Text, about: "its name in the workflow" },
    Field { json: "branch", kind: Kind::Text, about: "the branch it ran for" },
    Field { json: "code_host", kind: Kind::Word(CODE_HOSTS), about: "where it came from; local: a run from a computer" },
    Field { json: "status", kind: Kind::Word(JOB_STATUS), about: "how it stands" },
    Field { json: "queue", kind: Kind::Text, about: "the queue it went to: standard, release…" },
    Field { json: "runner", kind: Kind::Text, about: "the runner it went to: aws, aws-acme, modal…" },
    Field { json: "machine", kind: Kind::Text, about: "its machine's type: c8a.xlarge, 4cpu-12gb" },
    Field { json: "computer", kind: Kind::Text, about: "the computer of your own it ran on, by its name" },
    Field { json: "cpu", kind: Kind::Number, about: "its machine's CPUs" },
    Field { json: "region", kind: Kind::Text, about: "its machine's region" },
    Field { json: "spot", kind: Kind::Bool, about: "on an AWS spot machine; false: on-demand" },
    Field { json: "created_at", kind: Kind::Time, about: "when it was queued" },
    Field { json: "duration_ms", kind: Kind::Duration, about: "how long its machine ran it" },
    Field { json: "cost_usd", kind: Kind::Money, about: "what its machine cost" },
];

/// A run record's fields that a filter takes.
pub const RUN_FIELDS: &[Field] = &[
    Field { json: "id", kind: Kind::Id, about: "the run's id" },
    Field { json: "attempt", kind: Kind::Number, about: "its attempt" },
    Field { json: "repo", kind: Kind::Text, about: "its repository, as owner/name" },
    Field { json: "workflow", kind: Kind::Text, about: "its workflow's name" },
    Field { json: "branch", kind: Kind::Text, about: "the branch it ran for" },
    Field { json: "code_host", kind: Kind::Word(CODE_HOSTS), about: "where it came from; local: a run from a computer" },
    Field { json: "status", kind: Kind::Word(RUN_STATUS), about: "how it stands" },
    Field { json: "jobs", kind: Kind::Number, about: "how many of its jobs SuperCI ran" },
    Field { json: "created_at", kind: Kind::Time, about: "when its first job was queued" },
    Field { json: "duration_ms", kind: Kind::Duration, about: "from its first job queued to its last one over" },
    Field { json: "cost_usd", kind: Kind::Money, about: "what its machines cost together" },
];

/// How a job stands (one of `JOB_STATUS`).
pub fn job_status(j: &Value) -> &'static str {
    // (A record ended without its machine running the job, the job run elsewhere all the same: how GitHub says it
    // ended. A job's own record is swept when another job's machine ran it, and cancelled when another SuperCI's did.)
    let state = match (j["state"].as_str().unwrap_or_default(), j["conclusion"].as_str()) {
        ("swept" | "orphan" | "cancelled", Some(_)) => "done",
        (state, _) => state,
    };
    match (state, j["conclusion"].as_str()) {
        ("done", Some("success")) => "passed",
        ("done", Some("failure" | "timed_out" | "startup_failure")) => "failed",
        ("done", Some("cancelled")) => "cancelled",
        ("done", Some("skipped" | "neutral")) => "skipped",
        ("done", _) => "done",
        ("failed" | "swept", _) => "failed",
        // (An orphan is a job cancelled while its machine came up: that machine is ended unless it takes another job.)
        ("cancelled" | "orphan", _) => "cancelled",
        ("running", _) => "running",
        ("waiting", _) => "waiting",
        _ => "starting",
    }
}

/// When a job's wait for a machine began (ms), as every figure counts it (see `plane::waits_since`): what a page or a list
/// shows as when it was queued. None: no time is kept for it.
pub fn waits_since(j: &Value) -> Option<u64> {
    Some(crate::plane::waits_since(j["at_ms"].as_u64()?, j["queued_ms"].as_u64(), j["started_ms"].as_u64()))
}

/// What a job cost, as of `now_ms` while it runs: its machine's, or a runner service's where a route job sent it, from
/// when it started there. None for a job that neither ran.
pub fn job_cost(j: &Value, now_ms: u64) -> Option<f64> {
    if !j["machine_id"].is_string() && !(j["there"] == true && j["started_ms"].is_u64()) { return None }
    let mut job: crate::plane::Job = serde_json::from_value(j.clone()).ok()?;
    // Jobs recorded before prices were: the price of the machines started then.
    if job.usd_per_hour.is_none() {
        job.usd_per_hour = crate::plane::unsized_usd_per_hour(&job.cloud, job.at_ms);
        job.started_ms = job.started_ms.or(Some(job.at_ms));
    }
    // A Cloudflare container while its runner waits: memory and disk only (CPU is billed as used).
    if job.cloud == "cloudflare" && job.waiting_usd_per_hour.is_none() {
        job.waiting_usd_per_hour = job.usd_per_hour.map(|p| (p - job.cpu.unwrap_or(4) as f64 * crate::plane::cloudflare_cpu_usd_per_hour(job.at_ms)).max(0.0));
    }
    job.usd_per_hour?;
    Some(crate::plane::job_usd(&job, now_ms))
}

/// A time as records say it (ISO 8601, UTC); none for none.
fn at(ms: Option<u64>) -> Value { ms.map_or(Value::Null, |ms| crate::aws::amz_iso(ms).into()) }

/// A job as lists give it (see `JOB_FIELDS`).
pub fn job(j: &Value, now_ms: u64) -> Value {
    let s = |k: &str| j[k].as_str().filter(|v| !v.is_empty());
    let n = |k: &str| j[k].as_u64();
    let duration = match (n("started_ms"), n("ended_ms")) { (Some(a), Some(b)) => Some(b.saturating_sub(a)), _ => None };
    // (Spot or not is said of AWS's machines: theirs are the instances.)
    let spot = s("machine_id").filter(|m| m.starts_with("i-")).map(|_| j["on_demand"] != true);
    json!({ "id": j["job_id"], "run": n("run_id").filter(|r| *r > 0), "attempt": n("attempt").filter(|a| *a > 0), "repo": s("repo"), "workflow": s("workflow"), "job": s("name"),
        "branch": s("branch"), "code_host": s("provider").unwrap_or("github"), "status": job_status(j), "queue": s("queue"), "runner": s("cloud"), "machine": s("machine_type"), "computer": s("computer"), "cpu": n("cpu"), "region": s("region"), "spot": spot,
        "created_at": at(n("at_ms")), "duration_ms": duration, "cost_usd": job_cost(j, now_ms).filter(|c| *c > 0.0) })
}

/// How long a run whose job lost its machine counts as going, for the job's next attempt to come.
const AGAIN_MS: u64 = 5 * 60_000;

/// Jobs by the run they are of (a workflow run on GitHub, a pipeline on GitLab; an attempt of one apart, where the
/// control plane kept which), newest first, as lists give them (see `RUN_FIELDS`): how each stands, from its first
/// job queued to its last one over, what its machines cost together, and the job over last (the one the run waited
/// for). Only the jobs SuperCI ran are counted: a run's jobs on other runners are not known here.
pub fn runs(jobs: &[Value], now_ms: u64) -> Vec<Value> {
    let key = |j: &Value| (j["repo"].as_str().unwrap_or_default().to_string(), j["run_id"].as_u64().unwrap_or_default(), j["attempt"].as_u64().unwrap_or_default());
    let mut order: Vec<(String, u64, u64)> = vec![];
    let mut by: std::collections::HashMap<(String, u64, u64), Vec<&Value>> = std::collections::HashMap::new();
    for j in jobs.iter().filter(|j| j["run_id"].as_u64().is_some_and(|r| r > 0)) {
        let k = key(j);
        if !by.contains_key(&k) { order.push(k.clone()) }
        by.entry(k).or_default().push(j);
    }
    let mut runs: Vec<Value> = order.into_iter().map(|k| {
        let rows = &by[&k];
        let n = |j: &Value, f: &str| j[f].as_u64();
        // (A first attempt its machine was taken back from, which SuperCI starts again by itself: the run is as its next
        // attempt is, once there is one. It comes within a minute or so: a run that was cancelled gets none, and is over.)
        let again = |j: &&&Value| j["provider"] == "local" && j["interrupted"] == true && j["no_spot"] != true && job_status(j) == "failed" && n(j, "ended_ms").is_none_or(|at| now_ms < at + AGAIN_MS);
        let words: Vec<&str> = rows.iter().filter(|j| !again(j)).map(|j| job_status(j)).collect();
        let going = words.is_empty() || words.iter().any(|w| ["running", "waiting", "starting"].contains(w));
        let status = if going { "running" } else if words.contains(&"failed") { "failed" } else if words.contains(&"cancelled") { "cancelled" }
            else if words.iter().all(|w| ["passed", "skipped"].contains(w)) { "passed" } else { "done" };
        let first_at = rows.iter().filter_map(|j| n(j, "at_ms")).min().unwrap_or_default();
        // (A job that never got a machine has no end of its own: the run is over when its last machine was.)
        let end = if going { None } else { rows.iter().filter_map(|j| n(j, "ended_ms")).max() };
        let took = match end { Some(end) => Some(end.saturating_sub(first_at)), None if going => Some(now_ms.saturating_sub(first_at)), None => None };
        let usd: f64 = rows.iter().filter_map(|j| job_cost(j, now_ms)).sum();
        // The one over last, with how long it waited for a machine and how long it ran.
        let last = rows.iter().filter(|j| n(j, "ended_ms").is_some() && n(j, "started_ms").is_some()).max_by_key(|j| n(j, "ended_ms")).map(|j| {
            let (queued, started, ended) = (waits_since(j).unwrap_or_default(), n(j, "started_ms").unwrap_or_default(), n(j, "ended_ms").unwrap_or_default());
            json!({ "id": j["job_id"], "job": j["name"].as_str().filter(|s| !s.is_empty()).or_else(|| j["repo"].as_str().map(|r| r.rsplit('/').next().unwrap_or(r))), "waited_ms": started.saturating_sub(queued), "ran_ms": ended.saturating_sub(started) })
        });
        let mut ids: Vec<u64> = rows.iter().filter_map(|j| n(j, "job_id")).collect();
        ids.sort_unstable();
        ids.dedup();
        // (The run's own: a job of a workflow it calls is named "caller / job" and comes from that workflow's file;
        // else the first queued. Never which the list happened to give first.)
        let first = rows.iter().min_by_key(|j| (j["name"].as_str().is_some_and(|n| n.contains(" / ")), n(j, "at_ms"), n(j, "job_id"))).copied().unwrap_or(rows[0]);
        let link = if first["provider"] == "local" { String::new() } else if first["provider"] == "gitea" { first["web"].as_str().unwrap_or_default().to_string() } else if first["provider"] == "gitlab" { format!("{}/{}/-/pipelines/{}", first["gitlab_url"].as_str().unwrap_or("https://gitlab.com"), k.0, k.1) }
            else { format!("{}/{}/actions/runs/{}{}", first["github_web"].as_str().unwrap_or("https://github.com"), k.0, k.1, if k.2 > 1 { format!("/attempts/{}", k.2) } else { String::new() }) };
        let mut run = json!({ "id": k.1, "attempt": Some(k.2).filter(|a| *a > 0), "repo": k.0, "workflow": first["workflow"].as_str().filter(|w| !w.is_empty()), "workflow_name": first["workflow_name"].as_str().filter(|w| !w.is_empty()), "branch": first["branch"].as_str().filter(|b| !b.is_empty()),
            "code_host": first["provider"].as_str().filter(|p| !p.is_empty()).unwrap_or("github"), "status": status, "jobs": ids.len(), "job_ids": ids, "created_at": at(Some(first_at)),
            "duration_ms": took, "cost_usd": Some(usd).filter(|c| *c > 0.0), "last": last, "link": link });
        // (Its number at GitHub, #N, where the control plane knows it: kept only then, as records before it had none.)
        if let Some(number) = rows.iter().find_map(|j| n(j, "run_number")) { run["number"] = number.into() }
        run
    }).collect();
    runs.sort_by(|a, b| b["created_at"].as_str().cmp(&a["created_at"].as_str()));
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: u64 = 1_790_000_000_000;

    fn job(id: u64, run: u64, state: &str, conclusion: Option<&str>) -> Value {
        json!({ "job_id": id, "run_id": run, "repo": "acme/app", "name": format!("job {id}"), "workflow": "CI", "state": state, "conclusion": conclusion, "at_ms": T + id, "installation_id": 42, "cloud": "aws", "seen_in_progress": true })
    }

    /// A run that calls another workflow goes by its own, whichever job a list gives first: not the called one's
    /// (its jobs named "caller / job"), and of its own the first queued.
    #[test]
    fn a_run_goes_by_its_own_workflow_not_one_it_calls() {
        let mut called = job(3, 1, "done", Some("success"));
        (called["name"], called["workflow"], called["at_ms"]) = ("build / compile".into(), ".github/workflows/build.yml".into(), T.into());
        let mut own = job(2, 1, "done", Some("success"));
        own["workflow"] = ".github/workflows/ci.yml".into();
        let mut later = job(1, 1, "done", Some("success"));
        (later["workflow"], later["at_ms"]) = ("other.yml".into(), (T + 9).into());
        assert_eq!(runs(&[called, later, own], T)[0]["workflow"], ".github/workflows/ci.yml");
    }

    /// When a job's wait began: as GitHub told of it, whenever GitHub made it; once GitHub let it go, when it held it
    /// back after that; as GitHub made it, when it had begun before it was told of.
    #[test]
    fn a_jobs_wait_is_counted_from_when_something_could_run_it() {
        let since = |queued: Option<u64>, started: Option<u64>| waits_since(&json!({ "at_ms": T, "queued_ms": queued, "started_ms": started }));
        for (queued, started, from) in [(None, None, T), (Some(T - 2_000), None, T), (Some(T - 9_000_000), Some(T + 5_000), T), (Some(T + 60_000), Some(T + 70_000), T + 60_000),
            (Some(T), Some(T), T), (Some(T - 9_000), Some(T - 3_000), T - 9_000), (None, Some(T - 3_000), T)] {
            assert_eq!(since(queued, started), Some(from), "{queued:?} {started:?}");
        }
        assert_eq!(waits_since(&json!({ "queued_ms": T })), None);
        // In a run's row: the last job's wait, without the hour that GitHub held it.
        let held = json!({ "job_id": 1, "run_id": 1, "repo": "acme/app", "name": "deploy", "state": "done", "conclusion": "success", "at_ms": T, "queued_ms": T + 3_600_000, "started_ms": T + 3_620_000, "ended_ms": T + 3_700_000, "cloud": "aws" });
        assert_eq!(runs(&[held], T + 9_000_000)[0]["last"]["waited_ms"], 20_000);
    }

    #[test]
    fn each_state_is_said_in_a_lists_words() {
        for (state, conclusion, said) in [("done", Some("success"), "passed"), ("done", Some("failure"), "failed"), ("done", Some("timed_out"), "failed"), ("done", Some("startup_failure"), "failed"),
            ("done", Some("cancelled"), "cancelled"), ("done", Some("skipped"), "skipped"), ("done", Some("neutral"), "skipped"), ("done", None, "done"), ("done", Some("stale"), "done"),
            ("failed", None, "failed"), ("swept", None, "failed"), ("cancelled", None, "cancelled"), ("orphan", None, "cancelled"), ("running", None, "running"), ("waiting", None, "waiting"),
            // Its own machine never had it, and it ended all the same: as GitHub says.
            ("swept", Some("success"), "passed"), ("orphan", Some("success"), "passed"), ("cancelled", Some("success"), "passed"), ("cancelled", Some("failure"), "failed"), ("cancelled", Some("cancelled"), "cancelled"),
            ("launching", None, "starting"), ("", None, "starting")] {
            assert_eq!(job_status(&job(1, 1, state, conclusion)), said, "{state} {conclusion:?}");
            assert!(JOB_STATUS.contains(&said));
        }
    }

    /// A job's queue, as lists give it and a filter takes it; none for a job from before queues.
    #[test]
    fn a_job_says_its_queue_and_a_filter_holds_it_to_one() {
        let mut j = job(7, 70, "done", Some("success"));
        let before = super::job(&j, T);
        j["queue"] = "release".into();
        let row = super::job(&j, T);
        assert_eq!((row["queue"].as_str(), before["queue"].is_null()), (Some("release"), true));
        let holds = |q: &str, r: &Value| crate::filter::parse(q, JOB_FIELDS, T).unwrap().matches(r);
        assert!(holds("queue:release", &row) && !holds("queue:standard", &row) && holds("-queue:standard", &row) && !holds("queue:release", &before) && holds("-queue:release", &before));
    }

    #[test]
    fn a_job_record_says_what_is_kept_and_nothing_for_what_is_not() {
        let mut j = job(7, 70, "done", Some("success"));
        j["machine_id"] = "i-0abc".into();
        j["machine_type"] = "c8a.xlarge".into();
        j["cpu"] = 4.into();
        j["region"] = "us-east-1".into();
        j["started_ms"] = (T + 1_000).into();
        j["ended_ms"] = (T + 61_000).into();
        j["usd_per_hour"] = 0.36.into();
        let r = super::job(&j, T + 100_000);
        assert_eq!((r["id"].as_u64(), r["run"].as_u64(), r["code_host"].as_str(), r["status"].as_str(), r["spot"].as_bool(), r["duration_ms"].as_u64(), r["created_at"].as_str()),
            (Some(7), Some(70), Some("github"), Some("passed"), Some(true), Some(60_000), Some("2026-09-21T14:13:20Z")), "{r}");
        assert!(r["cost_usd"].as_f64().is_some_and(|c| (c - 0.006).abs() < 1e-9), "{r}");
        j["on_demand"] = true.into();
        assert_eq!(super::job(&j, T)["spot"], false);
        // Not AWS's machine, no run, no attempt, nothing ended: none said.
        let bare = super::job(&json!({ "job_id": 8, "run_id": 0, "attempt": 0, "state": "waiting", "provider": "gitlab", "machine_id": "sandbox-1", "repo": "", "installation_id": 0, "cloud": "", "seen_in_progress": false }), T);
        for k in ["run", "attempt", "repo", "spot", "duration_ms", "cost_usd", "runner", "created_at"] { assert!(bare[k].is_null(), "{k}: {bare}") }
        assert_eq!((bare["code_host"].as_str(), bare["status"].as_str()), (Some("gitlab"), Some("waiting")));
    }

    #[test]
    fn a_jobs_cost_from_before_prices_were_kept_is_the_price_then() {
        let old = |cloud: &str| json!({ "job_id": 1, "run_id": 1, "repo": "acme/app", "installation_id": 42, "seen_in_progress": true, "state": "done", "cloud": cloud, "machine_id": "m", "at_ms": T, "ended_ms": T + 3_600_000, "cpu": 2 });
        let (cf, modal) = (job_cost(&old("cloudflare"), T).unwrap(), job_cost(&old("modal"), T).unwrap());
        assert!(cf > 0.0 && modal > 0.0 && cf != modal, "{cf} {modal}");
        assert_eq!(job_cost(&old("aws"), T), None, "no price kept, none known");
        assert_eq!(job_cost(&json!({ "job_id": 1, "state": "waiting" }), T), None, "no machine");
        assert_eq!(job_cost(&json!({ "machine_id": "m", "at_ms": "soon" }), T), None, "no job");
    }

    /// A job that a route job sent to a runner service ran on no machine of SuperCI's: what it cost is counted all the
    /// same, so far or as it ended, on its own and in its run. Waiting there costs nothing.
    #[test]
    fn a_job_at_a_runner_service_costs_what_it_did_there() {
        let at = T + 3_660_000;
        let there = |id: u64, state: &str, more: Value| {
            let mut j = job(id, 1, state, None);
            for (k, v) in [("cloud", json!("blacksmith")), ("there", json!(true)), ("usd_per_hour", json!(0.48)), ("at_ms", json!(T))] { j[k] = v }
            for (k, v) in more.as_object().unwrap() { j[k] = v.clone() }
            j
        };
        let waiting = there(1, "launched", json!({}));
        let running = there(2, "running", json!({ "started_ms": T + 60_000 }));
        let covered = there(3, "done", json!({ "started_ms": T + 60_000, "ended_ms": T + 120_000, "cost_usd": 0.0 }));
        let past = there(4, "done", json!({ "started_ms": T + 60_000, "ended_ms": T + 150_000, "cost_usd": 0.004 }));
        assert_eq!([&waiting, &running, &covered, &past].map(|j| job_cost(j, at)), [None, Some(0.48), Some(0.0), Some(0.004)]);
        assert_eq!(runs(&[covered, past], at)[0]["cost_usd"], 0.004);
        // (One that ran on no machine known of, and that no route job sent there.)
        let mut other = running;
        other["there"] = false.into();
        assert_eq!(job_cost(&other, at), None);
    }

    #[test]
    fn runs_are_their_jobs_together_each_attempt_apart() {
        let mut jobs = vec![job(1, 10, "done", Some("success")), job(2, 10, "done", Some("skipped")), job(3, 20, "done", Some("success")), job(4, 20, "running", None),
            job(5, 30, "done", Some("failure")), job(6, 30, "done", Some("cancelled")), job(7, 40, "done", Some("cancelled")), job(8, 50, "done", None), job(9, 0, "done", None)];
        for (i, j) in jobs.iter_mut().enumerate() { j["started_ms"] = (T + 100 + i as u64).into(); j["ended_ms"] = (T + 60_000 + i as u64 * 1_000).into() }
        jobs[3].as_object_mut().unwrap().remove("ended_ms");
        // (Run 20's number at GitHub, on one of its jobs as the control plane gave it.)
        jobs[3]["run_number"] = 9162.into();
        // A second attempt of run 10, on GitLab-hosted acme's own instance; a first attempt of a run from a computer
        // whose machine was taken back, which SuperCI starts again.
        let mut again = job(11, 10, "done", Some("success"));
        again["attempt"] = 2.into();
        let mut gitlab = job(12, 60, "done", Some("success"));
        gitlab["provider"] = "gitlab".into();
        gitlab["gitlab_url"] = "https://gitlab.acme.test".into();
        let mut taken = job(13, 70, "failed", None);
        for (k, v) in [("provider", json!("local")), ("interrupted", json!(true))] { taken[k] = v }
        let mut taken_again = taken.clone();
        taken_again["job_id"] = 14.into();
        taken_again["state"] = "running".into();
        let mut no_spot = taken.clone();
        for (k, v) in [("job_id", json!(15)), ("run_id", json!(80)), ("no_spot", json!(true))] { no_spot[k] = v }
        jobs.extend([again, gitlab, taken, taken_again, no_spot]);
        let runs = runs(&jobs, T + 120_000);
        let of = |id: u64, attempt: Option<u64>| runs.iter().find(|r| r["id"] == id && r["attempt"].as_u64() == attempt).cloned().unwrap_or_else(|| panic!("{id}: {runs:?}"));
        assert!(of(20, None)["number"] == 9162 && of(10, None).get("number").is_none(), "a number where one is known, and no field where none is");
        assert_eq!(runs.len(), 9, "{runs:?}");
        let status = |id: u64| of(id, None)["status"].as_str().unwrap().to_string();
        assert_eq!([status(10), status(20), status(30), status(40), status(50), status(60), status(70), status(80)], ["passed", "running", "failed", "cancelled", "done", "passed", "running", "failed"]);
        assert_eq!(of(10, Some(2))["link"], "https://github.com/acme/app/actions/runs/10/attempts/2");
        assert_eq!((of(10, None)["link"].as_str(), of(60, None)["link"].as_str(), of(70, None)["link"].as_str()), (Some("https://github.com/acme/app/actions/runs/10"), Some("https://gitlab.acme.test/acme/app/-/pipelines/60"), Some("")));
        // How long: from its first job queued to its last over; one still going, until now.
        let ten = of(10, None);
        assert_eq!((ten["jobs"].as_u64(), ten["job_ids"].clone(), ten["duration_ms"].as_u64(), ten["last"]["id"].as_u64()), (Some(2), json!([1, 2]), Some(61_000 - 1), Some(2)), "{ten}");
        assert_eq!(of(20, None)["duration_ms"].as_u64(), Some(120_000 - 3));
        assert!(of(10, None)["cost_usd"].is_null() && of(10, None)["code_host"] == "github" && of(60, None)["code_host"] == "gitlab");
        // The newest first.
        assert!(runs.windows(2).all(|w| w[0]["created_at"].as_str() >= w[1]["created_at"].as_str()));
        // A run whose jobs never got a machine: over with no end of its own.
        assert!(super::runs(&[job(1, 5, "failed", None)], T)[0]["duration_ms"].is_null());
        // Its machine was taken back, and no attempt came after it (its run was cancelled): over once one would have.
        let mut alone = job(1, 7, "failed", None);
        for (k, v) in [("provider", json!("local")), ("interrupted", json!(true)), ("started_ms", T.into()), ("ended_ms", (T + 100).into())] { alone[k] = v }
        let stands = |after: u64| super::runs(&[alone.clone()], T + 100 + after)[0]["status"].clone();
        assert_eq!((stands(AGAIN_MS - 1), stands(AGAIN_MS)), (json!("running"), json!("failed")));
        // One that failed of itself is over at once.
        let mut failed = alone.clone();
        failed["interrupted"] = json!(null);
        assert_eq!(super::runs(&[failed], T + 101)[0]["status"], "failed");
        // The job over last is one that ran: one that ended without a machine starting is passed over.
        let (mut ran, mut never) = (job(1, 6, "done", Some("success")), job(2, 6, "failed", None));
        (ran["started_ms"], ran["ended_ms"], never["ended_ms"]) = ((T + 100).into(), (T + 200).into(), (T + 900).into());
        assert_eq!(super::runs(&[ran, never], T)[0]["last"]["id"], 1);
    }

    #[test]
    fn a_containers_wait_is_priced_as_kept_else_as_its_memory_and_disk() {
        // An hour waiting for its runner, an hour running, at $1 an hour.
        let priced = |cloud: &str, waiting: Option<f64>| {
            let mut j = job(1, 1, "done", Some("success"));
            (j["cloud"], j["machine_id"], j["usd_per_hour"], j["launched_ms"], j["started_ms"], j["ended_ms"]) = (cloud.into(), "c-1".into(), 1.0.into(), T.into(), (T + 3_600_000).into(), (T + 7_200_000).into());
            if let Some(w) = waiting { j["waiting_usd_per_hour"] = w.into() }
            (job_cost(&j, T).unwrap() * 1e6).round() / 1e6
        };
        // Kept: as kept. Not kept, a container's: its memory and disk alone (four CPUs' price taken off). Another
        // cloud's machine: the whole price while it waits.
        assert_eq!((priced("cloudflare", Some(0.25)), priced("cloudflare", None), priced("aws", None)), (1.25, 1.712, 2.0));
    }
}
