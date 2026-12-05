//! Your own computers: one joins by a code a signed-in person approves (from the CLI or the dashboard), keeps only its
//! host key (the control plane only its hash), says it is there, and is taken out.
mod common;
use common::{json, part, post, words};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use superci_testkit::{serve, Served};

/// `superci hosts serve` on "this computer" (its own folder), asking every 50 ms, its lines read as they come.
fn serving(served: &Served, folder: &std::path::Path, more: &[&str]) -> (Child, std::sync::mpsc::Receiver<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci"));
    c.args(["hosts", "serve", &format!("--plane={}", served.url), "--name=office-mini", &format!("--folder={}", folder.display())]).args(more)
        .env("SUPERCI_HOST_EVERY_MS", "50").env("SUPERCI_HOME", folder.join("home")).stdout(Stdio::piped()).stderr(Stdio::piped());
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

/// The code a line shows.
fn code_in(line: &str) -> String { line.split_whitespace().find(|w| w.len() == 10 && w.as_bytes()[4] == b'-').unwrap().trim_end_matches(':').to_string() }

fn ask(served: &Served, path: &str, key: Option<&str>, body: serde_json::Value) -> (u16, serde_json::Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.post(&format!("{}{path}", served.url));
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    let mut r = r.send(body.to_string()).unwrap();
    (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap_or_default())
}

fn machine() -> serde_json::Value { serde_json::json!({ "name": "build-box", "os": "linux", "arch": "x64", "cpus": 16, "memory_mb": 65536, "version": "0.23.0" }) }

#[test]
fn a_computer_joins_by_a_code_approved_from_the_cli_and_is_taken_out() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let folder = common::temp("host");
    let (mut child, rx) = serving(&served, &folder, &[]);
    let code = code_in(&line_with(&rx, "Approve this computer"));

    // Approved: the CI had no runner of computers, so `computers` is made, and the computer joins it.
    let (status, done) = json(&home, &["hosts", "approve", &code.to_lowercase().replace('-', " ")]);
    assert_eq!(status, 0, "{done}");
    let joined = line_with(&rx, "This computer is");
    assert!(joined.contains("in computers") && joined.contains(&served.url), "{joined}");

    // Kept on the computer, for its owner only; in the control plane only the key's hash.
    let kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(folder.join("host.json")).unwrap()).unwrap();
    let key = kept["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("superci_host_") && kept["runner"] == "computers", "{kept}");
    #[cfg(unix)] assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(folder.join("host.json")).unwrap().permissions()) & 0o777, 0o600);
    let stored = format!("{:?}", served.store.0.lock().unwrap());
    assert!(!stored.contains(&key) && stored.contains(&superci_core::crypto::sha256_hex(key.as_bytes())));

    // Listed, and retrieved by its id; a code once used is gone.
    let (_, list) = json(&home, &["hosts", "list"]);
    let host = list["hosts"][0].clone();
    assert!(host["name"] == "office-mini" && host["runner"] == "computers" && host.get("key_hash").is_none() && list["waiting"] == serde_json::json!([]), "{list}");
    let id = host["id"].as_str().unwrap().to_string();
    let (_, one) = json(&home, &["hosts", "retrieve", &id]);
    assert_eq!(one["id"], id.as_str());
    let (status, none) = json(&home, &["hosts", "retrieve", "hnothere"]);
    assert!(status == 1 && none["error"].as_str().unwrap().contains("No computer hnothere"), "{none}");
    let (status, again) = json(&home, &["hosts", "approve", &code]);
    assert!(status != 0 && again["error"].as_str().unwrap().contains("No computer is waiting with this code"), "{again}");

    // Started again, it is the same computer (no new code); for another control plane, refused.
    let _ = child.kill();
    let (mut again, rx) = serving(&served, &folder, &[]);
    assert!(line_with(&rx, "This computer is").contains(&id));
    let other = Command::new(env!("CARGO_BIN_EXE_superci")).args(["hosts", "serve", "--plane=https://elsewhere.example", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!other.status.success() && String::from_utf8_lossy(&other.stderr).contains("runs jobs for"), "{other:?}");

    // Taken out: its key ends at once, and the computer forgets it.
    let (status, unconfirmed) = json(&home, &["hosts", "delete", &id]);
    assert!(status != 0 && unconfirmed["error"].as_str().unwrap().contains("--confirm"), "{unconfirmed}");
    let (status, gone) = json(&home, &["hosts", "delete", &id, "--confirm"]);
    assert_eq!(status, 0, "{gone}");
    assert!(line_with(&rx, "removed from the CI").contains("forgotten"));
    assert!(!again.wait().unwrap().success() && !folder.join("host.json").exists());
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({})).0, 401);
    let (_, list) = json(&home, &["hosts", "list"]);
    assert_eq!(list["hosts"], serde_json::json!([]));
    let (status, missing) = json(&home, &["hosts", "delete", &id, "--confirm"]);
    assert!(status != 0 && missing["error"].as_str().unwrap().contains("No such computer"), "{missing}");
}

