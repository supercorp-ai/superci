//! The last release's control plane and this one, run side by side through the same jobs on every row, with the same
//! clouds answering (stand-ins that record what each is asked). Each scenario is a CI: its order (AWS spot and
//! on-demand, Cloudflare, Modal sandboxes and Functions, a runner service passed over, several rows, none set), own
//! computers joining and asking for work, route jobs placing a run's jobs at runner services, settings written a change
//! at a time. Compared, step by step:
//! - what each sends out: AWS's launch (its fields, and the script a machine boots with), the Cloudflare and Modal
//!   launchers' bodies, the work a computer is given, what a route job tells GitHub, every other call;
//! - what each answers: webhooks, settings written, computers' asks, then `/health`, `/status`, `/jobs`, `/runs`,
//!   `/hosts` and each job's page;
//! - what each keeps: its store after the jobs;
//! - what each reads of what the other kept: this one on the last release's store (an update), the last release on
//!   this one's (a rollback, or a newer CLI beside a control plane not yet updated);
//! - what Modal is asked to make for each job by both versions' Modal programs (Python, run against a stand-in for
//!   Modal), each on what its own control plane sends and on what the other's sends (one updated before the other);
//! - what jobs start in: Cloudflare's container start and its Docker; programs between SuperCI and the clouds changed
//!   since the last release's tag.
//!
//! In what is sent out, a value added, gone or changed differs (what it goes to may be older); in an answer or a record,
//! one gone or changed (what reads it reads what it knows). A difference fails unless `intended.json` lists it (`was`,
//! `now`, `why`, and `users`: how an existing user is moved, see tests/intended.rs), by its key or a pattern of keys
//! (`*`). A value long enough to be a script is listed by its fingerprint (`sha256:` and twelve hex digits), and the
//! failure shows the lines that differ. Values made at random (ids, codes, keys, tokens) and each version's number are
//! the same in both; prices and estimates are not compared (they may be fixed freely).

use serde_json::{json, Value};
use std::collections::BTreeMap;

const PLANE_ID: &str = "abc123def456";
const PLANE_URL: &str = "https://plane.acme.workers.dev";
const KEY: &str = "dashboard-session-key-1";
/// The token a move is made with (the dashboard's, given to both control planes).
const MOVE_TOKEN: &str = "move-token-0123456789abcdef";
/// The moment both are asked at (fixed: some answers follow the date).
const NOW_MS: u64 = 1_797_638_400_000; // 2026-12-19

