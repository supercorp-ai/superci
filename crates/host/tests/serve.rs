//! `superci-host serve` on "this computer": joins by a code (approved here with a device key, as the dashboard and
//! `superci hosts approve` do), keeps its key for its owner only, says it is there, and stops when taken out.
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use superci_testkit::{serve, Served};

/// `superci-host serve` on "this computer" (its own folder), asking every 50 ms, its lines read as they come.
fn serving(served: &Served, folder: &std::path::Path, more: &[&str]) -> (Child, std::sync::mpsc::Receiver<String>) { serving_with(served, folder, more, &[]) }

/// The same, with these in its environment.
fn serving_with(served: &Served, folder: &std::path::Path, more: &[&str], envs: &[(&str, &str)]) -> (Child, std::sync::mpsc::Receiver<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.args(["serve", &format!("--plane={}", served.url), "--name=office-mini", &format!("--folder={}", folder.display())]).args(more)
        .env("SUPERCI_HOST_EVERY_MS", "50").env("SUPERCI_HOME", folder.join("home")).env("SUPERCI_HOST_KIT", "/nowhere").envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped());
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

fn temp(what: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("superci-host-{what}-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn host(args: &[&str]) -> std::process::Output { Command::new(env!("CARGO_BIN_EXE_superci-host")).args(args).output().unwrap() }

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
/// and runs until `<it>.<name>.done` is there, or for ever.
fn vm(dir: &std::path::Path, ends: bool) -> String {
    let at = dir.join(if ends { "vm" } else { "forever" });
    let wait = if ends { r#"while [ ! -e "$0.$1.done" ]; do sleep 0.05; done"# } else { "while :; do sleep 0.05; done" };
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
    let (mut child, rx) = serving_with(&served, &folder, &["--jobs=2", "--cpus=1", "--memory-gb=4"], &[("SUPERCI_HOST_VM", &program)]);
    approve(&served, &code_in(&line_with(&rx, "Approve this computer")));
    line_with(&rx, "This computer is");
    // Its room said: two jobs, each at most 1 CPU and 4 GB.
    let room_for_two = || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while served.store.under("host:").first().is_none_or(|(_, h)| h["room"]["jobs"] != 2) { assert!(std::time::Instant::now() < end, "no room said"); std::thread::sleep(std::time::Duration::from_millis(20)) }
    };
    room_for_two();
    let room = &served.store.under("host:")[0].1["room"];
    assert!(room["job_cpus"] == 1 && room["job_memory_mb"] == 4096 && room["job_disk_gb"] == 60, "{room}");

    // A job: its VM started with its runner's config; it ends, and the computer is told to end its VM.
    let (id, q) = served.github.queue("build", "superci", served.now_ms());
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
    // Its status, for this computer's app: on, the job running with its repository and job.
    let status = || serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(folder.join("status.json")).unwrap_or_default()).unwrap_or_default();
    let until = |what: &str, ok: &dyn Fn(&serde_json::Value) -> bool| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !ok(&status()) { assert!(std::time::Instant::now() < end, "its status not {what}: {}", status()); std::thread::sleep(std::time::Duration::from_millis(20)) }
    };
    until("running it", &|s| s["state"] == "on" && s["runner"] == "computers" && s["running"][0]["name"] == name.as_str() && s["running"][0]["title"] == "build" && s["running"][0]["os"] == "linux");
    served.webhook(served.github.start(id));
    served.webhook(served.github.finish(id, "success", "done", served.now_ms()));
    assert_eq!(line_with(&rx, "stopped."), format!("Job {name} stopped."));

    // Another, whose VM ends by itself (once the computer says its room is back: a job placed before waits for the
    // next sweep).
    room_for_two();
    let (id, q) = served.github.queue("lint", "superci", served.now_ms());
    served.webhook(q);
    let name = line_seen(&rx, "started.", &served).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    std::fs::write(format!("{program}.{name}.done"), "").unwrap();
    assert_eq!(line_with(&rx, "ended."), format!("Job {name} ended."));
    let _ = id;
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
        Some((401, r#"{"error":"removed"}"#))]);
    let folder = temp("longest");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display()), "--jobs=2", "--cpus=4", "--memory-gb=8"], &[("SUPERCI_HOST_VM", &forever)]);
    assert!(code == Some(1) && said.contains("Job a started.\nJob a ended.\nJob b started.\nJob b stopped.\nJob c started.") && !said.contains("nothere") && said.contains("removed from the CI"), "{said}");
    let asked = asked.join().unwrap();
    // What it says it has and runs, each time.
    let body = |n: usize| -> serde_json::Value { serde_json::from_str(asked[n].split("\r\n\r\n").nth(1).unwrap()).unwrap() };
    assert!(body(0)["running"] == serde_json::json!([]) && body(0)["room"]["jobs"] == 2 && body(2)["running"] == serde_json::json!(["b"]) && body(2)["room"]["jobs"] == 1, "{asked:?}");

    // No VM to run it in (none yet in this build without a stand-in), or one that cannot start: said, not run.
    for (envs, why) in [(vec![], "Job a not started: this computer has no VM to run it in yet."), (vec![("SUPERCI_HOST_VM", "/nowhere/vm")], "Job a not started: ")] {
        let (plane, _) = scripted(vec![Some((200, r#"{"work":[{"name":"a","work":{}}]}"#)), Some((401, "{}"))]);
        let folder = temp("novm");
        std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
        let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &envs);
        assert!(code == Some(1) && said.contains(why) && !said.contains("Job a started"), "{said}");
    }
}

#[test]
fn its_room_is_a_number_of_each_within_what_a_computer_has() {
    let folder = temp("give");
    for flag in ["--jobs=0", "--cpus=x", "--memory-gb=99999", "--disk-gb=0"] {
        let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["serve", "--plane=https://a.example", &format!("--folder={}", folder.display()), flag]).output().unwrap();
        let name = flag.trim_start_matches("--").split('=').next().unwrap();
        assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains(&format!("--{name} is a number from 1 to")), "{o:?}");
    }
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
    let key = kept["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("superci_host_") && kept["runner"] == "computers", "{kept}");
    #[cfg(unix)] assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(folder.join("host.json")).unwrap().permissions()) & 0o777, 0o600);
    let id = kept["host"].as_str().unwrap().to_string();

    // Started again, it is the same computer (no new code); for another control plane, refused.
    let _ = child.kill();
    let (mut again, rx) = serving(&served, &folder, &[]);
    assert!(line_with(&rx, "This computer is").contains(&id));
    let other = host(&["serve", "--plane=https://elsewhere.example", &format!("--folder={}", folder.display())]);
    assert!(other.status.code() == Some(1) && String::from_utf8_lossy(&other.stderr).contains("runs jobs for"), "{other:?}");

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
    let none = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["serve", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!none.status.success() && String::from_utf8_lossy(&none.stderr).contains("Say which control plane"), "{none:?}");
    let plain = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["serve", "--plane=ftp://x", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!plain.status.success() && String::from_utf8_lossy(&plain.stderr).contains("--plane is the control plane's address"), "{plain:?}");
    // One that is not there.
    let gone = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["serve", "--plane=http://127.0.0.1:9", &format!("--folder={}", folder.display())]).output().unwrap();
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
    // (macOS jobs' image is made on a Mac alone: elsewhere the word is refused, saying so.)
    if cfg!(not(target_os = "macos")) {
        let mac = host(&["macos", "--folder=nowhere"]);
        assert!(mac.status.code() == Some(2) && String::from_utf8_lossy(&mac.stderr).contains("on a Mac only"));
    }
}

