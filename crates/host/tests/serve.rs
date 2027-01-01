#![cfg(unix)]
//! `superci-host serve` on "this computer": joins by a code (approved here with a device key, as the dashboard and
//! `superci hosts approve` do), keeps its key for its owner only, says it is there, and stops when taken out.
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use superci_testkit::{serve, Served};

/// `superci-host serve` on "this computer" (its own folder), asking every 50 ms, its lines read as they come.
fn serving(served: &Served, folder: &std::path::Path, more: &[&str]) -> (Child, std::sync::mpsc::Receiver<String>) { serving_with(served, folder, more, &[]) }

/// The same, with these in its environment.
fn serving_with(served: &Served, folder: &std::path::Path, more: &[&str], envs: &[(&str, &str)]) -> (Child, std::sync::mpsc::Receiver<String>) {
    let mut c = program();
    c.args(["serve", &format!("--plane={}", served.url), "--name=office-mini", &format!("--folder={}", folder.display())]).args(more)
        .env("SUPERCI_HOST_EVERY_MS", "50").env("SUPERCI_HOME", folder.join("home")).env("SUPERCI_HOST_KIT", "/nowhere").envs(ubuntu().iter().map(|(k, v)| (*k, v.as_str()))).envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    for out in [Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>, Box::new(child.stderr.take().unwrap())] {
        let tx = tx.clone();
        std::thread::spawn(move || for line in BufReader::new(out).lines().map_while(Result::ok) { let _ = tx.send(line); });
    }
    (child, rx)
}

/// The next line that has `what` in it (30 s at most).
fn line_with(rx: &std::sync::mpsc::Receiver<String>, what: &str) -> String {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while let Ok(l) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) { if l.contains(what) { return l } }
    panic!("no line with {what}")
}

/// The same, saying what the control plane holds when there is none.
fn line_seen(rx: &std::sync::mpsc::Receiver<String>, what: &str, served: &Served) -> String {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut seen = vec![];
    while let Ok(l) = rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) { if l.contains(what) { return l } seen.push(l) }
    panic!("no line with {what}; said {seen:?}; jobs {:?}; computers {:?}; offers {:?}", served.store.under("job:"), served.store.under("host:"), served.store.under("hwork:"))
}

/// The code a line shows.
fn code_in(line: &str) -> String { line.split_whitespace().find(|w| w.len() == 10 && w.as_bytes()[4] == b'-').unwrap().trim_end_matches(':').to_string() }

fn ask(served: &Served, path: &str, key: Option<&str>, body: serde_json::Value) -> (u16, serde_json::Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.post(&format!("{}{path}", served.url));
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    let mut r = r.send(body.to_string()).unwrap();
    (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap_or_default())
}

/// superci-host, with a SuperCI's folder of its own: serving says there which folder this computer serves from, and the
/// one of whoever runs these tests is for their own.
fn program() -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.env("SUPERCI_HOME", temp("home"));
    c
}