/// A request as both make it (`Request` is each version's own type).
#[derive(Clone, Debug)]
struct Asked { method: &'static str, path: String, headers: Vec<(String, String)>, body: String }

/// One CI's setup: what its settings say, and the jobs sent to it, each queued, taken by its runner, and ended (or,
/// where `custom` says, what happens instead: time passing, machines saying how they started, AWS taking one back, a
/// job's events late, twice or in another order). `faults`: the clouds that fail (see `answer`); `gitlab`: its jobs
/// come from GitLab.
#[derive(Default)]
struct Scenario { name: &'static str, settings: Value, labels: Vec<&'static str>, computers: bool, writes: Vec<Value>, faults: Vec<&'static str>, custom: Option<Vec<Asked>>, gitlab: bool }

/// The rows and the labels each is tried with: every kind of machine a job may be given.
fn scenarios() -> Vec<Scenario> {
    let launchers = json!([{ "cloud": "cloudflare", "url": "https://runners.acme.workers.dev" }, { "cloud": "modal", "url": "https://acme--superci-runners.modal.run" }]);
    let order = |rows: &[&str]| json!({ "version": 1, "routing": { "order": rows.iter().map(|r| json!({ "cloud": r })).collect::<Vec<_>>() }, "launchers": launchers });
    let sizes = vec!["superci", "superci/cpu=2", "superci/cpu=4", "superci/cpu=8/ram=32", "superci/cpu=16", "superci/cpu=1/ram=8", "superci/arch=arm64", "superci/arch=arm64/cpu=8",
        "superci/disk=100", "superci/spot=false", "superci/image=ubuntu24", "superci/nested-virt=true", "superci/scratch=ramdisk", "superci/gpu=t4", "superci/family=m7g/cpu=4"];
    let mut out = vec![
        Scenario { name: "aws", settings: order(&["aws"]), labels: sizes.clone(), computers: false, writes: vec![], ..Default::default() },
        Scenario { name: "aws-on-demand", settings: order(&["aws-on-demand"]), labels: sizes.clone(), computers: false, writes: vec![], ..Default::default() },
        Scenario { name: "cloudflare", settings: order(&["cloudflare"]), labels: sizes.clone(), computers: false, writes: vec![], ..Default::default() },
        Scenario { name: "modal", settings: order(&["modal"]), labels: sizes.clone(), computers: false, writes: vec![], ..Default::default() },
        Scenario { name: "modal-functions", settings: order(&["modal-functions"]), labels: sizes.clone(), computers: false, writes: vec![], ..Default::default() },
        // (A runner service in the order, for jobs not routed: passed over, said why.)
        Scenario { name: "github passed over", settings: { let mut o = order(&["github"]); o["routing"]["public_repos"] = json!(["acme/app"]); o }, labels: sizes.clone(), computers: false, writes: vec![], ..Default::default() },
        Scenario { name: "order", settings: order(&["cloudflare", "modal", "aws"]), labels: sizes.clone(), computers: false, writes: vec![], ..Default::default() },
        // (Route jobs, `uses: …/route.yml`: each job they list placed by the order, runner services first; for a
        // private repository and a public one, which GitHub's own runners take free.)
        Scenario { name: "route", settings: order(&["blacksmith", "github", "cloudflare", "aws"]), labels: vec!["superci/route"], computers: false, writes: vec![], ..Default::default() },
        Scenario { name: "route public", settings: { let mut o = order(&["github", "blacksmith", "cloudflare", "aws"]); o["routing"]["public_repos"] = json!(["acme/app"]); o }, labels: vec!["superci/route"], computers: false, writes: vec![], ..Default::default() },
        // (Settings written as the dashboard and the CLI write them, a change at a time, then jobs under them.)
        Scenario { name: "settings written", settings: Value::Null, labels: vec!["superci", "superci/cpu=4", "superci/queue=release", "superci/cpu=8/queue=release", "superci/gpu=t4"], computers: false, writes: vec![
            json!([{ "op": "set", "path": ["launchers"], "value": launchers }]),
            json!([{ "op": "set", "path": ["routing", "order"], "value": [{ "cloud": "cloudflare" }, { "cloud": "modal" }, { "cloud": "aws" }, { "cloud": "aws-on-demand" }] }]),
            json!([{ "op": "set", "path": ["routing", "order", "aws", "max_jobs"], "value": 4 }, { "op": "set", "path": ["routing", "order", "cloudflare", "monthly_usd"], "value": 50 }]),
            json!([{ "op": "set", "path": ["routing", "order", "modal", "off"], "value": true, "from": null }]),
            json!([{ "op": "arrange", "path": ["routing", "order"], "keys": ["aws", "cloudflare", "modal", "aws-on-demand"] }]),
            json!([{ "op": "add", "path": ["routing", "public_repos"], "value": "acme/site" }]),
            json!([{ "op": "set", "path": ["queues"], "value": [{ "name": "standard", "order": ["aws", "cloudflare"] }, { "name": "release", "order": ["aws-on-demand"], "max_minutes": 60 }] }]),
            json!([{ "op": "set", "path": ["accounts"], "value": [{ "name": "computers", "provider": "machine" }] }, { "op": "set", "path": ["runners"], "value": [{ "name": "linux", "account": "computers" }] }]),
            // (Refused, as each says why: a change over one made meanwhile, and settings SuperCI does not take.)
            json!([{ "op": "set", "path": ["routing", "order", "aws", "max_jobs"], "value": 9, "from": 3 }]),
            json!([{ "op": "set", "path": ["routing", "order"], "value": "not a list" }]),
        ], ..Default::default() },
        // (Its other settings, as the dashboard names them: more labels, a name, a default machine, AWS's regions,
    // Cloudflare's location.)
    Scenario { name: "named settings", settings: { let mut o = order(&["cloudflare", "modal", "aws"]); o["named"] = json!({ "LABELS": "[\"superci\",\"acmeci\"]", "NAME": "AcmeCI", "MACHINE": "{\"cpu\":4,\"ram\":16}", "AWS_REGIONS": "[\"us-east-1\",\"us-west-2\"]", "CF_LOCATION": "weur" }); o },
        labels: vec!["superci", "acmeci", "acmeci/cpu=8", "superci/cpu=2", "acmeci/arch=arm64", "acmeci/gpu=t4"], ..Default::default() },
    // (An order saved short of what was connected, as an older dashboard saved it: shown with the rest after it, and
    // the jobs only those can run go there, as before; this one saves the order so.)
    Scenario { name: "saved short", settings: order(&["cloudflare"]), labels: vec!["superci", "superci/arch=arm64", "superci/gpu=t4", "superci/cpu=8"], writes: vec![
        json!([{ "op": "set", "path": ["routing", "max_minutes"], "value": 120 }]),
    ], ..Default::default() },
    // (A place taken out of the order, with AWS connected: a job only AWS can run then goes nowhere, where the last
    // release put it on AWS all the same, its order shown with AWS in it.)
    Scenario { name: "taken out", settings: order(&["cloudflare", "aws", "modal"]), labels: vec!["superci", "superci/arch=arm64", "superci/gpu=t4"], writes: vec![
        json!([{ "op": "set", "path": ["routing", "order"], "value": [{ "cloud": "cloudflare" }, { "cloud": "modal" }] }]),
    ], ..Default::default() },
    // (A CI that never set its order: what it was given at first.)
        Scenario { name: "no settings", settings: Value::Null, labels: vec!["superci", "superci/cpu=4"], computers: false, writes: vec![], ..Default::default() },
        // (Own computers, each runner's: a Linux one and a Mac that takes macOS and x64 jobs, joined, asking for work.)
        Scenario { name: "computers", settings: json!({ "version": 1, "routing": { "order": [{ "cloud": "linux" }, { "cloud": "mac" }, { "cloud": "cloudflare", "off": true }] }, "launchers": launchers,
            "records": { "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "linux", "account": "computers" }, { "name": "mac", "account": "computers" }] } }),
            labels: [sizes.clone(), vec!["superci/os=macos", "superci/os=macos/cpu=4", "superci/arch=x64", "superci/arch=arm64/nested-virt=true"]].concat(), computers: true, writes: vec![], ..Default::default() },
    ];
    // (A cloud that fails: the job goes on down the order, or waits and is tried again, as before.)
    let few = vec!["superci", "superci/cpu=4", "superci/arch=arm64", "superci/gpu=t4"];
    for (name, rows, faults) in [("spot short", vec!["aws", "aws-on-demand"], vec!["aws-spot"]), ("aws short", vec!["aws", "cloudflare"], vec!["aws"]), ("aws short only", vec!["aws"], vec!["aws"]),
        ("cloudflare down", vec!["cloudflare", "modal"], vec!["cloudflare"]), ("modal down", vec!["modal", "aws"], vec!["modal"]), ("modal down only", vec!["modal-functions"], vec!["modal"]),
        ("github refuses runners", vec!["aws", "cloudflare"], vec!["jit"]), ("github down", vec!["aws"], vec!["github"])] {
        let labels = few.clone();
        let mut steps = vec![];
        for (i, l) in labels.iter().enumerate() { steps.push(webhook("queued", 10 + i as u64, l, None, true)) }
        steps.extend([alarm(1), alarm(2), alarm(5)]);
        out.push(Scenario { name, settings: order(&rows), labels, faults, custom: Some(steps), ..Default::default() });
    }
    // (Time passing, each minute's alarm: a machine whose runner never comes, a job running past its bound, one whose
    // machine says how it started and is then taken back by AWS, one cancelled while it waited.)
    for row in ["aws", "aws-on-demand", "cloudflare", "modal", "modal-functions"] {
        out.push(Scenario { name: Box::leak(format!("time {row}").into_boxed_str()), settings: order(&[row]), labels: vec!["superci", "superci/cpu=4", "superci/cpu=2", "superci/arch=arm64"], custom: Some(time_steps()), ..Default::default() });
    }
    // (GitHub slow to hand jobs out: runners online and waiting, jobs still queued there.)
    out.push(Scenario { name: "time github slow", settings: order(&["aws"]), labels: vec!["superci", "superci/cpu=4", "superci/cpu=2", "superci/arch=arm64"], faults: vec!["slow handout"], custom: Some(time_steps()), ..Default::default() });
    out.push(Scenario { name: "time computers", settings: json!({ "version": 1, "routing": { "order": [{ "cloud": "linux" }] }, "launchers": launchers, "records": { "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "linux", "account": "computers" }] } }),
        labels: vec!["superci", "superci/cpu=4", "superci/cpu=2", "superci/arch=arm64"], computers: true, custom: Some(time_computers_steps()), ..Default::default() });
    // (A job's events as GitHub may send them: late, twice, crossed between runners, for labels not ours.)
    out.push(Scenario { name: "events", settings: order(&["aws"]), labels: vec!["superci", "superci/cpu=4", "superci/cpu=8", "superci/cpu=2", "superci/arch=arm64", "ubuntu-latest", "superci/cpu=16", "superci/disk=200"], custom: Some(event_steps()), ..Default::default() });
    // (GitLab's jobs, by its webhook: tagged for SuperCI, each given its own runner; never on Modal, which runs no Docker.)
    out.push(Scenario { name: "gitlab", settings: { let mut o = order(&["cloudflare", "aws"]); o["gitlab"] = json!(true); o }, labels: few.clone(), gitlab: true, ..Default::default() });
    out.push(Scenario { name: "gitlab running", settings: { let mut o = order(&["aws"]); o["gitlab"] = json!(true); o }, labels: few.clone(), gitlab: true, custom: Some((0..few.len() as u64).flat_map(|i| [gitlab_event("pending", 10 + i, None), gitlab_event("running", 10 + i, Some(500 + i))]).chain([alarm(1)]).collect()), ..Default::default() });
    out.push(Scenario { name: "gitlab passes over modal", settings: { let mut o = order(&["modal"]); o["gitlab"] = json!(true); o }, labels: few.clone(), gitlab: true, ..Default::default() });
    // (Every kind of label, sizes crossed with each other, and ones SuperCI refuses, on several rows.)
    out.push(Scenario { name: "every label", settings: order(&["cloudflare", "modal", "aws"]), labels: every_label(), ..Default::default() });
    out.push(Scenario { name: "every label aws", settings: order(&["aws"]), labels: every_label(), ..Default::default() });
    out
}

/// Labels crossed: CPUs, memory, architecture, disk, spot, an image, a GPU; a sample of every crossing (each seventh),
/// and labels SuperCI refuses or does not know.
fn every_label() -> Vec<&'static str> {
    let mut out = vec![];
    let mut n = 0;
    for cpu in ["", "cpu=1", "cpu=2", "cpu=4", "cpu=8", "cpu=16", "cpu=32", "cpu=64"] { for ram in ["", "ram=4", "ram=16", "ram=64", "ram=256"] { for arch in ["", "arch=arm64", "arch=x64"] { for more in ["", "disk=40", "disk=500", "spot=false", "image=ubuntu24", "gpu=t4", "gpu=a10g", "scratch=ramdisk", "nested-virt=true"] {
        n += 1;
        if n % 7 != 0 { continue }
        let parts: Vec<&str> = [cpu, ram, arch, more].into_iter().filter(|p| !p.is_empty()).collect();
        out.push(&*Box::leak(if parts.is_empty() { "superci".to_string() } else { format!("superci/{}", parts.join("/")) }.into_boxed_str()));
    } } } }
    out.extend(["superci/cpu=0", "superci/cpu=three", "superci/cpu=3", "superci/ram=0", "superci/what=1", "superci/gpu=h100", "superci/gpu=nope", "superci/os=windows", "superci/os=macos", "superci/disk=99999", "superci/cpu=4/cpu=8", "superci/", "superci//cpu=4", "SuperCI/CPU=4", "superci/family=c7i", "superci/family=nothing", "superci/queue=none", "superci/image=ubuntu22", "superci/image=docker.io/library/ubuntu:24.04"]);
    out
}

/// The plane's minute alarm, `minutes` after the step before.
fn alarm(minutes: u64) -> Asked { Asked { method: "ALARM", path: format!("+{minutes} min"), headers: vec![], body: minutes.to_string() } }

/// The runner's name for job `job`, as SuperCI names it.
fn runner_of(job: u64) -> String { format!("superci-{PLANE_ID}-{job}") }

/// A machine telling its job's control plane how its start went, or that AWS is taking it back (`what`: hello,
/// interrupted), with the job's link as kept.
fn machine_says(what: &str, job: u64, query: &str) -> Asked {
    let token = if what == "hello" { "hello" } else { "notice" };
    Asked { method: "POST", path: format!("/{what}?runner={}&t={{store:job:{job}.{token}}}{query}", runner_of(job)), headers: vec![], body: String::new() }
}

/// Time passing for jobs on a row: see the scenario.
fn time_steps() -> Vec<Asked> {
    let l = ["superci", "superci/cpu=4", "superci/cpu=2", "superci/arch=arm64"];
    let mut s = vec![];
    for (i, label) in l.iter().enumerate() { s.push(webhook("queued", 10 + i as u64, label, None, true)) }
    // (Job 11 runs on; 12's machine says how it started, runs, and AWS takes it back; 13 is cancelled while it waits.)
    s.push(machine_says("hello", 12, &format!("&script={}&boot=12.5&ready={}&listening={}&gh=3", NOW_MS + 20_000, NOW_MS + 30_000, NOW_MS + 31_000)));
    s.extend([webhook("in_progress", 11, l[1], Some(&runner_of(11)), true), webhook("in_progress", 12, l[2], Some(&runner_of(12)), true)]);
    s.push(alarm(1));
    s.push(webhook("completed", 13, l[3], None, true));
    s.extend([alarm(2), machine_says("interrupted", 12, ""), alarm(1), webhook("completed", 12, l[2], Some(&runner_of(12)), true)]);
    // (Ten minutes on, the machine whose runner never came; an hour; past the job bound; a day; two.)
    for m in [8, 3, 50, 120, 240, 60, 600, 1440, 1440] { s.push(alarm(m)) }
    s
}

/// Time passing for own computers: jobs given out, a computer silent, then back, a job never started.
fn time_computers_steps() -> Vec<Asked> {
    let l = ["superci", "superci/cpu=4", "superci/cpu=2", "superci/arch=arm64"];
    let mut s = join(1, "linux", "x64");
    s.push(hello(1, &[]));
    for (i, label) in l.iter().enumerate() { s.push(webhook("queued", 10 + i as u64, label, None, true)) }
    s.push(hello(1, &[]));
    s.push(webhook("in_progress", 10, l[0], Some(&runner_of(10)), true));
    s.extend([alarm(1), hello(1, &[]), alarm(3), alarm(10), hello(1, &[]), alarm(60), hello(1, &[]), webhook("completed", 10, l[0], Some(&runner_of(10)), true), alarm(400), hello(1, &[]), alarm(1440)]);
    s
}

/// A job's events as GitHub may send them.
fn event_steps() -> Vec<Asked> {
    let l = ["superci", "superci/cpu=4", "superci/cpu=8", "superci/cpu=2", "superci/arch=arm64", "ubuntu-latest", "superci/cpu=16", "superci/disk=200"];
    let mut s = vec![];
    // (10: cancelled before its queued event arrives.)
    s.extend([webhook("completed", 10, l[0], None, true), webhook("queued", 10, l[0], None, true)]);
    // (11: queued twice, redelivered.)
    s.extend([webhook("queued", 11, l[1], None, true), webhook("queued", 11, l[1], None, true)]);
    // (12 and 13: each taken by the other's runner.)
    s.extend([webhook("queued", 12, l[2], None, true), webhook("queued", 13, l[3], None, true), webhook("in_progress", 12, l[2], Some(&runner_of(13)), true), webhook("in_progress", 13, l[3], Some(&runner_of(12)), true)]);
    // (14: several labels, SuperCI's among them; 15: not SuperCI's; 16: taken by GitHub's own runner; 17: completed
    // before in progress.)
    s.push(webhook_labels("queued", 14, &["self-hosted", "linux", l[4]], None, true));
    s.push(webhook("queued", 15, l[5], None, true));
    s.extend([webhook("queued", 16, l[6], None, true), webhook("in_progress", 16, l[6], Some("GitHub Actions 1000000016"), true)]);
    s.extend([webhook("queued", 17, l[7], None, true), webhook("completed", 17, l[7], Some(&runner_of(17)), true), webhook("in_progress", 17, l[7], Some(&runner_of(17)), true)]);
    s.push(alarm(1));
    for (job, label) in [(11, l[1]), (12, l[2]), (13, l[3])] { s.push(webhook("in_progress", job, label, Some(&runner_of(job)), true)); s.push(webhook("completed", job, label, Some(&runner_of(job)), true)) }
    s.push(webhook_labels("completed", 14, &["self-hosted", "linux", l[4]], Some(&runner_of(14)), true));
    s.extend([webhook("completed", 16, l[6], Some("GitHub Actions 1000000016"), true), alarm(15)]);
    s
}

fn webhook(action: &str, job: u64, label: &str, runner: Option<&str>, private: bool) -> Asked { webhook_labels(action, job, &[label], runner, private) }

/// (A job's run is one of three by its id, 3 to 5: runs listed and paged as well as jobs. One over that no runner took
/// was cancelled while it waited: GitHub says no other end of it.)
fn webhook_labels(action: &str, job: u64, labels: &[&str], runner: Option<&str>, private: bool) -> Asked {
    let ended = match runner { _ if action != "completed" => Value::Null, Some(_) => json!("success"), None => json!("cancelled") };
    let body = json!({ "action": action, "workflow_job": { "id": job, "run_id": 3 + job % 3, "labels": labels, "runner_name": runner, "workflow_name": "CI", "name": "test", "conclusion": ended },
        "repository": { "full_name": "acme/app", "private": private }, "installation": { "id": 42 } }).to_string();
    let sig = format!("sha256={}", superci_core::crypto::hex(&superci_core::crypto::hmac_sha256(b"whsec", body.as_bytes())));
    Asked { method: "POST", path: "/webhook".into(), headers: vec![("x-github-event".into(), "workflow_job".into()), ("x-hub-signature-256".into(), sig)], body }
}

/// GitLab's job event (`pending`, `running`, `success`, …), as its project webhook sends it; a running job's runner is
/// the one made for it (GitLab's ids, 500 on, in the order they were made).
fn gitlab_event(status: &str, job: u64, runner: Option<u64>) -> Asked {
    let body = json!({ "object_kind": "build", "build_id": job, "build_status": status, "project_id": 7, "project": { "id": 7, "path_with_namespace": "acme/app", "default_branch": "main" },
        "pipeline_id": 5, "build_name": "test", "build_stage": "test", "ref": "main", "tag": false, "runner": runner.map(|r| json!({ "id": r })) }).to_string();
    Asked { method: "POST", path: "/gitlab/webhook".into(), headers: vec![("x-gitlab-token".into(), GITLAB_SECRET.into())], body }
}

const GITLAB: &str = "https://gitlab.acme.dev";
const GITLAB_SECRET: &str = "gitlab-hook-secret-0123456789";

fn post(path: &str, key: Option<&str>, body: Value) -> Asked {
    Asked { method: "POST", path: path.into(), headers: key.map(|k| vec![("authorization".into(), format!("Bearer {k}"))]).unwrap_or_default(), body: body.to_string() }
}

/// Computer `n` (of `os` and `arch`) joining the CI's runner of its own (`linux`, `mac`), as superci-host and a person
/// approving it do.
fn join(n: usize, os: &str, arch: &str) -> Vec<Asked> {
    vec![post("/hosts/join", None, json!({ "name": format!("box-{n}"), "os": os, "arch": arch, "cpus": 16, "memory_mb": 65536, "version": "0.25.3" })),
        post("/hosts/approve", Some(KEY), json!({ "code": "{code}", "runner": if os == "macos" { "mac" } else { "linux" } })),
        post("/hosts/join/poll", None, json!({ "code": "{code}", "device": "{device}" }))]
}

/// Computer `n` asking for work, as superci-host does: its room, and what it runs.
fn hello(n: usize, running: &[&str]) -> Asked {
    let room = if n == 1 { json!({ "jobs": 4, "cpus": 16, "memory_mb": 65536, "job_cpus": 8, "job_memory_mb": 32768, "job_disk_gb": 100, "nested_virt": true, "images": ["ubuntu26", "ubuntu24"], "free_disk_gb": 400 }) }
        else { json!({ "jobs": 4, "cpus": 16, "memory_mb": 65536, "job_cpus": 8, "job_memory_mb": 32768, "job_disk_gb": 100, "macos_jobs": 2, "x64": true, "grows": true, "images": ["ubuntu26"] }) };
    post("/hosts/hello", Some(&format!("{{key{n}}}")), json!({ "version": "0.25.3", "room": room, "running": running, "stored": {}, "making": {}, "peaks": {} }))
}

fn get(path: &str) -> Asked { Asked { method: "GET", path: path.into(), headers: vec![("authorization".into(), format!("Bearer {KEY}"))], body: String::new() } }

/// What the clouds answer, the same for both: GitHub, AWS, the launchers. Anything else: 404, recorded all the same.
fn answer(method: &str, url: &str, body: &str, launches: usize) -> (u16, &'static str, String) {
    let j = |v: Value| (201, "application/json", v.to_string());
    let x = |s: &str| (200, "text/xml", s.to_string());
    // (The clouds a scenario has fail, each as it does: AWS has no machine, a launcher is down, GitHub refuses.)
    let fails = |f: &str| SCENE.with(|s| s.borrow().0.contains(&f.to_string()));
    let aws_short = (500, "text/xml", "<Response><Errors><Error><Code>InsufficientInstanceCapacity</Code><Message>We currently do not have sufficient capacity in the Availability Zone you requested.</Message></Error></Errors></Response>".to_string());
    if body.contains("Action=RunInstances") && (fails("aws") || fails("aws-spot") && body.contains("MarketType=spot")) { return aws_short }
    if body.contains("Action=CreateFleet") && (fails("aws") || fails("aws-spot")) { return aws_short }
    if url.ends_with("/launch") && url.contains("workers.dev") && fails("cloudflare") { return (503, "text/plain", "Service Unavailable".into()) }
    if url.ends_with("/launch") && url.contains("modal.run") && fails("modal") { return (500, "text/plain", "Internal Server Error".into()) }
    if url.ends_with("/generate-jitconfig") && fails("jit") { return (422, "application/json", json!({ "message": "Validation Failed" }).to_string()) }
    if url.starts_with("https://api.github.com/") && fails("github") { return (503, "application/json", json!({ "message": "Service Unavailable" }).to_string()) }
    // (GitLab: its job as tagged, a runner made for it, the rest as GitLab answers.)
    if let Some(p) = url.strip_prefix(GITLAB).and_then(|p| p.strip_prefix("/api/v4")) {
        let p = p.split('?').next().unwrap_or(p);
        if let Some(job) = p.strip_prefix("/projects/7/jobs/").and_then(|j| j.parse::<usize>().ok()) {
            let tags = SCENE.with(|s| s.borrow().1.get(job.wrapping_sub(10)).cloned().map(|l| vec![l]).unwrap_or_default());
            return (200, "application/json", json!({ "id": job, "status": "pending", "tag_list": tags, "ref": "main", "tag": false, "pipeline": { "id": 5, "source": "push", "sha": "abc123" }, "name": "test", "stage": "test" }).to_string())
        }
        if p == "/user/runners" { return j(json!({ "id": 500 + SCENE.with(|s| s.borrow().2), "token": "glrt-runnertoken0123456789" })) }
        if p.starts_with("/runners/") && method == "DELETE" { return (204, "application/json", String::new()) }
        if p.starts_with("/runners/") && p.ends_with("/jobs") { return (200, "application/json", "[]".into()) }
        if p.starts_with("/runners/") { return (200, "application/json", "{}".into()) }
        if p == "/projects/7/jobs" { return (200, "application/json", "[]".into()) }
        if p == "/personal_access_tokens/self" { return (200, "application/json", json!({ "active": true, "scopes": ["api"], "expires_at": "2027-06-01" }).to_string()) }
        if p.ends_with("/cancel") || p.ends_with("/retry") { return j(json!({})) }
    }
    // (A route job's runner, as GitHub has one: its registration, the latest runner, the job handed over, then the
    // rest of its exchange as Test's route had it.)
    let path = url.split('?').next().unwrap_or(url);
    if path.ends_with("/generate-jitconfig") && body.contains("/route") { return j(json!({ "encoded_jit_config": route_jit(), "runner": { "id": 77 } })) }
    if path == "https://api.github.com/repos/actions/runner/releases/latest" { return (200, "application/json", json!({ "tag_name": "v2.339.0" }).to_string()) }
    if path.ends_with("/acquirejob") {
        // (The job handed over with nothing of its run: the route goes by GitHub's event.)
        let mut m: Value = route_recorded("POST", "https://run-actions-3-azure-eastus.actions.githubusercontent.com/156/acquirejob").map(|r| serde_json::from_str(&r.2).unwrap()).unwrap_or_default();
        m["contextData"] = json!({ "inputs": route_inputs() });
        return (200, "application/json", m.to_string())
    }
    if let Some(r) = route_recorded(method, path) { return r }
    // (An organization on GitHub's Free plan, with Blacksmith's App, nothing billed this month.)
    if path == "https://api.github.com/orgs/acme" { return (200, "application/json", json!({ "login": "acme", "plan": { "name": "free" } }).to_string()) }
    if path == "https://api.github.com/orgs/acme/installations" { return (200, "application/json", json!({ "total_count": 1, "installations": [{ "id": 1, "app_slug": "blacksmith-sh" }] }).to_string()) }
    if path.contains("/settings/billing/usage") { return (200, "application/json", json!({ "usageItems": [] }).to_string()) }
    if path == "https://api.github.com/orgs/acme/repos" { return (200, "application/json", "[]".into()) }
    // (The runner groups its repositories may use: the default one, which takes every repository.)
    if path == "https://api.github.com/orgs/acme/actions/runner-groups" { return (200, "application/json", json!({ "total_count": 1, "runner_groups": [{ "id": 1, "name": "Default", "visibility": "all", "default": true, "allows_public_repositories": false }] }).to_string()) }
    if method == "DELETE" && path.contains("/actions/runners/") { return (204, "application/json", String::new()) }
    // (A runner's state: gone, unless GitHub is slow to hand jobs out, when it is online and waits for its job.)
    if method == "GET" && path.starts_with("https://api.github.com/orgs/acme/actions/runners/") {
        return if fails("slow handout") { (200, "application/json", json!({ "status": "online", "busy": false }).to_string()) } else { (404, "application/json", json!({ "message": "Not Found" }).to_string()) }
    }
    if url.ends_with("/app/installations") { return (200, "application/json", json!([{ "id": 42, "account": { "login": "acme" }, "repository_selection": "all" }]).to_string()) }
    if url.ends_with("/app/installations/42/access_tokens") { return j(json!({ "token": "ghs_test" })) }
    if url.ends_with("/actions/runners/generate-jitconfig") { return j(json!({ "encoded_jit_config": "JITCONFIG", "runner": { "id": 100 + launches } })) }
    if ["/actions/runs/3", "/actions/runs/4", "/actions/runs/5"].iter().any(|r| url.contains(r)) && method == "GET" { return (200, "application/json", json!({ "event": "push", "repository": { "id": 1 }, "head_repository": { "id": 1 }, "status": "queued" }).to_string()) }
    if url.contains("/actions/jobs/") && method == "GET" { return (200, "application/json", json!({ "status": "queued", "labels": ["superci"] }).to_string()) }
    if url.ends_with("/launch") {
        let function = serde_json::from_str::<Value>(body).ok().is_some_and(|b| b["function"] == true);
        return j(if url.contains("modal") { json!({ "id": if function { "fc-1" } else { "sb-1" }, "kind": if function { "function" } else { "sandbox" } }) } else { json!({ "id": "container-1", "kind": "standard-2" }) })
    }
    if url.ends_with("/stop") { return j(json!({ "stopped": true })) }
    if url.starts_with("https://api.pricing.") { return (400, "application/x-amz-json-1.1", json!({ "__type": "AccessDeniedException", "message": "not authorized" }).to_string()) }
    if url.starts_with("https://ec2.") {
        if body.contains("Action=DescribeImages") { return x("<imagesSet><item><imageId>ami-new</imageId><creationDate>2026-12-01T00:00:00.000Z</creationDate></item></imagesSet>") }
        if body.contains("Action=RunInstances") { return x("<RunInstancesResponse><instancesSet><item><instanceId>i-0abc</instanceId><placement><availabilityZone>us-east-1b</availabilityZone></placement></item></instancesSet></RunInstancesResponse>") }
        if body.contains("Action=TerminateInstances") { return x("<TerminateInstancesResponse/>") }
        if body.contains("Action=DescribeSpotPriceHistory") { return x("<spotPriceHistorySet><item><spotPrice>0.0650</spotPrice><timestamp>2026-12-01T00:00:00.000Z</timestamp></item></spotPriceHistorySet>") }
        if body.contains("Action=DescribeVpcs") { return x("<DescribeVpcsResponse><vpcSet/></DescribeVpcsResponse>") }
    }
    (404, "text/plain", format!("unexpected {method} {url}"))
}

thread_local! {
    /// The scenario being run, for the clouds' answers: what fails, its labels (GitLab tags a job by them), and how
    /// many runners GitLab has made.
    static SCENE: std::cell::RefCell<(Vec<String>, Vec<String>, usize)> = const { std::cell::RefCell::new((Vec::new(), Vec::new(), 0)) };
}

fn scene(s: &Scenario) { SCENE.with(|c| *c.borrow_mut() = (s.faults.iter().map(|f| f.to_string()).collect(), s.labels.iter().map(|l| l.to_string()).collect(), 0)) }

/// The jobs a route job lists (its `jobs` input): one for each label it routes.
const ROUTED: &[&str] = &["superci", "superci/cpu=2", "superci/cpu=4", "superci/cpu=8", "superci/cpu=16", "superci/arch=arm64", "superci/cpu=4/arch=arm64", "superci/os=windows",
    "superci/os=macos", "superci/gpu=t4", "superci/disk=100", "superci/spot=false", "superci/nested-virt=true", "superci/cpu=6"];

/// The route's inputs as GitHub hands them over: its `jobs` list, and its `label` (as defaulted).
fn route_inputs() -> Value {
    let jobs: Vec<String> = ROUTED.iter().enumerate().map(|(i, l)| format!("job{i}: {l}")).collect();
    json!({ "t": 2, "d": [{ "k": "jobs", "v": jobs.join("\n") }, { "k": "label", "v": "superci" }] })
}

/// A route's exchange with GitHub as Test's route had it (2026-12-13), as the core's own tests replay it.
const ROUTE_RECORDED: &str = include_str!("../../core/tests/fixtures/runner/route.json");

fn route_recorded(method: &str, url: &str) -> Option<(u16, &'static str, String)> {
    let all: Value = serde_json::from_str(ROUTE_RECORDED).unwrap();
    let x = all.as_array().unwrap().iter().find(|x| x["method"] == method && x["url"] == url)?;
    Some((x["status"].as_u64().unwrap() as u16, "application/json", match &x["answer"] { Value::String(t) if t.is_empty() => String::new(), v => v.to_string() }))
}

/// A route's runner configuration as GitHub gives one: the runner service's, with GitHub's broker and token address.
fn route_jit() -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let jit = superci_core::runner_service::jit_config("https://pipelinesghubeus25.actions.githubusercontent.com/abc", "route");
    let part = |v: &Value| -> Value { serde_json::from_slice(&STANDARD.decode(v.as_str().unwrap()).unwrap()).unwrap() };
    let mut all = part(&json!(jit));
    let (mut runner, mut creds) = (part(&all[".runner"]), part(&all[".credentials"]));
    runner["ServerUrlV2"] = json!("https://broker.actions.githubusercontent.com/");
    creds["Data"]["AuthorizationUrl"] = json!("https://pipelinesghubeus25.actions.githubusercontent.com/abc/_apis/oauth2/token");
    (all[".runner"], all[".credentials"]) = (json!(STANDARD.encode(runner.to_string())), json!(STANDARD.encode(creds.to_string())));
    STANDARD.encode(all.to_string())
}

/// One RSA key for both (making one is slow).
fn pem() -> String {
    use rsa::pkcs1::EncodeRsaPrivateKey;
    static PEM: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PEM.get_or_init(|| rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 1024).unwrap().to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).unwrap().to_string()).clone()
}

/// What one version did in one scenario: its calls out, its answers, what it kept.
#[derive(Default, Debug)]
struct Seen { calls: Vec<Value>, answers: Vec<(String, Value)>, store: BTreeMap<String, String>, at: u64 }

/// `t` with each `{store:KEY.FIELD}` said as that record's field (a machine's link to its job, as it was given it).
fn from_store(t: &str, store: &BTreeMap<String, String>) -> String {
    let mut out = t.to_string();
    while let Some(a) = out.find("{store:") {
        let Some(b) = out[a..].find('}') else { break };
        let (key, field) = out[a + 7..a + b].rsplit_once('.').unwrap();
        let v = store.get(key).and_then(|v| serde_json::from_str::<Value>(v).ok()).and_then(|v| v[field].as_str().map(str::to_string)).unwrap_or_default();
        out.replace_range(a..a + b + 1, &v);
    }
    out
}

/// The fakes and a scenario's run, for one version's core (`$core`), in a module of their own (`$m`).
macro_rules! world {
    ($m:ident, $core:ident) => {
        mod $m {
            use super::*;
            use std::cell::RefCell;
            use $core::io::{self, Clock, Http, Request, Response, Store, Timer};
            use $core::plane::{Cache, Config, ControlPlane};

            #[derive(Default)]
            pub struct Mem(pub RefCell<BTreeMap<String, String>>);
            #[async_trait::async_trait(?Send)]
            impl Store for Mem {
                async fn get(&self, k: &str) -> io::Result<Option<String>> { Ok(self.0.borrow().get(k).cloned()) }
                async fn put(&self, k: &str, v: String) -> io::Result<()> { self.0.borrow_mut().insert(k.into(), v); Ok(()) }
                async fn put_if_absent(&self, k: &str, v: String) -> io::Result<bool> { let mut m = self.0.borrow_mut(); if m.contains_key(k) { return Ok(false) } m.insert(k.into(), v); Ok(true) }
                async fn delete(&self, k: &str) -> io::Result<()> { self.0.borrow_mut().remove(k); Ok(()) }
                async fn list(&self, p: &str) -> io::Result<Vec<(String, String)>> { Ok(self.0.borrow().range(p.to_string()..).take_while(|(k, _)| k.starts_with(p)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
            }

            #[derive(Default)]
            pub struct Clouds(pub RefCell<Vec<(String, String, String)>>);
            #[async_trait::async_trait(?Send)]
            impl Http for Clouds {
                async fn send(&self, r: Request) -> io::Result<Response> {
                    let body = String::from_utf8_lossy(&r.body).to_string();
                    let launches = self.0.borrow().iter().filter(|c| c.1.ends_with("generate-jitconfig")).count();
                    SCENE.with(|s| s.borrow_mut().2 = self.0.borrow().iter().filter(|c| c.1.ends_with("/user/runners")).count());
                    self.0.borrow_mut().push((r.method.clone(), r.url.clone(), body.clone()));
                    let (status, kind, said) = answer(&r.method, &r.url, &body, launches);
                    Ok(Response::new(status, kind, said))
                }
            }

            pub struct At(pub std::cell::Cell<u64>);
            impl Clock for At { fn now_ms(&self) -> u64 { self.0.get() } }
            pub struct Never;
            #[async_trait::async_trait(?Send)]
            impl Timer for Never { async fn wake_in(&self, _: u64) -> io::Result<()> { Ok(()) } async fn pause(&self, _: u64) {} }

            /// Its configuration as a control plane reads it: the settings the dashboard keeps in its cloud, by name
            /// (`named`), read by this version; the records as kept.
            fn config(settings: &Value) -> Config {
                let mut c = Config::new(PLANE_ID.into());
                let all: Vec<(String, String)> = super::named_settings(settings).into_iter().collect();
                c.read_settings(&all);
                if !settings["records"].is_null() { c.records = serde_json::from_value(settings["records"].clone()).expect("records") }
                // (Each named setting read: one this version cannot read is dropped by it, unsaid; here it fails.)
                assert!(c.app.is_some() && settings["routing"].is_null() == (c.routing == Default::default()) && c.launchers.len() == settings["launchers"].as_array().map_or(0, Vec::len) && c.gitlab.is_some() == (settings["gitlab"] == true),
                    "{}: the settings as kept are not all read", stringify!($core));
                c.aws_own = Some(("123456789012".into(), "us-east-1".into()));
                c.aws_own_creds = Some($core::aws::Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: Some("tok".into()), expires_at_ms: u64::MAX });
                c
            }

            /// What this version's settings types make of what a control plane exported (the dashboard reads them so,
            /// and writes them to the control plane it moves to): each read, and said again.
            pub fn reads_export(exported: &Value) -> Result<Value, String> {
                let routing: $core::plane::Routing = serde_json::from_value(exported["routing"].clone()).map_err(|e| format!("routing: {e}"))?;
                let machine: $core::spec::Spec = serde_json::from_value(exported["machine"].clone()).map_err(|e| format!("machine: {e}"))?;
                let app: Option<$core::github::App> = serde_json::from_value(exported["app"].clone()).map_err(|e| format!("app: {e}"))?;
                let gitlab: Option<$core::gitlab::GitLab> = serde_json::from_value(exported["gitlab"].clone()).map_err(|e| format!("gitlab: {e}"))?;
                Ok(json!({ "routing": routing, "machine": machine, "app": app, "gitlab": gitlab }))
            }

            /// `steps` sent to this version's plane over `store`, in order: what it did.
            pub fn run(settings: &Value, store: BTreeMap<String, String>, steps: &[Asked]) -> Seen { run_at(NOW_MS, settings, store, steps) }

            /// As `run`, from the moment `at`.
            pub fn run_at(at: u64, settings: &Value, store: BTreeMap<String, String>, steps: &[Asked]) -> Seen {
                let (store, clouds, cache, config, clock) = (Mem(RefCell::new(store)), Clouds::default(), Cache::default(), config(settings), At(std::cell::Cell::new(at)));
                let plane = ControlPlane { store: &store, http: &clouds, clock: &clock, timer: &Never, config: &config, cache: &cache, containers: None };
                let mut seen = Seen::default();
                // (What earlier answers said, for later steps: `{code}`, `{device}`, and each computer's `{key1}`, `{key2}`.)
                let mut vars: Vec<(String, String)> = vec![];
                for s in steps {
                    // (Time passing: the alarm each minute brings, as many minutes on.)
                    if s.method == "ALARM" {
                        let before = clouds.0.borrow().len();
                        clock.0.set(clock.0.get() + s.body.parse::<u64>().unwrap() * 60_000);
                        let done = futures::executor::block_on(plane.alarm());
                        seen.answers.push((format!("ALARM {}", s.path), json!({ "ok": done.is_ok(), "error": done.err().map(|e| e.to_string()) })));
                        for (method, url, body) in clouds.0.borrow()[before..].iter() { seen.calls.push(call(method, url, body)) }
                        continue
                    }
                    let fill = |t: &str| super::from_store(&vars.iter().fold(t.to_string(), |t, (k, v)| t.replace(&format!("{{{k}}}"), v)), &store.0.borrow());
                    let mut r = Request::new(s.method, &format!("{PLANE_URL}{}", fill(&s.path)));
                    for (k, v) in &s.headers { r = r.with_header(k, &fill(v)) }
                    let r = r.with_body(fill(&s.body));
                    let before = clouds.0.borrow().len();
                    let a = futures::executor::block_on(plane.handle(r));
                    let said = serde_json::from_slice::<Value>(&a.body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&a.body).into_owned()));
                    for k in ["code", "device"] { if let Some(v) = said[k].as_str() { vars.retain(|(n, _)| n != k); vars.push((k.into(), v.into())) } }
                    if let Some(v) = said["key"].as_str() { let n = vars.iter().filter(|(n, _)| n.starts_with("key")).count() + 1; vars.push((format!("key{n}"), v.into())) }
                    seen.answers.push((format!("{} {}", s.method, s.path), json!({ "status": a.status, "body": said })));
                    for (method, url, body) in clouds.0.borrow()[before..].iter() { seen.calls.push(call(method, url, body)) }
                }
                seen.store = store.0.into_inner();
                seen.at = clock.0.get();
                seen
            }

            /// This version's control plane over `store` at `at`, served over HTTP on this machine while `program` runs
            /// (given its address and a key that reads it, as a coding agent is): what the program printed, and its exit.
            pub fn serve(settings: &Value, store: BTreeMap<String, String>, at: u64, program: &str, args: &[&str]) -> (String, i32) {
                use std::io::{Read, Write};
                let (store, clouds, cache, config, clock) = (Mem(RefCell::new(store)), Clouds::default(), Cache::default(), config(settings), At(std::cell::Cell::new(at)));
                let plane = ControlPlane { store: &store, http: &clouds, clock: &clock, timer: &Never, config: &config, cache: &cache, containers: None };
                let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
                let address = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
                static HOMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
                let home = std::env::temp_dir().join(format!("superci-compat-home-{}-{}-{:?}-{}", std::process::id(), module_path!().rsplit("::").next().unwrap_or_default(), std::thread::current().id(), HOMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)).replace(['(', ')'], ""));
                let _ = std::fs::remove_dir_all(&home);
                std::fs::create_dir_all(&home).unwrap();
                let mut child = std::process::Command::new(program).current_dir(&home).args(args).env("SUPERCI_PLANE", &address).env("SUPERCI_KEY", KEY).env("SUPERCI_HOME", &home).env("HOME", &home).env("NO_COLOR", "1").env("TZ", "UTC")
                    .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn().unwrap();
                let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
                let (o, e) = (std::thread::spawn(move || { let mut s = String::new(); let _ = out.read_to_string(&mut s); s }), std::thread::spawn(move || { let mut s = String::new(); let _ = err.read_to_string(&mut s); s }));
                listener.set_nonblocking(true).unwrap();
                let started = std::time::Instant::now();
                let code = loop {
                    match listener.accept() {
                        Ok((mut conn, _)) => {
                            conn.set_nonblocking(false).unwrap();
                            conn.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
                            let mut raw = vec![];
                            let mut buf = [0u8; 8192];
                            let head_end = loop {
                                let n = conn.read(&mut buf).unwrap_or(0);
                                if n == 0 { break None }
                                raw.extend_from_slice(&buf[..n]);
                                if let Some(i) = raw.windows(4).position(|w| w == b"\r\n\r\n") { break Some(i + 4) }
                            };
                            let Some(head_end) = head_end else { continue };
                            let head = String::from_utf8_lossy(&raw[..head_end]).to_string();
                            let mut lines = head.split("\r\n");
                            let first: Vec<String> = lines.next().unwrap_or_default().split(' ').map(str::to_string).collect();
                            let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))).collect();
                            let length = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
                            let mut body = raw[head_end..].to_vec();
                            while body.len() < length { let n = conn.read(&mut buf).unwrap_or(0); if n == 0 { break } body.extend_from_slice(&buf[..n]) }
                            let method: &'static str = match first.first().map(String::as_str) { Some("POST") => "POST", Some("PUT") => "PUT", Some("DELETE") => "DELETE", _ => "GET" };
                            let mut r = Request::new(method, &format!("{PLANE_URL}{}", first.get(1).cloned().unwrap_or_default()));
                            for (k, v) in headers.iter().filter(|(k, _)| k != "host" && k != "content-length") { r = r.with_header(k, v) }
                            let a = futures::executor::block_on(plane.handle(r.with_body(body)));
                            let mut reply = format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n", a.status, a.body.len());
                            for (k, v) in &a.headers { reply.push_str(&format!("{k}: {v}\r\n")) }
                            reply.push_str("\r\n");
                            let _ = conn.write_all(reply.as_bytes());
                            let _ = conn.write_all(&a.body);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            if let Some(status) = child.try_wait().unwrap() { break status.code().unwrap_or(-1) }
                            if started.elapsed() > std::time::Duration::from_secs(60) { let _ = child.kill(); break -9 }
                            std::thread::sleep(std::time::Duration::from_millis(3));
                        }
                        Err(e) => panic!("{e}"),
                    }
                };
                let _ = std::fs::remove_dir_all(&home);
                (format!("{}{}", o.join().unwrap(), e.join().unwrap()).replace(&address, PLANE_URL), code)
            }
        }
    };
}