/// A control plane that answers as `script` says, one connection each, in turn (`None`: the connection dropped with
/// no answer), then no more connections. What each request was is given back, in turn.
fn scripted(script: Vec<Option<(u16, &'static str)>>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let asked = std::thread::spawn(move || {
        let mut asked = vec![];
        for answer in script {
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
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(args).env("SUPERCI_HOST_EVERY_MS", "20").env("SUPERCI_HOST_KIT", "/nowhere").envs(envs.iter().copied()).output().unwrap();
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
}

#[test]
fn join_alone_shows_its_code_in_its_status_keeps_its_key_and_ends() {
    let served = with_computers();
    let folder = temp("join");
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.args(["join", &format!("--plane={}", served.url), "--name=office-mini", &format!("--folder={}", folder.display())]).env("SUPERCI_HOST_EVERY_MS", "50").stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = c.spawn().unwrap();
    // (Its code, as its app reads it.)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let code = loop {
        let s: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("status.json")).unwrap_or_default()).unwrap_or_default();
        if s["state"] == "joining" { assert_eq!(s["plane"], served.url.as_str()); break s["code"].as_str().unwrap().to_string() }
        assert!(std::time::Instant::now() < end, "no code in its status");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    approve(&served, &code);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("in computers."), "{out:?}");
    let s: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("status.json")).unwrap()).unwrap();
    assert!(s["state"] == "joined" && s["runner"] == "computers" && folder.join("host.json").is_file(), "{s}");
    // Joined: again is refused, and an address that is none.
    let again = host(&["join", &format!("--plane={}", served.url), &format!("--folder={}", folder.display())]);
    assert!(again.status.code() == Some(1) && String::from_utf8_lossy(&again.stderr).contains("runs jobs for"), "{again:?}");
    let none = host(&["join", "--plane=ftp://x", &format!("--folder={}", temp("join-none").display())]);
    assert!(none.status.code() == Some(2) && String::from_utf8_lossy(&none.stderr).contains("--plane is"), "{none:?}");
    // A join refused: why, in its status.
    let gone = temp("join-gone");
    let refused = host(&["join", "--plane=http://127.0.0.1:9", &format!("--folder={}", gone.display())]);
    let s: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(gone.join("status.json")).unwrap()).unwrap();
    assert!(refused.status.code() == Some(1) && s["state"] == "failed" && s["said"].as_str().is_some_and(|e| e.contains("did not answer")), "{refused:?} {s}");
}

