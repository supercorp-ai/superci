//! superci-host joining a real control plane, on every system it is published for: this program, as built for the system
//! these tests run on, asks to join, is approved by a person, says its room, and leaves when taken out. No stand-in
//! answers for the control plane: what one side says and the other takes is what this is about (issue 335).
use std::io::{BufRead, BufReader, Read};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use superci_testkit::{serve, Served};

fn ask(served: &Served, method: &str, path: &str, key: Option<&str>, body: serde_json::Value) -> (u16, serde_json::Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = ureq::http::Request::builder().method(method).uri(format!("{}{path}", served.url));
    if let Some(k) = key { r = r.header("authorization", format!("Bearer {k}")) }
    let mut r = agent.run(r.body(body.to_string()).unwrap()).unwrap();
    (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap_or_default())
}

/// Asks `what` until it answers, twenty seconds at most.
fn until<T>(what: &str, mut ask: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(t) = ask() { return t }
        assert!(Instant::now() < end, "{what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn this_computer_joins_a_real_control_plane_says_its_room_and_leaves() {
    let served = serve(|c| {
        c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("computers")];
    });
    let folder = std::env::temp_dir().join(format!("superci-host-join-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // (What starts a job's VM: none is started here. A debug build then asks for no kit and no hypervisor.)
    let mut child = Command::new(env!("CARGO_BIN_EXE_superci-host"))
        .args(["serve", &format!("--plane={}", served.url), "--name=office", &format!("--folder={}", folder.display()), "--jobs=1", "--cpus=1", "--memory-gb=1"])
        .env("SUPERCI_HOST_EVERY_MS", "50").env("SUPERCI_HOME", folder.join("home")).env("SUPERCI_HOST_VM", env!("CARGO_BIN_EXE_superci-host")).env("SUPERCI_HOST_KIT", folder.join("no-kit"))
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    for out in [Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>, Box::new(child.stderr.take().unwrap())] {
        let tx = tx.clone();
        std::thread::spawn(move || for line in BufReader::new(out).lines().map_while(Result::ok) { let _ = tx.send(line); });
    }
    drop(tx);
    let mut said = vec![];
    let end = Instant::now() + Duration::from_secs(30);
    let code = loop {
        let Ok(line) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) else { panic!("it was given no code: {said:?}") };
        if let Some(code) = line.split("with the code ").nth(1) { break code[..9].to_string() }
        said.push(line);
    };
    // What waits to be approved is this computer, by its own system and architecture.
    let system = match std::env::consts::OS { "macos" => "macOS", "windows" => "Windows", "linux" => "Linux", other => panic!("superci-host is not published for {other}") };
    let (_, waits) = ask(&served, "GET", "/hosts", Some(&served.key), serde_json::Value::Null);
    let asked = &waits["waiting"][0];
    assert_eq!((asked["os"].as_str().map(superci_core::spec::os_name), asked["name"].as_str()), (Some(system), Some("office")), "{waits}");
    let (status, approved) = ask(&served, "POST", "/hosts/approve", Some(&served.key), serde_json::json!({ "code": code, "runner": "computers" }));
    assert_eq!(status, 200, "{approved}");
    // Its room is taken as it says it, for the Linux jobs every computer's VMs run.
    let host = until("it says no room", || served.store.under("host:").into_iter().map(|(_, h)| h).find(|h| h["room"]["jobs"] == 1));
    assert_eq!(host["machine"]["os"], std::env::consts::OS, "{host}");
    // Taken out, it ends by itself.
    let (status, out) = ask(&served, "DELETE", &format!("/hosts/{}", host["id"].as_str().unwrap()), Some(&served.key), serde_json::Value::Null);
    assert_eq!(status, 200, "{out}");
    until("it still serves once taken out", || child.try_wait().unwrap());
    let _ = std::fs::remove_dir_all(&folder);
}

/// Every system superci-host is published for, by the names of the files a release has, is one a control plane takes.
/// Read from the release's own workflow: a system added there and not here, or not to the control plane, fails.
#[test]
fn every_system_superci_host_is_published_for_can_join() {
    let publish = include_str!("../../../.github/workflows/publish.yml");
    let mut systems: Vec<(&str, &str)> = publish.split("superci-host-").skip(1)
        .filter_map(|rest| { let mut w = rest.split(|c: char| !c.is_ascii_alphanumeric()); Some((w.next()?, w.next()?)) })
        .filter(|(_, arch)| ["x64", "arm64"].contains(arch)).collect();
    systems.sort_unstable();
    systems.dedup();
    assert_eq!(systems, [("darwin", "arm64"), ("linux", "arm64"), ("linux", "x64"), ("windows", "x64")], "a system more or less: say so here once it can join");
    let served = serve(|_| {});
    let refused: Vec<String> = systems.into_iter().filter_map(|(file, arch)| {
        let os = if file == "darwin" { "macos" } else { file };
        let (status, said) = ask(&served, "POST", "/hosts/join", None, serde_json::json!({ "name": "office", "os": os, "arch": arch, "cpus": 8, "memory_mb": 16384, "version": env!("CARGO_PKG_VERSION") }));
        (status != 200).then(|| format!("{os} {arch}: {said}"))
    }).collect();
    assert!(refused.is_empty(), "published, and turned away by every control plane: {refused:?}");
}