world!(was, released);
world!(now, superci_core);

/// The settings a dashboard keeps in a control plane's cloud, by name, as it writes them (a scenario's `routing`,
/// `launchers`, `gitlab`, and its `named` ones as they are): the GitHub App, a dashboard session's key, a move token.
fn named_settings(settings: &Value) -> BTreeMap<String, String> {
    let mut all = BTreeMap::new();
    all.insert("GITHUB_APP".into(), json!({ "id": 99, "slug": "superci-acme", "pem": pem(), "webhook_secret": "whsec", "owner": "acme", "owner_is_org": true }).to_string());
    all.insert("DEVICE_KEY_4102444800_a1b2c3".into(), KEY.into());
    all.insert("MOVE_TOKEN".into(), MOVE_TOKEN.into());
    if !settings["routing"].is_null() { all.insert("ROUTING".into(), settings["routing"].to_string()); }
    if !settings["launchers"].is_null() { all.insert("LAUNCHERS".into(), settings["launchers"].to_string()); }
    if settings["gitlab"] == true { all.insert("GITLAB".into(), json!({ "url": GITLAB, "token": "glpat-token0123456789", "hook_secret": GITLAB_SECRET }).to_string()); }
    for (k, v) in settings["named"].as_object().into_iter().flatten() { all.insert(k.clone(), v.as_str().map_or(v.to_string(), str::to_string)); }
    all
}