#[test]
fn a_computer_waiting_is_approved_on_the_dashboard_into_the_runner_chosen() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    // Two runners of computers: which one is asked.
    let (_, first) = ask(&served, "/hosts/join", None, machine());
    let (link_child, link) = common::dashboard(&home);
    let mut link_child = link_child;
    let (status, _, said) = post(&link, "/hosts/approve", &[("code", first["code"].as_str().unwrap()), ("runner", "office")]);
    assert_eq!(status, 303, "{}", words(&said));
    let (_, second) = ask(&served, "/hosts/join", None, machine());
    let (status, _, said) = post(&link, "/hosts/approve", &[("code", second["code"].as_str().unwrap()), ("runner", "lab")]);
    assert_eq!(status, 303, "{}", words(&said));
    let (_, third) = ask(&served, "/hosts/join", None, machine());
    let (status, _, said) = post(&link, "/hosts/approve", &[("code", third["code"].as_str().unwrap())]);
    assert!(status == 400 && words(&said).contains("lab, office"), "{}", words(&said));

    // The page: the command, the code waiting with a choice of runner, the computers joined.
    let page = (0..40).map(|_| { std::thread::sleep(std::time::Duration::from_millis(250)); words(&part(&link, "/?p=provider&id=machine&fragment=1").1) }).find(|p| p.contains("Waiting")).unwrap_or_default();
    assert!(page.contains(&format!("superci hosts serve --plane={}", served.url)) && page.contains(third["code"].as_str().unwrap()) && page.contains("Linux · x64 · 16 CPU · 64 GB"), "{page}");
    let html = part(&link, "/?p=provider&id=machine&fragment=1").1;
    assert!(html.contains(r#"<select name="runner" aria-label="Runner"><option>lab</option><option>office</option></select>"#), "{html}");
    // Providers lists it, no longer "Soon".
    let providers = words(&part(&link, "/?p=providers&fragment=1").1);
    assert!(providers.contains("Your own computer Your own Mac or Linux machine, a clean VM per job Set up") && !providers.contains("Your own computer, Google Cloud"), "{providers}");

    // Joined once each asks again; their key is given once.
    let (status, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": first["code"], "device": first["device"] }));
    assert!(status == 200 && got["runner"] == "office", "{got}");
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": first["code"], "device": first["device"] })).0, 404);
    let (_, lab) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": second["code"], "device": second["device"] }));
    let page = words(&part(&link, "/?p=provider&id=machine&fragment=1").1);
    assert!(page.contains("build-box office · Linux") && page.contains("build-box lab"), "{page}");

    // Removed on the page.
    let (status, _, _) = post(&link, "/hosts/remove", &[("id", lab["host"].as_str().unwrap())]);
    assert_eq!(status, 303);
    let (status, _, said) = post(&link, "/hosts/remove", &[("id", lab["host"].as_str().unwrap())]);
    assert!(status == 404 && words(&said).contains("No such computer"), "{}", words(&said));
    // A word a runner cannot have, and one taken by a provider.
    for word in ["Bad Word", "aws"] {
        let (status, _, said) = post(&link, "/hosts/approve", &[("code", third["code"].as_str().unwrap()), ("runner", word)]);
        assert!(status == 400 && words(&said).contains("cannot be its runner"), "{word}: {}", words(&said));
    }
    let _ = link_child.kill();
}

#[test]
fn joins_are_refused_what_they_cannot_be() {
    let served = serve(|_| {});
    // What a computer says of itself must be one.
    for bad in [serde_json::json!({}), serde_json::json!({ "name": "", "os": "linux", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1" }),
        serde_json::json!({ "name": "a", "os": "windows", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1" }), serde_json::json!({ "name": "a", "os": "linux", "arch": "x64", "cpus": 0, "memory_mb": 1024, "version": "1" }),
        serde_json::json!({ "name": "a", "os": "linux", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1 2" })] {
        assert_eq!(ask(&served, "/hosts/join", None, bad.clone()).0, 400, "{bad}");
    }
    // A code asked with the wrong secret, or not one at all.
    let (_, j) = ask(&served, "/hosts/join", None, machine());
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": "nope" })).0, 404);
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": "AEIO-UAEI", "device": "x" })).0, 400);
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": "BBBB-BBBB", "device": "x" })).0, 404);
    // Waiting: not yet.
    let (status, w) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    assert!(status == 202 && w["waiting"] == true, "{w}");
    // Twenty at once at most.
    for _ in 0..19 { assert_eq!(ask(&served, "/hosts/join", None, machine()).0, 200) }
    assert_eq!(ask(&served, "/hosts/join", None, machine()).0, 429);
    // Ten minutes later, gone; and room again.
    served.later(10 * 60_000);
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] })).0, 404);
    assert_eq!(ask(&served, "/hosts/join", None, machine()).0, 200);
    // Approving needs a device key, and a runner of computers there is.
    assert_eq!(ask(&served, "/hosts/approve", None, serde_json::json!({ "code": j["code"], "runner": "computers" })).0, 404);
    let (status, no) = ask(&served, "/hosts/approve", Some(&served.key), serde_json::json!({ "code": j["code"], "runner": "computers" }));
    assert!(status == 400 && no["error"].as_str().unwrap().contains("no runner of your own computers"), "{no}");
    // A key that is no host's.
    assert_eq!(ask(&served, "/hosts/hello", Some("superci_host_00"), serde_json::json!({})).0, 401);
    assert_eq!(ask(&served, "/hosts/hello", Some(&served.key), serde_json::json!({})).0, 401);
}

#[test]
fn serve_says_what_it_needs_and_waits_out_a_control_plane_that_does_not_answer() {
    let served = serve(|_| {});
    let folder = common::temp("host");
    // No control plane named, nor kept.
    let none = Command::new(env!("CARGO_BIN_EXE_superci")).args(["hosts", "serve", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!none.status.success() && String::from_utf8_lossy(&none.stderr).contains("Say which control plane"), "{none:?}");
    let plain = Command::new(env!("CARGO_BIN_EXE_superci")).args(["hosts", "serve", "--plane=ftp://x", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!plain.status.success() && String::from_utf8_lossy(&plain.stderr).contains("--plane is the control plane's address"), "{plain:?}");
    // One that is not there.
    let gone = Command::new(env!("CARGO_BIN_EXE_superci")).args(["hosts", "serve", "--plane=http://127.0.0.1:9", &format!("--folder={}", folder.display())]).output().unwrap();
    assert!(!gone.status.success() && String::from_utf8_lossy(&gone.stderr).contains("did not answer"), "{gone:?}");
    // A code whose ten minutes end while it waits.
    let (mut child, rx) = serving(&served, &folder, &[]);
    line_with(&rx, "Approve this computer");
    served.later(10 * 60_000);
    assert!(line_with(&rx, "ask for another").contains("superci hosts serve"));
    assert!(!child.wait().unwrap().success());
}
