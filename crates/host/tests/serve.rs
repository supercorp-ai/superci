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
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(args).env("SUPERCI_HOST_EVERY_MS", "20").envs(envs.iter().copied()).output().unwrap();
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
    let (plane, asked) = scripted(vec![Some((500, "{}")), Some((500, "{}")), None, Some((200, "{}")), None, None, Some((200, "{}")), Some((401, r#"{"error":"removed"}"#))]);
    let folder = temp("hello");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }).to_string()).unwrap();
    let (code, said) = ended(&["serve", &format!("--folder={}", folder.display())], &[]);
    assert!(code == Some(1) && said.contains("This computer was removed from the CI"), "{said}");
    assert_eq!((said.matches("answered 500; asking again").count(), said.matches("did not answer").count()), (1, 1), "{said}");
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