/// A call out, as comparable: a form's fields by name (AWS), its boot script decoded; a JSON body as JSON.
fn call(method: &str, url: &str, body: &str) -> Value {
    use base64::Engine;
    let url = url.split('?').next().unwrap_or(url);
    if body.contains("Action=") {
        let mut fields: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
        if let Some(d) = fields.get("UserData").and_then(|u| base64::engine::general_purpose::STANDARD.decode(u).ok()) { fields.insert("UserData".into(), String::from_utf8_lossy(&d).into_owned()); }
        return json!({ "to": format!("{method} {url}"), "aws": fields })
    }
    json!({ "to": format!("{method} {url}"), "body": serde_json::from_str::<Value>(body).unwrap_or(Value::String(body.into())) })
}

/// The steps of a scenario: each label's job queued, then taken by its runner and ended; then each page read.
fn steps(s: &Scenario) -> Vec<Asked> {
    if let Some(custom) = &s.custom { return [custom.clone(), read_steps(s)].concat() }
    if s.gitlab {
        let mut out = vec![];
        for i in 0..s.labels.len() as u64 { out.extend([gitlab_event("pending", 10 + i, None), gitlab_event("pending", 10 + i, None), gitlab_event("running", 10 + i, Some(500 + i)), gitlab_event("success", 10 + i, Some(500 + i))]) }
        out.extend([alarm(1), alarm(10)]);
        out.extend(reads(0));
        out.extend((0..s.labels.len()).map(|i| get(&format!("/job?id={}&gl=", 10 + i))));
        return out
    }
    let mut out: Vec<Asked> = s.writes.iter().map(|w| post("/settings", Some(KEY), json!({ "changes": w }))).collect();
    if s.computers {
        for (n, (os, arch)) in [("linux", "x64"), ("macos", "arm64")].iter().enumerate() { out.extend(join(n + 1, os, arch)) }
        // (Each says its room before the first job: a computer not heard from yet takes none.)
        out.extend([hello(1, &[]), hello(2, &[])]);
    }
    for (i, label) in s.labels.iter().enumerate() {
        let job = 10 + i as u64;
        // (Named by the CI's name, as its runners are.)
        let runner = format!("{}-{PLANE_ID}-{job}", if s.name == "named settings" { "acmeci" } else { "superci" });
        // (GitHub's own runners take a public repository's jobs: free.)
        let private = !matches!(s.name, "github passed over" | "route public");
        out.push(webhook("queued", job, label, None, private));
        if s.computers { out.extend([hello(1, &[]), hello(2, &[])]) }
        out.extend([webhook("in_progress", job, label, Some(&runner), private), webhook("completed", job, label, Some(&runner), private)]);
    }
    out.extend(reads(s.labels.len()));
    out
}