#[test]
fn a_join_refused_says_why_or_what_answered() {
    for (answer, why) in [((429, r#"{"error":"Too many computers are waiting to be approved: try again in a few minutes"}"#), "Too many computers are waiting"),
        ((404, "not here"), "answered 404: is it a SuperCI control plane")] {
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
    let (plane, asked) = scripted(vec![Some((500, r#"{"error":"busy"}"#)), Some((500, "{}")), None, Some((200, "{}")), None, None, Some((200, "{}")), Some((401, r#"{"error":"removed"}"#))]);
    let folder = temp("hello");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    assert!(code == Some(1) && said.contains("This computer was removed from the CI"), "{said}");
    assert_eq!((said.matches("answered 500: busy; asking again").count(), said.matches("did not answer").count()), (1, 1), "{said}");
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
        std::fs::write(kept.join("host.json"), r#"{"plane":"https://a.example","host":"habc","runner":"r","key":"k"}"#).unwrap();
        let envs: Vec<(&str, &str)> = envs.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let (code, said) = ended(&["serve", "--plane=https://b.example"], &envs);
        assert!(code == Some(1) && said.contains("runs jobs for https://a.example already"), "{said}");
    }
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).arg("serve").env_remove("SUPERCI_HOME").env_remove("HOME").output().unwrap();
    assert!(o.status.code() == Some(1) && String::from_utf8_lossy(&o.stderr).contains("No folder to keep this computer's key in"), "{o:?}");
}

/// `service create` writes a systemd user unit for `serve` with the flags given (its jobs' VMs outliving it) and
/// starts it; `delete` stops and removes it; a computer not joined is told to join first. (systemd itself is a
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
    let run = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_superci-host")).args(args).env("HOME", &home).env_remove("XDG_CONFIG_HOME").env("PATH", &path).output().unwrap();
    let folder_flag = format!("--folder={}", folder.display());

    let not_joined = run(&["service", "create", &folder_flag]);
    assert!(not_joined.status.code() == Some(2) && String::from_utf8_lossy(&not_joined.stderr).contains("Join this computer first"), "{not_joined:?}");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": "https://plane.example", "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
    let made = run(&["service", "create", &folder_flag, "--jobs=1", "--image=ghcr.io/acmeci/image:1"]);
    assert!(made.status.success() && String::from_utf8_lossy(&made.stdout).contains("Serving with this computer"), "{made:?}");
    let unit = std::fs::read_to_string(home.join(".config/systemd/user/superci-host.service")).unwrap();
    assert!(unit.contains(&format!("ExecStart=\"{}\" \"serve\" \"--folder={}\" \"--image=ghcr.io/acmeci/image:1\" \"--jobs=1\"", env!("CARGO_BIN_EXE_superci-host"), folder.display())), "{unit}");
    assert!(unit.contains("KillMode=process") && unit.contains("Restart=always") && unit.contains(&format!("append:{}", folder.join("serve.log").display())), "{unit}");
    assert_eq!(std::fs::read_to_string(&asked).unwrap(), "--user daemon-reload\n--user enable superci-host.service\n--user restart superci-host.service\n");

    std::fs::remove_file(&asked).unwrap();
    let gone = run(&["service", "delete", &folder_flag]);
    assert!(gone.status.success() && String::from_utf8_lossy(&gone.stdout).contains("Stopped"), "{gone:?}");
    assert!(!home.join(".config/systemd/user/superci-host.service").exists());
    assert_eq!(std::fs::read_to_string(&asked).unwrap(), "--user disable --now superci-host.service\n--user daemon-reload\n");
    let none = run(&["service", "delete", &folder_flag]);
    assert!(none.status.success() && String::from_utf8_lossy(&none.stdout).contains("No service here."));
    // A tool that fails is said.
    std::fs::write(bin.join("systemctl"), "#!/bin/sh\necho no user bus >&2\nexit 1\n").unwrap();
    let failed = run(&["service", "create", &folder_flag]);
    assert!(failed.status.code() == Some(1) && String::from_utf8_lossy(&failed.stderr).contains("`systemctl --user daemon-reload` failed: no user bus"), "{failed:?}");
    let wrong = run(&["service"]);
    assert_eq!(wrong.status.code(), Some(2));
}

#[test]
fn the_kits_of_other_versions_go_once_no_job_running_uses_them() {
    let (plane, _) = scripted(vec![Some((401, "{}"))]);
    let folder = temp("kits");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
    for v in ["0.0.1", "0.0.2", env!("CARGO_PKG_VERSION")] { std::fs::create_dir_all(folder.join("kit").join(v)).unwrap() }
    // A job an older version started, running still.
    let mut job = { use std::os::unix::process::CommandExt; Command::new("sleep").arg("30").process_group(0).spawn().unwrap() };
    std::fs::create_dir_all(folder.join("jobs/old")).unwrap();
    std::fs::write(folder.join("jobs/old/state.json"), serde_json::json!({ "name": "old", "pid": job.id(), "cpu": 1, "memory_mb": 1024, "until_ms": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 + 60_000, "version": "0.0.2" }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    let _ = job.kill();
    let _ = job.wait();
    assert!(code == Some(1) && said.contains("Job old runs still: taken on."), "{said}");
    let kits: std::collections::BTreeSet<String> = std::fs::read_dir(folder.join("kit")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert_eq!(kits, ["0.0.2", env!("CARGO_PKG_VERSION")].map(String::from).into(), "{said}");
}

#[test]
fn a_computer_moves_to_its_control_planes_version_from_the_release_checked_by_its_checksum() {
    use sha2::Digest;
    let new: &'static str = "#!/bin/sh\necho \"the new one ran: $*\"\n";
    let sum: &'static str = Box::leak(format!("{:x}  superci-host\n", sha2::Sha256::digest(new.as_bytes())).into_boxed_str());
    let os = if cfg!(target_os = "macos") { "darwin" } else { "linux" };
    let cpu = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    // A copy of this program, which it puts the new one in place of.
    let run = |plane: &str, releases: &str| {
        let folder = temp("update");
        std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
        let exe = folder.join("superci-host");
        std::fs::copy(env!("CARGO_BIN_EXE_superci-host"), &exe).unwrap();
        // (Started again while Linux says the copy is busy: another test's process, forked meanwhile, held it open for
        // writing till its own exec.)
        let o = (0..100).find_map(|_| match Command::new(&exe).args(["serve", &format!("--folder={}", folder.display())]).env("SUPERCI_HOST_EVERY_MS", "20").env("SUPERCI_HOST_KIT", "/nowhere").env("SUPERCI_HOST_RELEASES", releases).output() {
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy => { std::thread::sleep(std::time::Duration::from_millis(20)); None }
            o => Some(o.unwrap()),
        }).expect("the copy stayed busy");
        (o.status.code(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr), std::fs::read(&exe).unwrap())
    };
    let hello = r#"{"work":[],"stop":[],"version":"9.9.9"}"#;

    let (plane, _) = scripted(vec![Some((200, hello))]);
    let (releases, asked) = scripted(vec![Some((200, sum)), Some((200, new))]);
    let (code, said, now) = run(&plane, &releases);
    assert!(code == Some(0) && said.contains("Updating to 9.9.9, as the control plane.") && said.contains("the new one ran: serve --folder="), "{said}");
    assert_eq!(now, new.as_bytes());
    let asked = asked.join().unwrap();
    assert!(asked[0].starts_with(&format!("GET /v9.9.9/superci-host-{os}-{cpu}.sha256 ")) && asked[1].starts_with(&format!("GET /v9.9.9/superci-host-{os}-{cpu} ")), "{asked:?}");

    // A file its checksum does not name: not put in place, said once, and not asked for again soon.
    let (plane, _) = scripted(vec![Some((200, hello)), Some((200, hello)), Some((401, "{}"))]);
    let (releases, _) = scripted(vec![Some((200, "0000  superci-host\n")), Some((200, new))]);
    let (code, said, now) = run(&plane, &releases);
    assert!(code == Some(1) && said.matches("Not updated to 9.9.9: ").count() == 1 && said.contains("is not the file its checksum names") && said.contains("removed from the CI"), "{said}");
    assert_eq!(now, std::fs::read(env!("CARGO_BIN_EXE_superci-host")).unwrap());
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
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["delete", "--confirm", &format!("--folder={}", folder.display())]).env("HOME", &home).output().unwrap();
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(o.status.success() && said.contains(&format!("This computer is out of the CI at {}.", served.url)) && !said.contains("service"), "{o:?}");
    // Out of the CI (in its record of changes, by its name), its key ended; nothing of it left here.
    assert!(served.store.under("host:").is_empty() && served.store.under("hkey:").is_empty());
    assert!(served.store.under("change:").iter().any(|(_, c)| c["who"] == "the computer office-mini" && c["what"].as_str().unwrap_or_default().contains("removed from computers")), "{:?}", served.store.under("change:"));
    assert!(!folder.exists());
    // Asked again (its key gone, or no folder): nothing to take out, said the same.
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["delete", "--confirm", &format!("--folder={}", folder.display())]).env("HOME", &home).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("Nothing of superci-host is left here"), "{o:?}");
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
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["delete", "--confirm", &format!("--folder={}", folder.display())]).env("HOME", temp("not-ours-home")).output().unwrap();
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
    let (plane, asked) = scripted(vec![Some((200, r#"{"work":[],"stop":[],"clear":true}"#)), Some((401, "{}"))]);
    let folder = temp("clear");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
    for (d, bytes) in [("cache/c/ns/e1", 10_000), ("registry", 20_000), ("disks", 30_000)] {
        std::fs::create_dir_all(folder.join(d)).unwrap();
        std::fs::write(folder.join(d).join("f"), vec![1u8; bytes]).unwrap();
    }
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    assert!(code == Some(1) && said.contains("Its caches are cleared, as asked."), "{said}");
    assert!(!folder.join("cache").exists() && !folder.join("registry").exists() && folder.join("disks/f").exists());
    let asked = asked.join().unwrap();
    let body: serde_json::Value = serde_json::from_str(asked[0].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    // (What each takes on the disk: at least its bytes.)
    let s = &body["stored"];
    assert!(s["caches"].as_u64().unwrap() >= 10_000 && s["layers"].as_u64().unwrap() >= 20_000 && s["images"].as_u64().unwrap() >= 30_000, "{body}");
    let body: serde_json::Value = serde_json::from_str(asked[1].split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(body["stored"]["caches"] == 0 && body["stored"]["layers"] == 0, "measured again once cleared: {body}");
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
    until("without jobs, saying why", &|h| h["os"] == "macos" && h["room"]["jobs"] == 0 && h["room"]["macos_jobs"].is_null()
        && h["room"]["notes"].to_string().contains("No macOS jobs: The macOS jobs' image is made on a Mac only."));
    let _ = child.kill();
    let _ = child.wait();
    // One made (of this setup; one of an older setup is not taken): jobs go on with it while a newer one is made.
    for d in ["25A100-1", "25A200-2"] { std::fs::create_dir_all(folder.join("macos").join(d)).unwrap(); std::fs::write(folder.join("macos").join(d).join("ready"), "").unwrap() }
    let (mut child, rx) = serving_with(&served, &folder, &["--macos-jobs=1"], &mac);
    let said = line_with(&rx, "macOS jobs' image was not made");
    assert!(said.starts_with("A newer macOS jobs' image was not made (The macOS jobs' image is made on a Mac only); jobs go on with ") && said.ends_with("25A200-2."), "{said}");
    until("taking a macOS job and no Linux job", &|h| h["room"]["jobs"] == 2 && h["room"]["linux_jobs"] == 0 && h["room"]["macos_jobs"] == 1
        && h["room"]["notes"] == serde_json::json!(["No Linux jobs: this computer has no VM to run it in yet."]));
    // A macOS job: started in a process of its own (which, here, has no Mac to run it in, and ends).
    let (_, q) = served.github.queue("ios", "superci/os=macos", served.now_ms());
    served.webhook(q);
    let name = line_seen(&rx, "started.", &served).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    assert_eq!(line_with(&rx, "ended."), format!("Job {name} ended."));
    // What its process said is kept, once its folder is gone.
    assert!(std::fs::read_to_string(folder.join("logs").join(format!("{name}.log"))).is_ok_and(|l| !l.is_empty()));
    let _ = child.kill();
    let _ = child.wait();
}
