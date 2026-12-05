//! `superci-host serve` on "this computer": joins by a code (approved here with a device key, as the dashboard and
//! `superci hosts approve` do), keeps its key for its owner only, says it is there, and stops when taken out.
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use superci_testkit::{serve, Served};

/// `superci-host serve` on "this computer" (its own folder), asking every 50 ms, its lines read as they come.
fn serving(served: &Served, folder: &std::path::Path, more: &[&str]) -> (Child, std::sync::mpsc::Receiver<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.args(["serve", &format!("--plane={}", served.url), "--name=office-mini", &format!("--folder={}", folder.display())]).args(more)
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

/// A control plane whose CI has a runner of computers, `computers`.
fn with_computers() -> Served {
    serve(|c| c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap())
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
}