/// The rows a scenario's order names (each must take a job, or the scenario proves nothing of it).
fn rows_of(s: &Scenario) -> Vec<String> {
    s.settings["routing"]["order"].as_array().into_iter().flatten().filter(|p| p["off"] != true).filter_map(|p| p["cloud"].as_str().map(str::to_string)).collect()
}

/// Every page that reads what is kept.
fn reads(jobs: usize) -> Vec<Asked> {
    let mut r: Vec<Asked> = ["/health", "/status", "/jobs", "/runs", "/hosts", "/keys", "/secrets", "/caches"].iter().map(|p| get(p)).collect();
    r.extend((0..jobs).map(|i| get(&format!("/job?id={}", 10 + i))));
    r
}

fn first_store(_: &Scenario) -> BTreeMap<String, String> { BTreeMap::new() }

/// The pages read after a scenario's jobs (its GitLab jobs by their own ids).
fn read_steps(s: &Scenario) -> Vec<Asked> {
    if !s.gitlab { return reads(s.labels.len()) }
    let mut r = reads(0);
    r.extend((0..s.labels.len()).map(|i| get(&format!("/job?id={}&gl=", 10 + i))));
    r
}

/// Whether a scenario's faults keep `row` from taking any job (it is then not asked to).
fn faulted(s: &Scenario, row: &str) -> bool {
    s.faults.iter().any(|f| match *f { "slow handout" => false, "aws" => row.starts_with("aws"), "aws-spot" => row == "aws", "modal" => row.starts_with("modal"), "cloudflare" => row == "cloudflare", _ => true })
}

/// A value as `intended.json` lists it: whole, or a long text by its fingerprint.
fn listed(v: &Value) -> Value {
    let text = v.to_string();
    if text.len() <= 400 { return v.clone() }
    use sha2::Digest;
    Value::String(format!("sha256:{}", &superci_core::crypto::hex(&sha2::Sha256::digest(text.as_bytes()))[..12]))
}

/// The lines of two long values that differ (each value pretty, so a script's lines are its own).
fn lines_differing(w: &Value, n: &Value) -> String {
    let text = |v: &Value| match v { Value::String(s) => s.clone(), v => serde_json::to_string_pretty(v).unwrap() };
    let (w, n) = (text(w), text(n));
    let (wl, nl): (Vec<&str>, Vec<&str>) = (w.lines().collect(), n.lines().collect());
    let gone: Vec<String> = wl.iter().filter(|l| !nl.contains(l)).map(|l| format!("  - {l}")).collect();
    let came: Vec<String> = nl.iter().filter(|l| !wl.contains(l)).map(|l| format!("  + {l}")).collect();
    [gone, came].concat().into_iter().take(40).collect::<Vec<_>>().join("\n")
}

/// Values that differ only for being made anew each time (random tokens and ids): the same in both.
/// (Money is left out: prices and estimates may be fixed freely.)
fn steady(v: &Value) -> Value {
    let money = |k: &str| ["usd", "cost", "price", "estimate", "saved", "spent", "spend"].iter().any(|m| k.to_ascii_lowercase().contains(m));
    match v {
        Value::Object(m) => Value::Object(m.iter().filter(|(k, _)| !money(k)).map(|(k, v)| (k.clone(), steady(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(steady).collect()),
        Value::String(s) => Value::String(crate::steady_text(s)),
        v => v.clone(),
    }
}

/// A text with either version's own number said as `<version>` (each says its own), and its random runs (32 or more
/// letters and digits in a row that mix both) as `<random>`.
fn steady_text(s: &str) -> String {
    let s = &s.replace(released::plane::VERSION, "<version>").replace(superci_core::plane::VERSION, "<version>");
    let s = &RANDOM.with(|r| r.borrow().iter().fold(s.to_string(), |s, v| s.replace(v.as_str(), "<random>")));
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        // (Made at random: long, with digits among its letters, or both cases; or a hex id.)
        let (digits, lower, upper) = (run.chars().any(|c| c.is_ascii_digit()), run.chars().any(|c| c.is_ascii_lowercase()), run.chars().any(|c| c.is_ascii_uppercase()));
        let hex = run.len() >= 16 && digits && run.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
        // (A join's code, `BCDF-GHJK`.)
        let code = run.len() == 9 && run.as_bytes()[4] == b'-' && run.chars().enumerate().all(|(i, c)| i == 4 || c.is_ascii_uppercase());
        let mixed = hex || code || (run.len() >= 32 && digits && (lower || upper)) || (run.len() >= 16 && [digits, lower, upper].iter().filter(|b| **b).count() == 3) || (run.len() >= 20 && lower && upper);
        out.push_str(if mixed { "<random>" } else { run.as_str() });
        run.clear();
    };
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || "_-+/=".contains(c) { run.push(c) } else { flush(&mut run, &mut out); out.push(c) }
    }
    flush(&mut run, &mut out);
    out
}

thread_local! {
    /// The values a run made at random (see `made_at_random`): said as `<random>` wherever they are.
    static RANDOM: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Fields whose values a control plane makes at random: ids, codes, keys and tokens.
const RANDOM_FIELDS: &[&str] = &["id", "host", "code", "device", "key", "kid", "private_b64", "hello", "notice", "nonce", "token", "secret"];

/// What a run made at random, by the fields it is in, in what it answered and kept (the longest first, so that one
/// within another is said whole).
fn made_at_random(seen: &Seen) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => for (k, v) in m {
                // (A job's `check`: its token alone, where the same word elsewhere is a link or a sentence.)
                let token = |t: &str| k == "check" && t.len() == 24 && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
                if let Some(t) = v.as_str().filter(|t| (t.len() >= 8 && RANDOM_FIELDS.contains(&k.as_str())) || token(t)) { out.push(t.to_string()) }
                walk(v, out)
            },
            Value::Array(a) => for v in a { walk(v, out) },
            Value::String(t) => if let Ok(inner) = serde_json::from_str::<Value>(t) { if inner.is_object() { walk(&inner, out) } },
            _ => {}
        }
    }
    let mut out = vec![];
    for (_, a) in &seen.answers { walk(a, &mut out) }
    for v in seen.store.values() { walk(&Value::String(v.clone()), &mut out) }
    out.sort_by_key(|t| std::cmp::Reverse(t.len()));
    out.dedup();
    out
}

/// Each thing done, by a name both share, down to each value in it (`plane · <scenario> · <step> · <where in it>`):
/// each answer, what was kept (what was sent out: `asked_by_both`).
fn named(scenario: &str, steps: &[Asked], seen: &Seen) -> BTreeMap<String, Value> {
    RANDOM.with(|r| *r.borrow_mut() = made_at_random(seen));
    let mut out = BTreeMap::new();
    let mut put = |key: String, v: Value| leaves(&format!("plane · {scenario} · {key}"), &v, &mut out);
    for (i, (step, answer)) in seen.answers.iter().enumerate() {
        let what = steps.get(i).map(|s| if s.path == "/webhook" {
            let b: Value = serde_json::from_str(&s.body).unwrap();
            let labels: Vec<&str> = b["workflow_job"]["labels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            format!("{} {} job {} #{i}", labels.join(","), b["action"].as_str().unwrap_or_default(), b["workflow_job"]["id"])
        } else if s.path == "/gitlab/webhook" { let b: Value = serde_json::from_str(&s.body).unwrap(); format!("gitlab {} job {} #{i}", b["build_status"].as_str().unwrap_or_default(), b["build_id"]) }
        else { format!("{} #{i}", step.split('?').next().unwrap_or(step)) }).unwrap_or_default();
        put(format!("{what} · answer"), steady(answer));
    }
    for (k, v) in kept(&seen.store) { put(format!("kept {k}"), v) }
    out
}

/// What was sent out, by where it went, in order there (a step's calls may come in another order and mean the same).
fn asked(seen: &Seen) -> BTreeMap<String, Vec<Value>> {
    RANDOM.with(|r| *r.borrow_mut() = made_at_random(seen));
    let mut by: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for c in &seen.calls { by.entry(steady_text(c["to"].as_str().unwrap_or_default())).or_default().push(steady(c)) }
    by
}

/// Two lists of calls side by side, each in its order: a call beside the same one in the other list, else beside one that
/// asks for the same kind of thing (at AWS: its action, by the same filter), else alone. So one call more is said as that
/// one, and not as every call after it having changed.
fn side_by_side<'a>(was: &'a [Value], now: &'a [Value]) -> Vec<(Option<&'a Value>, Option<&'a Value>)> {
    let kind = |c: &Value| (c["aws"]["Action"].clone(), c["aws"]["Filter.1.Name"].clone());
    let alike = |i: usize, j: usize| if was[i] == now[j] { 3 } else { usize::from(kind(&was[i]) == kind(&now[j])) };
    // (How much is alike from each place in both on, at most.)
    let mut most = vec![vec![0; now.len() + 1]; was.len() + 1];
    for i in (0..was.len()).rev() {
        for j in (0..now.len()).rev() { most[i][j] = most[i + 1][j].max(most[i][j + 1]).max(match alike(i, j) { 0 => 0, a => a + most[i + 1][j + 1] }) }
    }
    let (mut i, mut j, mut out) = (0, 0, vec![]);
    while i < was.len() || j < now.len() {
        let beside = if i < was.len() && j < now.len() { alike(i, j) } else { 0 };
        if beside > 0 && most[i][j] == beside + most[i + 1][j + 1] { out.push((Some(&was[i]), Some(&now[j]))); i += 1; j += 1 }
        else if i < was.len() && most[i][j] == most[i + 1][j] { out.push((Some(&was[i]), None)); i += 1 }
        else { out.push((None, Some(&now[j]))); j += 1 }
    }
    out
}

/// What was sent out in both, each call under a number the two have in common (see `side_by_side`), down to each value in it.
fn asked_by_both(scenario: &str, was: &Seen, now: &Seen) -> [BTreeMap<String, Value>; 2] {
    let (was, now, none) = (asked(was), asked(now), vec![]);
    let mut out = [BTreeMap::new(), BTreeMap::new()];
    for to in was.keys().chain(now.keys()).collect::<std::collections::BTreeSet<_>>() {
        for (i, (w, n)) in side_by_side(was.get(to).unwrap_or(&none), now.get(to).unwrap_or(&none)).into_iter().enumerate() {
            for (call, out) in [w, n].into_iter().zip(&mut out) {
                let Some(mut c) = call.cloned() else { continue };
                let key = format!("plane · {scenario} · calls to {to} · {i}");
                // (A machine's boot script whole: its lines said apart when it differs.)
                if let Some(script) = c["aws"].as_object_mut().and_then(|f| f.remove("UserData")) { leaves(&format!("{key} · boot script"), &json!({ "": script }), out) }
                c.as_object_mut().map(|o| o.remove("to"));
                leaves(&key, &c, out);
            }
        }
    }
    out
}