fn temp(what: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("superci-host-{what}-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A file that says a computer has much room and memory, whatever the one this runs on has (`SUPERCI_HOST_FREE`).
fn roomy(folder: &std::path::Path) -> String { let f = folder.join("free"); std::fs::write(&f, "900").unwrap(); f.display().to_string() }

fn host(args: &[&str]) -> std::process::Output { program().args(args).output().unwrap() }

/// Approves a code as a person signed in does: with a device key, into the runner of computers (see `with_computers`).
fn approve(served: &Served, code: &str) {
    let (status, said) = ask(served, "/hosts/approve", Some(&served.key), serde_json::json!({ "code": code, "runner": "computers" }));
    assert_eq!(status, 200, "{said}");
}

/// A control plane whose CI has a runner of computers, `computers`, the only one in its order (its own containers off).
fn with_computers() -> Served {
    serve(|c| {
        c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("computers"), superci_core::plane::Pool { off: true, ..superci_core::plane::Pool::of("cloudflare") }];
    })
}

/// A stand-in for a job's VM (`SUPERCI_HOST_VM`): it keeps the work it is given beside itself (`<it>.<name>.work`),
/// and runs until `<it>.<name>.done` is there (then says in its folder that its job used at most 2 GB, as a VM's init
/// does), or for ever.
fn vm(dir: &std::path::Path, ends: bool) -> String {
    let at = dir.join(if ends { "vm" } else { "forever" });
    let wait = if ends { r#"while [ ! -e "$0.$1.done" ]; do sleep 0.05; done; echo 2048 > "$2/peak_mb""# } else { "while :; do sleep 0.05; done" };
    std::fs::write(&at, format!("#!/bin/sh\ncat > \"$0.$1.work\"\n{wait}\n")).unwrap();
    #[cfg(unix)] std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    at.display().to_string()
}

#[test]
fn each_job_runs_in_a_vm_of_its_own_taken_from_the_control_plane_and_ended_when_its_job_is() {
    let served = with_computers();
    served.connect_github();
    let folder = temp("vms");
    let program = vm(&folder, true);
    // (Its machine said to let no VM start VMs, whatever the machine running this test lets: no nested-virt jobs.)
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("nested"), "N\n").unwrap();
    let nested = folder.join("nested").display().to_string();
    let (mut child, rx) = serving_with(&served, &folder, &["--jobs=2", "--cpus=1", "--memory-gb=4"], &[("SUPERCI_HOST_VM", &program), ("SUPERCI_HOST_NESTED", &nested), ("SUPERCI_HOST_FREE", &roomy(&folder))]);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    line_with(&rx, "This computer is");
    // Its room said: two jobs, each at most 1 CPU and 4 GB.
    let room_for_two = || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while served.store.under("host:").first().is_none_or(|(_, h)| h["room"]["jobs"] != 2) { assert!(std::time::Instant::now() < end, "no room said"); std::thread::sleep(std::time::Duration::from_millis(20)) }
    };
    room_for_two();
    let host = &served.store.under("host:")[0].1;
    let room = &host["room"];
    // Jobs share half the machine's memory. On a small runner that can be less than the requested 4 GB.
    let available = host["machine"]["memory_mb"].as_u64().unwrap() / 2;
    assert_eq!(room["memory_mb"], available);
    assert!(room["job_cpus"] == 1 && room["job_memory_mb"] == available.min(4096) && room["job_disk_gb"] == 60, "{room}");
    // (A Mac's own chip says it, which nothing stands in for.)
    assert!(room.get("nested_virt").is_none() || cfg!(target_os = "macos"), "{room}");

    // A job: its VM started with its runner's config; it ends, and the computer is told to end its VM.
    let label = if cfg!(target_arch = "aarch64") { "superci/arch=arm64" } else { "superci" };
    let (id, q) = served.github.queue("build", label, served.now_ms());
    served.webhook(q);
    let started = line_seen(&rx, "started.", &served);
    let name = started.trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    // (Once its stand-in has written all it was given.)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let work = loop {
        if let Some(w) = std::fs::read_to_string(format!("{program}.{name}.work")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) { break w }
        assert!(std::time::Instant::now() < end, "no work written");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert!(work["jit"].is_string() && work["max_minutes"] == 360 && work["title"] == "build" && work["repo"].as_str().is_some_and(|r| !r.is_empty()), "{work}");
    // (Its architecture said: an x64 one, on a Mac with Apple silicon, runs on its x64 jobs' disk by Rosetta.)
    assert_eq!(work["arch"], if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }, "{work}");
    // Its status, for this computer's app: on, the job running with its repository and job.
    let status = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(folder.join("status.json")).unwrap_or_default()).unwrap_or_default();
    let until = |what: &str, ok: &dyn Fn(&serde_json::Value) -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ok(&status()) { assert!(std::time::Instant::now() < end, "its status not {what}: {}", status()); std::thread::sleep(std::time::Duration::from_millis(20)) }
    };
    until("running it", &|s| s["state"] == "on" && s["joins"][0]["runner"] == "computers" && s["running"][0]["runner"] == "computers" && s["running"][0]["name"] == name.as_str() && s["running"][0]["title"] == "build" && s["running"][0]["os"] == "linux");
    served.webhook(served.github.start(id));
    served.webhook(served.github.finish(id, "success", "done", served.now_ms()));
    assert_eq!(line_with(&rx, "stopped."), format!("Job {name} stopped."));

    // Another, whose VM ends by itself (once the computer says its room is back: a job placed before waits for the
    // next sweep).
    room_for_two();
    let (id, q) = served.github.queue("lint", label, served.now_ms());
    served.webhook(q);
    let name = line_seen(&rx, "started.", &served).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    std::fs::write(format!("{program}.{name}.done"), "").unwrap();
    assert_eq!(line_with(&rx, "ended."), format!("Job {name} ended."));
    // The most memory it used, as its VM said: told its CI, kept with the job.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while served.store.under("peak:") != vec![(format!("peak:{id}"), serde_json::json!(2048))] { assert!(std::time::Instant::now() < end, "no peak kept: {:?}", served.store.under("peak:")); std::thread::sleep(std::time::Duration::from_millis(20)) }
    // Paused from its app (a file in its folder): no room said, with why, until it is gone.
    std::fs::write(folder.join("paused"), "").unwrap();
    until("paused", &|s| s["state"] == "paused" && s["room"]["jobs"] == 0);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while served.store.under("host:").first().is_none_or(|(_, h)| h["room"]["jobs"] != 0 || !h["room"]["notes"][0].as_str().is_some_and(|n| n.starts_with("Paused"))) { assert!(std::time::Instant::now() < end, "not paused"); std::thread::sleep(std::time::Duration::from_millis(20)) }
    std::fs::remove_file(folder.join("paused")).unwrap();
    until("on again", &|s| s["state"] == "on");
    room_for_two();
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn a_computer_ends_a_vm_at_its_jobs_longest_time_or_when_told_says_one_it_cannot_start_and_ends_all_when_taken_out() {
    let dir = temp("edges");
    let forever = vm(&dir, false);
    let (plane, asked) = scripted(vec![
        Some((200, r#"{"work":[{"name":"a","work":{"jit":"x","max_minutes":0},"cpu":2,"ram_gb":4}],"stop":["nothere"]}"#)),
        Some((200, r#"{"work":[{"name":"b","work":{"jit":"y"},"cpu":1,"ram_gb":1}]}"#)),
        Some((200, r#"{"stop":["b"]}"#)),
        Some((200, r#"{"work":[{"name":"c","work":{}}]}"#)),
        Some((401, REMOVED))]);
    let folder = temp("longest");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display()), "--jobs=2", "--cpus=4", "--memory-gb=8"], &[("SUPERCI_HOST_VM", &forever), ("SUPERCI_HOST_FREE", &roomy(&folder))]);
    assert!(code == Some(1) && said.contains("Job a started.\nJob a ended.\nJob b started.\nJob b stopped.\nJob c started.") && !said.contains("nothere") && said.contains("removed from the CI"), "{said}");
    let asked = asked.join().unwrap();
    // What it says it has and runs, each time.
    let body = |n: usize| -> serde_json::Value { serde_json::from_str(asked[n].split("\r\n\r\n").nth(1).unwrap()).unwrap() };
    assert!(body(0)["version"] == env!("CARGO_PKG_VERSION") && body(0)["running"] == serde_json::json!([]) && body(0)["room"]["jobs"] == 2 && body(2)["running"] == serde_json::json!(["b"]) && body(2)["room"]["jobs"] == 1, "{asked:?}");

    // No VM to run it in (none yet in this build without a stand-in), or one that cannot start: said, not run.
    for (envs, why) in [(vec![], "Job a not started: this computer has no VM to run it in yet."), (vec![("SUPERCI_HOST_VM", "/nowhere/vm")], "Job a not started: ")] {
        let (plane, _) = scripted(vec![Some((200, r#"{"work":[{"name":"a","work":{}}]}"#)), Some((401, REMOVED))]);
        let folder = temp("novm");
        std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
        let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &envs);
        assert!(code == Some(1) && said.contains(why) && !said.contains("Job a started"), "{said}");
    }

    // A name that is no folder of its own here: not started.
    // (On a Mac, with a stand-in: no macOS jobs unless said.)
    let (plane, asked) = scripted(vec![Some((200, r#"{"work":[{"name":".x","work":{}},{"name":"a/b","work":{}},{"name":"","work":{}}]}"#)), Some((401, REMOVED))]);
    let folder = temp("badname");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[("SUPERCI_HOST_VM", &forever), ("SUPERCI_HOST_OS", "macos"), ("SUPERCI_HOST_FREE", &roomy(&folder))]);
    let room: serde_json::Value = serde_json::from_str(asked.join().unwrap()[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(room["room"]["jobs"] == 2 && room["room"].get("macos_jobs").is_none(), "{room}");
    assert!(code == Some(1) && said.matches("not started: its name is not one this computer takes.").count() == 3 && !said.contains("started.\n"), "{said}");
}

/// A computer joined to two CIs (two companies, say, each taken as hostile to the other): each told only of its own
/// jobs and caches, its stops and clears reaching only its own (a job of the same name included); the newest version
/// of theirs moved to (by its numbers: 9.9.10-rc.1 after 9.9.9); what a CI left goes with it.
#[test]
fn a_computer_in_two_cis_keeps_each_ones_jobs_and_caches_apart() {
    let dir = temp("two");
    let forever = vm(&dir, false);
    let (a, asked_a) = scripted(vec![Some((200, r#"{"work":[{"name":"x","work":{},"cpu":1,"ram_gb":1}]}"#)), Some((200, "{}")), Some((200, r#"{"clear":true,"version":"9.9.10-rc.1"}"#)), Some((200, r#"{"version":"9.9.10-rc.1"}"#)), Some((401, REMOVED))]);
    let (b, asked_b) = scripted(vec![Some((200, r#"{"work":[{"name":"x","work":{},"cpu":1,"ram_gb":1}]}"#)), Some((200, r#"{"stop":["x"]}"#)), Some((200, r#"{"version":"9.9.9"}"#)), Some((200, r#"{"version":"9.9.9"}"#)), Some((401, REMOVED))]);
    let folder = temp("two-folder");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": a, "host": "haaa", "runner": "a-ci", "key": "superci_host_a" }, { "plane": b, "host": "hbbb", "runner": "b-ci", "key": "superci_host_b" }] }).to_string()).unwrap();
    for (d, bytes) in [("cache/haaa", 10_000), ("cache/hbbb", 50_000), ("cache/hgone", 1), ("registry/hgone", 1)] {
        std::fs::create_dir_all(folder.join(d)).unwrap();
        std::fs::write(folder.join(d).join("f"), vec![1u8; bytes]).unwrap();
    }
    std::fs::write(folder.join("cache/stray"), "x").unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display()), "--jobs=2"], &[("SUPERCI_HOST_VM", &forever), ("SUPERCI_HOST_RELEASES", "http://127.0.0.1:9")]);
    assert!(code == Some(1) && said.matches("Job x started.").count() == 2 && said.matches("Job x stopped.").count() == 1 && said.contains("The caches of a-ci are cleared, as asked."), "{said}");
    // (A release candidate of a later version is newer than the release before it, by its numbers.)
    let first = |v: &str| said.find(&format!("Updating to {v}, as the newest of its control planes."));
    assert!(first("9.9.10-rc.1").is_some() && first("9.9.9").is_none() && said.contains("removed from its CIs"), "{said}");
    let bodies = |asked: Vec<String>, key: &str| -> Vec<serde_json::Value> {
        assert!(asked.iter().all(|a| a.contains(&format!("authorization: Bearer {key}"))), "{asked:?}");
        asked.iter().map(|a| serde_json::from_str(a.split("\r\n\r\n").nth(1).unwrap()).unwrap()).collect()
    };
    let (a, b) = (bodies(asked_a.join().unwrap(), "superci_host_a"), bodies(asked_b.join().unwrap(), "superci_host_b"));
    // (b's stop of its x: a's x runs on; each told only of its own.)
    assert!(a[1]["running"] == serde_json::json!(["x"]) && a[2]["running"] == serde_json::json!(["x"]) && b[1]["running"] == serde_json::json!(["x"]) && b[2]["running"] == serde_json::json!([]), "{a:?} {b:?}");
    // (Each one's caches its own: a's cleared, b's kept.)
    let caches = |v: &serde_json::Value| v["stored"]["caches"].as_u64().unwrap();
    assert!((10_000..50_000).contains(&caches(&a[0])) && caches(&b[0]) >= 50_000 && caches(&b[3]) >= 50_000, "{a:?} {b:?}");
    // (What CIs no longer joined left, gone; and at the end, all.)
    assert!(!folder.join("cache/hgone").exists() && !folder.join("cache/stray").exists() && !folder.join("cache/hbbb").exists() && !folder.join("registry/hgone").exists() && !folder.join("host.json").exists());
}

#[test]
fn the_host_reports_the_shared_budget_and_caps_each_job_at_it() {
    let folder = temp("shared-budget");
    let (plane, asked) = scripted(vec![Some((401, REMOVED))]);
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display()), "--github-sizing=true", "--total-cpus=1", "--total-memory-gb=1", "--cpus=4", "--memory-gb=8"], &[("SUPERCI_HOST_VM", "/nowhere/vm")]);
    assert!(code == Some(1) && said.contains("removed from the CI"), "{said}");
    let requests = asked.join().unwrap();
    let hello: serde_json::Value = serde_json::from_str(requests[0].split_once("\r\n\r\n").unwrap().1).unwrap();
    let room = &hello["room"];
    assert_eq!(room["github_sizing"], true);
    assert!(room["cpus"] == 1 && room["job_cpus"] == 1 && room["memory_mb"] == 1024 && room["job_memory_mb"] == 1024, "{room}");
}

#[test]
fn shared_disk_counts_running_jobs_before_they_write_and_releases_their_space() {
    let folder = temp("disk-budget");
    let forever = vm(&folder, false);
    let (plane, asked) = scripted(vec![
        Some((200, r#"{"work":[{"name":"linux","disk_gb":20,"work":{}},{"name":"mac","work":{"os":"macos"}},{"name":"extra","disk_gb":1,"work":{}}]}"#)),
        Some((200, r#"{"stop":["linux"]}"#)),
        Some((200, r#"{"stop":["mac"]}"#)),
        Some((401, REMOVED))]);
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let free = folder.join("free");
    std::fs::write(&free, "180").unwrap();
    let (_, said) = ended(&["serve", &format!("--folder={}", folder.display()), "--jobs=8", "--disk-gb=20", "--total-disk-gb=120"],
        &[("SUPERCI_HOST_VM", &forever), ("SUPERCI_HOST_FREE", free.to_str().unwrap())]);
    assert!(said.contains("Job extra not started") && !said.contains("Job extra started"), "{said}");
    let rooms = asked.join().unwrap().into_iter().map(|r| {
        let body: serde_json::Value = serde_json::from_str(r.split_once("\r\n\r\n").unwrap().1).unwrap();
        let room = &body["room"];
        (room["disk_budget"]["left_gb"].as_u64().unwrap(), room["jobs"].as_u64().unwrap())
    }).collect::<Vec<_>>();
    assert_eq!(rooms, [(120, 6), (0, 0), (20, 1), (120, 6)]);
}

/// Disks that grow (`--disk-grow-gb`): a job is counted at what it is promised, what it has not used of that stays its
/// own, and with too little left on the computer the job furthest past it is stopped, its control plane told why.
#[test]
fn a_job_past_its_promised_disk_is_stopped_when_the_computer_is_short_of_it() {
    let folder = temp("disk-grows");
    let forever = vm(&folder, false);
    let free = folder.join("free");
    std::fs::write(&free, "100").unwrap();
    // Their disks, as their VMs would have made and filled them, and the computer nearly full: all while its second ask
    // waits for its answer, so that each round after it finds them so.
    let (at, full) = (folder.clone(), free.clone());
    let fill = move |ask: usize| if ask == 1 {
        for (name, gb, mb) in [("small", 60, 1), ("over", 60, 2), ("most", 60, 8), ("fixed", 1, 16)] {
            use std::io::Write;
            let mut f = std::fs::File::create(at.join("jobs").join(format!("habc-{name}")).join("own.raw")).unwrap();
            f.write_all(&vec![1; mb << 20]).unwrap();
            f.set_len(gb << 30).unwrap();
            f.sync_all().unwrap();
        }
        std::fs::write(&full, "9").unwrap();
    };
    let (plane, asked) = scripted_as(vec![
        Some((200, r#"{"work":[{"name":"small","disk_gb":14,"work":{}},{"name":"over","disk_gb":0,"work":{}},{"name":"most","disk_gb":0,"work":{}},{"name":"fixed","disk_gb":1,"work":{}}]}"#)),
        Some((200, "{}")), Some((200, "{}")), Some((200, "{}")), Some((401, REMOVED))], fill);
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (_, said) = ended(&["serve", &format!("--folder={}", folder.display()), "--jobs=8", "--disk-gb=14", "--disk-grow-gb=60"],
        &[("SUPERCI_HOST_VM", &forever), ("SUPERCI_HOST_FREE", free.to_str().unwrap())]);
    // (Those past what they were promised, the furthest first; never one within it, or one whose disk does not grow.)
    let stopped = said.lines().filter_map(|l| l.strip_prefix("Job ")?.split_once(" stopped: ")).map(|(n, _)| n).collect::<Vec<_>>();
    assert_eq!(stopped, ["most", "over"], "{said}");
    let bodies: Vec<serde_json::Value> = asked.join().unwrap().iter().map(|r| serde_json::from_str(r.split_once("\r\n\r\n").unwrap().1).unwrap()).collect();
    assert!(bodies[0]["room"]["job_disk_gb"] == 14 && bodies[0]["room"]["disk_most_gb"] == 60 && bodies[0]["room"]["jobs"] == 8 && bodies[0]["room"]["disk_budget"].is_null(), "{}", bodies[0]);
    let told: Vec<&serde_json::Value> = bodies.iter().flat_map(|b| b["said"].as_array().into_iter().flatten()).collect();
    assert!(told.len() == 2 && told[0]["name"] == "most" && told[0]["over"] == true && told[0]["log"].as_str().unwrap().contains("this computer had 9 GB of disk left, and the job had used 1 GB, past the 0 GB it is promised"), "{told:?}");
    let log = std::fs::read_dir(folder.join("logs")).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().contains("most")).expect("its log");
    assert!(std::fs::read_to_string(log).unwrap().contains("SuperCI stopped this job:"));
}

#[test]
fn shared_disk_survives_restarting_the_service_with_jobs_from_an_older_version() {
    let folder = temp("disk-adopt");
    let (plane, asked) = scripted(vec![Some((401, REMOVED))]);
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let mut children = vec![];
    for (name, macos) in [("linux", false), ("mac", true)] {
        let dir = folder.join("jobs").join(format!("habc-{name}"));
        std::fs::create_dir_all(&dir).unwrap();
        let job = locked_job(&dir);
        std::fs::write(dir.join("state.json"), serde_json::json!({ "name": name, "host": "habc", "pid": job.id(), "cpu": 1, "memory_mb": 1024, "until_ms": 4102444800000u64, "version": "0.23.5", "macos": macos }).to_string()).unwrap();
        // (One of them with a disk that grows: charged what it is promised.)
        std::fs::write(dir.join("job.json"), if macos { r#"{"disk_gb":20}"# } else { r#"{"disk_gb":60,"disk_promised_gb":20}"# }).unwrap();
        children.push(job);
    }
    let _ = ended(&["serve", &format!("--folder={}", folder.display()), "--total-disk-gb=135"], &[("SUPERCI_HOST_VM", "/nowhere")]);
    for mut child in children { let _ = child.kill(); let _ = child.wait(); }
    let requests = asked.join().unwrap();
    let hello: serde_json::Value = serde_json::from_str(requests[0].split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(hello["room"]["disk_budget"]["left_gb"], 15, "{hello}");
}

#[test]
fn its_room_is_a_number_of_each_within_what_a_computer_has() {
    let folder = temp("give");
    for flag in ["--jobs=0", "--cpus=x", "--memory-gb=99999", "--disk-gb=0", "--total-cpus=0", "--total-memory-gb=x", "--total-disk-gb=0", "--disk-grow-gb=0", "--cache-gb=0"] {
        let o = program().args(["serve", "--plane=https://a.example", &format!("--folder={}", folder.display()), flag]).output().unwrap();
        let name = flag.trim_start_matches("--").split('=').next().unwrap();
        assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains(&format!("--{name} is a number from 1 to")), "{o:?}");
    }
    // macOS jobs: on a Mac alone (here a Linux computer taken for one), Apple's two at once at most, one unless said.
    let mac = |flags: &[&str], os: &str| program().args(["serve", "--plane=http://127.0.0.1:9", &format!("--folder={}", folder.display())]).args(flags).env("SUPERCI_HOST_OS", os).env_remove("SUPERCI_HOST_VM").output().unwrap();
    for (flags, os, code, why) in [(&["--macos-jobs=1"][..], "linux", 2, "--macos-jobs is for Macs."), (&["--macos-jobs=3"], "macos", 2, "--macos-jobs is 0, 1 or 2"), (&[], "macos", 1, "did not answer")] {
        // (A Mac this runs on is never taken for another system.)
        if cfg!(target_os = "macos") && os == "linux" { continue }
        let o = mac(flags, os);
        assert!(o.status.code() == Some(code) && String::from_utf8_lossy(&o.stderr).contains(why), "{flags:?} {os}: {o:?}");
    }
    // x64 jobs by Rosetta: on a Mac with Apple silicon alone (this computer taken for an arm64 or an x64 one,
    // `SUPERCI_HOST_ARCH`).
    let apple = |flags: &[&str], os: &str, arm: bool| program().args(["serve", "--plane=http://127.0.0.1:9", &format!("--folder={}", folder.display())])
        .args(if os == "macos" { &["--macos-jobs=0"][..] } else { &[] }).args(flags).env("SUPERCI_HOST_OS", os).env("SUPERCI_HOST_ARCH", if arm { "arm64" } else { "x64" }).env_remove("SUPERCI_HOST_VM").output().unwrap();
    for (flags, os, arm, code, why) in [(&["--x64-jobs=true"][..], "linux", true, 2, "--x64-jobs is for Macs with Apple silicon."), (&["--x64-jobs=yes"], "macos", true, 2, "--x64-jobs is true or false."),
        (&["--x64-jobs=true"], "macos", true, 1, "did not answer"), (&["--x64-jobs=false"], "linux", false, 1, "did not answer"),
        (&["--x64-jobs=true"], "macos", false, 2, "--x64-jobs is for Macs with Apple silicon: this one runs x64 jobs as they are.")] {
        if cfg!(target_os = "macos") && os == "linux" { continue }
        let o = apple(flags, os, arm);
        assert!(o.status.code() == Some(code) && String::from_utf8_lossy(&o.stderr).contains(why), "{flags:?} {os} {arm}: {o:?}");
    }
    // (Its x64 jobs' disk, made apart: asked for only on an arm64 computer.)
    let o = program().args(["disk", &format!("--folder={}", folder.display()), "--arch=x64"]).env("SUPERCI_HOST_ARCH", "x64").output().unwrap();
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("--arch is x64, on an arm64 computer."), "{o:?}");
}

#[test]
fn a_computer_joins_keeps_its_key_for_its_owner_and_stops_when_taken_out() {
    let served = with_computers();
    let folder = temp("join");
    let (mut child, rx) = serving(&served, &folder, &[]);
    let code = code_in(&line_with(&rx, "Approve this computer"));
    approve(&served, &code);
    let joined = line_with(&rx, "This computer is");
    assert!(joined.contains("in computers") && joined.contains(&served.url), "{joined}");
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("host.json")).unwrap()).unwrap();
    let kept = &kept["joins"][0];
    let key = kept["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("superci_host_") && kept["runner"] == "computers", "{kept}");
    #[cfg(unix)] assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(folder.join("host.json")).unwrap().permissions()) & 0o777, 0o600);
    let id = kept["host"].as_str().unwrap().to_string();

    // Started again, it is the same computer (no new code); for another control plane, it joins that one too (here
    // one that does not answer: the one it joined kept).
    let _ = child.kill();
    let (mut again, rx) = serving(&served, &folder, &[]);
    assert!(line_with(&rx, "This computer is").contains(&id));
    let other = host(&["serve", "--plane=http://127.0.0.1:9", &format!("--folder={}", folder.display())]);
    assert!(other.status.code() == Some(1) && String::from_utf8_lossy(&other.stderr).contains("did not answer"), "{other:?}");
    assert!(std::fs::read_to_string(folder.join("host.json")).unwrap().contains(&id));

    // Taken out: its key ends, and the computer forgets it.
    let (status, _) = superci_testkit_delete(&served, &id);
    assert_eq!(status, 200);
    assert!(line_with(&rx, "removed from the CI").contains("forgotten"));
    assert!(!again.wait().unwrap().success() && !folder.join("host.json").exists());
}

fn superci_testkit_delete(served: &Served, id: &str) -> (u16, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.delete(&format!("{}/hosts/{id}", served.url)).header("authorization", &format!("Bearer {}", served.key)).call().unwrap();
    (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
}

#[test]
fn serve_says_what_it_needs_and_waits_out_a_control_plane_that_does_not_answer() {
    let served = serve(|_| {});
    let folder = temp("wait");
    // No control plane named, nor kept.
    let none = program().args(["serve", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!none.status.success() && String::from_utf8_lossy(&none.stderr).contains("Say which control plane"), "{none:?}");
    let plain = program().args(["serve", "--plane=ftp://x", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!plain.status.success() && String::from_utf8_lossy(&plain.stderr).contains("--plane is the control plane's address"), "{plain:?}");
    // One that is not there.
    let gone = program().args(["serve", "--plane=http://127.0.0.1:9", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!gone.status.success() && String::from_utf8_lossy(&gone.stderr).contains("did not answer"), "{gone:?}");
    // A code whose ten minutes end while it waits.
    let (mut child, rx) = serving(&served, &folder, &[]);
    line_with(&rx, "Approve this computer");
    served.later(10 * 60_000);
    assert!(line_with(&rx, "ask for another").contains("superci-host serve"));
    assert!(!child.wait().unwrap().success());
}

#[test]
fn it_says_its_version_and_help_and_refuses_what_is_no_command() {
    let v = host(&["--version"]);
    assert!(v.status.success() && String::from_utf8_lossy(&v.stdout).starts_with("superci-host "));
    for args in [&[][..], &["help"]] {
        let h = host(args);
        assert!(h.status.success() && String::from_utf8_lossy(&h.stdout).contains("superci-host serve [--plane=URL]"));
    }
    let no = host(&["frobnicate"]);
    assert!(no.status.code() == Some(2) && String::from_utf8_lossy(&no.stderr).contains("No command frobnicate"));
    // Its own commands without the folder they work in.
    for (args, why) in [(&["disk"][..], "Say the folder"), (&["job"], "Say the job's folder")] {
        let o = host(args);
        assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains(why), "{args:?}: {o:?}");
    }
    // (macOS jobs' image is made on a Mac alone: elsewhere the word is refused, saying so.)
    if cfg!(not(target_os = "macos")) {
        let mac = host(&["macos", "--folder=nowhere"]);
        assert!(mac.status.code() == Some(2) && String::from_utf8_lossy(&mac.stderr).contains("on a Mac only"));
    }
}

/// A control plane that answers as `script` says, one connection each, in turn (`None`: the connection dropped with
/// no answer), then no more connections. What each request was is given back, in turn.
/// What a control plane answers a computer it removed.
const REMOVED: &str = r#"{"error":"removed","removed":true}"#;

fn scripted(script: Vec<Option<(u16, &'static str)>>) -> (String, std::thread::JoinHandle<Vec<String>>) { scripted_as(script, |_| {}) }

/// The same, `before` run with each ask's number (from 0) before it is answered.
fn scripted_as(script: Vec<Option<(u16, &'static str)>>, before: impl Fn(usize) + Send + 'static) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let asked = std::thread::spawn(move || {
        let mut asked = vec![];
        for (n, answer) in script.into_iter().enumerate() {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = vec![];
            let mut buf = [0u8; 4096];
            // (The head, then its body as long as it says.)
            while let Ok(n) = s.read(&mut buf) {
                if n == 0 { break }
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                    if body.len() >= len { break }
                }
            }
            asked.push(String::from_utf8_lossy(&got).to_string());
            before(n);
            if let Some((status, body)) = answer {
                let _ = s.write_all(format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        }
        asked
    });
    (url, asked)
}

/// `superci-host` run to its end, asking every 20 ms: how it ended and what it said.
fn ended(args: &[&str], envs: &[(&str, &str)]) -> (Option<i32>, String) {
    let o = program().args(args).env("SUPERCI_HOST_EVERY_MS", "20").env("SUPERCI_HOST_KIT", "/nowhere").envs(ubuntu().iter().map(|(k, v)| (*k, v.as_str()))).envs(envs.iter().copied()).output().unwrap();
    (o.status.code(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
}

#[test]
fn a_join_waits_through_a_control_plane_that_drops_a_question_and_ends_when_its_code_is_gone() {
    let (plane, asked) = scripted(vec![Some((200, r#"{"code":"BCDF-GHJK","device":"d1","poll_s":0}"#)), None, Some((202, r#"{"waiting":true}"#)), Some((404, r#"{"error":"This code was used: ask for another."}"#))]);
    let folder = temp("gone");
    // (Its address as `localhost`, as a control plane served on this computer may be given.)
    let plane = plane.replace("127.0.0.1", "localhost");
    let (code, said) = ended(&["serve", &format!("--plane={plane}"), &format!("--folder={}", folder.display())], &[]);
    assert!(code == Some(1) && said.contains("Approve this computer with the code BCDF-GHJK") && said.contains("This code was used: ask for another. Run `superci-host serve` again"), "{said}");
    // Named by its own host name, with what it has.
    let asked = asked.join().unwrap();
    let hostname = String::from_utf8_lossy(&Command::new("hostname").output().unwrap().stdout).trim().to_string();
    assert!(asked[0].starts_with("POST /hosts/join ") && asked[0].contains(&format!(r#""name":"{}""#, hostname.chars().take(64).collect::<String>())) && asked[0].contains(r#""os":"linux""#) || cfg!(target_os = "macos"), "{}", asked[0]);
    assert!(asked[1..].iter().all(|a| a.starts_with("POST /hosts/join/poll ") && a.contains(r#""device":"d1""#)));
    assert!(!folder.join("host.json").exists());
    // (`join`, which the apps start, names no command to run: a button of theirs asks for another code.)
    let (plane, asked) = scripted(vec![Some((200, r#"{"code":"BCDF-GHJK","device":"d1","poll_s":0}"#)), Some((404, r#"{"error":"This code was used: ask for another"}"#))]);
    let (code, said) = ended(&["join", &format!("--plane={plane}"), &format!("--folder={}", temp("gone-app").display())], &[]);
    assert!(code == Some(1) && said.trim_end().ends_with("This code was used: ask for another."), "{said}");
    asked.join().unwrap();
}

#[test]
fn join_alone_shows_its_code_for_its_app_keeps_its_key_and_ends() {
    let served = with_computers();
    let folder = temp("join");
    let mut c = program();
    c.args(["join", &format!("--plane={}", served.url), "--name=office-mini", &format!("--folder={}", folder.display())]).env("SUPERCI_HOST_EVERY_MS", "50").stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = c.spawn().unwrap();
    // (Its code, as its app reads it.)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let code = loop {
        let s: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("joining.json")).unwrap_or_default()).unwrap_or_default();
        if s["state"] == "joining" { assert_eq!(s["plane"], served.url.as_str()); break s["code"].as_str().unwrap().to_string() }
        assert!(std::time::Instant::now() < end, "no code for its app");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    approve(&served, &code);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("in computers."), "{out:?}");
    assert!(!folder.join("joining.json").exists() && std::fs::read_to_string(folder.join("host.json")).unwrap().contains(r#""runner":"computers""#));
    // Joined: again to its control plane, it is that computer still; another is joined beside it (here one that does
    // not answer: the one joined kept); and an address that is none.
    let again = host(&["join", &format!("--plane={}/", served.url), &format!("--folder={}", folder.display())]);
    assert!(again.status.success() && String::from_utf8_lossy(&again.stdout).contains("in computers already."), "{again:?}");
    let other = host(&["join", "--plane=https://127.0.0.1:9", &format!("--folder={}", folder.display())]);
    assert!(other.status.code() == Some(1) && String::from_utf8_lossy(&other.stderr).contains("did not answer"), "{other:?}");
    assert!(std::fs::read_to_string(folder.join("host.json")).unwrap().contains(served.url.as_str()));
    let none = host(&["join", "--plane=ftp://x", &format!("--folder={}", temp("join-none").display())]);
    assert!(none.status.code() == Some(2) && String::from_utf8_lossy(&none.stderr).contains("--plane is"), "{none:?}");
    // (And none said at all.)
    let unsaid = host(&["join", &format!("--folder={}", temp("join-unsaid").display())]);
    assert!(unsaid.status.code() == Some(2) && String::from_utf8_lossy(&unsaid.stderr).contains("--plane is the control plane's address"), "{unsaid:?}");
    // Addresses a control plane may have: https, or this computer's own by name (none answers here).
    for plane in ["https://127.0.0.1:9", "http://localhost:9"] {
        let o = host(&["join", &format!("--plane={plane}"), &format!("--folder={}", temp("join-at").display())]);
        assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("did not answer"), "{plane}: {o:?}");
    }
    // A join refused: why, for its app.
    let gone = temp("join-gone");
    let refused = host(&["join", "--plane=http://127.0.0.1:9", &format!("--folder={}", gone.display())]);
    let s: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(gone.join("joining.json")).unwrap()).unwrap();
    assert!(refused.status.code() == Some(1) && s["state"] == "failed" && s["said"].as_str().is_some_and(|e| e.contains("did not answer")), "{refused:?} {s}");
}

/// A computer served from a folder of its own: found there again by commands that name none (as its app's); a second
/// serve of that folder waits for the first to end.
#[test]
fn a_folder_served_from_is_found_again_and_served_by_one_at_a_time() {
    let served = with_computers();
    let folder = temp("served-at");
    let (mut first, rx) = serving(&served, &folder, &[]);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    line_with(&rx, "This computer is");
    let (mut second, rx2) = serving(&served, &folder, &[]);
    line_with(&rx2, "Another superci-host serves from");
    let _ = first.kill();
    let _ = first.wait();
    line_with(&rx2, "This computer is");
    let _ = second.kill();
    let _ = second.wait();
    // (Its folder named nowhere: the one it served from, kept in SuperCI's folder.)
    let o = program().args(["join", &format!("--plane={}", served.url)]).env("SUPERCI_HOME", folder.join("home")).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("already"), "{o:?}");
    // (One no longer joined there: not.)
    std::fs::remove_file(folder.join("host.json")).unwrap();
    let o = program().args(["service", "create"]).env("SUPERCI_HOME", folder.join("home")).env("HOME", folder.join("home")).output().unwrap();
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("Join this computer first"), "{o:?}");
}

/// Joined beside a serve running (a second CI, from its app or a terminal): the serve running asks that one for jobs
/// too; leaving one of several is said by its address, and leaves the other.
#[test]
fn a_second_ci_joined_beside_a_serve_is_served_by_it_and_left_alone() {
    let (one, two) = (with_computers(), with_computers());
    let folder = temp("second");
    let (mut first, rx) = serving(&one, &folder, &[]);
    approve(&one, &code_in(&line_with(&rx, "Approve this computer")));
    line_with(&rx, "This computer is");
    let (mut second, rx2) = serving(&two, &folder, &[]);
    approve(&two, &code_in(&line_with(&rx2, "Approve this computer")));
    assert!(line_with(&rx2, "serves it too").contains(&format!("the superci-host serving from {} serves it too", folder.display())));
    assert!(second.wait().unwrap().success());
    // (Each control plane hears from it, as its own computer.)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while two.store.under("host:").first().is_none_or(|(_, h)| h["room"].is_null()) { assert!(std::time::Instant::now() < end, "not served: {:?}", two.store.under("host:")); std::thread::sleep(std::time::Duration::from_millis(20)) }
    // (Its status, written once each round: both, from the round after.)
    let status = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(folder.join("status.json")).unwrap_or_default()).unwrap_or_default();
    while status()["joins"].as_array().map(Vec::len) != Some(2) { assert!(std::time::Instant::now() < end, "{}", status()); std::thread::sleep(std::time::Duration::from_millis(20)) }
    // (A job of each CI running here: leaving one ends its job alone.)
    let joined: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("host.json")).unwrap()).unwrap();
    let id_of = |url: &str| joined["joins"].as_array().unwrap().iter().find(|k| k["plane"] == url).unwrap()["host"].as_str().unwrap().to_string();
    let mut jobs = vec![];
    for (url, name) in [(&one.url, "kept"), (&two.url, "left")] {
        let dir = folder.join("jobs").join(format!("{}-{name}", id_of(url)));
        std::fs::create_dir_all(&dir).unwrap();
        let job = locked_job(&dir);
        std::fs::write(dir.join("state.json"), serde_json::json!({ "name": name, "host": id_of(url), "pid": job.id(), "cpu": 1, "memory_mb": 1024, "until_ms": 0, "version": "0" }).to_string()).unwrap();
        jobs.push(job);
    }
    // Several joined, none named: which to leave is asked; one named is left, the other kept.
    let delete = |more: &[&str]| program().args(["delete", &format!("--folder={}", folder.display())]).args(more).env("HOME", temp("second-home")).output().unwrap();
    let o = delete(&["--confirm"]);
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("joined several CIs: say which") && String::from_utf8_lossy(&o.stderr).contains(&two.url), "{o:?}");
    let o = delete(&["--plane=https://nowhere.example", "--confirm"]);
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("did not join the CI at https://nowhere.example"), "{o:?}");
    let o = delete(&[&format!("--plane={}", two.url)]);
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("Add --confirm."), "{o:?}");
    let o = delete(&[&format!("--plane={}", two.url), "--confirm"]);
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(o.status.success() && said.contains(&format!("This computer is out of the CI at {}.", two.url)) && said.contains("Job left ended.") && !said.contains("Job kept"), "{o:?}");
    assert!(jobs[1].wait().is_ok() && jobs[0].try_wait().unwrap().is_none());
    let _ = jobs[0].kill();
    let _ = jobs[0].wait();
    let o = delete(&["--plane=ftp://x", "--confirm"]);
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("--plane is"), "{o:?}");
    assert!(two.store.under("host:").is_empty() && one.store.under("host:").len() == 1 && folder.join("host.json").is_file());
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while std::fs::read_to_string(folder.join("status.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).is_none_or(|s| s["joins"].as_array().map(Vec::len) != Some(1)) {
        assert!(std::time::Instant::now() < end, "still serving both: {} (written {:?} ago), host.json {}, serve {:?}, it said {:?}", status(), std::fs::metadata(folder.join("status.json")).and_then(|m| m.modified()).ok().and_then(|m| m.elapsed().ok()),
            std::fs::read_to_string(folder.join("host.json")).unwrap_or_default(), first.try_wait(), rx.try_iter().collect::<Vec<_>>());
        std::thread::sleep(std::time::Duration::from_millis(20))
    }
    // (One joined, another named: not left.)
    let o = delete(&[&format!("--plane={}", two.url), "--confirm"]);
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains(&format!("did not join the CI at {}", two.url)) && folder.join("host.json").is_file(), "{o:?}");
    let _ = first.kill();
    let _ = first.wait();
}

/// Out of every CI it joined at once, as SuperCI for Windows' uninstaller has it when the person wants nothing kept: one
/// that does not answer is said, and nothing is left here either way.
#[test]
fn a_computer_leaves_every_ci_it_joined_when_all_is_said() {
    let (plane, asked) = scripted(vec![Some((200, "{}"))]);
    let folder = temp("leaves-all");
    let join = |plane: &str, host: &str| serde_json::json!({ "plane": plane, "host": host, "runner": "computers", "key": format!("superci_host_{host}") });
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [join(&plane, "hone"), join("http://127.0.0.1:9", "htwo")] }).to_string()).unwrap();
    std::fs::create_dir_all(folder.join("images")).unwrap();
    std::fs::write(folder.join("images/disk.raw"), "an image").unwrap();
    let home = temp("leaves-all-home").display().to_string();
    let (all, envs) = ([&format!("--folder={}", folder.display()), "--all"], [("HOME", home.as_str())]);
    let (code, said) = ended(&["delete", all[0], all[1]], &envs);
    assert!(code == Some(2) && said.contains("Add --confirm.") && folder.join("host.json").is_file(), "{said}");
    let (code, said) = ended(&["delete", all[0], all[1], "--confirm"], &envs);
    assert!(code == Some(0) && said.contains(&format!("This computer is out of the CI at {plane}.")) && said.contains("`superci hosts delete htwo --confirm`") && said.contains("Nothing of superci-host is left here"), "{said}");
    assert!(!folder.exists() && asked.join().unwrap()[0].contains("superci_host_hone"));
}

/// A control plane naming this computer by what is no id, or by the id another CI it joined named it: not joined (each
/// CI's things here are kept under its id).
#[test]
fn a_join_named_as_no_id_or_as_another_cis_computer_is_refused() {
    let folder = joined_folder("https://a.example");
    for (host, why) in [("../x", r#"named this computer "../x", not an id"#), ("", "not an id"), ("habc", "as another CI it joined named it")] {
        let joined: &'static str = Box::leak(format!(r#"{{"host":"{host}","runner":"computers","key":"superci_host_y"}}"#).into_boxed_str());
        let (plane, _) = scripted(vec![Some(JOIN), Some((200, joined))]);
        let (code, said) = ended(&["join", &format!("--plane={plane}"), &format!("--folder={}", folder.display())], &[]);
        assert!(code == Some(1) && said.contains(why), "{host}: {said}");
        let j: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("joining.json")).unwrap()).unwrap();
        assert!(j["state"] == "failed" && j["said"].as_str().is_some_and(|s| s.contains(why)), "{j}");
        assert_eq!(serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(folder.join("host.json")).unwrap()).unwrap()["joins"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn a_join_refused_says_why_or_what_answered() {
    for (answer, why) in [((429, r#"{"error":"Too many computers are waiting to be approved: try again in a few minutes"}"#), "Too many computers are waiting"),
        ((404, "not here"), "Its address is in the dashboard, under Providers, Your computers, Add a computer.")] {
        let (plane, _) = scripted(vec![Some(answer)]);
        let (code, said) = ended(&["serve", &format!("--plane={plane}"), &format!("--folder={}", temp("refused").display())], &[]);
        assert!(code == Some(1) && said.contains(why), "{said}");
    }
}

#[test]
fn a_key_that_cannot_be_kept_is_said() {
    let joined = || scripted(vec![Some((200, r#"{"code":"BCDF-GHJK","device":"d1","poll_s":0}"#)), Some((200, r#"{"host":"habc","runner":"computers","key":"superci_host_x"}"#))]).0;
    // Its folder under a file; its key's file a folder.
    let file = temp("file").join("plain");
    std::fs::write(&file, "x").unwrap();
    let (code, said) = ended(&["serve", &format!("--plane={}", joined()), &format!("--folder={}", file.join("host").display())], &[]);
    assert!(code == Some(1) && said.contains("plain/host"), "{said}");
    let folder = temp("dir");
    std::fs::create_dir_all(folder.join("host.json")).unwrap();
    let (code, said) = ended(&["serve", &format!("--plane={}", joined()), &format!("--folder={}", folder.display())], &[]);
    assert!(code == Some(1) && said.contains(&folder.display().to_string()), "{said}");
}

#[test]
fn a_joined_computer_says_once_when_the_control_plane_errs_or_does_not_answer_and_stops_when_taken_out() {
    // (A 401 that does not say it was removed, as from a control plane put back to a version with no computers: asked
    // again, its key kept.)
    let (plane, asked) = scripted(vec![Some((500, r#"{"error":"busy"}"#)), Some((500, "{}")), None, Some((200, "{}")), None, None, Some((200, "{}")), Some((401, "Key refused (SuperCI 0.21.1)")), Some((200, "{}")), Some((401, REMOVED))]);
    let folder = temp("hello");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    assert!(code == Some(1) && said.contains("This computer was removed from the CI"), "{said}");
    assert_eq!((said.matches("answered 500: busy; asking again").count(), said.matches("did not answer").count(), said.matches("answered 401; asking again").count()), (1, 1, 1), "{said}");
    assert!(asked.join().unwrap().iter().all(|a| a.starts_with("POST /hosts/hello ") && a.contains("authorization: Bearer superci_host_x")));
    assert!(!folder.join("host.json").exists());
}

#[test]
fn its_folder_is_superci_homes_or_the_home_folders_and_without_either_it_is_said() {
    // (Each stops at once, at an address that is none: past finding its folder.)
    let home = temp("home");
    for (envs, kept) in [(vec![("SUPERCI_HOME", home.join("s").display().to_string()), ("HOME", "/nowhere".to_string())], home.join("s/host")),
        (vec![("SUPERCI_HOME", String::new()), ("HOME", home.display().to_string())], home.join(".superci/host"))] {
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::write(kept.join("host.json"), r#"{"joins":[{"plane":"https://a.example","host":"habc","runner":"r","key":"k"}]}"#).unwrap();
        let envs: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (code, said) = ended(&["join", "--plane=https://a.example"], &envs);
        assert!(code == Some(0) && said.contains("This computer is habc in r already."), "{said}");
    }
    for args in [&["serve"][..], &["join", "--plane=https://a.example"], &["service", "create"], &["delete", "--confirm"]] {
        let o = program().args(args).env_remove("SUPERCI_HOME").env_remove("HOME").output().unwrap();
        assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("No folder"), "{args:?}: {o:?}");
    }
    // A service needs a home folder for its file.
    let o = program().args(["service", "create"]).env("SUPERCI_HOME", home.join("s")).env_remove("HOME").output().unwrap();
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("No home folder (HOME)"), "{o:?}");
}

/// `service create` writes a systemd user unit for `serve` with the flags given (its jobs' VMs outliving it) and
/// starts it; `delete` stops and removes it, as does taking its folder out of its last CI (another folder's, not); a
/// computer not joined is told to join first. (systemd itself is a
/// stand-in here that keeps what it was asked.)
#[cfg(target_os = "linux")]
#[test]
fn a_joined_computer_serves_as_a_service_started_with_it_and_stopped_by_delete() {
    let dir = temp("service");
    let (home, bin, folder) = (dir.join("home"), dir.join("bin"), dir.join("folder"));
    for d in [&home, &bin, &folder] { std::fs::create_dir_all(d).unwrap() }
    let asked = dir.join("asked");
    std::fs::write(bin.join("systemctl"), format!("#!/bin/sh\necho \"$*\" >> {}\n", asked.display())).unwrap();
    std::fs::set_permissions(bin.join("systemctl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let run_in = |superci: Option<&std::path::Path>, exe: &std::path::Path, args: &[&str]| (0..100).find_map(|_| match Command::new(exe).args(args).env("HOME", &home).env_remove("XDG_CONFIG_HOME").env_remove("SUPERCI_HOME").envs(superci.map(|s| ("SUPERCI_HOME", s))).env("PATH", &path).output() {
        // (Started while Linux says the copy is busy: another test's process, forked meanwhile, held it open.)
        Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => { std::thread::sleep(std::time::Duration::from_millis(20)); None }
        o => Some(o.unwrap()),
    }).expect("the program stayed busy");
    let run_of = |exe: &std::path::Path, args: &[&str]| run_in(None, exe, args);
    let run = |args: &[&str]| run_of(std::path::Path::new(env!("CARGO_BIN_EXE_superci-host")), args);
    let folder_flag = format!("--folder={}", folder.display());

    let not_joined = run(&["service", "create", &folder_flag]);
    assert!(not_joined.status.code() == Some(2) && String::from_utf8_lossy(&not_joined.stderr).contains("Join this computer first"), "{not_joined:?}");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": "https://plane.example", "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let made = run(&["service", "create", &folder_flag, "--jobs=1", "--image=ghcr.io/acmeci/image:1"]);
    assert!(made.status.success() && String::from_utf8_lossy(&made.stdout).contains("Serving with this computer"), "{made:?}");
    // (This program outside its home folder, as a package's: the service runs a copy in SuperCI's folder, which may
    // update itself; that copy's own service, itself.)
    let copy = home.join(".superci/bin/superci-host");
    assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(env!("CARGO_BIN_EXE_superci-host")).unwrap());
    let unit = std::fs::read_to_string(home.join(".config/systemd/user/superci-host.service")).unwrap();
    assert!(unit.contains(&format!("ExecStart=\"{}\" \"serve\" \"--folder={}\" \"--image=ghcr.io/acmeci/image:1\" \"--jobs=1\"", copy.display(), folder.display())), "{unit}");
    std::fs::remove_file(&copy).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_superci-host"), &copy).unwrap();
    assert!(run_of(&copy, &["service", "create", &folder_flag, "--jobs=1"]).status.success());
    assert!(std::fs::read_to_string(home.join(".config/systemd/user/superci-host.service")).unwrap().contains(&format!("ExecStart=\"{}\" \"serve\"", copy.display())));
    // (SuperCI's folder outside the home folder, as on another disk: a copy goes there once, and that copy's own service
    // is itself, not copied over itself.)
    let (apart, inode) = (dir.join("apart/bin/superci-host"), |p: &std::path::Path| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(p).unwrap()));
    assert!(run_in(Some(&dir.join("apart")), std::path::Path::new(env!("CARGO_BIN_EXE_superci-host")), &["service", "create", &folder_flag, "--jobs=1"]).status.success());
    let first = inode(&apart);
    assert!(run_in(Some(&dir.join("apart")), &apart, &["service", "create", &folder_flag, "--jobs=1"]).status.success());
    assert!(std::fs::read_to_string(home.join(".config/systemd/user/superci-host.service")).unwrap().contains(&format!("ExecStart=\"{}\" \"serve\"", apart.display())) && inode(&apart) == first);
    std::fs::write(&asked, "").unwrap();
    run(&["service", "create", &folder_flag, "--jobs=1", "--image=ghcr.io/acmeci/image:1"]);
    assert!(unit.contains("KillMode=process") && unit.contains("Restart=always") && unit.contains(&format!("append:{}", folder.join("serve.log").display())), "{unit}");
    assert_eq!(std::fs::read_to_string(&asked).unwrap(), "--user daemon-reload\n--user enable superci-host.service\n--user restart superci-host.service\n");

    // Another folder of this user taken out of its last CI: this folder's service is not its own, and goes on.
    let (other, refused) = (dir.join("other"), serde_json::json!({ "joins": [{ "plane": "http://127.0.0.1:9", "host": "hdef", "runner": "computers", "key": "superci_host_y" }] }).to_string());
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("host.json"), &refused).unwrap();
    let left = run(&["delete", &format!("--folder={}", other.display()), "--confirm"]);
    assert!(left.status.success() && !String::from_utf8_lossy(&left.stdout).contains("service"), "{left:?}");
    assert!(home.join(".config/systemd/user/superci-host.service").is_file());
    // Whose it is: the command line's (the app leaves it running), then the app's when the app makes it, then the
    // command line's again when it is made from there; `retrieve` says so, and the flag is no flag of serve's.
    let said = |o: std::process::Output| serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap();
    assert_eq!(said(run(&["service", "retrieve", &folder_flag])), serde_json::json!({ "service": true, "by_app": false }));
    assert!(run(&["service", "create", &folder_flag, "--jobs=1", "--by-app"]).status.success());
    assert_eq!(said(run(&["service", "retrieve", &folder_flag])), serde_json::json!({ "service": true, "by_app": true }));
    let unit = std::fs::read_to_string(home.join(".config/systemd/user/superci-host.service")).unwrap();
    assert!(!unit.contains("by-app") && unit.contains("\"--jobs=1\""), "{unit}");
    assert!(run(&["service", "create", &folder_flag, "--jobs=1"]).status.success());
    assert_eq!(said(run(&["service", "retrieve", &folder_flag])), serde_json::json!({ "service": true, "by_app": false }));
    // (Another folder's service is not this one's: none, for it.)
    assert_eq!(said(run(&["service", "retrieve", &format!("--folder={}", dir.join("other").display())])), serde_json::json!({ "service": false, "by_app": false }));
    // The app's, stopped with its jobs ended ("Stop jobs and quit"): a job running here ends, and the mark goes.
    assert!(run(&["service", "create", &folder_flag, "--by-app"]).status.success());
    std::fs::create_dir_all(folder.join("jobs/j1")).unwrap();
    let mut job = locked_job(&folder.join("jobs/j1"));
    std::fs::write(folder.join("jobs/j1/state.json"), serde_json::json!({ "name": "j1", "host": "habc", "pid": job.id(), "cpu": 1, "memory_mb": 1024, "until_ms": 0, "version": "0.0.1" }).to_string()).unwrap();
    // (One whose state says no process yet, held all the same: left, never its group 0, which is the program's own.)
    std::fs::create_dir_all(folder.join("jobs/j0")).unwrap();
    let mut unstarted = locked_job(&folder.join("jobs/j0"));
    std::fs::write(folder.join("jobs/j0/state.json"), serde_json::json!({ "name": "j0", "host": "habc", "pid": 0, "cpu": 1, "memory_mb": 1024, "until_ms": 0, "version": "0.0.1" }).to_string()).unwrap();
    let ended = run(&["service", "delete", &folder_flag, "--end-jobs"]);
    assert!(ended.status.success() && String::from_utf8_lossy(&ended.stdout).contains("Job j1 ended.") && String::from_utf8_lossy(&ended.stdout).contains("and its jobs ended"), "{ended:?}");
    assert!(job.wait().unwrap().code().is_none(), "the job was killed");
    assert!(!String::from_utf8_lossy(&ended.stdout).contains("Job j0") && unstarted.try_wait().unwrap().is_none(), "{ended:?}");
    unstarted.kill().unwrap();
    unstarted.wait().unwrap();
    assert_eq!(said(run(&["service", "retrieve", &folder_flag])), serde_json::json!({ "service": false, "by_app": false }));
    std::fs::remove_dir_all(folder.join("jobs")).unwrap();
    // (A mark that cannot be written: said.)
    std::fs::create_dir_all(folder.join("service-by-app/x")).unwrap();
    let unmarked = run(&["service", "create", &folder_flag]);
    assert!(unmarked.status.code() == Some(1) && String::from_utf8_lossy(&unmarked.stderr).contains("service-by-app"), "{unmarked:?}");
    std::fs::remove_dir_all(folder.join("service-by-app")).unwrap();
    assert!(run(&["service", "create", &folder_flag, "--jobs=1", "--image=ghcr.io/acmeci/image:1"]).status.success());
    std::fs::remove_file(&asked).unwrap();
    let gone = run(&["service", "delete", &folder_flag]);
    assert!(gone.status.success() && String::from_utf8_lossy(&gone.stdout).contains("Stopped"), "{gone:?}");
    assert!(!home.join(".config/systemd/user/superci-host.service").exists());
    assert_eq!(std::fs::read_to_string(&asked).unwrap(), "--user disable --now superci-host.service\n--user daemon-reload\n");
    let none = run(&["service", "delete", &folder_flag]);
    assert!(none.status.success() && String::from_utf8_lossy(&none.stdout).contains("No service here."));
    // This folder taken out of its last CI: its own service goes with it.
    assert!(run(&["service", "create", &folder_flag]).status.success());
    std::fs::write(folder.join("host.json"), &refused).unwrap();
    let out = run(&["delete", &folder_flag, "--confirm"]);
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Its service is stopped and removed."), "{out:?}");
    assert!(!home.join(".config/systemd/user/superci-host.service").exists());
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("host.json"), &refused).unwrap();
    assert!(run(&["service", "create", &folder_flag]).status.success());
    // A tool that fails is said: making a service, and stopping this folder's as it is taken out.
    std::fs::write(bin.join("systemctl"), "#!/bin/sh\necho no user bus >&2\nexit 1\n").unwrap();
    let failed = run(&["service", "create", &folder_flag]);
    assert!(failed.status.code() == Some(1) && String::from_utf8_lossy(&failed.stderr).contains("`systemctl --user daemon-reload` failed: no user bus"), "{failed:?}");
    let failed = run(&["delete", &folder_flag, "--confirm"]);
    assert!(failed.status.code() == Some(1) && String::from_utf8_lossy(&failed.stderr).contains("failed: no user bus"), "{failed:?}");
    let wrong = run(&["service"]);
    assert_eq!(wrong.status.code(), Some(2));
}

/// A job's process as `superci-host` starts one: in a group of its own, holding its folder's lock while it runs.
fn locked_job(dir: &std::path::Path) -> std::process::Child { locked_job_for(dir, "30") }

fn locked_job_for(dir: &std::path::Path, seconds: &str) -> std::process::Child {
    use std::os::unix::process::CommandExt;
    let lock = std::fs::File::create(dir.join("lock")).unwrap();
    lock.lock().unwrap();
    Command::new("sleep").arg(seconds).process_group(0).stdin(lock).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
}

#[test]
fn the_kits_of_other_versions_go_once_no_job_running_uses_them() {
    // (Asked again and again till the job taken on that ends by itself has ended, some seconds.)
    let (plane, _) = scripted(std::iter::repeat_n(Some((200, "{}")), 400).chain([Some((401, REMOVED))]).collect());
    let folder = temp("kits");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    for v in ["0.0.1", "0.0.2", env!("CARGO_PKG_VERSION")] { std::fs::create_dir_all(folder.join("kit").join(v)).unwrap() }
    // A job an older version started, running still.
    std::fs::create_dir_all(folder.join("jobs/old")).unwrap();
    let mut job = locked_job(&folder.join("jobs/old"));
    std::fs::write(folder.join("jobs/old/state.json"), serde_json::json!({ "name": "old", "host": "habc", "pid": job.id(), "cpu": 1, "memory_mb": 1024, "until_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 + 60_000, "version": "0.0.2" }).to_string()).unwrap();
    // Others that run no more: one whose process ended, one whose id another process has now (this test's: not ended
    // for it), one with no process, one with nothing kept.
    let mut gone = Command::new("true").spawn().unwrap();
    let _ = gone.wait();
    for (name, pid) in [("ended", gone.id()), ("reused", std::process::id()), ("none", 0)] {
        std::fs::create_dir_all(folder.join("jobs").join(name)).unwrap();
        if name == "reused" { std::fs::write(folder.join("jobs/reused/lock"), "").unwrap() }
        std::fs::write(folder.join("jobs").join(name).join("state.json"), serde_json::json!({ "name": name, "pid": pid, "cpu": 1, "memory_mb": 1024, "until_ms": 0, "version": "0.0.1" }).to_string()).unwrap();
    }
    std::fs::create_dir_all(folder.join("jobs/nothing")).unwrap();
    // One taken on that ends by itself while this one serves: forgotten, its folder gone.
    std::fs::create_dir_all(folder.join("jobs/short")).unwrap();
    let mut short = locked_job_for(&folder.join("jobs/short"), "3");
    std::fs::write(folder.join("jobs/short/state.json"), serde_json::json!({ "name": "short", "host": "habc", "pid": short.id(), "cpu": 1, "memory_mb": 1024, "until_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 + 60_000, "version": "0.0.2" }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    let _ = short.wait();
    assert!(code == Some(1) && said.contains("Job old runs still: taken on.") && said.contains("Job short runs still: taken on.") && said.contains("Job short ended.") && !said.contains("Job ended") && !said.contains("Job reused") && !said.contains("Job none"), "{said}");
    // (Removed from its CI, it ended the job it took on, as its own: its folder gone with it.)
    assert_eq!(std::os::unix::process::ExitStatusExt::signal(&job.wait().unwrap()), Some(libc::SIGKILL));
    assert_eq!(std::fs::read_dir(folder.join("jobs")).unwrap().count(), 0);
    let kits: std::collections::BTreeSet<String> = std::fs::read_dir(folder.join("kit")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(kits, ["0.0.2", env!("CARGO_PKG_VERSION")].map(String::from).into(), "{said}");
}

#[test]
fn a_computer_moves_to_its_control_planes_version_from_the_release_checked_by_its_signature() {
    let new: &'static str = "#!/bin/sh\necho \"the new one ran: $*\"\n";
    let sum = signature(new.as_bytes());
    let os = if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    let cpu = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    // A copy of this program, which it puts the new one in place of.
    let run_with = |plane: &str, releases: &str, envs: &[(&str, &str)]| {
        let folder = temp("update");
        std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
        let exe = folder.join("superci-host");
        std::fs::copy(env!("CARGO_BIN_EXE_superci-host"), &exe).unwrap();
        // (On a Mac without macOS jobs: their image, Apple's own download, would be made before it looks for an update.)
        // (Started again while Linux says the copy is busy: another test's process, forked meanwhile, held it open for
        // writing till its own exec.)
        let o = (0..100).find_map(|_| match Command::new(&exe).args(["serve", &format!("--folder={}", folder.display())]).env("SUPERCI_HOME", temp("home")).args(cfg!(target_os = "macos").then_some("--macos-jobs=0")).env("SUPERCI_HOST_EVERY_MS", "20").env("SUPERCI_HOST_KIT", "/nowhere").env("SUPERCI_HOST_RELEASES", releases).env("SUPERCI_HOST_SIGNED_BY", signer()).envs(envs.iter().copied()).output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => { std::thread::sleep(std::time::Duration::from_millis(20)); None }
            o => Some(o.unwrap()),
        }).expect("the copy stayed busy");
        (o.status.code(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr), std::fs::read(&exe).unwrap())
    };
    let run = |plane: &str, releases: &str| run_with(plane, releases, &[]);
    let hello = r#"{"work":[],"stop":[],"version":"9.9.9"}"#;

    let (plane, _) = scripted(vec![Some((200, hello))]);
    let (releases, asked) = scripted(vec![Some((200, sum)), Some((200, new))]);
    let (code, said, now) = run(&plane, &releases);
    assert!(code == Some(0) && said.contains("Updating to 9.9.9, as the control plane.") && said.contains("the new one ran: serve --folder="), "{said}");
    assert_eq!(now, new.as_bytes());
    let asked = asked.join().unwrap();
    assert!(asked[0].starts_with(&format!("GET /v9.9.9/superci-host-{os}-{cpu}.sig ")) && asked[1].starts_with(&format!("GET /v9.9.9/superci-host-{os}-{cpu} ")), "{asked:?}");

    // A rollback uses the same signed path, with the old release requested by the plane.
    let (plane, _) = scripted(vec![Some((200, r#"{"work":[],"stop":[],"version":"0.23.3"}"#))]);
    let (releases, asked) = scripted(vec![Some((200, sum)), Some((200, new))]);
    let (code, said, now) = run(&plane, &releases);
    assert!(code == Some(0) && said.contains("Updating to 0.23.3, as the control plane."), "{said}");
    assert_eq!(now, new.as_bytes());
    assert!(asked.join().unwrap()[0].starts_with("GET /v0.23.3/"));

    // A file not signed with the release key (no signature, one of something else, or by another key): not put in
    // place, said once, and not asked for again soon.
    for (sig, signed_by) in [("!!", signer()), ("AAAA", signer()), (signature(b"another file"), signer()), (sum, "04ab"), (sum, "04a"), (sum, "a\u{e9}")] {
        let (plane, _) = scripted(vec![Some((200, hello)), Some((200, hello)), Some((401, REMOVED))]);
        let (releases, _) = scripted(vec![Some((200, sig)), Some((200, new))]);
        let (code, said, now) = run_with(&plane, &releases, &[("SUPERCI_HOST_SIGNED_BY", signed_by)]);
        assert!(code == Some(1) && said.matches("Not updated to 9.9.9: ").count() == 1 && said.contains("is not signed with SuperCI's release key") && said.contains("removed from the CI"), "{sig}: {said}");
        assert_eq!(now, std::fs::read(env!("CARGO_BIN_EXE_superci-host")).unwrap());
    }
    // Tried again at once for another version, and for the same once its hour is over (here at once).
    let bad = |n: usize| scripted((0..n).flat_map(|_| [Some((200, "AAAA")), Some((200, new))]).collect()).0;
    let (plane, _) = scripted(vec![Some((200, hello)), Some((200, r#"{"work":[],"stop":[],"version":"9.9.8"}"#)), Some((401, REMOVED))]);
    let (_, said, _) = run(&plane, &bad(2));
    assert!(said.contains("Not updated to 9.9.9: ") && said.contains("Not updated to 9.9.8: "), "{said}");
    let (plane, _) = scripted(vec![Some((200, hello)), Some((200, hello)), Some((401, REMOVED))]);
    let (_, said, _) = run_with(&plane, &bad(2), &[("SUPERCI_HOST_RETRY_MS", "0")]);
    assert_eq!(said.matches("Not updated to 9.9.9: ").count(), 2, "{said}");
    // A version that is none: nothing asked of the releases.
    let (plane, _) = scripted(vec![Some((200, r#"{"work":[],"stop":[],"version":""}"#)), Some((200, r#"{"work":[],"stop":[],"version":"9.9/x"}"#)), Some((401, REMOVED))]);
    let (_, said, _) = run(&plane, "http://127.0.0.1:9");
    assert!(said.contains(r#"Not updated to : "" is not a version"#) && said.contains(r#""9.9/x" is not a version"#), "{said}");
    // A release whose program says it is another version (here this one, started by it): moved to once, not at each round.
    let same: &'static str = Box::leak(format!("#!/bin/sh\nexec '{}' \"$@\"\n", env!("CARGO_BIN_EXE_superci-host")).into_boxed_str());
    let (plane, _) = scripted(vec![Some((200, hello)), Some((200, hello)), Some((200, hello)), Some((401, REMOVED))]);
    let (releases, _) = scripted(vec![Some((200, signature(same.as_bytes()))), Some((200, same))]);
    let (code, said, _) = run(&plane, &releases);
    assert!(code == Some(1) && said.matches("Updating to 9.9.9, ").count() == 1 && said.contains(&format!("The program of 9.9.9 says it is {}: it is asked for again later.", env!("CARGO_PKG_VERSION"))) && !said.contains("Not updated"), "{said}");
    // The OS refuses to start this signed file. The next service start must still run the old binary.
    let junk: &'static str = "#!/nowhere/sh\n";
    let junk_sum = signature(junk.as_bytes());
    let (plane, _) = scripted(vec![Some((200, hello)), Some((401, REMOVED))]);
    let (releases, _) = scripted(vec![Some((200, junk_sum)), Some((200, junk))]);
    let (code, said, now) = run(&plane, &releases);
    assert!(code == Some(1) && said.contains("Not started again on 9.9.9: "), "{said}");
    assert_eq!(now, std::fs::read(env!("CARGO_BIN_EXE_superci-host")).unwrap());
}

/// A version is not moved to while the job image's disk is being made (a restart would cut it): here its VM's programs
/// are being fetched from a server that never answers.
#[test]
fn a_computer_does_not_move_to_another_version_while_its_disk_is_made() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = silent.local_addr().unwrap();
    std::thread::spawn(move || { let held: Vec<_> = silent.incoming().flatten().collect(); drop(held) });
    let carried = temp("carried-slow");
    for f in ["superci-init", "mke2fs", "mke2fs.LICENSES"] { std::fs::write(carried.join(f), b"x").unwrap() }
    let (plane, _) = scripted(vec![Some((200, r#"{"version":"9.9.9"}"#)), Some((200, r#"{"version":"9.9.9"}"#)), Some((401, REMOVED))]);
    let folder = temp("not-quiet");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let fetched = format!("cloud-hypervisor http://{at}/ch 00");
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[("SUPERCI_HOST_KIT", ""), ("SUPERCI_HOST_CARRIED", carried.to_str().unwrap()), ("SUPERCI_HOST_FETCHED", &fetched)]);
    assert!(code == Some(1) && said.contains("Getting the VM's programs.") && !said.contains("Updating"), "{said}");
}

#[test]
fn a_computer_deleted_on_itself_leaves_its_ci_by_its_own_key_and_its_folder_goes() {
    let served = with_computers();
    let folder = temp("leave");
    let (mut child, rx) = serving(&served, &folder, &[]);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    line_with(&rx, "This computer is");
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(served.store.under("host:").len(), 1);
    let home = temp("leave-home");
    // (A job's folder with nothing kept in it, and a link to a folder elsewhere: the link goes, not what it links to.)
    std::fs::create_dir_all(folder.join("jobs/nothing")).unwrap();
    // (Jobs that run no more: one with no process, one whose lock none holds: not ended again.)
    for (name, pid) in [("none", 0), ("done", std::process::id())] {
        std::fs::create_dir_all(folder.join("jobs").join(name)).unwrap();
        std::fs::write(folder.join("jobs").join(name).join("lock"), "").unwrap();
        std::fs::write(folder.join("jobs").join(name).join("state.json"), serde_json::json!({ "name": name, "pid": pid, "cpu": 1, "memory_mb": 1024, "until_ms": 0, "version": "0.0.1" }).to_string()).unwrap();
    }
    let elsewhere = temp("leave-elsewhere");
    std::fs::write(elsewhere.join("kept"), "kept").unwrap();
    std::os::unix::fs::symlink(&elsewhere, folder.join("linked")).unwrap();
    let o = program().args(["delete", "--confirm", &format!("--folder={}", folder.display())]).env("HOME", &home).output().unwrap();
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(o.status.success() && said.contains(&format!("This computer is out of the CI at {}.", served.url)) && !said.contains("service") && !said.contains("Job "), "{o:?}");
    // Out of the CI (in its record of changes, by its name), its key ended; nothing of it left here.
    assert!(served.store.under("host:").is_empty() && served.store.under("hkey:").is_empty());
    assert!(served.store.under("change:").iter().any(|(_, c)| c["who"] == "the computer office-mini" && c["what"].as_str().unwrap_or_default().contains("removed from computers")), "{:?}", served.store.under("change:"));
    assert!(!folder.exists() && elsewhere.join("kept").exists());
    // Asked again (its key gone, or no folder; an empty one; no home folder for a service): nothing to take out, said
    // the same.
    for (at, home) in [(&folder, Some(&home)), (&temp("leave-empty"), None)] {
        let mut c = program();
        c.args(["delete", "--confirm", &format!("--folder={}", at.display())]);
        match home { Some(h) => c.env("HOME", h), None => c.env_remove("HOME") };
        let o = c.output().unwrap();
        assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("Nothing of superci-host is left here"), "{o:?}");
    }
    // An empty HOME: no service looked for (its file would be read from wherever this runs), the rest as usual.
    let (plane, _) = scripted(vec![Some((200, "{}"))]);
    let o = program().args(["delete", "--confirm", &format!("--folder={}", joined_folder(&plane).display())]).env("HOME", "").output().unwrap();
    assert!(o.status.success() && !String::from_utf8_lossy(&o.stdout).contains("service"), "{o:?}");
    // Its control plane erring as it leaves: said, with how to take it out there.
    let (plane, _) = scripted(vec![Some((500, r#"{"error":"busy"}"#))]);
    let o = program().args(["delete", "--confirm", &format!("--folder={}", joined_folder(&plane).display())]).env("HOME", &home).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("The control plane answered 500: busy: take it out there too (`superci hosts delete habc --confirm`)."), "{o:?}");
}

#[test]
fn a_computer_deleted_in_a_folder_not_its_users_empties_its_own_and_says_so() {
    use std::os::unix::fs::PermissionsExt;
    // (Its folder where this user made it in a folder of another's, as /mnt on GitHub's machines: kept, empty.)
    let parent = temp("not-ours");
    let folder = parent.join("superci");
    std::fs::create_dir_all(folder.join("disks")).unwrap();
    std::fs::write(folder.join("disks/image.ext4"), b"disk").unwrap();
    std::fs::write(folder.join("host.log"), b"log").unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o555)).unwrap();
    let o = program().args(["delete", "--confirm", &format!("--folder={}", folder.display())]).env("HOME", temp("not-ours-home")).output().unwrap();
    std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o755)).unwrap();
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(o.status.success() && said.contains("Nothing of superci-host is left here"), "{o:?}");
    // (Root may change any folder: its folder goes then.)
    let root = String::from_utf8_lossy(&Command::new("id").arg("-u").output().unwrap().stdout).trim() == "0";
    if root { assert!(!folder.exists()) } else {
        assert!(said.contains(&format!("Its folder {} is empty (the folder it is in is not this user's to change).", folder.display())), "{said}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
    }
}

#[test]
fn a_computer_says_what_it_keeps_and_clears_its_caches_when_told() {
    let (plane, asked) = scripted(vec![Some((200, r#"{"work":[],"stop":[],"clear":true}"#)), Some((401, REMOVED))]);
    let folder = temp("clear");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    for (d, bytes) in [("cache/habc/ns/e1", 10_000), ("registry/habc", 20_000), ("disks", 30_000)] {
        std::fs::create_dir_all(folder.join(d)).unwrap();
        std::fs::write(folder.join(d).join("f"), vec![1u8; bytes]).unwrap();
    }
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    assert!(code == Some(1) && said.contains("The caches of computers are cleared, as asked."), "{said}");
    assert!(!folder.join("cache/habc").exists() && !folder.join("registry/habc").exists() && folder.join("disks/f").exists());
    let asked = asked.join().unwrap();
    let body: serde_json::Value = serde_json::from_str(asked[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    // (What each takes on the disk: at least its bytes.)
    let s = &body["stored"];
    assert!(s["caches"].as_u64().unwrap() >= 10_000 && s["layers"].as_u64().unwrap() >= 20_000 && s["images"].as_u64().unwrap() >= 30_000, "{body}");
    let body: serde_json::Value = serde_json::from_str(asked[1].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(body["stored"]["caches"] == 0 && body["stored"]["layers"] == 0, "measured again once cleared: {body}");
}

/// What each CI says is left until its jobs come here is there for this computer's app (`status.json`), with the CI's
/// name, and said once among its service's lines, with where it is done (issue 336); one from before says neither. And
/// what all of it takes on this computer's disk, each image by itself (issue 339).
#[test]
fn what_is_left_until_jobs_come_and_what_it_takes_is_there_for_its_app() {
    const FIRST: &str = r#"{"name":"Acme","lacks":[{"what":"github","title":"Acme is not connected to GitHub yet","detail":"No jobs can come until it is.","button":"Connect GitHub","page":"https://ci.acme.dev/connect"},{"what":"arch","title":"Jobs with runs-on: superci wait","detail":"They ask for an x64 machine, and this Mac runs arm64 ones.","button":"Run x64 jobs too"}]}"#;
    const THEN: &str = r#"{"name":"Acme","lacks":[{"what":"arch","title":"Jobs with runs-on: superci wait","detail":"They ask for an x64 machine, and this Mac runs arm64 ones.","button":"Run x64 jobs too"},{"what":"order","title":"GitHub comes first","detail":"Jobs that GitHub can take go there before this Mac."},{"what":"size","title":"Public repositories' jobs with runs-on: superci skip this Mac","detail":"They ask for 4 CPUs and 16 GB of memory, and this Mac gives a job at most 4 CPUs and 8 GB.","button":"Give jobs more"},{"what":"new"},{"what":"new","title":"Something new"}]}"#;
    const LAST: &str = r#"{"name":"Acme","lacks":[{"what":"order","title":"GitHub comes first","detail":"Jobs that GitHub can take go there before this Mac."}]}"#;
    let folder = temp("lacks");
    for (d, bytes) in [("disks", 30_000), ("x64/disks", 20_000), ("blobs", 10_000), ("cache/habc/ns/e1", 8_000), ("registry/habc", 4_000), ("jobs/none", 2_000)] {
        std::fs::create_dir_all(folder.join(d)).unwrap();
        std::fs::write(folder.join(d).join("f"), vec![1u8; bytes]).unwrap();
    }
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let (keep, at) = (seen.clone(), folder.join("status.json"));
    // (Asked at every fifth hello while something is left, and told nothing of it between.)
    let every_fifth = |of: [&'static str; 4]| of.into_iter().flat_map(|a| [Some((200, a))].into_iter().chain((0..4).map(|_| Some((200, "{}"))))).chain([Some((401, REMOVED))]).collect::<Vec<_>>();
    // (As it stands after each answer: read before the next is given.)
    let (plane, asked) = scripted_as(every_fifth([FIRST, FIRST, THEN, LAST]),
        move |_| keep.lock().unwrap().push(std::fs::read_to_string(&at).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()));
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    assert_eq!(code, Some(1), "{said}");
    let asks = |asked: Vec<String>| asked.iter().map(|a| serde_json::from_str::<serde_json::Value>(a.split("\r\n\r\n").nth(1).unwrap()).unwrap()["lacks"] == true).collect::<Vec<_>>();
    // (With only who comes first left to say, which is nothing to do: once a minute.)
    assert_eq!(asks(asked.join().unwrap()), (0..21).map(|n| [0, 5, 10, 15].contains(&n)).collect::<Vec<_>>());
    let seen = seen.lock().unwrap();
    let ci = |n: usize| seen[n]["joins"][0].clone();
    let of = |body: &str| serde_json::from_str::<serde_json::Value>(body).unwrap()["lacks"].clone();
    assert_eq!(ci(1)["plane"], plane.as_str());
    for (n, body) in [(1, FIRST), (5, FIRST), (6, FIRST), (10, FIRST), (11, THEN), (15, THEN), (16, LAST), (20, LAST)] { assert_eq!((&ci(n)["name"], &ci(n)["lacks"]), (&serde_json::json!("Acme"), &of(body)), "{n}") }
    let lines = |what: &str| said.lines().filter(|l| l.contains(what)).collect::<Vec<_>>();
    assert_eq!(lines("not connected"), ["Acme is not connected to GitHub yet. No jobs can come until it is. Connect GitHub: https://ci.acme.dev/connect"]);
    assert_eq!(lines("superci wait"), ["Jobs with runs-on: superci wait. They ask for an x64 machine, and this Mac runs arm64 ones. Run x64 jobs too: superci-host serve --x64-jobs=true, or in SuperCI for Mac under Images & cache."]);
    assert_eq!(lines("skip this Mac"), ["Public repositories' jobs with runs-on: superci skip this Mac. They ask for 4 CPUs and 16 GB of memory, and this Mac gives a job at most 4 CPUs and 8 GB. Give jobs more: superci-host serve's --cpus and --memory-gb, or in SuperCI under Resources."]);
    assert_eq!(lines("comes first"), ["GitHub comes first. Jobs that GitHub can take go there before this Mac."]);
    assert!(lines("Something new").is_empty());
    // What it takes: each at least its files' bytes, and all of them together. (What a job that is over left was removed
    // as it started.)
    let takes = |k: &str| seen[1]["takes"][k].as_u64().unwrap_or_else(|| panic!("{k}: {}", seen[1]));
    for (k, bytes) in [("linux", 30_000), ("x64", 20_000), ("downloads", 10_000), ("caches", 12_000)] { assert!(takes(k) >= bytes, "{k}: {}", seen[1]["takes"]) }
    assert!(takes("jobs") == 0 && !folder.join("jobs/none").exists(), "{}", seen[1]["takes"]);
    assert_eq!(takes("all"), ["linux", "x64", "macos", "own_images", "downloads", "caches", "jobs"].map(takes).iter().sum::<u64>());
    // A control plane from before it said any of it: neither is there, and it is asked again in a minute.
    let (keep, at) = (std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new())), folder.join("status.json"));
    let before = keep.clone();
    let (plane, asked) = scripted_as((0..21).map(|_| Some((200, "{}"))).chain([Some((401, REMOVED))]).collect(),
        move |_| keep.lock().unwrap().push(std::fs::read_to_string(&at).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()));
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    assert_eq!(ended(&["serve", &format!("--folder={}", folder.display())], &[]).0, Some(1));
    assert_eq!(asks(asked.join().unwrap()), (0..22).map(|n| n == 0 || n == 20).collect::<Vec<_>>());
    let ci = before.lock().unwrap()[1]["joins"][0].clone();
    assert!(ci["plane"] == plane.as_str() && ci.get("name").is_none() && ci.get("lacks").is_none(), "{ci}");
}

/// The image of macOS or x64 jobs is kept though a Mac takes no more of them, and goes when it is asked for: not while
/// they are on, while a job of theirs runs or while it is made; and what it took is no longer counted (issue 339).
#[test]
fn the_image_of_jobs_a_mac_takes_no_more_is_deleted_when_asked() {
    let folder = temp("room-back");
    let delete = |of: &str| ended(&["images", "delete", &format!("--of={of}"), &format!("--folder={}", folder.display())], &[]);
    let refused = |of: &str, why: &str| { let (code, said) = delete(of); assert!(code == Some(1) && said.contains(why), "{of}: {code:?} {said}") };
    std::fs::create_dir_all(&folder).unwrap();
    for (of, jobs) in [("macos", "macOS"), ("x64", "x64")] { refused(of, &format!("No image of {jobs} jobs is here.")) }
    assert_eq!((delete("windows").0, delete("").0), (Some(2), Some(2)));
    let file = |at: &str, bytes: usize| { let p = folder.join(at); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, vec![1u8; bytes]).unwrap() };
    for at in ["macos/26C62-2/disk.img", "macos-26/25G83-2/disk.img", "x64/disks/a.ext4", "disks/b.ext4"] { file(at, 40_000) }
    file("macos.lock", 0);
    file("x64/disk.lock", 0);

    // On (its service's last word, though it does not run now): it would be made again.
    std::fs::write(folder.join("status.json"), r#"{"state":"on","macos_image":{"state":"ready"},"x64_image":{"state":"making"}}"#).unwrap();
    for (of, jobs) in [("macos", "macOS"), ("x64", "x64")] { refused(of, &format!("This Mac takes {jobs} jobs, so their image would be made again. Turn them off first.")) }
    std::fs::write(folder.join("status.json"), r#"{"state":"on","macos_image":null,"x64_image":null}"#).unwrap();
    // A job of theirs that still runs (its process holds its lock); one of the other kind, and one that is over, do not count.
    let job = |name: &str, spec: &str| { file(&format!("jobs/{name}/job.json"), 0); std::fs::write(folder.join("jobs").join(name).join("job.json"), spec).unwrap(); let f = std::fs::File::create(folder.join("jobs").join(name).join("lock")).unwrap(); f.lock().unwrap(); f };
    let (mac, x64) = (job("m", r#"{"os":"macos"}"#), job("x", r#"{"x64":true}"#));
    refused("macos", "A macOS job runs on it now. Delete it once that is over.");
    refused("x64", "An x64 job runs on it now. Delete it once that is over.");
    let _its_own = job("l", r#"{"x64":false}"#);
    drop((mac, x64));
    // Being made, by one whose service was stopped meanwhile.
    let making: Vec<std::fs::File> = ["macos.lock", "x64/disk.lock"].iter().map(|l| { let f = std::fs::File::open(folder.join(l)).unwrap(); f.lock().unwrap(); f }).collect();
    for of in ["macos", "x64"] { refused(of, "It is still being made. Delete it once that is over.") }
    drop(making);
    // One of its folders that this person may not empty: said, with why.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let may = |mode: u32| std::fs::set_permissions(folder.join("x64/disks"), std::fs::Permissions::from_mode(mode)).unwrap();
        may(0o500);
        refused("x64", "It could not be deleted: ");
        may(0o700);
        assert!(folder.join("x64/disks/a.ext4").exists());
    }

    // Off, while its service runs: gone, the older macOS with it, and no longer counted there.
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
    let (keep, at) = (seen.clone(), folder.join("status.json"));
    let host = folder.clone();
    let (plane, asked) = scripted_as((0..6).map(|_| Some((200, "{}"))).chain([Some((401, REMOVED))]).collect(), move |n| {
        keep.lock().unwrap().push(std::fs::read_to_string(&at).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default());
        if n == 3 {
            for (of, said) in [("macos", "The macOS jobs' image is deleted: it took 0 GB. It is made again when macOS jobs are turned on again."), ("x64", "The x64 jobs' image is deleted: it took 0 GB. It is made again when x64 jobs are turned on again.")] {
                let (code, out) = ended(&["images", "delete", &format!("--of={of}"), &format!("--folder={}", host.display())], &[]);
                assert!(code == Some(0) && out.contains(said), "{out}");
            }
        }
    });
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (code, said) = ended(&["serve", "--macos-jobs=0", &format!("--folder={}", folder.display())], &[("SUPERCI_HOST_OS", "macos")]);
    assert_eq!(code, Some(1), "{said}");
    asked.join().unwrap();
    let seen = seen.lock().unwrap();
    let takes = |n: usize| ["linux", "x64", "macos"].map(|k| seen[n]["takes"][k].as_u64().unwrap_or(0) > 0);
    assert_eq!((takes(2), takes(5)), ([true, true, true], [true, false, false]), "{} {}", seen[2], seen[5]);
    assert_eq!([("macos", false), ("macos-26", false), ("x64", false), ("disks/b.ext4", true)].map(|(p, there)| folder.join(p).exists() == there), [true; 4]);
}

/// A Linux computer taken for a Mac (`SUPERCI_HOST_OS`, a debug build's): what a Mac does with macOS jobs' images
/// that cannot be made here (`superci-host macos` is refused off a Mac), measured where coverage is.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_mac_goes_on_with_its_made_macos_image_when_a_newer_cannot_be_made_and_takes_macos_jobs_without_linux_room() {
    let served = with_computers();
    served.connect_github();
    let folder = temp("as-mac");
    let mac = [("SUPERCI_HOST_OS", "macos")];
    let host_of = || served.store.under("host:").first().map(|(_, h)| h.clone()).unwrap_or_default();
    let until = |what: &str, ok: &dyn Fn(&serde_json::Value) -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !ok(&host_of()) { assert!(std::time::Instant::now() < end, "not {what}: {}", host_of()); std::thread::sleep(std::time::Duration::from_millis(20)) }
    };
    // None made: none can be here, so it takes no macOS jobs, and says why. (No VM kit either: no Linux jobs.)
    let (mut child, rx) = serving_with(&served, &folder, &["--macos-jobs=1"], &mac);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    assert_eq!(line_with(&rx, "macOS jobs' image was not made"), "The macOS jobs' image was not made: The macOS jobs' image is made on a Mac only.");
    until("without jobs, saying why", &|h| h["machine"]["os"] == "macos" && h["room"]["jobs"] == 0 && h["room"]["macos_jobs"].is_null()
        && h["room"]["notes"].to_string().contains("No macOS jobs: The macOS jobs' image is made on a Mac only."));
    let _ = child.kill();
    let _ = child.wait();
    // One made (of this setup; one of an older setup is not taken): jobs go on with it while a newer one is made.
    for d in ["25A100-1", "25A200-2"] { std::fs::create_dir_all(folder.join("macos").join(d)).unwrap(); std::fs::write(folder.join("macos").join(d).join("ready"), "").unwrap() }
    // (One of this setup not made to its end is not taken either.)
    std::fs::create_dir_all(folder.join("macos/25A300-2")).unwrap();
    // (Twenty consoles kept already, older: the oldest goes once another is kept.)
    std::fs::create_dir_all(folder.join("logs")).unwrap();
    for i in 0..20 {
        let f = std::fs::File::create(folder.join("logs").join(format!("old-{i:02}.log"))).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(3600 - i * 60)).unwrap();
    }
    let (mut child, rx) = serving_with(&served, &folder, &["--macos-jobs=1"], &mac);
    let said = line_with(&rx, "macOS jobs' image was not made");
    assert!(said.starts_with("A newer macOS jobs' image was not made (The macOS jobs' image is made on a Mac only); jobs go on with ") && said.ends_with("25A200-2."), "{said}");
    until("taking a macOS job and no Linux job", &|h| h["room"]["jobs"] == 2 && h["room"]["linux_jobs"] == 0 && h["room"]["macos_jobs"] == 1
        && h["room"]["notes"] == serde_json::json!(["No Linux jobs: this computer has no VM to run it in yet."]));
    // A macOS job: started in a process of its own (which, here, has no Mac to run it in, and ends).
    // (A Mac of this computer's architecture: an Intel one is asked for by its own label.)
    let (_, q) = served.github.queue("ios", if cfg!(target_arch = "x86_64") { "superci/os=macos/arch=x64" } else { "superci/os=macos" }, served.now_ms());
    served.webhook(q);
    let name = line_seen(&rx, "started.", &served).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    assert_eq!(line_with(&rx, "ended."), format!("Job {name} ended."));
    // What its process said is kept, once its folder is gone (the oldest of those kept gone).
    assert!(std::fs::read_to_string(kept_log(&folder, &name)).is_ok_and(|l| !l.is_empty()));
    assert!(std::fs::read_dir(folder.join("logs")).unwrap().count() == 20 && !folder.join("logs/old-00.log").exists());
    let _ = child.kill();
    let _ = child.wait();

    // A macOS job running (a stand-in's VM): its place taken; paused, no room for more of either.
    let stand_in = vm(&folder, true);
    let (mut child, rx) = serving_with(&served, &folder, &["--macos-jobs=1"], &[("SUPERCI_HOST_OS", "macos"), ("SUPERCI_HOST_VM", &stand_in)]);
    // (Its room said first: Linux jobs too now, with a VM to run them in.)
    until("taking jobs of both", &|h| h["room"]["macos_jobs"] == 1 && h["room"]["linux_jobs"].is_null());
    let (_, q) = served.github.queue("ios", if cfg!(target_arch = "x86_64") { "superci/os=macos/arch=x64" } else { "superci/os=macos" }, served.now_ms());
    served.webhook(q);
    let name = line_seen(&rx, "started.", &served).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    until("its macOS place taken", &|h| h["room"]["macos_jobs"] == 0 && h["room"]["jobs"] == 1);
    std::fs::write(folder.join("paused"), "").unwrap();
    until("paused", &|h| h["room"]["macos_jobs"] == 0 && h["room"]["jobs"] == 0 && h["room"]["notes"][0] == "Paused on this computer: no further jobs.");
    let _ = child.kill();
    let _ = child.wait();
    std::fs::write(format!("{stand_in}.{name}.done"), "").unwrap();
    std::fs::remove_file(folder.join("paused")).unwrap();

    // A newer image made (a stand-in's): said, and taken.
    let made = folder.join("macos/25A400-2");
    let (mut child, rx) = serving_with(&served, &folder, &["--macos-jobs=1"], &[("SUPERCI_HOST_OS", "macos"), ("SUPERCI_HOST_MACOS_IMAGE", made.to_str().unwrap())]);
    assert_eq!(line_with(&rx, "image is made"), "The macOS jobs' image is made.");
    let _ = child.kill();
    let _ = child.wait();

    // One made beside it, on a Mac that takes two at once: both places while Apple's download comes, one while its own
    // VM is the other of Apple's two, and both again once it is made.
    let step = made.with_extension("later");
    std::fs::write(&step, "Downloading macOS from Apple: 1% of 25 GB.").unwrap();
    let (mut child, _rx) = serving_with(&served, &folder, &["--macos-jobs=2", "--jobs=2"], &[("SUPERCI_HOST_OS", "macos"), ("SUPERCI_HOST_VM", &stand_in), ("SUPERCI_HOST_MACOS_IMAGE", made.to_str().unwrap())]);
    until("taking two while it downloads", &|h| h["room"]["macos_jobs"] == 2);
    // (Written beside it and renamed over it: never read half written.)
    let next = folder.join("step");
    std::fs::write(&next, "Saving a booted macOS for jobs of 4 CPUs and 9 GB.").unwrap();
    std::fs::rename(&next, &step).unwrap();
    until("taking one beside its own VM", &|h| h["room"]["macos_jobs"] == 1);
    std::fs::remove_file(&step).unwrap();
    until("taking two once it is made", &|h| h["room"]["macos_jobs"] == 2);
    let _ = child.kill();
    let _ = child.wait();
}

/// A Mac with Apple silicon taking x64 jobs (this computer taken for one), its VMs a stand-in's: x64 jobs said as taken
/// at once (a stand-in needs no disk made for them).
#[cfg(not(target_os = "macos"))]
#[test]
fn a_mac_taking_x64_jobs_with_a_stand_ins_vms_says_so() {
    let served = with_computers();
    served.connect_github();
    let folder = temp("as-mac-x64");
    let stand_in = vm(&folder, true);
    let (mut child, rx) = serving_with(&served, &folder, &["--macos-jobs=0", "--x64-jobs=true"], &[("SUPERCI_HOST_OS", "macos"), ("SUPERCI_HOST_ARCH", "arm64"), ("SUPERCI_HOST_VM", &stand_in)]);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    let host_of = || served.store.under("host:").first().map(|(_, h)| h.clone()).unwrap_or_default();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while host_of()["room"]["x64"] != true { assert!(std::time::Instant::now() < end, "no x64 room said: {}", host_of()); std::thread::sleep(std::time::Duration::from_millis(20)) }
    let _ = child.kill();
    let _ = child.wait();
}

/// `superci-host` with these arguments and environment, ended after `most` if it has not ended: all it said.
fn within(args: &[&str], envs: &[(&str, &str)], most: std::time::Duration) -> String { within_of(env!("CARGO_BIN_EXE_superci-host").as_ref(), args, envs, most) }

/// The same with a copy of the program.
fn within_of(program: &std::path::Path, args: &[&str], envs: &[(&str, &str)], most: std::time::Duration) -> String {
    let started = Command::new(program).args(args).env("SUPERCI_HOME", temp("home")).env("SUPERCI_HOST_EVERY_MS", "20").env("SUPERCI_HOST_KIT", "/nowhere").envs(ubuntu().iter().map(|(k, v)| (*k, v.as_str()))).envs(envs.iter().copied())
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    // (Nothing said: a copy Linux says is busy, to start again.)
    let mut c = match started { Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => return String::new(), c => c.unwrap() };
    let outs: Vec<_> = [Box::new(c.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>, Box::new(c.stderr.take().unwrap())].into_iter()
        .map(|mut o| std::thread::spawn(move || { let mut s = String::new(); let _ = o.read_to_string(&mut s); s })).collect();
    let end = std::time::Instant::now() + most;
    while c.try_wait().unwrap().is_none() && std::time::Instant::now() < end { std::thread::sleep(std::time::Duration::from_millis(20)) }
    let _ = c.kill();
    let _ = c.wait();
    // (Its own processes, a job's or a stand-in's, in groups of their own: ended with it.)
    outs.into_iter().map(|o| o.join().unwrap()).collect::<Vec<_>>().join("\n")
}
use std::io::Read as _;

/// Every step a flow passes (`SUPERCI_HOST_FAULTS`: see the program's `faults`), failing in turn, each in a run of the
/// flow of its own (four at once): the step fails there, and the program says so and goes on or ends, never panics.
fn sweep(flow: &(dyn Fn(&[(&str, &str)]) -> String + Sync)) {
    let dir = temp("sweep");
    let list = dir.join("steps");
    let said = flow(&[("SUPERCI_HOST_FAULTS", list.to_str().unwrap())]);
    let mut steps: Vec<String> = std::fs::read_to_string(&list).unwrap_or_default().lines().map(str::to_string).collect();
    steps.sort();
    steps.dedup();
    assert!(!steps.is_empty(), "no steps: {said}");
    std::thread::scope(|s| for chunk in steps.chunks(steps.len().div_ceil(4)) {
        let dir = &dir;
        s.spawn(move || for (i, step) in chunk.iter().enumerate() {
            let file = dir.join(format!("{}-{i}", superci_core::crypto::random_id(8)));
            let said = flow(&[("SUPERCI_HOST_FAULTS", file.to_str().unwrap()), ("SUPERCI_HOST_FAULT", step)]);
            let listed = std::fs::read_to_string(&file).unwrap_or_default();
            assert!(listed.lines().any(|l| l == format!("failed {step}")), "{step} did not fail; said: {said}");
            assert!(!said.contains("panicked"), "{step}: {said}");
        });
    });
}

/// A computer's folder joined to this control plane.
fn joined_folder(plane: &str) -> std::path::PathBuf {
    let folder = temp("swept");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    folder
}

const JOIN: (u16, &str) = (200, r#"{"code":"BCDF-GHJK","device":"d1","poll_s":0}"#);
const JOINED: (u16, &str) = (200, r#"{"host":"habc","runner":"computers","key":"superci_host_x"}"#);

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_computers_life_failing_is_said_and_gone_on_from() {
    sweep(&|envs| {
        // Joins, takes a job (a stand-in's VM) and is told of one not here, stops it, clears its caches, is taken out.
        let (plane, _) = scripted(vec![Some(JOIN), Some(JOINED), Some((200, r#"{"work":[{"name":"a","work":{"jit":"x"},"cpu":1,"ram_gb":1}],"stop":["nothere"]}"#)),
            Some((200, r#"{"stop":["a"]}"#)), Some((200, r#"{"clear":true}"#)), Some((401, REMOVED))]);
        let folder = temp("swept");
        // (A stand-in for the job's VM that ends by itself, so that none outlives a run ended.)
        let stand_in = folder.join("vm");
        std::fs::write(&stand_in, "#!/bin/sh\ncat > /dev/null\nsleep 5\n").unwrap();
        std::fs::set_permissions(&stand_in, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let mut envs = envs.to_vec();
        envs.push(("SUPERCI_HOST_VM", stand_in.to_str().unwrap()));
        within(&["serve", &format!("--plane={plane}"), &format!("--folder={}", folder.display())], &envs, std::time::Duration::from_secs(10))
    });
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_macs_macos_job_failing_is_said_and_gone_on_from() {
    sweep(&|envs| {
        // (A Linux computer taken for a Mac, with a macOS image made: its job's process started, which ends here.)
        let (plane, _) = scripted(vec![Some((200, r#"{"work":[{"name":"m","work":{"os":"macos","script":"true"},"cpu":1,"ram_gb":1}]}"#)), Some((200, "{}")), Some((200, "{}")), Some((401, REMOVED))]);
        let folder = joined_folder(&plane);
        std::fs::create_dir_all(folder.join("macos/25A1-2")).unwrap();
        std::fs::write(folder.join("macos/25A1-2/ready"), "").unwrap();
        let mut envs = envs.to_vec();
        envs.push(("SUPERCI_HOST_OS", "macos"));
        within(&["serve", "--macos-jobs=1", &format!("--folder={}", folder.display())], &envs, std::time::Duration::from_secs(10))
    });
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_leaving_one_of_two_cis_failing_is_said() {
    sweep(&|envs| {
        let (plane, _) = scripted(vec![Some((200, "{}"))]);
        let folder = temp("swept-two");
        std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": "https://a.example", "host": "haaa", "runner": "a", "key": "k" }, { "plane": plane, "host": "hbbb", "runner": "b", "key": "superci_host_x" }] }).to_string()).unwrap();
        within(&["delete", &format!("--plane={plane}"), "--confirm", &format!("--folder={}", folder.display())], envs, std::time::Duration::from_secs(10))
    });
}

/// A serve that waits for another serving from its folder (here the test, holding its lock a moment).
#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_serve_waiting_for_another_failing_is_said() {
    sweep(&|envs| {
        let (plane, _) = scripted(vec![Some((401, REMOVED))]);
        let folder = joined_folder(&plane);
        let held = std::fs::File::create(folder.join("serve.lock")).unwrap();
        held.lock().unwrap();
        let release = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(500)); drop(held) });
        let said = within(&["serve", &format!("--folder={}", folder.display())], envs, std::time::Duration::from_secs(10));
        release.join().unwrap();
        said
    });
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_join_alone_failing_is_said() {
    sweep(&|envs| {
        let (plane, _) = scripted(vec![Some(JOIN), Some(JOINED)]);
        within(&["join", &format!("--plane={plane}"), &format!("--folder={}", temp("swept").display())], envs, std::time::Duration::from_secs(10))
    });
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_service_made_and_removed_failing_is_said() {
    sweep(&|envs| {
        let dir = temp("swept-service");
        let (home, bin) = (dir.join("home"), dir.join("bin"));
        for d in [&home, &bin] { std::fs::create_dir_all(d).unwrap() }
        std::fs::write(bin.join("systemctl"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(bin.join("systemctl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let folder = joined_folder("https://plane.example");
        let mut envs = envs.to_vec();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        envs.extend([("HOME", home.to_str().unwrap()), ("PATH", path.as_str()), ("XDG_CONFIG_HOME", "")]);
        let folder = format!("--folder={}", folder.display());
        within(&["service", "create", &folder], &envs, std::time::Duration::from_secs(10)) + &within(&["service", "delete", &folder], &envs, std::time::Duration::from_secs(10))
    });
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_computer_deleted_on_itself_failing_is_said() {
    sweep(&|envs| {
        let (plane, _) = scripted(vec![Some((200, "{}"))]);
        let folder = joined_folder(&plane);
        // A job's process, its folder, and a service.
        std::fs::create_dir_all(folder.join("jobs/j")).unwrap();
        let mut job = locked_job(&folder.join("jobs/j"));
        std::fs::write(folder.join("jobs/j/state.json"), serde_json::json!({ "name": "j", "pid": job.id(), "cpu": 1, "memory_mb": 1024, "until_ms": 0, "version": "0" }).to_string()).unwrap();
        let home = temp("swept-home");
        let (bin, unit) = (home.join("bin"), home.join(".config/systemd/user/superci-host.service"));
        std::fs::create_dir_all(unit.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(&unit, "").unwrap();
        std::fs::write(bin.join("systemctl"), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(bin.join("systemctl"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let mut envs = envs.to_vec();
        envs.extend([("HOME", home.to_str().unwrap()), ("PATH", path.as_str()), ("XDG_CONFIG_HOME", "")]);
        let said = within(&["delete", "--confirm", &format!("--folder={}", folder.display())], &envs, std::time::Duration::from_secs(10));
        let _ = job.kill();
        let _ = job.wait();
        said
    });
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_computer_moving_to_its_control_planes_version_failing_is_said() {
    let new: &'static str = "#!/bin/sh\necho \"the new one ran: $*\"\n";
    let sum = signature(new.as_bytes());
    sweep(&|envs| {
        let (plane, _) = scripted(vec![Some((200, r#"{"version":"9.9.9"}"#)), Some((401, REMOVED))]);
        let (releases, _) = scripted(vec![Some((200, sum)), Some((200, new))]);
        let folder = joined_folder(&plane);
        let exe = folder.join("superci-host");
        std::fs::copy(env!("CARGO_BIN_EXE_superci-host"), &exe).unwrap();
        let mut envs = envs.to_vec();
        envs.push(("SUPERCI_HOST_RELEASES", &releases));
        envs.push(("SUPERCI_HOST_SIGNED_BY", signer()));
        // (A copy of this program, which puts the new one in its place; started again while Linux says the copy is
        // busy, as in the test of its update.)
        let folder_flag = format!("--folder={}", folder.display());
        for _ in 0..100 {
            let said = within_of(&exe, &["serve", &folder_flag], &envs, std::time::Duration::from_secs(10));
            if !said.is_empty() { return said }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("the copy stayed busy")
    });
}

/// A registry's answer to a path: its status, headers and body (`None`: no length said, the connection closed after).
type Route = (String, u16, String, Option<Vec<u8>>);

/// A Debian package (an `ar` archive) whose files (its `data.tar`, plain as Ubuntu's kernel packages have it) are
/// these: `(path, what)`.
fn deb(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(vec![]);
    for (path, what) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(what.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, path, *what).unwrap();
    }
    let data = tar.into_inner().unwrap();
    let size = data.len().to_string();
    ar(&[("debian-binary", "4", b"2.0\n"), ("control.tar", "3", b"odd"), ("data.tar", &size, &data)])
}

/// An `ar` archive of these members, each `(name, size as its header says it, bytes)`: a header of 60 bytes, its bytes
/// padded to an even length.
fn ar(members: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut a = b"!<arch>\n".to_vec();
    for (name, size, b) in members {
        a.extend(format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{size:<10}`\n", 0, 0, 0, 100644).into_bytes());
        a.extend_from_slice(b);
        if b.len() % 2 == 1 { a.push(b'\n') }
    }
    a
}

/// The architecture in Ubuntu's packages' names.
const DEB_ARCH: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };

/// Ubuntu's archive as a test's own (`SUPERCI_HOST_UBUNTU`) with a kernel of its own pinned (`SUPERCI_HOST_KERNEL`,
/// `9.9-test`): its two packages these (each `(file's bytes, served's)`: one served otherwise is not the one pinned),
/// a status of their own when not 200.
fn ubuntu_of(kernel: (Vec<u8>, Vec<u8>, u16), modules: (Vec<u8>, Vec<u8>, u16)) -> [(&'static str, String); 2] { ubuntu_pinning("9.9-test 9.9.1", kernel, modules) }

/// The same, its kernel `version build`.
fn ubuntu_pinning(kernel_is: &str, kernel: (Vec<u8>, Vec<u8>, u16), modules: (Vec<u8>, Vec<u8>, u16)) -> [(&'static str, String); 2] {
    let hex = |b: &[u8]| sha(b).trim_start_matches("sha256:").to_string();
    let (version, build) = kernel_is.split_once(' ').unwrap();
    let (image, mods) = (format!("/linux-image-unsigned-{version}_{build}_{DEB_ARCH}.deb"), format!("/linux-modules-{version}_{build}_{DEB_ARCH}.deb"));
    let pin = format!("{kernel_is} {} {}", hex(&kernel.0), hex(&modules.0));
    let at = registry(vec![(image, kernel.2, String::new(), Some(kernel.1)), (mods, modules.2, String::new(), Some(modules.1))], None, "");
    [("SUPERCI_HOST_UBUNTU", at), ("SUPERCI_HOST_KERNEL", pin)]
}

/// GitHub's kernel's packages as tests have them: `a kernel` (with a file besides), and its modules' overlayfs (with a
/// module besides; its files' member named as GNU's `ar` names one, `data.tar/`).
fn kernel_debs() -> (Vec<u8>, Vec<u8>) {
    let gnu = |b: Vec<u8>| { let at = b.windows(16).position(|w| w == b"data.tar        ").unwrap(); [&b[..at], b"data.tar/       ", &b[at + 16..]].concat() };
    (deb(&[("./usr/share/doc/linux/copyright", b"GPL"), ("./boot/vmlinuz-9.9-test", b"a kernel")]),
        gnu(deb(&[("./usr/lib/modules/9.9-test/kernel/fs/fuse/virtiofs.ko.zst", b"virtiofs"), ("./usr/lib/modules/9.9-test/kernel/fs/overlayfs/overlay.ko.zst", b"overlay"), ("./usr/lib/modules/9.9-test/kernel/drivers/rtc/rtc-pl031.ko.zst", b"pl031"), ("./usr/lib/modules/9.9-test/modules.order", b"")])))
}

/// The archive every test's program is given (`ended`, `within`), unless it says another.
fn ubuntu() -> &'static [(&'static str, String); 2] {
    static ONE: std::sync::OnceLock<[(&'static str, String); 2]> = std::sync::OnceLock::new();
    ONE.get_or_init(|| { let (k, m) = kernel_debs(); ubuntu_of((k.clone(), k, 200), (m.clone(), m, 200)) })
}

/// A registry of a test's own (`SUPERCI_HOST_REGISTRY`): each path's answer, others 404. With `token`, a path is
/// answered only with that bearer token, else with `challenge` (401); `/token` gives the token, `/wrong` another, `/empty` none.
fn registry(routes: Vec<Route>, token: Option<&'static str>, challenge: &'static str) -> String {
    use std::io::{BufRead, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let challenge = challenge.replace("{url}", &url);
    std::thread::spawn(move || for c in l.incoming().flatten() {
        let (routes, challenge) = (routes.clone(), challenge.clone());
        std::thread::spawn(move || {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut head = vec![];
            loop { let mut h = String::new(); if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() { break } head.push(h) }
            let path = head.first().and_then(|l| l.split_whitespace().nth(1)).unwrap_or_default().to_string();
            let path = path.split('?').next().unwrap_or_default().to_string();
            let authorized = head.iter().any(|h| token.is_some_and(|t| h.trim().eq_ignore_ascii_case(&format!("authorization: Bearer {t}"))));
            let mut c = c;
            let (status, headers, body) = if path == "/token" { (200, String::new(), Some(format!(r#"{{"token":"{}"}}"#, token.unwrap_or("none")).into_bytes())) }
                else if path == "/wrong" { (200, String::new(), Some(br#"{"access_token":"wrong"}"#.to_vec())) }
                else if path == "/empty" { (200, String::new(), Some(b"{}".to_vec())) }
                else if token.is_some() && !authorized { (401, format!("www-authenticate: {challenge}\r\n"), Some(vec![])) }
                else { routes.iter().find(|r| r.0 == path).map_or((404, String::new(), Some(vec![])), |r| (r.1, r.2.clone(), r.3.clone())) };
            // (A layer's part, where one is asked for: as registries give it, unless its route says it takes none.)
            let asked = head.iter().find_map(|h| h.to_ascii_lowercase().strip_prefix("range: bytes=").map(|r| r.trim().to_string()));
            let (status, body) = match (asked.and_then(|r| r.split_once('-').and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok()?)))), &body) {
                (Some((from, to)), Some(b)) if status == 200 && path.contains("/blobs/") && !headers.contains("accept-ranges: none") => (206, Some(b[from.min(b.len())..(to + 1).min(b.len())].to_vec())),
                _ => (status, body),
            };
            let _ = match &body {
                Some(b) => c.write_all(&[format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n{headers}\r\n", b.len()).into_bytes(), b.clone()].concat()),
                None => c.write_all(format!("HTTP/1.1 {status} X\r\nconnection: close\r\n{headers}\r\n").as_bytes()),
            };
        });
    });
    url
}

/// A server in front of the one at `url` that drops the first connection made to it and passes the others on.
fn dropping_first(url: &str) -> String {
    let to = url.trim_start_matches("http://").to_string();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for c in l.incoming().flatten().skip(1) {
        let server = std::net::TcpStream::connect(&to).unwrap();
        for (mut from, mut into) in [(c.try_clone().unwrap(), server.try_clone().unwrap()), (server, c)] {
            std::thread::spawn(move || { let _ = std::io::copy(&mut from, &mut into); let _ = into.shutdown(std::net::Shutdown::Write); });
        }
    });
    at
}

/// A server in front of the one at `url` that drops every connection made to it until `up` is set, and passes the
/// others on: a registry not reached (as a name not looked up), then reached.
fn down_until(url: &str, up: std::sync::Arc<std::sync::atomic::AtomicBool>) -> String {
    let to = url.trim_start_matches("http://").to_string();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for c in l.incoming().flatten() {
        if !up.load(std::sync::atomic::Ordering::SeqCst) {
            // (Its request read before it is closed: closed with a request unread, the system resets it instead, and
            // what the host says of it would depend on which came first.)
            let mut c = c;
            let _ = c.set_read_timeout(Some(std::time::Duration::from_secs(2)));
            let (mut got, mut buf) = (vec![], [0u8; 4096]);
            while !got.windows(4).any(|w| w == b"\r\n\r\n") { match std::io::Read::read(&mut c, &mut buf) { Ok(n @ 1..) => got.extend_from_slice(&buf[..n]), _ => break } }
            continue
        }
        let server = std::net::TcpStream::connect(&to).unwrap();
        for (mut from, mut into) in [(c.try_clone().unwrap(), server.try_clone().unwrap()), (server, c)] {
            std::thread::spawn(move || { let _ = std::io::copy(&mut from, &mut into); let _ = into.shutdown(std::net::Shutdown::Write); });
        }
    });
    at
}

/// A server in front of the one at `url` that cuts off its first layer's answer midway (its head and a few bytes of
/// it passed on): whether it has.
fn cutting_first_layer(url: &str) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let to = url.trim_start_matches("http://").to_string();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    let cut = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let ranges = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let (was, asked) = (cut.clone(), ranges.clone());
    std::thread::spawn(move || for mut c in l.incoming().flatten() {
        let (to, cut, ranges) = (to.clone(), cut.clone(), ranges.clone());
        std::thread::spawn(move || {
            let mut server = std::net::TcpStream::connect(&to).unwrap();
            let mut asked = [0u8; 8192];
            let n = c.read(&mut asked).unwrap_or(0);
            let _ = server.write_all(&asked[..n]);
            let said = String::from_utf8_lossy(&asked[..n]).to_string();
            if said.contains("/blobs/") { ranges.lock().unwrap().extend(said.lines().find_map(|h| h.strip_prefix("range: ").map(str::to_string))) }
            let layer = said.contains("/blobs/") && !cut.swap(true, std::sync::atomic::Ordering::SeqCst);
            let mut answer = vec![];
            let _ = server.read_to_end(&mut answer);
            let head = answer.windows(4).position(|w| w == b"\r\n\r\n").map_or(answer.len(), |p| p + 4);
            let _ = c.write_all(if layer { &answer[..(head + 4).min(answer.len())] } else { &answer });
        });
    });
    (at, was, asked)
}

/// This computer's architecture, as registries say it.
const REG_ARCH: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
const GZIP: &str = "application/vnd.oci.image.layer.v1.tar+gzip";

/// `npx @superci/host`: its launcher (npm-host/) fetches this version's program from the release once, only when signed
/// with the release key, keeps it in SuperCI's folder and runs it with what it was given; from then on it runs that one.
#[test]
fn the_npm_launcher_fetches_a_signed_program_once_and_runs_it() {
    let launcher = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../npm-host/bin/superci-host.js");
    let new: &'static str = "#!/bin/sh\necho \"ran: $*\"\n";
    let system = format!("{}-{}", if cfg!(target_os = "macos") { "darwin" } else { "linux" }, if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" });
    let run = |releases: &str, home: &std::path::Path| Command::new("node").arg(&launcher).args(["serve", "--x"]).env("SUPERCI_HOME", home).env("SUPERCI_HOST_RELEASES", releases).env("SUPERCI_HOST_SIGNED_BY", signer()).output().unwrap();
    let home = temp("npm-home");
    let (releases, asked) = scripted(vec![Some((200, signature(new.as_bytes()))), Some((200, new))]);
    let o = run(&releases, &home);
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("ran: serve --x") && home.join("bin/superci-host").is_file(), "{o:?}");
    let asked = asked.join().unwrap();
    assert!(asked[0].starts_with(&format!("GET /v0.0.0/superci-host-{system}.sig ")) && asked[1].starts_with(&format!("GET /v0.0.0/superci-host-{system} ")), "{asked:?}");
    // (Kept: run again, nothing asked of the releases.)
    let o = run("http://127.0.0.1:9", &home);
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("ran: serve --x"), "{o:?}");
    // Not signed with the release key, not there, or no release at all: said, and nothing kept.
    for (script, said) in [(vec![Some((200, "AAAA")), Some((200, new))], "is not signed with SuperCI's release key"), (vec![Some((404, ""))], ": 404")] {
        let other = temp("npm-other");
        let (releases, _) = scripted(script);
        let o = run(&releases, &other);
        assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains(said) && !other.join("bin").exists(), "{o:?}");
    }
    let o = run("http://127.0.0.1:9", &temp("npm-none"));
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("http://127.0.0.1:9/v0.0.0/"), "{o:?}");
}

/// A test's release key in place of SuperCI's (`SUPERCI_HOST_SIGNED_BY`): its public half, and a file's signature
/// with it as a release gives it (DER, in base64).
fn test_key() -> p256::ecdsa::SigningKey { p256::ecdsa::SigningKey::from_slice(&[7u8; 32]).unwrap() }
fn signer() -> &'static str {
    let point = test_key().verifying_key().to_encoded_point(false);
    Box::leak(point.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>().into_boxed_str())
}
fn signature(body: &[u8]) -> &'static str {
    use base64::Engine;
    use p256::ecdsa::signature::Signer;
    let sig: p256::ecdsa::Signature = test_key().sign(body);
    Box::leak(base64::engine::general_purpose::STANDARD.encode(sig.to_der().as_bytes()).into_boxed_str())
}

fn sha(b: &[u8]) -> String { use sha2::Digest; format!("sha256:{:x}", sha2::Sha256::digest(b)) }

/// An image's answers in a registry: its manifest at its tag (or an index there, and its manifest by digest), and its
/// layers.
/// Routes, each changed by `f`.
fn changed_routes(mut routes: Vec<Route>, f: &dyn Fn(&mut Route)) -> Vec<Route> { routes.iter_mut().for_each(f); routes }

fn image_routes(repo: &str, tag: &str, layers: &[(&[u8], &str)], index: bool) -> Vec<Route> { image_routes_saying(repo, tag, layers, index, serde_json::Value::Null) }

/// The same, its manifest saying these `annotations` (as SuperCI's copy of GitHub's image says its own).
fn image_routes_saying(repo: &str, tag: &str, layers: &[(&[u8], &str)], index: bool, annotations: serde_json::Value) -> Vec<Route> {
    let manifest = serde_json::json!({ "annotations": annotations, "layers": layers.iter().map(|(b, kind)| serde_json::json!({ "digest": sha(b), "mediaType": kind, "size": b.len() })).collect::<Vec<_>>() }).to_string().into_bytes();
    let digest = sha(&manifest);
    let mut routes: Vec<Route> = layers.iter().map(|(b, _)| (format!("/v2/{repo}/blobs/{}", sha(b)), 200, String::new(), Some(b.to_vec()))).collect();
    let json = "content-type: application/vnd.oci.image.manifest.v1+json\r\n".to_string();
    if index {
        let index = serde_json::json!({ "manifests": [{ "digest": digest, "platform": { "os": "linux", "architecture": REG_ARCH } }] }).to_string().into_bytes();
        routes.push((format!("/v2/{repo}/manifests/{tag}"), 200, json.clone(), Some(index)));
        routes.push((format!("/v2/{repo}/manifests/{digest}"), 200, json, Some(manifest)));
    } else {
        routes.push((format!("/v2/{repo}/manifests/{tag}"), 200, json, Some(manifest)));
    }
    routes
}

/// A VM kit whose VM never starts (its Cloud Hypervisor fails at once).
fn failing_kit() -> std::path::PathBuf {
    let kit = temp("kit");
    for f in ["superci-init", "mke2fs"] { std::fs::write(kit.join(f), b"x").unwrap() }
    std::fs::write(kit.join("cloud-hypervisor"), "#!/bin/sh\necho no VM here >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(kit.join("cloud-hypervisor"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    kit
}

/// The images a disk test's registry has: `reg.example/acme/app:1` (an index), GitHub's runner image, and the slim
/// and full ones (Ubuntu 26.04's, and 24.04's).
fn images() -> Vec<Route> {
    [image_routes("acme/app", "1", &[(b"layer one", GZIP)], true), image_routes("actions/actions-runner", "latest", &[(b"the runner", GZIP)], false),
        image_routes("catthehacker/ubuntu", "act-26.04", &[(&[1u8; 3000], GZIP)], false), image_routes("supercorp-ai/superci-image", "ubuntu26", &[(&[2u8; 3000], GZIP)], false),
        image_routes("catthehacker/ubuntu", "act-24.04", &[(&[3u8; 3000], GZIP)], false), image_routes("supercorp-ai/superci-image", "ubuntu24", &[(&[4u8; 3000], GZIP)], false)].concat()
}

/// The builder VM and registry are stand-ins. Give their host a fixed amount of free space
/// so unpacking the test archive on a small runner cannot change which disk requests fit.
#[cfg(target_os = "linux")]
fn disk_test_space() -> String {
    let free = temp("disk-space").join("free");
    std::fs::write(&free, "50").unwrap();
    free.display().to_string()
}

#[cfg(target_os = "linux")]
#[test]
fn an_images_layers_are_pulled_checked_by_their_digests_and_a_disk_not_made_is_said() {
    let free = disk_test_space();
    let kit = failing_kit();
    let disk = |reg: &str, folder: &std::path::Path, args: &[&str]| {
        let (folder, kit) = (format!("--folder={}", folder.display()), format!("--kit={}", kit.display()));
        let args = [&["disk", folder.as_str(), kit.as_str()][..], args].concat();
        ended(&args, &[("SUPERCI_HOST_REGISTRY", reg), ("SUPERCI_HOST_FREE", &free)])
    };
    let app = ["--image=reg.example/acme/app:1", "--job-disk-gb=1"];
    // Pulled (an index's image for this computer), its layers kept by their digests; the VM that makes the disk fails.
    // (The registry drops its first connection: asked again.)
    // (And cuts its first layer off midway, 4 of its 9 bytes come: the rest asked for, from where it stopped.)
    let (reg, cut, ranges) = cutting_first_layer(&dropping_first(&registry(images(), None, "")));
    let folder = temp("pull");
    let (code, said) = disk(&reg, &folder, &app);
    assert!(cut.load(std::sync::atomic::Ordering::SeqCst), "{said}");
    assert_eq!(ranges.lock().unwrap()[..2], ["bytes=0-8".to_string(), "bytes=4-8".to_string()], "{said}");
    assert!(said.contains("going on from 0 MB") && said.contains("Pulling reg.example/acme/app:1: layer 1 of 1, 0 of 1 MB."), "{said}");
    assert!(code == Some(1) && said.contains("Pulling reg.example/acme/app:1.") && said.contains("Pulling ghcr.io/actions/actions-runner:latest.")
        && said.contains("Unpacking 4 layers in a VM.") && said.contains("the image's disk was not made"), "{said}");
    // (No disk; GitHub's kernel beside where it would be, the builder's too.)
    let disks: Vec<String> = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(folder.join("blobs").join(sha(b"layer one").replace(':', "-")).is_file() && disks.len() == 1 && disks[0].ends_with(".ext4.kernel"), "{disks:?}");
    let kernel = folder.join("disks").join(&disks[0]);
    assert_eq!((std::fs::read(kernel.join("vmlinuz")).unwrap(), std::fs::read(kernel.join("modules/overlay.ko.zst")).unwrap()), (b"a kernel".to_vec(), b"overlay".to_vec()));
    // Again: what is kept is not fetched (a registry with no layers serves it as well).
    let manifests: Vec<Route> = images().into_iter().filter(|r| !r.0.contains("/blobs/")).collect();
    let (_, said) = disk(&registry(manifests, None, ""), &folder, &app);
    assert!(said.contains("Unpacking 4 layers in a VM."), "{said}");
    // A layer another maker is writing (one a host left running when it restarted): waited for, and what it kept
    // taken, not fetched again (this registry has none of it).
    let waits = temp("waits");
    let blob = waits.join("blobs").join(sha(b"layer one").replace(':', "-"));
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    let other = std::fs::File::create(blob.with_extension("lock")).unwrap();
    other.lock().unwrap();
    let no_layer: Vec<Route> = images().into_iter().filter(|r| r.0 != format!("/v2/acme/app/blobs/{}", sha(b"layer one"))).collect();
    let (folder_arg, kit_arg) = (format!("--folder={}", waits.display()), format!("--kit={}", kit.display()));
    let mut maker = program().args(["disk", &folder_arg, &kit_arg]).args(app).env("SUPERCI_HOST_EVERY_MS", "20").env("SUPERCI_HOST_KIT", "/nowhere")
        .envs(ubuntu().iter().map(|(k, v)| (*k, v.as_str()))).env("SUPERCI_HOST_REGISTRY", registry(no_layer, None, "")).env("SUPERCI_HOST_FREE", &free)
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn().unwrap();
    let mut lines = std::io::BufRead::lines(std::io::BufReader::new(maker.stderr.take().unwrap())).map_while(Result::ok);
    let mut said = String::new();
    for line in lines.by_ref() { said += &line; said += "\n"; if line.contains("layer 1 of 1 (1 MB)") { break } }
    std::fs::write(&blob, b"layer one").unwrap();
    drop(other);
    said.extend(lines.map(|l| l + "\n"));
    maker.wait().unwrap();
    assert!(said.contains("Unpacking 4 layers in a VM.") && !said.contains("came as"), "{said}");
    // From a registry that gives a layer whole when a part is asked for: taken whole.
    let whole = changed_routes(images(), &|r: &mut Route| if r.0.contains("/blobs/") { r.2 = "accept-ranges: none\r\n".into() });
    let (_, said) = disk(&registry(whole, None, ""), &temp("whole"), &app);
    assert!(said.contains("Unpacking 4 layers in a VM."), "{said}");
    // A Mac's x64 jobs' disk (an arm64 computer's: here this one taken for it): the image's amd64 build, in a folder of
    // its own, and its twins over it, named by that build's digest. None made: said, Rosetta alone; so for an image
    // named without its tag (the twins of one named so asked for by its whole name).
    let amd64 = |mut routes: Vec<Route>| {
        for r in routes.iter_mut().filter(|r| r.0 == "/v2/acme/app/manifests/1" || r.0 == "/v2/acme/app/manifests/latest") { r.3 = Some(String::from_utf8(r.3.clone().unwrap()).unwrap().replace(REG_ARCH, "amd64").into_bytes()) }
        routes
    };
    let x64 = |routes: Vec<Route>, image: &str| {
        let folder = temp("x64");
        let (code, said) = ended(&["disk", &format!("--folder={}", folder.display()), &format!("--kit={}", kit.display()), "--arch=x64", &format!("--image={image}"), "--job-disk-gb=1"],
            &[("SUPERCI_HOST_REGISTRY", &registry(routes, None, "")), ("SUPERCI_HOST_FREE", &free), ("SUPERCI_HOST_ARCH", "arm64")]);
        // (Its builder VM run by Rosetta, which a computer that is no Mac has not.)
        assert!(code == Some(1) && said.contains("Rosetta runs on a Mac only") && folder.join("x64/blobs").is_dir() && !folder.join("blobs").exists(), "{said}");
        said
    };
    let said = x64(amd64(images()), "reg.example/acme/app:1");
    assert!(said.contains("No twins for this image (acme/app:twins-") && said.contains("its x64 jobs run on Rosetta alone.") && said.contains("Unpacking 4 layers in a VM."), "{said}");
    let said = x64(amd64([images(), image_routes("acme/app", "latest", &[(b"layer one", GZIP)], true)].concat()), "reg.example:5000/acme/app");
    assert!(said.contains("No twins for this image (acme/app:twins-") && said.contains("Unpacking 4 layers in a VM."), "{said}");
    let build = amd64(images()).into_iter().find(|r| r.0.starts_with("/v2/acme/app/manifests/sha256:")).unwrap().0.rsplit(':').next().unwrap().to_string();
    let twins = image_routes("acme/app", &format!("twins-{build}"), &[(b"its twins", GZIP)], false);
    let said = x64(amd64([images(), twins].concat()), "reg.example/acme/app:1");
    assert!(said.contains("Pulled its twins.") && said.contains("Unpacking 5 layers in a VM."), "{said}");
    // Behind a registry's token, as GitHub's and Docker Hub's are (anonymous, for public images).
    let (_, said) = disk(&registry(images(), Some("t1"), r#"Bearer realm="{url}/token",service="reg",scope="pull""#), &temp("token"), &app);
    assert!(said.contains("Unpacking 4 layers in a VM."), "{said}");

    // A job's disk beside it beyond the room: refused before a layer is pulled, saying the slim image's size.
    let (code, said) = disk(&reg, &temp("room"), &["--image=reg.example/acme/app:1", "--job-disk-gb=16000"]);
    assert!(code == Some(1) && said.contains("reg.example/acme/app:1 needs about 1 GB and a job 16000 GB, with 10 GB kept free;") && said.ends_with("lower --disk-gb, or use --image=slim (fewer tools, about 1 GB)\n") && !said.contains("Pulling"), "{said}");
    let (_, said) = disk(&reg, &temp("room"), &["--image=full", "--job-disk-gb=16000"]);
    assert!(said.contains("GitHub's full image needs about 1 GB"), "{said}");
    let (_, said) = disk(&reg, &temp("room"), &["--image=slim", "--job-disk-gb=16000"]);
    assert!(said.trim_end().ends_with("lower --disk-gb"), "{said}");
    // (Either on Ubuntu 24.04, by its name.)
    for (image, named) in [("full24", "supercorp-ai/superci-image:ubuntu24"), ("slim24", "catthehacker/ubuntu:act-24.04")] {
        let (_, said) = disk(&reg, &temp("room"), &[&format!("--image={image}"), "--job-disk-gb=16000"]);
        assert!(said.contains(&format!("ghcr.io/{named} needs about 1 GB")), "{said}");
    }

    // What a registry answers that is no image this computer takes, each said.
    let changed = |f: &dyn Fn(&mut Route)| { let mut r = images(); r.iter_mut().for_each(f); r };
    let index_of = |arch: &str| changed(&|r: &mut Route| if r.0 == "/v2/acme/app/manifests/1" { r.3 = Some(String::from_utf8(r.3.clone().unwrap()).unwrap().replace(REG_ARCH, arch).into_bytes()) });
    for (routes, token, challenge, why) in [
        (index_of("s390x"), None, "", format!("reg.example/acme/app:1 has no linux/{REG_ARCH} image")),
        (changed(&|r: &mut Route| if r.0.starts_with("/v2/acme/app/manifests/sha256") { r.3 = Some(String::from_utf8(r.3.clone().unwrap()).unwrap().replace("tar+gzip", "tar+zstd").into_bytes()) }), None, "", "a layer of application/vnd.oci.image.layer.v1.tar+zstd, not gzip".into()),
        (changed(&|r: &mut Route| if r.0.contains("/acme/app/blobs/") { r.3 = Some(b"another layer".to_vec()) }), None, "", format!("layer {} came as {}", sha(b"layer one"), sha(&b"another layer"[..9]))),
        (changed(&|r: &mut Route| if r.0.contains("/acme/app/blobs/") { r.1 = 500 }), None, "", format!("layer {}: 500", sha(b"layer one"))),
        (changed(&|r: &mut Route| if r.0 == "/v2/acme/app/manifests/1" { r.1 = 404 }), None, "", "acme/app:1: 404".into()),
        (images(), Some("t1"), r#"Bearer realm="{url}/empty",service="reg",scope="pull""#, "acme/app: no token".into()),
        (images(), Some("t1"), r#"Basic realm="reg""#, "acme/app: asks for a sign-in".into()),
        (changed(&|r: &mut Route| if r.0 == "/v2/acme/app/manifests/1" { r.3 = Some(b"not a manifest".to_vec()) }), None, "", "expected".into()),
        // (Its token taken for its manifests, refused for a layer.)
        (changed(&|r: &mut Route| if r.0.contains("/acme/app/blobs/") { r.1 = 401 }), Some("t1"), r#"Bearer realm="{url}/token",service="reg",scope="pull""#, format!("layer {}: 401", sha(b"layer one"))),
    ] {
        let (code, said) = disk(&registry(routes, token, challenge), &temp("refused"), &app);
        assert!(code == Some(1) && said.contains(&why), "{why}: {said}");
    }
    // A token the registry does not take after all; and a registry that does not answer.
    let (code, said) = disk(&registry(images(), Some("t1"), r#"Bearer realm="{url}/wrong",service="reg",scope="pull""#), &temp("refused"), &app);
    assert!(code == Some(1) && said.contains("acme/app:1: 401"), "{said}");
    let (code, said) = disk("http://127.0.0.1:9", &temp("down"), &app);
    assert!(code == Some(1) && said.contains("acme/app: "), "{said}");
    // Images named as Docker names them: Docker Hub's short names, a digest, and a registry's address with its port;
    // an index whose first image is another system's.
    let windows_first = |r: &mut Route| if r.0 == "/v2/acme/app/manifests/1" {
        let mut index: serde_json::Value = serde_json::from_slice(r.3.as_ref().unwrap()).unwrap();
        index["manifests"].as_array_mut().unwrap().insert(0, serde_json::json!({ "digest": "sha256:0", "platform": { "os": "windows", "architecture": REG_ARCH } }));
        r.3 = Some(index.to_string().into_bytes());
    };
    let named = [image_routes("library/alpine", "3", &[(b"alpine", GZIP)], false), image_routes("acme/app", "latest", &[(b"app", GZIP)], false), changed(&windows_first)].concat();
    let reg = registry(named, None, "");
    let digest = images().into_iter().find(|r| r.0.starts_with("/v2/acme/app/manifests/sha256")).unwrap().0.rsplit('/').next().unwrap().to_string();
    for image in ["alpine:3", "acme/app", &format!("reg.example/acme/app@{digest}"), "localhost:5000/acme/app:1"] {
        let (_, said) = disk(&reg, &temp("named"), &[&format!("--image={image}"), "--job-disk-gb=1"]);
        assert!(said.contains(&format!("Pulling {image}.")) && said.contains("Unpacking 4 layers in a VM."), "{image}: {said}");
    }
}

/// A VM kit whose builder VM says this of the disk it made (its Cloud Hypervisor writes it to the VM's console).
#[cfg(target_os = "linux")]
fn saying_kit(said: &str) -> std::path::PathBuf {
    let kit = failing_kit();
    std::fs::write(kit.join("cloud-hypervisor"), format!("#!/bin/sh\nfor a in \"$@\"; do case \"$a\" in file=*) echo '{said}' > \"${{a#file=}}\";; esac; done\n")).unwrap();
    kit
}

/// Disks left by 0.23.3, without GitHub's kernel (nor, Slim's, the runner's ICU package): made again, then reused.
#[cfg(target_os = "linux")]
#[test]
fn disks_made_before_githubs_kernel_are_made_again() {
    let free = disk_test_space();
    let reg = registry(images(), None, "");
    for (image, tag) in [("slim", "act-26.04"), ("full", "ubuntu26")] {
        let folder = temp(image);
        let disks = folder.join("disks");
        std::fs::create_dir_all(&disks).unwrap();
        // These registry fixtures have one manifest per tag, without an index.
        let key = sha(format!("2 {tag}: latest:home/runner/").as_bytes());
        let old = disks.join(format!("{}.ext4", key.trim_start_matches("sha256:")));
        std::fs::write(&old, b"before the upgrade").unwrap();
        let disk = |kit: &std::path::Path| {
            let (code, said) = ended(&["disk", &format!("--folder={}", folder.display()), &format!("--kit={}", kit.display()), &format!("--image={image}"), "--job-disk-gb=1"],
                &[("SUPERCI_HOST_REGISTRY", &reg), ("SUPERCI_HOST_FREE", &free)]);
            assert_eq!(code, Some(0), "{said}");
            std::path::PathBuf::from(said.lines().find(|line| line.ends_with(".ext4")).unwrap())
        };
        let made = disk(&saying_kit("build: /dev/vda made, 2 files"));
        assert!(made != old && !old.exists(), "{image}");
        // Reusing a suitable disk must work even when no VM can start to make one.
        assert_eq!(disk(&failing_kit()), made);
    }
}

/// An image's disk said made by its builder VM: kept, and what the disks and layers before it left removed (but the
/// disk a running job boots from); one said not made, said.
#[cfg(target_os = "linux")]
#[test]
fn an_images_disk_made_is_kept_and_what_it_replaces_goes() {
    let free = disk_test_space();
    let reg = registry(images(), None, "");
    let disk = |kit: &std::path::Path, folder: &std::path::Path| ended(&["disk", &format!("--folder={}", folder.display()), &format!("--kit={}", kit.display()), "--image=reg.example/acme/app:1", "--job-disk-gb=1"], &[("SUPERCI_HOST_REGISTRY", &reg), ("SUPERCI_HOST_FREE", &free)]);
    let folder = temp("made");
    for d in ["disks/other.ext4", "disks/other.part", "disks/running.ext4", "blobs/sha256-old"] { std::fs::create_dir_all(folder.join(d).parent().unwrap()).unwrap(); std::fs::write(folder.join(d), "x").unwrap() }
    for d in ["disks/other.build", "disks/other.ext4.kernel", "disks/running.ext4.kernel"] { std::fs::create_dir_all(folder.join(d)).unwrap() }
    for (job, kept) in [("a", Some(serde_json::json!({ "disk": folder.join("disks/running.ext4") }).to_string())), ("b", Some("not json".to_string())), ("c", None)] {
        std::fs::create_dir_all(folder.join("jobs").join(job)).unwrap();
        if let Some(k) = kept { std::fs::write(folder.join("jobs").join(job).join("job.json"), k).unwrap() }
    }
    let (code, said) = disk(&saying_kit("build: /dev/vda made, 2 files"), &folder);
    assert_eq!(code, Some(0), "{said}");
    // (The disk's path on its own line: what it prints.)
    let made = said.lines().find(|l| l.ends_with(".ext4")).unwrap_or_default().to_string();
    assert!(made.ends_with(".ext4") && std::path::Path::new(&made).is_file(), "{said}");
    let mut disks: Vec<String> = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    disks.sort();
    let name = std::path::Path::new(&made).file_name().unwrap().to_string_lossy().to_string();
    let mut want = vec!["running.ext4".to_string(), "running.ext4.kernel".to_string(), format!("{name}.kernel"), name];
    want.sort();
    assert_eq!(disks, want);
    // (And all it was made of: the next image shares none of it.)
    assert!(!folder.join("blobs").exists());
    // Looked for again: found made, with nothing fetched (a registry with no layers) and no VM started.
    let bare = registry(images().into_iter().filter(|r| !r.0.contains("/blobs/")).collect(), None, "");
    let again = |ubuntu: &[(&'static str, String)]| {
        let envs: Vec<(&str, &str)> = [("SUPERCI_HOST_REGISTRY", bare.as_str()), ("SUPERCI_HOST_FREE", free.as_str())].into_iter().chain(ubuntu.iter().map(|(k, v)| (*k, v.as_str()))).collect();
        ended(&["disk", &format!("--folder={}", folder.display()), &format!("--kit={}", failing_kit().display()), "--image=reg.example/acme/app:1", "--job-disk-gb=1"], &envs)
    };
    std::fs::create_dir_all(folder.join("blobs")).unwrap();
    std::fs::write(folder.join("blobs/kept-by-an-earlier-version"), "x").unwrap();
    let (code, said) = again(&[]);
    assert!(code == Some(0) && said.trim() == made && !folder.join("blobs").exists(), "{said}");
    // Its kernel kept without a module this version boots: its packages alone fetched again. With them nowhere: said, the
    // disk left as it is.
    let module = std::path::PathBuf::from(format!("{made}.kernel")).join("modules/overlay.ko.zst");
    std::fs::remove_file(&module).unwrap();
    let (code, said) = again(&[(ubuntu()[0].0, "http://127.0.0.1:9".into())]);
    assert!(code == Some(1) && said.contains("http://127.0.0.1:9") && !module.exists() && std::path::Path::new(&made).is_file(), "{said}");
    let (code, said) = again(&[]);
    assert!(code == Some(0) && said.contains("Getting GitHub's kernel") && !said.contains("Pulling") && module.is_file() && !folder.join("blobs").exists(), "{said}");
    // Said not made by its VM: why.
    let (code, said) = disk(&saying_kit("build: /dev/vda: no room"), &temp("not-made"));
    assert!(code == Some(1) && said.contains("the image's disk was not made: build: /dev/vda: no room"), "{said}");
    // Each step of one said made failing: said.
    let kit = saying_kit("build: /dev/vda made");
    sweep(&|envs| {
        let mut envs = envs.to_vec();
        envs.push(("SUPERCI_HOST_REGISTRY", &reg));
        envs.push(("SUPERCI_HOST_FREE", &free));
        within(&["disk", &format!("--folder={}", temp("swept-made").display()), &format!("--kit={}", kit.display()), "--image=reg.example/acme/app:1", "--job-disk-gb=1"], &envs, std::time::Duration::from_secs(20))
    });
}

/// GitHub's small image for a computer's jobs, as a job's process has it made: pulled with GitHub's runner and its kernel,
/// made a disk, and kept in its folder; each step failing is said.
#[cfg(target_os = "linux")]
#[test]
fn githubs_small_image_is_pulled_and_made_a_disk() {
    let free = disk_test_space();
    let tag = format!("ubuntu-slim-{}{}", superci_core::ours::SLIM_BUILD, if cfg!(target_arch = "aarch64") { "-arm64" } else { "" });
    let reg = registry([image_routes("supercorp-ai/superci-image", &tag, &[(b"the small one", GZIP)], false), image_routes("actions/actions-runner", "latest", &[(b"the runner", GZIP)], false)].concat(), None, "");
    let make = |kit: &std::path::Path, x64: bool, envs: &[(&str, &str)]| {
        let top = temp("small");
        let (at, made) = (top.join("ubuntu-slim/1-1-x"), top.join("ubuntu-slim/1-1-x.make"));
        std::fs::create_dir_all(&made).unwrap();
        std::fs::write(made.join("order.json"), serde_json::json!({ "folders": [], "keys": [], "base": at, "to": at, "repo": "", "cpu": 2, "memory_mb": 1024, "kit": kit, "x64": x64, "macos": false, "most_gb": 0, "job": "a" }).to_string()).unwrap();
        let envs = [&[("SUPERCI_HOST_REGISTRY", reg.as_str()), ("SUPERCI_HOST_FREE", free.as_str())], envs].concat();
        (within(&["image", &format!("--dir={}", made.display())], &envs, std::time::Duration::from_secs(20)), at)
    };
    let kit = saying_kit("build: /dev/vda made, 2 files");
    // (For x64 jobs, as a Mac's are, by a stand-in for its Rosetta: on this x64 computer, the same as its own.)
    let rosetta = temp("small-rosetta");
    std::fs::write(rosetta.join("rosetta"), "").unwrap();
    std::fs::write(rosetta.join("virtiofsd"), "#!/bin/sh\necho 'Waiting for vhost-user socket' >&2\nexec sleep 20\n").unwrap();
    std::fs::set_permissions(rosetta.join("virtiofsd"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (said, at) = make(&kit, cfg!(target_arch = "x86_64"), &[("SUPERCI_HOST_ROSETTA", rosetta.to_str().unwrap())]);
    assert!(said.contains(&format!("Pulling ghcr.io/supercorp-ai/superci-image:{tag}.")) && said.contains("Pulling ghcr.io/actions/actions-runner:latest.") && said.contains("Unpacking 4 layers in a VM."), "{said}");
    assert!(at.join("ready").is_file() && at.join("disk.img").is_file() && at.join("disk.img.kernel").is_dir(), "{said}");
    sweep(&|envs| make(&kit, false, envs).0);
}

/// An image's disk not made for want of room is made by itself once there is more (no restart): jobs only then.
/// A Linux computer taken for a Mac: the macOS jobs' image, not made for want of room, made once there is room.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_macos_image_not_made_for_want_of_room_is_made_once_there_is_room() {
    let (plane, _) = scripted(std::iter::repeat_n(Some((200, "{}")), 150).chain([Some((401, REMOVED))]).collect());
    let folder = joined_folder(&plane);
    let free = folder.join("free");
    std::fs::write(&free, "5").unwrap();
    let made = folder.join("made");
    // (More room once the host has said the image was not made: its status says so; not after a set time, which a host
    // slow to start under load would outlast.)
    let more = { let (free, folder) = (free.clone(), folder.clone()); std::thread::spawn(move || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !std::fs::read_to_string(folder.join("status.json")).unwrap_or_default().contains("needs about 60 GB here while it is made") && std::time::Instant::now() < end { std::thread::sleep(std::time::Duration::from_millis(20)) }
        std::fs::write(&free, "100").unwrap()
    }) };
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display()), "--macos-jobs=1"], &[("SUPERCI_HOST_OS", "macos"), ("SUPERCI_HOST_MACOS_IMAGE", made.to_str().unwrap()), ("SUPERCI_HOST_FREE", free.to_str().unwrap())]);
    more.join().unwrap();
    assert!(code == Some(1) && said.contains("The macOS jobs' image was not made: their image needs about 60 GB here while it is made, and 5 GB is free. Free some room") && said.contains("The macOS jobs' image is made."), "{said}");
}

/// An image's disk not made for another reason (its registry not reached, as when a name is not looked up for a
/// moment) is made again by itself after a wait that grows (no restart): its control plane told why meanwhile, jobs
/// once it is made.
#[cfg(target_os = "linux")]
#[test]
fn a_disk_not_made_for_want_of_its_registry_is_made_again_after_a_wait() {
    let served = with_computers();
    let folder = temp("unreached");
    let free = disk_test_space();
    let (mut first, rx) = serving_with(&served, &folder, &["--disk-gb=1"], &[("SUPERCI_HOST_FREE", &free)]);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    (0..200).find(|_| { std::thread::sleep(std::time::Duration::from_millis(50)); std::fs::read_to_string(folder.join("host.json")).is_ok_and(|j| j.contains(r#""host""#)) }).expect("joined");
    let _ = first.kill();
    let _ = first.wait();
    let up = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (reg, kit) = (down_until(&registry(images(), None, ""), up.clone()), saying_kit("build: /dev/vda made"));
    let (mut child, rx) = serving_with(&served, &folder, &[&format!("--kit={}", kit.display()), "--image=reg.example/acme/app:1", "--disk-gb=1"],
        &[("SUPERCI_HOST_REGISTRY", &reg), ("SUPERCI_HOST_FREE", &free), ("SUPERCI_HOST_KVM", &free), ("SUPERCI_HOST_IMAGE_RETRY_MS", "200")]);
    // (Not made, and tried again by itself: twice, the second after a longer wait.)
    for _ in 0..2 { line_with(&rx, "The job image's disk was not made"); line_with(&rx, "Making the job image's disk"); }
    let host = || served.store.under("host:").iter().map(|(_, h)| h.to_string()).collect::<String>();
    // (Its control plane told why: in its notes, or, as it is tried again, in what it is making.)
    assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); host().contains("Peer disconnected") }), "{}", host());
    up.store(true, std::sync::atomic::Ordering::SeqCst);
    line_with(&rx, "The job image's disk is made.");
    assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); let h = host(); !h.contains("Peer disconnected") && !h.contains(r#""making""#) }), "{}", host());
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(target_os = "linux")]
#[test]
fn a_disk_not_made_for_want_of_room_is_made_once_there_is_room() {
    let served = with_computers();
    let folder = temp("roomless");
    let free = temp("roomless-free").join("free");
    std::fs::write(&free, "5").unwrap();
    // (Joined first, so the running job below is one of the CI it serves: a job of a CI it does not is stopped.)
    let (mut first, rx) = serving_with(&served, &folder, &["--disk-gb=1"], &[("SUPERCI_HOST_FREE", free.to_str().unwrap())]);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    let host = (0..200).find_map(|_| { std::thread::sleep(std::time::Duration::from_millis(50)); std::fs::read_to_string(folder.join("host.json")).ok()
        .and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok()).and_then(|j| j["joins"][0]["host"].as_str().map(str::to_string)) }).expect("joined");
    let _ = first.kill();
    let _ = first.wait();
    // (And one its control plane gave it, taken: a job running that its control plane did not give is stopped.)
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    served.store.0.lock().unwrap().insert(format!("hwork:{host}:a"), serde_json::json!({ "name": "a", "job": "job:1", "work": {}, "cpu": 1, "ram_gb": 1, "disk_gb": 1, "at_ms": now, "taken_ms": now, "counted_mb": 1024 }).to_string());
    // (A disk of the image before, made and bootable, that no job boots: it goes before the new one is tried, as its
    // room is what the new one needs; one a running job boots stays.)
    for d in ["disks/older.ext4", "disks/running.ext4"] { std::fs::create_dir_all(folder.join("disks")).unwrap(); std::fs::write(folder.join(d), "x").unwrap() }
    for d in ["disks/older.ext4.kernel", "disks/running.ext4.kernel", "jobs/a"] { std::fs::create_dir_all(folder.join(d)).unwrap() }
    std::fs::write(folder.join("jobs/a/job.json"), serde_json::json!({ "disk": folder.join("disks/running.ext4"), "disk_gb": 1 }).to_string()).unwrap();
    // (Running for real, its folder locked by its process: a folder with none is a job that ended, removed as the host
    // starts, at the same time as the disk is looked at, and its disk with it. Longer than a loaded computer takes to get
    // there; ended by the test.)
    let mut job = locked_job_for(&folder.join("jobs/a"), "300");
    std::fs::write(folder.join("jobs/a/state.json"), serde_json::json!({ "name": "a", "host": host, "pid": job.id(), "cpu": 1, "memory_mb": 1024, "until_ms": 4102444800000u64, "version": "0" }).to_string()).unwrap();
    let (reg, kit) = (registry(images(), None, ""), saying_kit("build: /dev/vda made"));
    // (Its builder VM a second long: its step is seen by its control plane meanwhile.)
    let ch = kit.join("cloud-hypervisor");
    std::fs::write(&ch, std::fs::read_to_string(&ch).unwrap().replacen("\n", "\nsleep 1\n", 1)).unwrap();
    let (mut child, rx) = serving_with(&served, &folder, &[&format!("--kit={}", kit.display()), "--image=reg.example/acme/app:1", "--disk-gb=1"],
        &[("SUPERCI_HOST_REGISTRY", &reg), ("SUPERCI_HOST_FREE", free.to_str().unwrap()), ("SUPERCI_HOST_KVM", free.to_str().unwrap())]);
    let not_made = line_with(&rx, "The job image's disk was not made");
    assert!(not_made.contains("5 GB is free here. Free some room"), "{not_made}");
    let disks = || { let mut d: Vec<String> = std::fs::read_dir(folder.join("disks")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); d.sort(); d };
    assert_eq!(disks(), ["running.ext4", "running.ext4.kernel"], "{not_made}; jobs: {:?}", std::fs::read_dir(folder.join("jobs")).into_iter().flatten().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
    // (No more room than then: not tried again; its control plane told why it takes no jobs.)
    let told = (0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(50)); served.store.under("host:").iter().any(|(_, h)| h.to_string().contains("No jobs: ")) });
    assert!(told && !rx.try_iter().any(|l| l.contains("Making the job image's disk")));
    std::fs::write(&free, "50").unwrap();
    line_with(&rx, "Making the job image's disk");
    let host = || served.store.under("host:").iter().map(|(_, h)| h.to_string()).collect::<String>();
    assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); host().contains(r#""making":{"image":"Unpacking"#) }), "{}", host());
    line_with(&rx, "The job image's disk is made.");
    assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); !host().contains(r#""making""#) }), "{}", host());
    // (Room for one more 1 GB disk and the 10 GB kept: nothing said of it; a GB less, said.)
    for (gb, said) in [("11", false), ("10", true)] {
        std::fs::write(&free, gb).unwrap();
        let note = "No further jobs: a job's disk is 1 GB, with 10 GB kept free; 10 GB is free here. Free some room, or lower --disk-gb.";
        assert!((0..200).any(|_| { std::thread::sleep(std::time::Duration::from_millis(20)); host().contains(&format!(r#""free_disk_gb":{gb}"#)) && host().contains(note) == said }), "{gb}: {}", host());
    }
    let _ = child.kill();
    let _ = child.wait();
    let _ = job.kill();
    let _ = job.wait();
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_an_images_disk_made_failing_is_said() {
    let free = disk_test_space();
    // (Its layers given whole when a part is asked for, as some registries give them: that way's steps too.)
    let whole = changed_routes(images(), &|r: &mut Route| if r.0.contains("/blobs/") { r.2 = "accept-ranges: none\r\n".into() });
    let reg = registry(whole, Some("t1"), r#"Bearer realm="{url}/token",service="reg",scope="pull""#);
    let parts = kit_parts(|_| {});
    sweep(&|envs| {
        let mut envs = envs.to_vec();
        envs.push(("SUPERCI_HOST_REGISTRY", &reg));
        envs.push(("SUPERCI_HOST_FREE", &free));
        envs.extend(parts.iter().map(|(k, v)| (*k, v.as_str())));
        within(&["disk", &format!("--folder={}", temp("swept-disk").display()), "--image=reg.example/acme/app:1", "--job-disk-gb=1"], &envs, std::time::Duration::from_secs(20))
    });
}

#[cfg(target_os = "linux")]
/// What a kit is made of in a test (`SUPERCI_HOST_CARRIED`, `SUPERCI_HOST_FETCHED`): carried files of its own, and a
/// Cloud Hypervisor that fails at once, fetched from a server of its own (`change` changing its answers).
fn kit_parts(change: impl Fn(&mut Route)) -> [(&'static str, String); 3] {
    let carried = temp("carried");
    for f in ["superci-init", "mke2fs", "mke2fs.LICENSES"] { std::fs::write(carried.join(f), b"x").unwrap() }
    let ch = b"#!/bin/sh\necho no VM here >&2\nexit 1\n".to_vec();
    let mut routes: Vec<Route> = vec![("/ch".into(), 200, String::new(), Some(ch.clone()))];
    routes.iter_mut().for_each(change);
    let at = registry(routes, None, "");
    let hex = |b: &[u8]| sha(b).trim_start_matches("sha256:").to_string();
    [("SUPERCI_HOST_KIT", String::new()), ("SUPERCI_HOST_CARRIED", carried.display().to_string()), ("SUPERCI_HOST_FETCHED", format!("cloud-hypervisor {at}/ch {}", hex(&ch)))]
}

#[cfg(target_os = "linux")]
#[test]
fn a_kit_is_made_of_what_the_program_carries_and_what_it_fetches_checked_by_its_sha256() {
    let free = disk_test_space();
    let reg = registry(images(), None, "");
    let disk = |folder: &std::path::Path, parts: &[(&'static str, String)]| {
        let envs: Vec<(&str, &str)> = [("SUPERCI_HOST_REGISTRY", reg.as_str()), ("SUPERCI_HOST_FREE", free.as_str())].into_iter().chain(parts.iter().map(|(k, v)| (*k, v.as_str()))).collect();
        ended(&["disk", &format!("--folder={}", folder.display()), "--image=reg.example/acme/app:1", "--job-disk-gb=1"], &envs)
    };
    // Made in the computer's folder, for this version: its VM (one that fails here) is started from it.
    let folder = temp("kit-made");
    let (code, said) = disk(&folder, &kit_parts(|_| {}));
    assert!(code == Some(1) && said.contains("Getting the VM's programs.") && said.contains("Unpacking 4 layers in a VM.") && said.contains("the image's disk was not made"), "{said}");
    let kit = folder.join("kit").join(env!("CARGO_PKG_VERSION"));
    let mut files: Vec<String> = std::fs::read_dir(&kit).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    files.sort();
    assert_eq!(files, ["cloud-hypervisor", "mke2fs", "mke2fs.LICENSES", "superci-init"]);
    // Made already: nothing fetched again (from a server that has nothing now).
    let (_, said) = disk(&folder, &kit_parts(|r| r.1 = 404));
    assert!(said.contains("Unpacking 4 layers in a VM."), "{said}");
    // A build carrying no VM programs, a file not there, and one not the one pinned: each said, nothing half-fetched kept.
    let (code, said) = disk(&temp("kit-none"), &[("SUPERCI_HOST_KIT", String::new()), ("SUPERCI_HOST_CARRIED", temp("carried-none").display().to_string())]);
    assert!(code == Some(1) && said.contains("this build of superci-host carries no VM programs (./build.sh makes them)"), "{said}");
    let (code, said) = disk(&temp("kit-404"), &kit_parts(|r| if r.0 == "/ch" { r.1 = 404 }));
    assert!(code == Some(1) && said.contains("/ch: http status: 404"), "{said}");
    let folder = temp("kit-other");
    let (code, said) = disk(&folder, &kit_parts(|r| if r.0 == "/ch" { r.3 = Some(b"another program".to_vec()) }));
    assert!(code == Some(1) && said.contains("/ch is not the one pinned"), "{said}");
    assert!(!folder.join("kit").join(env!("CARGO_PKG_VERSION")).join("cloud-hypervisor.part").exists() && !folder.join("kit").join(env!("CARGO_PKG_VERSION")).join("cloud-hypervisor").exists());
}

/// GitHub's kernel for an image's disk: fetched from Ubuntu's archive, each package checked by its SHA-256 and kept with
/// the layers, the kernel (an arm one's gzipped in its package: uncompressed) and the modules superci-init loads first
/// unpacked beside the disk, the builder VM booted with them; the one an image says its runner booted (SuperCI's copy
/// of GitHub's image) taken in place of the one for its Ubuntu release. A package not there, not the one pinned, not a
/// Debian package or not whole, or without what is taken from it: said, nothing unpacked.
#[cfg(target_os = "linux")]
#[test]
fn githubs_kernel_is_fetched_from_ubuntu_checked_and_unpacked_beside_the_disk() {
    let free = disk_test_space();
    let kit = failing_kit();
    let gz = |b: &[u8]| { use std::io::Write; let mut g = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()); g.write_all(b).unwrap(); g.finish().unwrap() };
    let disk = |reg: &str, ubuntu: &[(&'static str, String)], folder: &std::path::Path, image: &str| {
        let envs: Vec<(&str, &str)> = [("SUPERCI_HOST_REGISTRY", reg), ("SUPERCI_HOST_FREE", free.as_str())].into_iter().chain(ubuntu.iter().map(|(k, v)| (*k, v.as_str()))).collect();
        ended(&["disk", &format!("--folder={}", folder.display()), &format!("--kit={}", kit.display()), &format!("--image={image}"), "--job-disk-gb=1"], &envs)
    };
    let kernel_of = |folder: &std::path::Path| std::fs::read_dir(folder.join("disks")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".kernel"));
    let reg = registry(images(), None, "");
    let (k, m) = kernel_debs();
    let same = |b: &Vec<u8>| (b.clone(), b.clone(), 200);
    // Fetched, kept, unpacked (an arm kernel, gzipped: uncompressed); the builder VM boots it (here it fails).
    let arm = deb(&[("./boot/vmlinuz-9.9-test", &gz(b"an arm kernel"))]);
    let folder = temp("kernel");
    // (Disks an earlier version made, with no kernel beside them, and an earlier image's: removed first, but one a running
    // job boots from.)
    let disks = folder.join("disks");
    std::fs::create_dir_all(disks.join("booted.ext4.kernel")).unwrap();
    std::fs::create_dir_all(folder.join("jobs/running")).unwrap();
    for f in ["old.ext4", "running.ext4", "booted.ext4", "notes.txt"] { std::fs::write(disks.join(f), b"a disk").unwrap() }
    std::fs::write(folder.join("jobs/running/job.json"), serde_json::json!({ "disk": disks.join("running.ext4") }).to_string()).unwrap();
    // (An archive that cannot be reached first: the next one asked.)
    let [(k_at, at), pin] = ubuntu_of(same(&arm), same(&m));
    let (code, said) = disk(&reg, &[(k_at, format!("http://127.0.0.1:9 {at}")), pin], &folder, "reg.example/acme/app:1");
    assert!(code == Some(1) && said.contains("Getting GitHub's kernel: linux-image-unsigned-9.9-test_9.9.1_") && said.contains("the image's disk was not made"), "{said}");
    // (And, as a new disk is made, the earlier image's disk that no job boots, with its kernel: its room is the new one's.)
    assert!(["old.ext4", "booted.ext4", "booted.ext4.kernel"].iter().all(|f| !disks.join(f).exists()) && ["running.ext4", "notes.txt"].iter().all(|f| disks.join(f).exists()));
    let kernel = kernel_of(&folder).expect("its kernel");
    assert_eq!((std::fs::read(kernel.join("vmlinuz")).unwrap(), std::fs::read(kernel.join("modules/overlay.ko.zst")).unwrap()), (b"an arm kernel".to_vec(), b"overlay".to_vec()));
    // (Overlayfs; on arm the VM's clock too, PL031; and Rosetta's virtiofs where the kernel has it as a module (its
    // binfmt_misc not: built in), which of those it was kept beside them.)
    let mut taken: Vec<String> = std::fs::read_dir(kernel.join("modules")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    taken.sort();
    assert_eq!(taken, if cfg!(target_arch = "aarch64") { vec!["optional", "overlay.ko.zst", "rtc-pl031.ko.zst", "virtiofs.ko.zst"] } else { vec!["optional", "overlay.ko.zst", "virtiofs.ko.zst"] });
    assert_eq!(std::fs::read_to_string(kernel.join("modules/optional")).unwrap(), "virtiofs.ko.zst");
    assert!(folder.join("blobs").join(sha(&arm).replace(':', "-")).is_file() && folder.join("blobs").join(sha(&m).replace(':', "-")).is_file());
    // One kept without a module taken now (as an earlier build kept it): unpacked again from the packages kept.
    std::fs::remove_file(kernel.join("modules/overlay.ko.zst")).unwrap();
    let (_, said) = disk(&reg, &[(ubuntu_of(same(&arm), same(&m))[0].0, "http://127.0.0.1:9".into()), ubuntu_of(same(&arm), same(&m))[1].clone()], &folder, "reg.example/acme/app:1");
    assert!(!said.contains("Getting GitHub's kernel") && said.contains("the image's disk was not made"), "{said}");
    assert_eq!(std::fs::read(kernel.join("modules/overlay.ko.zst")).unwrap(), b"overlay");
    // (So too one kept without the list of those taken too.)
    std::fs::remove_file(kernel.join("modules/optional")).unwrap();
    let (_, said) = disk(&reg, &[(ubuntu_of(same(&arm), same(&m))[0].0, "http://127.0.0.1:9".into()), ubuntu_of(same(&arm), same(&m))[1].clone()], &folder, "reg.example/acme/app:1");
    assert!(!said.contains("Getting GitHub's kernel") && kernel.join("modules/optional").is_file(), "{said}");
    // (And one kept without the kernel itself.)
    std::fs::remove_file(kernel.join("vmlinuz")).unwrap();
    let (_, said) = disk(&reg, &[(ubuntu_of(same(&arm), same(&m))[0].0, "http://127.0.0.1:9".into()), ubuntu_of(same(&arm), same(&m))[1].clone()], &folder, "reg.example/acme/app:1");
    assert!(!said.contains("Getting GitHub's kernel") && kernel.join("vmlinuz").is_file(), "{said}");
    // The one the image says its runner booted, in place of its release's.
    let said_k = deb(&[("./boot/vmlinuz-9.8-said", b"the runner's kernel")]);
    // (Its modules under /lib/modules, as 24.04's packages have them.)
    let said_m = deb(&[("./lib/modules/9.8-said/kernel/fs/overlayfs/overlay.ko.zst", b"its overlay"), ("./lib/modules/9.8-said/kernel/drivers/rtc/rtc-pl031.ko.zst", b"its pl031")]);
    let ubuntu = ubuntu_pinning("9.8-said 9.8.1", same(&said_k), same(&said_m));
    let pin = ubuntu[1].1.clone();
    let saying = registry([image_routes_saying("acme/runner", "1", &[(b"layer one", GZIP)], false, serde_json::json!({ "dev.superci.kernel": pin })), images()].concat(), None, "");
    let folder = temp("kernel-said");
    // (This program's own pin for the image's release, not the one said: its archive has neither.)
    let (_, said) = disk(&saying, &[ubuntu[0].clone()], &folder, "reg.example/acme/runner:1");
    assert!(said.contains("the image's disk was not made"), "{said}");
    assert_eq!(std::fs::read(kernel_of(&folder).expect("its kernel").join("vmlinuz")).unwrap(), b"the runner's kernel");
    // Each package not there, not the one pinned, not a Debian package or not whole, or without what is taken from it.
    let named = |b: &[u8]| (b.to_vec(), b.to_vec(), 200);
    let cases: Vec<([(&'static str, String); 2], String)> = vec![
        (ubuntu_of((k.clone(), k.clone(), 404), same(&m)), format!("linux-image-unsigned-9.9-test_9.9.1_{DEB_ARCH}.deb: http status: 404")),
        (ubuntu_of(same(&k), (m.clone(), b"other".to_vec(), 200)), format!("linux-modules-9.9-test_9.9.1_{DEB_ARCH}.deb came as {}", sha(b"other"))),
        (ubuntu_of(named(&deb(&[("./boot/vmlinuz-other", b"k")])), same(&m)), format!("linux-image-unsigned-9.9-test_9.9.1_{DEB_ARCH}.deb has no boot/vmlinuz-9.9-test")),
        (ubuntu_of(named(&deb(&[])), same(&m)), "has no boot/vmlinuz-9.9-test".to_string()),
        (ubuntu_of(named(&deb(&[("./boot/vmlinuz-9.9-test", &[0x1f, 0x8b, 1, 2, 3])])), same(&m)), "its kernel: ".to_string()),
        (ubuntu_of(same(&k), named(&deb(&[("./usr/lib/modules/9.9-test/modules.order", b"")]))), "has not all of kernel/fs/overlayfs/overlay.ko.zst".to_string()),
        (ubuntu_of(named(b"a plain file"), same(&m)), "not a Debian package".to_string()),
        (ubuntu_of(named(b"abc"), same(&m)), "failed to fill whole buffer".to_string()),
        (ubuntu_of(named(&ar(&[("debian-binary", "4", b"2.0\n")])), same(&m)), "no data.tar in it".to_string()),
        (ubuntu_of(named(&ar(&[("control.tar", "lots", b"x")])), same(&m)), "not whole".to_string()),
        (ubuntu_of(named(&ar(&[("control.tar", "99", b"cut")])), same(&m)), "not whole".to_string()),
    ];
    for (ubuntu, says) in cases {
        let folder = temp("kernel-not");
        let (code, said) = disk(&reg, &ubuntu, &folder, "reg.example/acme/app:1");
        assert!(code == Some(1) && said.contains(&says), "{says}: {said}");
        // (Nothing of its kernel left, nor a disk.)
        assert_eq!(std::fs::read_dir(folder.join("disks")).map_or(0, |d| d.count()), 0, "{says}");
    }
}

/// On Windows, the modules its VMs' network is carried by (vsock and Hyper-V's sockets): taken with the kernel, kept
/// under `modules/link/` and put there in the VM's initramfs; a package without one refused. (Taken here on Linux as a
/// debug build takes them when told, `SUPERCI_HOST_LINK=1`.)
#[cfg(target_os = "linux")]
#[test]
fn the_modules_a_windows_vms_network_needs_are_kept_apart_and_put_in_its_initramfs() {
    let free = disk_test_space();
    // (A VM that keeps the initramfs it was given, then fails.)
    let kit = temp("kit-link");
    for f in ["superci-init", "mke2fs"] { std::fs::write(kit.join(f), b"x").unwrap() }
    let seen = kit.join("initrd-seen");
    let sized = kit.join("disk-size");
    std::fs::write(kit.join("cloud-hypervisor"), format!("#!/bin/sh\nwhile [ $# -gt 0 ]; do [ \"$1\" = --initramfs ] && cp \"$2\" {}; [ \"$1\" = --disk ] && {{ d=${{2#path=}}; wc -c < \"${{d%%,*}}\" > {}; }}; shift; done\necho no VM here >&2\nexit 1\n", seen.display(), sized.display())).unwrap();
    std::fs::set_permissions(kit.join("cloud-hypervisor"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let reg = registry(images(), None, "");
    let (k, _) = kernel_debs();
    let same = |b: &Vec<u8>| (b.clone(), b.clone(), 200);
    let modules = |link: &[(&str, &[u8])]| {
        let mut files: Vec<(String, &[u8])> = vec![("./usr/lib/modules/9.9-test/kernel/fs/overlayfs/overlay.ko.zst".into(), b"overlay"), ("./usr/lib/modules/9.9-test/kernel/drivers/rtc/rtc-pl031.ko.zst".into(), b"pl031")];
        files.extend(link.iter().map(|(m, b)| (format!("./usr/lib/modules/9.9-test/kernel/net/vmw_vsock/{m}"), *b)));
        deb(&files.iter().map(|(p, b)| (p.as_str(), *b)).collect::<Vec<_>>())
    };
    let disk_with = |m: &Vec<u8>, folder: &std::path::Path, more: &[(&str, &str)]| {
        let ubuntu = ubuntu_of(same(&k), same(m));
        let envs: Vec<(&str, &str)> = [("SUPERCI_HOST_REGISTRY", reg.as_str()), ("SUPERCI_HOST_FREE", free.as_str()), ("SUPERCI_HOST_LINK", "1")].into_iter().chain(ubuntu.iter().map(|(k, v)| (*k, v.as_str()))).chain(more.iter().copied()).collect();
        ended(&["disk", &format!("--folder={}", folder.display()), &format!("--kit={}", kit.display()), "--image=reg.example/acme/app:1", "--job-disk-gb=1"], &envs)
    };
    let disk = |m: &Vec<u8>, folder: &std::path::Path| disk_with(m, folder, &[]);
    let m = modules(&[("vsock.ko.zst", b"vsock"), ("hv_sock.ko.zst", b"hv_sock")]);
    let folder = temp("kernel-link");
    let (_, said) = disk(&m, &folder);
    assert!(said.contains("the image's disk was not made"), "{said}");
    let kernel = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(".kernel")).expect("its kernel");
    assert_eq!((std::fs::read(kernel.join("modules/link/vsock.ko.zst")).unwrap(), std::fs::read(kernel.join("modules/link/hv_sock.ko.zst")).unwrap()), (b"vsock".to_vec(), b"hv_sock".to_vec()));
    assert!(!kernel.join("modules/vsock.ko.zst").exists());
    // (In the initramfs: under modules/link/, after the folder itself, in their names' order.)
    let initrd = std::fs::read(&seen).expect("the VM was given its initramfs");
    // (Its build disk 4 GB, its layers being small: sparse, so taking no room.)
    assert_eq!(std::fs::read_to_string(&sized).unwrap().trim(), (4u64 << 30).to_string());
    let at = |name: &str| initrd.windows(name.len()).position(|w| w == name.as_bytes()).unwrap_or_else(|| panic!("no {name} in it"));
    assert!(at("modules/link\0") < at("modules/link/hv_sock.ko.zst") && at("modules/link/hv_sock.ko.zst") < at("modules/link/vsock.ko.zst"));
    // (Kept so, it is not unpacked again; kept without one, it is.)
    let (_, said) = disk(&m, &folder);
    assert!(!said.contains("Getting GitHub's kernel"), "{said}");
    std::fs::remove_file(kernel.join("modules/link/hv_sock.ko.zst")).unwrap();
    let (_, said) = disk(&m, &folder);
    assert!(!said.contains("Getting GitHub's kernel") && kernel.join("modules/link/hv_sock.ko.zst").is_file(), "{said}");
    // A link module that cannot be read as the initramfs is made: said, no disk.
    let steps = folder.join("steps");
    let _ = disk_with(&m, &folder, &[("SUPERCI_HOST_FAULTS", steps.to_str().unwrap())]);
    let listed = std::fs::read_to_string(&steps).unwrap();
    let read = listed.lines().find(|l| l.starts_with("crates/host/src/vm.rs:") && std::fs::read_to_string("src/vm.rs").unwrap().lines().nth(l.split(':').nth(1).unwrap().parse::<usize>().unwrap() - 1).unwrap().contains("modules/link/")).expect("the link modules' read, as a step");
    let (_, said) = disk_with(&m, &folder, &[("SUPERCI_HOST_FAULT", read)]);
    assert!(said.contains(&format!("its initramfs: {read} failed, as the test asked")), "{said}");
    // A package without one of them: refused, nothing kept.
    let folder = temp("kernel-link-not");
    let (code, said) = disk(&modules(&[("vsock.ko.zst", b"vsock")]), &folder);
    assert!(code == Some(1) && said.contains("has not all of") && said.contains("hv_sock.ko.zst"), "{said}");
    assert_eq!(std::fs::read_dir(folder.join("disks")).map_or(0, |d| d.count()), 0);
}

/// A job's cache node with its Docker Hub mirror (`superci-host cache-node`), Docker Hub being this registry: it, its
/// two addresses (the cache's, the mirror's) and its folder.
fn cache_node(plane: &str, reg: &str, envs: &[(&str, &str)]) -> (Child, Option<(String, String)>, std::path::PathBuf) {
    let dir = temp("node");
    let mut node = program().args(["cache-node", &format!("--plane={plane}"), &format!("--dir={}", dir.join("cache").display()), &format!("--registry={}", dir.join("registry").display())])
        .env("SUPERCI_HOST_REGISTRY", reg).envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
    let mut out = BufReader::new(node.stdout.take().unwrap());
    let (mut cache, mut mirror) = (String::new(), String::new());
    let at = (out.read_line(&mut cache).unwrap_or(0) > 0 && out.read_line(&mut mirror).unwrap_or(0) > 0).then(|| (format!("http://{}", cache.trim()), format!("http://{}", mirror.trim())));
    (node, at, dir)
}

/// Whether a file so named is anywhere under `dir`.
fn found(dir: &std::path::Path, name: &str) -> bool {
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.file_name() == name || (e.path().is_dir() && found(&e.path(), name)))
}

/// What Docker Hub has, for the mirror's tests.
fn hub() -> Vec<Route> {
    vec![
        ("/v2/library/alpine/manifests/3".into(), 200, "content-type: application/vnd.oci.image.index.v1+json\r\ndocker-content-digest: sha256:abc\r\n".into(), Some(br#"{"manifests":[]}"#.to_vec())),
        (format!("/v2/library/alpine/blobs/{}", sha(b"a layer")), 200, String::new(), Some(b"a layer".to_vec())),
        (format!("/v2/library/alpine/blobs/{}", sha(b"other")), 200, String::new(), Some(b"not other".to_vec())),
        (format!("/v2/library/alpine/blobs/{}", sha(b"long")), 200, String::new(), None),
        // (One cut off after its head says its length.)
        (format!("/v2/library/alpine/blobs/{}", sha(b"cut")), 200, "content-length: 100\r\n".into(), None),
        (format!("/v2/library/alpine/blobs/{}", sha(b"unkept")), 200, String::new(), Some(b"unkept".to_vec())),
    ]
}

#[cfg(target_os = "linux")]
#[test]
fn a_jobs_docker_hub_mirror_keeps_only_what_its_digest_holds_and_says_what_it_could_not_get() {
    let (mut node, at, dir) = cache_node("http://127.0.0.1:9", &registry(hub(), None, ""), &[]);
    let (_, base) = at.unwrap();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let get = |path: &str| { let mut r = agent.get(&format!("{base}{path}")).call().unwrap(); (r.status().as_u16(), r.headers().clone(), r.body_mut().read_to_vec().unwrap()) };
    let head = |path: &str| { let r = agent.head(&format!("{base}{path}")).call().unwrap(); (r.status().as_u16(), r.headers().get("content-length").map(|v| v.to_str().unwrap().to_string())) };
    // A tag's manifest, from Docker Hub with what it says of it, whole or its head alone.
    let (status, headers, body) = get("/v2/library/alpine/manifests/3");
    assert!(status == 200 && body == br#"{"manifests":[]}"# && headers["docker-content-digest"] == "sha256:abc" && headers["content-type"] == "application/vnd.oci.image.index.v1+json", "{headers:?}");
    assert_eq!(head("/v2/library/alpine/manifests/3"), (200, Some("16".into())));
    // A layer: given on as it comes, and kept when its digest holds; then given from the computer.
    let layer = format!("/v2/library/alpine/blobs/{}", sha(b"a layer"));
    assert_eq!(get(&layer).2, b"a layer");
    let kept = dir.join("registry").join(sha(b"a layer").replace(':', "-"));
    // (Kept just after it is given on: the job has it all first.)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !kept.is_file() && std::time::Instant::now() < end { std::thread::sleep(std::time::Duration::from_millis(20)) }
    assert!(kept.is_file());
    assert_eq!(head(&layer), (200, Some("7".into())));
    std::fs::write(&kept, b"kept here").unwrap();
    assert_eq!(get(&layer).2, b"kept here");
    // One whose bytes are not its digest's: given on (Docker checks it too), not kept; a head alone keeps nothing.
    let other = format!("/v2/library/alpine/blobs/{}", sha(b"other"));
    assert_eq!(head(&other).0, 200);
    assert_eq!(get(&other).2, b"not other");
    assert!(!dir.join("registry").join(sha(b"other").replace(':', "-")).exists());
    // One Docker Hub says no length of, or has not.
    assert_eq!(get(&format!("/v2/library/alpine/blobs/{}", sha(b"long"))).0, 502);
    assert_eq!(get(&format!("/v2/library/alpine/blobs/{}", sha(b"none"))).0, 404);
    // Cut off by Docker Hub: what came given on, nothing kept.
    let cut = agent.get(&format!("{base}/v2/library/alpine/blobs/{}", sha(b"cut"))).call().map(|mut r| r.body_mut().read_to_vec());
    assert!(!matches!(cut, Ok(Ok(_))) && !dir.join("registry").join(sha(b"cut").replace(':', "-")).exists());
    // Not Docker's question: another path, no name, a name or digest it does not take.
    for path in ["/nothing", "/v2/library/alpine/tags/list", "/v2//manifests/3", "/v2/library/al~pine/manifests/3", "/v2/library/alpine/manifests/a..b",
        "/v2/library/alpine/blobs/sha256:abc", &format!("/v2/library/alpine/blobs/sha256:{}", "z".repeat(64))] {
        assert_eq!(get(path).0, 404, "{path}");
    }
    assert_eq!(get("/v2").0, 200);
    let raw = |ask: &str| {
        let mut c = std::net::TcpStream::connect(base.trim_start_matches("http://")).unwrap();
        std::io::Write::write_all(&mut c, ask.as_bytes()).unwrap();
        c.shutdown(std::net::Shutdown::Write).unwrap();
        let mut said = String::new();
        let _ = c.read_to_string(&mut said);
        said
    };
    // A head cut short; what Docker accepts said over two lines, or not at all (then all an image's kinds).
    assert!(raw("GET /nothing HTTP/1.1\r\nhost: x\r\n").starts_with("HTTP/1.1 404"));
    assert!(raw("GET /v2/library/alpine/manifests/3 HTTP/1.1\r\nno colon\r\naccept: a\r\naccept: b\r\n\r\n").starts_with("HTTP/1.1 200"));
    assert!(raw("GET /v2/library/alpine/manifests/3 HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 200"));
    // Its folder gone meanwhile: given on, not kept.
    std::fs::remove_dir_all(dir.join("registry")).unwrap();
    assert_eq!(get(&format!("/v2/library/alpine/blobs/{}", sha(b"unkept"))).2, b"unkept");
    assert!(!dir.join("registry").exists());
    let _ = node.kill();
    let _ = node.wait();
    // A job that leaves before it has read a layer: nothing kept of it.
    let big = vec![7u8; 32 << 20];
    let (mut node, at, dir) = cache_node("http://127.0.0.1:9", &registry(vec![(format!("/v2/library/alpine/blobs/{}", sha(&big)), 200, String::new(), Some(big.clone()))], None, ""), &[]);
    let base = at.unwrap().1;
    let mut c = std::net::TcpStream::connect(base.trim_start_matches("http://")).unwrap();
    std::io::Write::write_all(&mut c, format!("GET /v2/library/alpine/blobs/{} HTTP/1.1\r\n\r\n", sha(&big)).as_bytes()).unwrap();
    let mut first = [0u8; 16];
    c.read_exact(&mut first).unwrap();
    drop(c);
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(std::fs::read_dir(dir.join("registry")).unwrap().count(), 0);
    let _ = node.kill();
    let _ = node.wait();
    // Docker Hub not answering: said as the registry's error.
    let (mut node, at, _) = cache_node("http://127.0.0.1:9", "http://127.0.0.1:9", &[]);
    let base = at.unwrap().1;
    for path in ["/v2/library/alpine/manifests/3", &layer] { assert_eq!(agent.get(&format!("{base}{path}")).call().unwrap().status(), 502) }
    let _ = node.kill();
    let _ = node.wait();
}

#[cfg(target_os = "linux")]
#[test]
fn every_step_of_a_jobs_cache_node_and_mirror_failing_is_answered_or_dropped() {
    let served = serve(|_| {});
    served.connect_github();
    let link = "host-cache-link-000000000002";
    served.store.0.lock().unwrap().insert(format!("cachem:{link}"), serde_json::json!({ "region": "host-hsweep", "arch": "x86_64", "until": u64::MAX / 4, "runner": "a-runner" }).to_string());
    let token = superci_testkit::GitHub::job_token(&serde_json::json!({ "repository_id": "197814629", "ac": serde_json::json!([{ "Scope": "refs/heads/main", "Permission": 3 }]).to_string(), "exp": 4_102_444_800u64 }));
    let reg = registry(hub(), None, "");
    sweep(&|envs| {
        let (mut node, at, node_dir) = cache_node(&served.url, &reg, envs);
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(10))).build().into();
        if let Some((cache, mirror)) = at {
            // (Each run its own entry: the runs share the control plane.)
            let (key, version) = (superci_core::crypto::random_id(8), "c".repeat(64));
            let post = |what: &str, body: serde_json::Value| agent.post(&format!("{cache}/cache/{link}/{what}")).send(body.to_string()).ok().and_then(|mut r| r.body_mut().read_json::<serde_json::Value>().ok()).unwrap_or_default();
            post("begin", serde_json::json!({ "token": token, "key": key, "version": version }));
            let signed = post("sign", serde_json::json!({ "token": token, "key": key, "version": version, "names": ["p00000"] }));
            if let Some(url) = signed["urls"][0].as_str() { let _ = agent.put(&url.replace("http://169.254.169.254:82", &cache)).send(&b"hello"[..]); }
            post("finish", serde_json::json!({ "token": token, "key": key, "version": version, "pieces": [["p00000", 5]] }));
            let hit = post("lookup", serde_json::json!({ "token": token, "key": key, "version": version }));
            if let Some(url) = hit["pieces"][0]["url"].as_str() { let _ = agent.get(&url.replace("http://169.254.169.254:82", &cache)).header("range", "bytes=1-2").call(); }
            let _ = agent.get(&format!("{cache}/cache/{link}/cache")).call();
            let layer = format!("/v2/library/alpine/blobs/{}", sha(b"a layer"));
            // (Each answer read whole: one dropped unread can close the connection before the mirror's last write, and
            // then the layer is not kept, and the ask below goes to Docker Hub instead of to what the computer keeps.)
            for path in ["/v2/library/alpine/manifests/3", &layer] { let _ = agent.get(&format!("{mirror}{path}")).call().map(|mut r| r.body_mut().read_to_vec()); }
            // (Asked again once it is kept, to be given from the computer: it is kept just after it is given on.)
            let kept = format!("sha256-{}", sha(b"a layer").trim_start_matches("sha256:"));
            // (Four runs at once on a busy runner: a second was not always enough.)
            let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
            while !found(&node_dir, &kept) && std::time::Instant::now() < until { std::thread::sleep(std::time::Duration::from_millis(20)) }
            let _ = agent.get(&format!("{mirror}{layer}")).call().map(|mut r| r.body_mut().read_to_vec());
        }
        let _ = node.kill();
        let _ = node.wait();
        String::new()
    });
}

/// Why a computer takes no Linux jobs, from its VM kit: a kit given that is not whole, none with a stand-in's VM, and a
/// kit made where Linux has no KVM.
#[cfg(target_os = "linux")]
#[test]
fn a_computer_without_a_whole_vm_kit_or_kvm_says_why_it_takes_no_jobs() {
    let notes = |args: &[&str], envs: &[(&str, &str)]| {
        let (plane, asked) = scripted(vec![Some((200, "{}")), Some((401, REMOVED))]);
        let folder = joined_folder(&plane);
        let (code, said) = ended(&[&["serve", &format!("--folder={}", folder.display())][..], args].concat(), envs);
        assert_eq!(code, Some(1), "{said}");
        let asked = asked.join().unwrap();
        let body: serde_json::Value = serde_json::from_str(asked[0].split("\r\n\r\n").nth(1).unwrap_or_default()).unwrap_or_default();
        body["room"]["notes"].to_string()
    };
    let said = notes(&["--kit=/nowhere"], &[]);
    assert!(said.contains("No jobs: the VM kit at /nowhere has no"), "{said}");
    let said = notes(&[], &[("SUPERCI_HOST_KIT", ""), ("SUPERCI_HOST_VM", "/bin/true")]);
    assert_eq!(said, "null");
    // (Its kit made of a test's own parts, then KVM looked for where it is not.)
    let (plane, _) = scripted((0..100).map(|_| Some((200, "{}"))).chain([Some((401, REMOVED))]).collect());
    let folder = joined_folder(&plane);
    let parts = kit_parts(|_| {});
    let envs: Vec<(&str, &str)> = parts.iter().map(|(k, v)| (*k, v.as_str())).chain([("SUPERCI_HOST_KVM", "/nowhere/kvm")]).collect();
    let (_, said) = ended(&["serve", &format!("--folder={}", folder.display())], &envs);
    assert!(said.contains("The job image's disk was not made: this computer has no KVM (/nowhere/kvm)."), "{said}");
}

#[test]
fn a_job_without_a_vm_kit_says_so() {
    let dir = temp("nokit");
    std::fs::write(dir.join("job.json"), "{}").unwrap();
    let o = program().args(["job", &format!("--dir={}", dir.display())]).env_remove("SUPERCI_HOST_KIT").output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("no VM kit: set --kit or SUPERCI_HOST_KIT"), "{o:?}");
}

/// A job's console kept once it ended: `logs/<its computer's id in its CI>-<its name>.log`.
fn kept_log(folder: &std::path::Path, name: &str) -> std::path::PathBuf {
    std::fs::read_dir(folder.join("logs")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|f| f.to_string_lossy().ends_with(&format!("-{name}.log")))).unwrap_or_default()
}
