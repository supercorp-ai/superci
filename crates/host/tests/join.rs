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

/// What answers where no control plane does (a page's address): with `says`, whatever is asked; and what it was asked.
fn page(status: u16, says: impl Into<String>) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let (at, says) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), says.into());
    let (url, asked) = (format!("http://{}", at.local_addr().unwrap()), std::sync::Arc::new(std::sync::Mutex::new(vec![])));
    let seen = asked.clone();
    std::thread::spawn(move || for mut c in at.incoming().map_while(Result::ok) {
        let mut r = BufReader::new(c.try_clone().unwrap());
        let (mut first, mut long) = (String::new(), 0);
        let _ = r.read_line(&mut first);
        loop {
            let mut line = String::new();
            if r.read_line(&mut line).unwrap_or(0) < 3 { break }
            if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") { long = n.trim().parse().unwrap() }
        }
        let _ = r.read_exact(&mut vec![0; long]);
        seen.lock().unwrap().push(first.split(' ').nth(1).unwrap_or_default().to_string());
        let _ = std::io::Write::write_all(&mut c, format!("HTTP/1.1 {status} Said\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{says}", says.len()).as_bytes());
    });
    (url, asked)
}

/// Joins at `address` as an app does, approved on the way when it is given a code: whether it did, what it said last, and
/// what its app is told meanwhile (`joining.json`).
fn joins(served: &Served, folder: &std::path::Path, address: &str) -> (bool, String, serde_json::Value) {
    std::fs::create_dir_all(folder).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_superci-host"))
        .args(["join", &format!("--plane={address}"), "--name=office", &format!("--folder={}", folder.display())])
        .env("SUPERCI_HOST_EVERY_MS", "50").env("SUPERCI_HOME", folder.join("home")).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut told = serde_json::Value::Null;
    until(&format!("{address}: it did not end"), || {
        let now = std::fs::read_to_string(folder.join("joining.json")).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).unwrap_or_default();
        if let Some(code) = now["code"].as_str().filter(|_| told.is_null()) {
            let (status, out) = ask(served, "POST", "/hosts/approve", Some(&served.key), serde_json::json!({ "code": code, "runner": "computers" }));
            assert_eq!(status, 200, "{out}");
            told = now.clone();
        }
        child.try_wait().unwrap()
    });
    let out = child.wait_with_output().unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), said.trim().lines().last().unwrap_or_default().to_string(), told)
}

fn with_computers() -> Served {
    serve(|c| {
        c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("computers")];
    })
}

/// The control planes a folder's computer is in.
fn kept(folder: &std::path::Path) -> Vec<String> {
    let j: serde_json::Value = std::fs::read_to_string(folder.join("host.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    j["joins"].as_array().into_iter().flatten().map(|k| k["plane"].as_str().unwrap().to_string()).collect()
}

/// An address is pasted as it was copied: with what a browser has after it, or without what it hides before it. It is the
/// same control plane's, kept once and by its own address (issue 344).
#[test]
fn an_address_joins_however_it_was_copied() {
    let served = with_computers();
    let folder = std::env::temp_dir().join(format!("superci-host-copied-{}", std::process::id()));
    let bare = served.url.strip_prefix("http://").unwrap().to_string();
    let mut wrong = vec![];
    for (n, address) in [format!("{}/?p=planes", served.url), format!("{}/#computers", served.url), format!("  {}/  ", served.url), bare.clone(), format!("{bare}/?p=planes")].into_iter().enumerate() {
        let here = folder.join(n.to_string());
        let (ok, said, told) = joins(&served, &here, &address);
        // (Its app knows the join by what was typed in it.)
        if !ok || kept(&here) != [served.url.clone()] || told["plane"] != address.trim() { wrong.push(format!("{address:?}: {said} {told} {:?}", kept(&here))) }
    }
    let _ = std::fs::remove_dir_all(&folder);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The address of a page is not the control plane's. Where who answers there says which that is, it is joined; where it
/// says nothing, or something that is no address, that is said in words a person can go by (issue 344).
#[test]
fn a_pages_address_leads_to_its_control_plane() {
    let served = with_computers();
    let folder = std::env::temp_dir().join(format!("superci-host-page-{}", std::process::id()));
    let (at, asked) = page(409, serde_json::json!({ "error": "That is the address of a page", "plane": served.url }).to_string());
    let (ok, said, told) = joins(&served, &folder.join("a"), &format!("{at}/abc/?p=planes"));
    assert!(ok, "{said}");
    assert_eq!((kept(&folder.join("a")), told["plane"].as_str()), (vec![served.url.clone()], Some(format!("{at}/abc/?p=planes").as_str())));
    assert_eq!(*asked.lock().unwrap(), ["/abc/hosts/join"]);
    // Pasted again: in it already, and asked for no code.
    let (ok, said, told) = joins(&served, &folder.join("a"), &format!("{at}/abc/"));
    assert!(ok && said.ends_with(" in computers already.") && told.is_null(), "{said}");
    // One that says what to do, and no address.
    let (at, _) = page(409, r#"{"error":"Open your workspace first"}"#);
    assert_eq!(joins(&served, &folder.join("b"), &at).1, "Open your workspace first");
    // One that leads to another page, or to nothing that is an address: not followed any further.
    let (other, asked) = page(409, serde_json::json!({ "error": "Not here either", "plane": served.url }).to_string());
    let (at, _) = page(409, serde_json::json!({ "error": "x", "plane": other }).to_string());
    assert_eq!((joins(&served, &folder.join("c"), &at).1.as_str(), asked.lock().unwrap().len()), ("Not here either", 1));
    let (at, _) = page(409, r#"{"error":"Somewhere else","plane":"ftp://example.com"}"#);
    assert_eq!(joins(&served, &folder.join("d"), &at).1, "Somewhere else");
    // One that leads to where nobody answers.
    let gone = format!("http://127.0.0.1:{}", superci_testkit::free_port());
    let (at, _) = page(409, serde_json::json!({ "error": "x", "plane": gone }).to_string());
    let said = joins(&served, &folder.join("f"), &at).1;
    assert!(said.contains(&format!("The control plane at {gone} did not answer: ")), "{said}");
    // A site that is no SuperCI at all.
    let (at, _) = page(404, "<h1>Not found</h1>");
    assert_eq!(joins(&served, &folder.join("e"), &at).1, format!("No SuperCI control plane is at {at}. Its address is in the dashboard, under Providers, Your computers, Add a computer."));
    for f in ["b", "c", "d", "e", "f"] { assert!(kept(&folder.join(f)).is_empty()) }
    let _ = std::fs::remove_dir_all(&folder);
}