#[test]
fn one_call_more_is_said_as_that_one_and_not_as_each_after_it() {
    let call = |action: &str, by: &str, what: &str| json!({ "aws": { "Action": action, "Filter.1.Name": by, "Filter.1.Value.1": what } });
    let (network, ends, other) = (call("DescribeSubnets", "tag:superci-network", "a"), call("TerminateInstances", "", "i-1"), call("TerminateInstances", "", "i-2"));
    let (machine, tagged) = (call("DescribeInstances", "instance-id", "i-1"), call("DescribeInstances", "tag:superci-plane", "a"));
    let pairs = |was: &[&Value], now: &[&Value]| { let own = |l: &[&Value]| l.iter().map(|c| (*c).clone()).collect::<Vec<_>>(); let (w, n) = (own(was), own(now)); side_by_side(&w, &n).into_iter().map(|(w, n)| (w.cloned(), n.cloned())).collect::<Vec<_>>() };
    let (both, gone, new) = (|c: &Value| (Some(c.clone()), Some(c.clone())), |c: &Value| (Some(c.clone()), None), |c: &Value| (None, Some(c.clone())));
    // One more, at the start, between and at the end; one less.
    assert_eq!(pairs(&[&network, &ends], &[&machine, &network, &machine, &ends, &machine]), [new(&machine), both(&network), new(&machine), both(&ends), new(&machine)]);
    assert_eq!(pairs(&[&network, &machine, &ends], &[&network, &ends]), [both(&network), gone(&machine), both(&ends)]);
    // One that asks otherwise for the same kind of thing: that one, changed. For another kind: one gone, one new.
    assert_eq!(pairs(&[&network, &ends], &[&network, &other]), [both(&network), (Some(ends.clone()), Some(other.clone()))]);
    assert_eq!(pairs(&[&tagged], &[&machine]), [gone(&tagged), new(&machine)]);
    // In another order: said.
    assert_eq!(pairs(&[&network, &ends], &[&ends, &network]).iter().filter(|(w, n)| w.is_none() || n.is_none()).count(), 2);
    assert!(pairs(&[], &[]).is_empty());
}

/// What was kept, steady: a record whose key is made at random (`change:<ms>-<random>`, `cachem:<random>`, one with a
/// computer's id) keyed by its kind and its place among its kind's, in the order of what it says.
fn kept(store: &BTreeMap<String, String>) -> Vec<(String, Value)> {
    let mut plain = vec![];
    let mut by_kind: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (k, v) in store {
        // (A queue's spend each day: money, left out as prices are.)
        if k.starts_with("qday:") { continue }
        let (key, v) = (steady_text(k), steady(&serde_json::from_str::<Value>(v).unwrap_or(Value::String(v.clone()))));
        // (A change's record, a cache's and a move's are named at random always.)
        let random = key.contains("<random>") || ["change:", "cachem:", "moved:"].iter().any(|k| key.starts_with(k));
        if random { by_kind.entry(key.split(':').next().unwrap_or_default().to_string()).or_default().push(v) } else { plain.push((key, v)) }
    }
    for (kind, mut vs) in by_kind {
        vs.sort_by_key(|v| v.to_string());
        plain.extend(vs.into_iter().enumerate().map(|(i, v)| (format!("{kind}:#{i}"), v)));
    }
    plain
}

/// A value's leaves, each by its path in it (`prefix · a.b[2].c`): an empty object or list is a leaf.
fn leaves(prefix: &str, v: &Value, out: &mut BTreeMap<String, Value>) {
    fn walk(prefix: &str, path: String, v: &Value, out: &mut BTreeMap<String, Value>) {
        match v {
            Value::Object(m) if !m.is_empty() => for (k, v) in m { walk(prefix, if path.is_empty() || k.is_empty() { format!("{path}{k}") } else { format!("{path}.{k}") }, v, out) },
            Value::Array(a) if !a.is_empty() => for (i, v) in a.iter().enumerate() { walk(prefix, format!("{path}[{i}]"), v, out) },
            v => { out.insert(if path.is_empty() { prefix.to_string() } else { format!("{prefix} · {path}") }, v.clone()); }
        }
    }
    walk(prefix, String::new(), v, out)
}

/// Whether `key` is matched by `pattern`, where `*` stands for any run of characters.
fn glob(pattern: &str, key: &str) -> bool {
    let (p, k): (Vec<char>, Vec<char>) = (pattern.chars().collect(), key.chars().collect());
    let (mut pi, mut ki, mut star, mut back) = (0, 0, None, 0);
    while ki < k.len() {
        if pi < p.len() && p[pi] == '*' { star = Some(pi); pi += 1; back = ki }
        else if pi < p.len() && p[pi] == k[ki] { pi += 1; ki += 1 }
        else if let Some(s) = star { pi = s + 1; back += 1; ki = back }
        else { return false }
    }
    p[pi..].iter().all(|c| *c == '*')
}

fn intended() -> BTreeMap<String, Value> { serde_json::from_str(include_str!("../intended.json")).expect("intended.json") }

/// The entry of `intended.json` that says a difference at `key` (`was` to `now`) is meant: by its key, or a pattern of
/// keys; its `was` and `now` as they are, `"*"` for any, and `now` as `"×2"` for twice what it was.
fn meant<'a>(intended: &'a BTreeMap<String, Value>, key: &str, was: &Value, now: &Value) -> Option<(&'a String, bool)> {
    let (lw, ln) = (listed(was), listed(now));
    let fits = |want: &Value, is: &Value| want == "*" || want == is;
    let times = |want: &Value| want.as_str().and_then(|w| w.strip_prefix('×')).and_then(|f| f.parse::<f64>().ok()).is_some_and(|f| lw.as_f64().zip(ln.as_f64()).is_some_and(|(w, n)| (w * f - n).abs() < 1e-9));
    intended.iter().filter(|(k, _)| glob(k, key)).map(|(k, i)| (k, fits(&i["was"], &lw) && (fits(&i["now"], &ln) || times(&i["now"])))).max_by_key(|(_, fits)| *fits)
}

/// What differs between two sets of things done that `intended.json` does not list, each said; the entries used noted
/// in `used`. In what is sent out, any value added, gone or changed differs (the program it goes to may be older); in
/// an answer or a record, one gone or changed (what reads it reads what it knows, and nothing more).
fn unlisted(was: &BTreeMap<String, Value>, now: &BTreeMap<String, Value>, intended: &BTreeMap<String, Value>, used: &mut std::collections::BTreeSet<String>) -> Vec<String> {
    let mut problems = vec![];
    let keys: std::collections::BTreeSet<&String> = was.keys().chain(now.keys()).collect();
    for key in keys {
        let (w, n) = (was.get(key), now.get(key));
        let sent = key.contains(" · calls to ");
        let differs = match (w, n) { (Some(w), Some(n)) => w != n, (Some(_), None) => true, (None, Some(_)) => sent, (None, None) => false };
        if !differs { continue }
        let (w, n) = (w.cloned().unwrap_or(Value::Null), n.cloned().unwrap_or(Value::Null));
        match meant(intended, key, &w, &n) {
            Some((k, true)) => { used.insert(k.clone()); }
            listed_as => {
                let long = listed(&w) != w || listed(&n) != n;
                let how = if long { format!("\n{}", lines_differing(&w, &n)) } else { String::new() };
                let otherwise = listed_as.map(|(k, _)| format!(" (differs otherwise than \"{k}\" says)")).unwrap_or_default();
                problems.push(format!("{key}{otherwise}: {}{how}", json!({ "was": listed(&w), "now": listed(&n) })));
            }
        }
    }
    problems
}

#[test]
fn each_row_is_asked_answered_and_kept_as_the_last_release_did_and_each_reads_what_the_other_kept() {
    let intended = intended();
    let (mut problems, mut used) = (vec![], std::collections::BTreeSet::new());
    for s in scenarios() {
        scene(&s);
        let (all, read) = (steps(&s), read_steps(&s));
        let (w, n) = (was::run(&s.settings, first_store(&s), &all), now::run(&s.settings, first_store(&s), &all));
        // (Each did what the scenario is for: the same steps answered, and no step failing in either.)
        for (seen, which) in [(&w, "the last release"), (&n, "this one")] {
            for (step, a) in &seen.answers { if a["status"].as_u64().is_some_and(|c| c >= 500) || a["ok"] == false { problems.push(format!("plane · {} · {step}: {which} failed: {a}", s.name)) } }
        }
        // (A row given no job tries nothing: the same in both, and so no proof.)
        for (seen, which) in [(&w, "the last release"), (&n, "this one")].into_iter().filter(|_| s.name.starts_with("route")) {
            let r: Value = seen.store.get("route:10").and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default();
            assert!(r["state"] == "routed" && r["routes"].as_array().is_some_and(|a| a.len() == ROUTED.len()), "{}: {which}'s route did not route each job: {r}", s.name);
        }
        for row in rows_of(&s).into_iter().filter(|r| !s.name.starts_with("route") && !s.name.contains("passe") && !faulted(&s, r) && !(s.name == "taken out" && r == "aws")) {
            let took = |seen: &Seen| seen.store.iter().filter(|(k, _)| k.starts_with("job:")).filter(|(_, v)| serde_json::from_str::<Value>(v).is_ok_and(|j| j["cloud"] == row || row == "aws-on-demand" && j["cloud"] == "aws" && j["on_demand"] == true)).count();
            assert!(took(&w) > 0 && took(&n) > 0, "{}: the row {row} took no job ({} in the last release, {} in this one)", s.name, took(&w), took(&n));
        }
        let (mut did, mut does) = (named(s.name, &all, &w), named(s.name, &all, &n));
        let [asked, asks] = asked_by_both(s.name, &w, &n);
        did.extend(asked);
        does.extend(asks);
        problems.extend(unlisted(&did, &does, &intended, &mut used));
        // (An update: this one reads the last release's store as the last release read it.)
        let (old_by_old, old_by_new) = (was::run_at(w.at, &s.settings, w.store.clone(), &read), now::run_at(w.at, &s.settings, w.store.clone(), &read));
        let only_answers = |seen: Seen| Seen { calls: vec![], store: BTreeMap::new(), ..seen };
        let update = format!("{} · update", s.name);
        problems.extend(unlisted(&named(&update, &read, &only_answers(old_by_old)), &named(&update, &read, &only_answers(old_by_new)), &intended, &mut used));
        // (A rollback, or a newer CLI beside a control plane not updated: the last release reads this one's store as
        // it reads its own, and fails on none of it.)
        let (own, new_by_old) = (was::run_at(w.at, &s.settings, w.store.clone(), &read), was::run_at(n.at, &s.settings, n.store.clone(), &read));
        for (step, a) in &new_by_old.answers {
            if a["status"].as_u64().unwrap_or(500) >= 500 { problems.push(format!("plane · {} · rollback · {step}: the last release fails on what this one kept: {a}", s.name)) }
        }
        let rollback = format!("{} · rollback", s.name);
        problems.extend(unlisted(&named(&rollback, &read, &only_answers(own)), &named(&rollback, &read, &only_answers(new_by_old)), &intended, &mut used));
        problems.extend(moved(&s, &w, &n, &intended, &mut used));
        // (Settings written by the last release over this one's, as a dashboard of either may, or a control plane put
        // back for a while: what this one kept there that the last release does not know is kept through it.)
        let write = [post("/settings", Some(KEY), json!({ "changes": [{ "op": "set", "path": ["routing", "max_cpu"], "value": 32 }] }))];
        let after = was::run_at(n.at, &s.settings, n.store.clone(), &write);
        let record = |seen: &BTreeMap<String, String>| -> BTreeMap<String, Value> {
            let mut out = BTreeMap::new();
            if let Some(v) = seen.get("settings").and_then(|v| serde_json::from_str::<Value>(v).ok()) { leaves("settings", &v, &mut out) }
            out.retain(|k, _| !["settings · version", "settings · routing.max_cpu"].contains(&k.as_str()) && !k.starts_with("settings · taken") && !k.starts_with("settings · copy"));
            out
        };
        let (kept, then) = (record(&n.store), record(&after.store));
        for (k, v) in &kept { if then.get(k) != Some(v) { problems.push(format!("plane · {} · the last release's settings write · {k}: this one kept {v}, the last release's write left {}", s.name, then.get(k).cloned().unwrap_or(Value::Null))) } }
    }
    for k in intended.keys().filter(|k| k.starts_with("plane · ") && !used.contains(*k)) { problems.push(format!("{k}: listed in intended.json, but nothing differs so")) }
    assert!(problems.is_empty(), "{} differences from the last release's control plane that intended.json does not say are meant (each: was, now; list it with why and users, or fix it):\n{}", problems.len(), problems.join("\n"));
}

/// A CI moved to another cloud while the versions differ (the dashboard exports one control plane and imports into
/// another, `superci plane move`): what each exports is the same; each version's settings types read the other's
/// export; what one imports from either reads as the same, and neither fails on the other's.
fn moved(s: &Scenario, w: &Seen, n: &Seen, intended: &BTreeMap<String, Value>, used: &mut std::collections::BTreeSet<String>) -> Vec<String> {
    let mut problems = vec![];
    let token = vec![("x-move-token".to_string(), MOVE_TOKEN.to_string()), ("authorization".to_string(), format!("Bearer {KEY}"))];
    let export = [Asked { method: "POST", path: "/move/export".into(), headers: token.clone(), body: "{}".into() }];
    let (ew, en) = (was::run_at(w.at, &s.settings, w.store.clone(), &export), now::run_at(n.at, &s.settings, n.store.clone(), &export));
    let body = |seen: &Seen| -> Value {
        let a = &seen.answers[0].1;
        assert_eq!(a["status"], 200, "{}: export: {a}", s.name);
        let mut b = a["body"].clone();
        // (Its records as what they say, each by its key: a record's added field is no difference.)
        let state: serde_json::Map<String, Value> = b["state"].as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_string(), serde_json::from_str(p[1].as_str()?).unwrap_or(p[1].clone())))).collect();
        b["state"] = Value::Object(state);
        b
    };
    let (bw, bn) = (body(&ew), body(&en));
    let as_seen = |b: &Value, store: &BTreeMap<String, String>| Seen { answers: vec![("POST /move/export".into(), b.clone())], store: store.clone(), ..Default::default() };
    let key = format!("{} · moved", s.name);
    problems.extend(unlisted(&named(&key, &export, &as_seen(&bw, &w.store)), &named(&key, &export, &as_seen(&bn, &n.store)), intended, used));
    // (The settings, read by each version's types: the dashboard of either may move a control plane of either.)
    for (reader, got_w, got_n) in [("the last release", was::reads_export(&bw), was::reads_export(&bn)), ("this one", now::reads_export(&bw), now::reads_export(&bn))] {
        match (got_w, got_n) {
            (Ok(a), Ok(b)) => {
                let (mut la, mut lb) = (BTreeMap::new(), BTreeMap::new());
                leaves(&format!("plane · {key} · settings read by {reader}"), &steady(&a), &mut la);
                leaves(&format!("plane · {key} · settings read by {reader}"), &steady(&b), &mut lb);
                problems.extend(unlisted(&la, &lb, intended, used));
            }
            (a, b) => problems.push(format!("plane · {key}: {reader} cannot read an export: {:?} {:?}", a.err(), b.err())),
        }
    }
    // (Imported into a new control plane of either version: what it then shows.)
    let import = |b: &Value| -> Vec<Asked> {
        let state: Vec<Value> = b["state"].as_object().into_iter().flatten().map(|(k, v)| json!([k, if v.is_string() { v.clone() } else { Value::String(v.to_string()) }])).collect();
        [vec![Asked { method: "POST", path: "/move/import".into(), headers: token.clone(), body: json!({ "state": state }).to_string() }], read_steps(s)].concat()
    };
    let (iw, in_) = (import(&bw), import(&bn));
    // (What it then keeps too: a record the import leaves out is gone.)
    let only = |seen: Seen| Seen { calls: vec![], ..seen };
    for (when, a, b) in [("moved in from the last release", was::run_at(w.at, &s.settings, BTreeMap::new(), &iw), now::run_at(w.at, &s.settings, BTreeMap::new(), &iw)),
        ("moved back from this one", was::run_at(w.at, &s.settings, BTreeMap::new(), &iw), was::run_at(n.at, &s.settings, BTreeMap::new(), &in_))] {
        for (step, x) in a.answers.iter().chain(&b.answers) { if x["status"].as_u64().unwrap_or(500) >= 500 { problems.push(format!("plane · {} · {when} · {step}: fails: {x}", s.name)) } }
        let k = format!("{} · {when}", s.name);
        problems.extend(unlisted(&named(&k, &iw, &only(a)), &named(&k, &in_, &only(b)), intended, used));
    }
    problems
}

/// What the Modal programs (the runners' launcher, and a control plane on Modal) ask Modal for, given `bodies`: the
/// program's source at `source`, run by fixtures/modal-sizes.py. None where there is no Python (outside CI).
fn modal_asked(kind: &str, source: &str, bodies: &[Value]) -> Option<Vec<Value>> {
    let runner = source.replace(if kind == "launcher" { "modal_launcher.py" } else { "modal_plane.py" }, "modal_runner.py");
    use std::io::Write;
    let here = env!("CARGO_MANIFEST_DIR");
    let fixture = format!("{here}/fixtures/modal-sizes.py");
    let child = std::process::Command::new("python3").args(["-I", &fixture, kind, &format!("{here}/{source}"), &format!("{here}/{runner}")])
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => { assert!(std::env::var_os("CI").is_none() && std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none(), "python3 is needed to run Modal's programs: {e}"); eprintln!("no python3 here: Modal's programs not run"); return None }
    };
    child.stdin.take().unwrap().write_all(Value::Array(bodies.to_vec()).to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{kind} {source}: {}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap())
}

/// The bodies a version's control plane sent Modal's launcher in a scenario, each with its job's label.
fn modal_bodies(s: &Scenario, seen: &Seen) -> Vec<(String, Value)> {
    seen.calls.iter().filter(|c| c["to"].as_str().is_some_and(|t| t.ends_with("modal.run/launch"))).map(|c| {
        let job = c["body"]["job"].as_u64().unwrap_or_default() as usize;
        (s.labels.get(job.wrapping_sub(10)).unwrap_or(&"?").to_string(), c["body"].clone())
    }).collect()
}

/// What Modal is asked to make for each job, by the last release's Modal programs and this one's, each on what its own
/// control plane sends, and, while one is updated before the other, each on what the other sends: as before, unless
/// `intended.json` says otherwise (`modal · <program> · <when> · <scenario> · <label> · <what>`). The cores a job gets
/// are what it costs: a change in them is a change in every bill.
#[test]
fn modal_is_asked_for_what_it_was_asked_for() {
    let intended = intended();
    let (mut problems, mut used) = (vec![], std::collections::BTreeSet::new());
    for s in scenarios().into_iter().filter(|s| ["modal", "modal-functions", "time modal", "time modal-functions"].contains(&s.name)) {
        scene(&s);
        let steps = steps(&s);
        let (old, new) = (modal_bodies(&s, &was::run(&s.settings, first_store(&s), &steps)), modal_bodies(&s, &now::run(&s.settings, first_store(&s), &steps)));
        assert!(!old.is_empty() && old.len() == new.len(), "{}: Modal's launcher asked {} times by the last release, {} by this one", s.name, old.len(), new.len());
        let labels: Vec<&String> = old.iter().map(|(l, _)| l).collect();
        let (old, new): (Vec<Value>, Vec<Value>) = (old.iter().map(|(_, b)| b.clone()).collect(), new.iter().map(|(_, b)| b.clone()).collect());
        for (kind, file) in [("launcher", "modal_launcher.py"), ("plane", "modal_plane.py")] {
            let (released, this) = (format!("released/{file}"), format!("../cli/src/{file}"));
            let Some(before) = modal_asked(kind, &released, &old) else { return };
            // (A control plane on Modal is its program and its Python together, updated at once.)
            let mut whens = vec![("updated", modal_asked(kind, &this, &new).unwrap())];
            if kind == "launcher" {
                whens.push(("control plane updated first", modal_asked(kind, &released, &new).unwrap()));
                whens.push(("launcher updated first", modal_asked(kind, &this, &old).unwrap()));
            }
            for (when, after) in whens {
                let (mut w, mut n) = (BTreeMap::new(), BTreeMap::new());
                for (i, label) in labels.iter().enumerate() {
                    let key = format!("modal · {kind} · {when} · {} · {label}", s.name);
                    leaves(&key, &before[i], &mut w);
                    leaves(&key, &after[i], &mut n);
                }
                problems.extend(unlisted(&w, &n, &intended, &mut used));
            }
        }
    }
    for k in intended.keys().filter(|k| k.starts_with("modal · ") && !used.contains(*k)) { problems.push(format!("{k}: listed in intended.json, but nothing differs so")) }
    assert!(problems.is_empty(), "{} differences in what Modal is asked for that intended.json does not say are meant (each: was, now; list it with why and users, or fix it):\n{}", problems.len(), problems.join("\n"));
}

/// What a job starts in on each provider, from this core and the last release's: Cloudflare's container start (and
/// the Docker it gives jobs), as the job sees them. (AWS's boot script is compared with each launch, Modal's runner
/// command with what Modal is asked.) As before, unless `intended.json` says otherwise (`program · …`): a job's
/// environment changed is a change every user's jobs see.
#[test]
fn the_programs_jobs_start_in_are_as_they_were() {
    let intended = intended();
    let (mut w, mut n) = (BTreeMap::new(), BTreeMap::new());
    for (name, was, now) in [("cloudflare container start", released::docker::start(), superci_core::docker::start()), ("docker wrapper", released::docker::WRAPPER.to_string(), superci_core::docker::WRAPPER.to_string())] {
        w.insert(format!("program · {name}"), Value::String(steady_text(&was)));
        n.insert(format!("program · {name}"), Value::String(steady_text(&now)));
    }
    let mut used = std::collections::BTreeSet::new();
    let mut problems = unlisted(&w, &n, &intended, &mut used);
    // Programs between SuperCI and the clouds, not run here: as the last release made them, or listed (`program ·
    // <path>`) with why and how users are moved. (The Modal programs and Cloudflare's start are run above.)
    let tag = format!("v{}", released::plane::VERSION);
    for path in ["crates/runners-cloudflare/src", "crates/plane-cloudflare/src", "crates/plane-aws/src", "crates/plane-modal/src", "crates/vm-init/src", "crates/cli/src/modal_jobs.py", "crates/core/src/setup.sh"] {
        // (Named from the repository's top: a coverage tool runs this in a copy inside the checkout, where a path
        // from here names an ignored folder git finds nothing of. What it names is tracked, or this compares nothing.)
        let (top, here) = (format!(":(top){path}"), concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let Ok(tracked) = std::process::Command::new("git").args(["--no-optional-locks", "ls-files", "--", &top]).current_dir(here).output() else { continue };
        if tracked.status.success() && tracked.stdout.is_empty() { problems.push(format!("program · {path}: not tracked by the git that is here, so not compared")); continue }
        let Ok(out) = std::process::Command::new("git").args(["--no-optional-locks", "diff", "--quiet", &tag, "--", &top]).current_dir(here).output() else { continue };
        let key = format!("program · {path}");
        match (out.status.code(), intended.get(&key)) {
            (Some(0), None) => {}
            (Some(0), Some(_)) => problems.push(format!("{key}: listed in intended.json, but as {tag} made it")),
            (Some(1), None) => problems.push(format!("{key}: changed since {tag}, and not compared here: list it in intended.json (was: \"{tag}\", now: \"changed\") with why and users")),
            (Some(1), Some(_)) => { used.insert(key); }
            // (The tag not here, nothing is compared: what is listed is not said to differ nothing.)
            (code, _) => { eprintln!("git diff {tag} -- {path}: {code:?} {}", String::from_utf8_lossy(&out.stderr)); tag_missing(&tag); used.insert(key); }
        }
    }
    for k in intended.keys().filter(|k| k.starts_with("program · ") && !used.contains(*k)) { problems.push(format!("{k}: listed in intended.json, but nothing differs so")) }
    assert!(problems.is_empty(), "{} differences in what jobs start in that intended.json does not say are meant:\n{}", problems.len(), problems.join("\n"));
}

/// The last release's tag is not here (a shallow checkout): what needs it is not checked, unless it must be (CI:
/// `scripts/released-cli.sh --tag` fetches it).
fn tag_missing(tag: &str) {
    assert!(std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none(), "{tag} is not here: scripts/released-cli.sh --tag fetches it");
    eprintln!("{tag} not here: the programs' sources are not compared with it");
}

/// The Modal programs kept here as 0.25.3 made them are what it made (where its tag is at hand).
#[test]
fn the_released_modal_programs_are_the_released_ones() {
    for file in ["modal_launcher.py", "modal_plane.py", "modal_runner.py"] {
        let tag = format!("v{}", released::plane::VERSION);
        let Ok(out) = std::process::Command::new("git").args(["--no-optional-locks", "show", &format!("{tag}:crates/cli/src/{file}")]).current_dir(env!("CARGO_MANIFEST_DIR")).output() else { return };
        if !out.status.success() { tag_missing(&tag); continue }
        let kept = std::fs::read(format!("{}/released/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(kept == out.stdout, "crates/compat/released/{file} is not {tag}'s: scripts/released-cli.sh --programs puts it back");
    }
}

/// The commands a key that reads may run (a coding agent's, a script's), each as text and as JSON.
const READS: &[&str] = &["status", "jobs list", "jobs list --limit=2", "jobs list --limit=2 --after={job}", "jobs list --filter=status:passed", "jobs list --filter=repo:acme/app", "jobs retrieve {job}",
    "runs list", "runs list --limit=1", "runs list --limit=1 --after={run}", "runs list --filter=status:passed", "runs retrieve {run}", "usage retrieve", "usage retrieve --period=month", "runners list", "queues list", "queues retrieve standard", "labels list", "name retrieve",
    "machine retrieve", "limits retrieve", "accounts list", "caches list", "caches retrieve", "connections list"];

/// The programs: the last release's CLI (`SUPERCI_RELEASED_CLI`, fetched by scripts/released-cli.sh) and this one's
/// (`SUPERCI_THIS_CLI`, else target/debug/superci where built). Without them this says so and passes, unless
/// `SUPERCI_COMPAT_CLIS` is set (as the compat job does, which builds this one).
fn programs() -> Option<(String, String)> {
    let var = |n: &str| std::env::var(n).ok().filter(|p| !p.is_empty() && std::path::Path::new(p).exists());
    let built = concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/debug/superci").to_string();
    let found = var("SUPERCI_RELEASED_CLI").zip(var("SUPERCI_THIS_CLI").or(std::path::Path::new(&built).exists().then_some(built)));
    if found.is_none() { assert!(std::env::var_os("SUPERCI_COMPAT_CLIS").is_none(), "SUPERCI_RELEASED_CLI and SUPERCI_THIS_CLI are needed: scripts/released-cli.sh fetches the first, `cargo build -p superci` makes the second"); eprintln!("no CLIs here: not run") }
    found
}

/// Each CLI reading each control plane, as a dashboard not yet updated reads one that is, and a newer one reads one not
/// yet updated: the last release's CLI prints of this control plane what it printed of its own, and this CLI prints of
/// the last release's control plane what it prints of this one (as text, and as JSON, which scripts read: there a value
/// added is no difference). A difference fails unless `intended.json` lists it (`cli reads · <scenario> · <which> ·
/// <command>`).
#[test]
fn each_cli_reads_each_control_plane_as_its_own() {
    let Some((old_cli, new_cli)) = programs() else { return };
    let intended = intended();
    // (Each scenario on a thread of its own, eight at once: each is a few hundred programs run.)
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let count = scenarios().len();
    let found: Vec<(Vec<String>, std::collections::BTreeSet<String>, usize)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads).map(|t| { let (intended, old_cli, new_cli) = (&intended, &old_cli, &new_cli); scope.spawn(move || {
            let (mut problems, mut used, mut read) = (vec![], std::collections::BTreeSet::new(), 0);
            for s in scenarios().into_iter().enumerate().filter(|(i, _)| i % threads == t).map(|(_, s)| s) {
                read_by_each(&s, old_cli, new_cli, intended, &mut problems, &mut used);
                read += 1;
            }
            (problems, used, read)
        }) }).collect();
        handles.into_iter().map(|h| h.join().expect("a scenario's reads")).collect()
    });
    assert_eq!(found.iter().map(|f| f.2).sum::<usize>(), count, "every scenario read");
    let (mut problems, mut used) = (vec![], std::collections::BTreeSet::new());
    for (p, u, _) in found { problems.extend(p); used.extend(u) }
    for k in intended.keys().filter(|k| k.starts_with("cli reads · ") && !used.contains(*k)) { problems.push(format!("{k}: listed in intended.json, but nothing differs so")) }
    assert!(problems.is_empty(), "{} differences in what a CLI prints of the other version's control plane that intended.json does not say are meant:\n{}", problems.len(), problems.join("\n"));
}

/// A scenario run by both control planes, each read by both CLIs (see `each_cli_reads_each_control_plane_as_its_own`).
fn read_by_each(s: &Scenario, old_cli: &str, new_cli: &str, intended: &BTreeMap<String, Value>, problems: &mut Vec<String>, used: &mut std::collections::BTreeSet<String>) {
    {
        scene(s);
        let all = steps(s);
        let (w, n) = (was::run(&s.settings, first_store(s), &all), now::run(&s.settings, first_store(s), &all));
        // (What either made at random, by its field: one token in thousands has no digit or no capital to be told by. A
        // value both have is not random.)
        let (rw, rn) = (made_at_random(&w), made_at_random(&n));
        let one_has = |a: &[String], b: &[String]| a.iter().filter(|t| t.len() >= 16 && !b.contains(t)).cloned().collect::<Vec<_>>();
        let mut random = [one_has(&rw, &rn), one_has(&rn, &rw)].concat();
        random.sort_by_key(|t| std::cmp::Reverse(t.len()));
        RANDOM.with(|r| *r.borrow_mut() = random);
        // (A job it kept, and its run, to read by id.)
        // (GitLab's are by their own ids: `jobs retrieve` reads GitHub's.)
        let kept = w.store.iter().find(|(k, _)| k.strip_prefix("job:").is_some_and(|id| id.bytes().all(|b| b.is_ascii_digit()))).and_then(|(_, v)| serde_json::from_str::<Value>(v).ok());
        for command in READS {
            let Some(kept) = kept.as_ref().or(Some(&Value::Null)).filter(|k| !k.is_null() || !command.contains('{')) else { continue };
            let command = command.replace("{job}", &kept["job_id"].to_string()).replace("{run}", &kept["run_id"].to_string());
            for json in [false, true] {
                let mut args: Vec<&str> = command.split(' ').collect();
                if json { args.push("--json") }
                for (which, own, other) in [("the last release's CLI on this control plane", was::serve(&s.settings, w.store.clone(), w.at, old_cli, &args), now::serve(&s.settings, n.store.clone(), n.at, old_cli, &args)),
                    ("this CLI on the last release's control plane", now::serve(&s.settings, n.store.clone(), n.at, new_cli, &args), was::serve(&s.settings, w.store.clone(), w.at, new_cli, &args))] {
                    if own.1 != 0 { problems.push(format!("{}: {which}: {} fails on its own control plane: {}", s.name, args.join(" "), own.0)); continue }
                    let key = format!("cli reads · {} · {which} · {}", s.name, args.join(" "));
                    if own.1 != other.1 { problems.push(format!("{key}: exits {} where it exits {} on its own\n{}", other.1, own.1, other.0.lines().take(6).collect::<Vec<_>>().join("\n"))) }
                    let parsed = |t: &str| serde_json::from_str::<Value>(t.trim()).ok().filter(|_| json);
                    // (This CLI on a control plane not yet updated shows less of it, and offers the update: it must
                    // read it all the same, failing on nothing it reads of its own.)
                    if which.starts_with("this CLI") {
                        let error = |t: &str| parsed(t).is_some_and(|v| !v["error"].is_null());
                        if error(&other.0) && !error(&own.0) { problems.push(format!("{key}: fails where it does not on its own: {}", other.0.chars().take(400).collect::<String>())) }
                        continue
                    }
                    let (mut a, mut b) = (BTreeMap::new(), BTreeMap::new());
                    match (parsed(&own.0), parsed(&other.0)) {
                        (Some(x), Some(y)) => { leaves(&key, &said_steady(&steady(&x)), &mut a); leaves(&key, &said_steady(&steady(&y)), &mut b) }
                        _ => { a.insert(key.clone(), Value::String(clock_out(&money_out(&steady_text(&own.0))))); b.insert(key.clone(), Value::String(clock_out(&money_out(&steady_text(&other.0))))); }
                    }
                    // (Its own first: in JSON a value only the other has is no difference.)
                    problems.extend(unlisted(&a, &b, intended, used).into_iter().map(|p| if p.len() > 1500 { format!("{}…", p.chars().take(1500).collect::<String>()) } else { p }));
                }
            }
        }
    }
}

/// A CLI's text with its sums of money said as `$<money>` (prices and estimates may be fixed freely; see `steady`).
fn money_out(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..=i]);
        let after = &rest[i + 1..];
        let n = after.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(after.len());
        let n = if after[..n].ends_with(['.', ',']) { n - 1 } else { n };
        if n > 0 { out.push_str("<money>") }
        rest = &after[n..];
    }
    // (What the code host's own runners would have cost is an estimate: whether it saved, and how much, with it.)
    let out = out + rest;
    out.split(" ($<money> saved, ").enumerate().map(|(i, p)| if i == 0 { p.to_string() } else { p.split_once(" less)").map_or(p.to_string(), |(_, r)| r.to_string()) }).collect()
}

/// A CLI's text with a run still going said without its length: each CLI asks at its own moment, a minute apart at
/// times (4981m and 4982m), so a running line's minutes are said as `<clock>m`.
fn clock_out(s: &str) -> String {
    s.split('\n').map(|line| if !line.contains(" running ") { line.to_string() } else {
        line.split(' ').map(|w| {
            let digits = w.trim_end_matches('m');
            if w.ends_with('m') && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) { "<clock>m".to_string() } else { w.to_string() }
        }).collect::<Vec<_>>().join(" ")
    }).collect::<Vec<_>>().join("\n")
}

/// What a CLI printed as JSON, steady: a run still going is as long as the CLI's own clock says when it asks, so its
/// length is said to the minute (as its text says it), and a running one's not at all (each CLI asks at its own
/// moment, at times either side of a minute's turn).
fn said_steady(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let running = m.values().any(|v| v.as_str() == Some("running"));
            Value::Object(m.iter().map(|(k, v)| (k.clone(), match v {
                Value::Number(_) if k == "duration_ms" && running => json!("<clock>"),
                Value::Number(n) if k == "duration_ms" => json!(n.as_u64().map(|ms| ms / 60_000 * 60_000)),
                v => said_steady(v),
            })).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(said_steady).collect()),
        v => v.clone(),
    }
}

/// What a CLI prints of a scenario's control plane (`SCENARIO`, `CLI`, `ARGS`), for a person to read.
#[test]
#[ignore]
fn show_cli() {
    let s = scenarios().into_iter().find(|s| s.name == std::env::var("SCENARIO").unwrap()).unwrap();
    scene(&s);
    let n = if std::env::var_os("OLD_PLANE").is_some() { was::run(&s.settings, first_store(&s), &steps(&s)) } else { now::run(&s.settings, first_store(&s), &steps(&s)) };
    let args = std::env::var("ARGS").unwrap();
    let args: Vec<&str> = args.split(' ').collect();
    let (out, code) = if std::env::var_os("OLD_PLANE").is_some() { was::serve(&s.settings, n.store.clone(), n.at, &std::env::var("CLI").unwrap(), &args) } else { now::serve(&s.settings, n.store.clone(), n.at, &std::env::var("CLI").unwrap(), &args) };
    println!("exit {code}\n{out}");
}

/// Where this build put a scenario's jobs and routes, and what computers and settings were answered, for a person to
/// read: `SCENARIO=computers cargo test -p superci-compat --test planes show -- --ignored --nocapture`.
#[test]
#[ignore]
fn show() {
    let s = scenarios().into_iter().find(|s| s.name == std::env::var("SCENARIO").unwrap()).unwrap();
    scene(&s);
    let steps = steps(&s);
    let n = now::run(&s.settings, first_store(&s), &steps);
    for c in &n.calls { if !c["to"].as_str().unwrap_or_default().contains("amazonaws") { println!("CALL {}", c.to_string().chars().take(300).collect::<String>()) } }
    for (k, v) in &n.store { if k.starts_with("job:") { let j: Value = serde_json::from_str(v).unwrap(); println!("JOB {k} {} cloud={} machine={} computer={} on_demand={} error={}", j["label"], j["cloud"], j["machine_type"], j["computer"], j["on_demand"], j["error"]) } }
    if let Some(v) = n.store.get("settings") { let v: Value = serde_json::from_str(v).unwrap(); println!("SETTINGS order={} known={}", v["routing"]["order"], v["routing"]["known"]) }
    if let Some(r) = n.store.get("route:10") { let r: Value = serde_json::from_str(r).unwrap(); for x in r["routes"].as_array().unwrap() { println!("ROUTE {} -> {} {}", x["asked"], x["place"], x["routed"]) } }
    for (step, a) in &n.answers { if step.contains("hosts") || step.contains("settings") || step.contains("ALARM") || std::env::var_os("ALL").is_some() { println!("ANSWER {step} {}", a.to_string().chars().take(200).collect::<String>()) } }
}
