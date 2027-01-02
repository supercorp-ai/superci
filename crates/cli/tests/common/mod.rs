//! What the CLI's end-to-end tests share: a workspace on this computer that keeps a control plane served here
//! (`superci_testkit`), a run played to its end on it, the CLI and the dashboard as they run.
#![allow(dead_code)]
use std::io::{BufRead, BufReader};
use std::process::{Command, Output, Stdio};
use std::collections::{BTreeMap, BTreeSet};
use superci_testkit::{Runner, Served};

/// A folder of its own for one test.
pub fn temp(what: &str) -> std::path::PathBuf {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("superci-{what}-{}-{}-{nanos}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A workspace on this computer that keeps the served control plane and a key it takes, as one signed in before
/// would (AWS's sign-in since ended).
pub fn home(served: &Served) -> std::path::PathBuf {
    let home = temp("home");
    let ws = home.join("workspaces/default");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("sign-ins.json"), serde_json::json!({
        "key": { "name": "DEVICE_KEY_4102444800_TEST", "value": served.key, "planes": ["testplane0001"] },
        "plane": { "Aws": { "account_id": "111111111111", "region": "us-east-1", "url": served.url, "plane_id": "testplane0001", "label": "superci" } },
    }).to_string()).unwrap();
    home
}

/// The same, signed in to the control plane's AWS account too (so it may change it), its AWS being the test kit's
/// stand-in.
pub fn signed_in(served: &Served) -> std::path::PathBuf {
    let home = home(served);
    let file = home.join("workspaces/default/sign-ins.json");
    let mut kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    kept["aws"] = serde_json::json!({ "region": "us-east-1", "account_id": "111111111111", "who": "arn:aws:sts::111111111111:assumed-role/Admin/someone",
        "creds": { "access_key_id": "ASIAEXAMPLE", "secret_access_key": "example", "session_token": "example", "expires_at_ms": 4102444800000u64 },
        "refresh_token": "", "dpop": { "private_b64": "", "kid": "" } });
    std::fs::write(&file, kept.to_string()).unwrap();
    std::fs::write(home.join("aws-at"), &served.aws.url).unwrap();
    home
}

/// The CLI or the dashboard, in `home`'s workspace (with its stand-in for AWS, if it has one).
pub fn command(home: &std::path::Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci"));
    c.env("SUPERCI_HOME", home).env_remove("SUPERCI_PLANE").env_remove("SUPERCI_KEY").env("SUPERCI_STAND_IN", std::fs::read_to_string(home.join("aws-at")).unwrap_or_default());
    // (Ended with the test: one that fails, or is stopped, leaves no dashboard running.)
    c.env("SUPERCI_EXIT_WITH", std::process::id().to_string());
    c
}

/// The CLI run in `home`'s workspace.
pub fn superci(home: &std::path::Path, args: &[&str]) -> Output { command(home).args(args).output().unwrap() }

/// The CLI's answer with `--json`, and how it ended.
pub fn json(home: &std::path::Path, args: &[&str]) -> (i32, serde_json::Value) {
    let o = superci(home, &[args, &["--json"]].concat());
    let text = String::from_utf8_lossy(&o.stdout);
    (o.status.code().unwrap_or(-1), serde_json::from_str(&text).unwrap_or_else(|_| panic!("{args:?}: {text}{}", String::from_utf8_lossy(&o.stderr))))
}

/// A run of one job played to its end in a checkout under `dir`: its step, its 12 lines (in colour) and log, passed.
/// A run from a computer of `workflow`'s job, its runner played: each step (its name, and how it ended) begun and
/// ended in turn, a line each.
pub fn played_steps(served: &Served, dir: &std::path::Path, workflow: &str, steps: &[(&str, &str)]) {
    std::fs::create_dir_all(dir.join(".github/workflows")).unwrap();
    std::fs::write(dir.join(".github/workflows/ci.yml"), workflow).unwrap();
    for args in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "t"]] { assert!(Command::new("git").current_dir(dir).args(args).status().unwrap().success()) }
    let cli = Command::new(env!("CARGO_BIN_EXE_superci")).current_dir(dir).args(["runs", "create", "--workflow=.github/workflows/ci.yml", "--quiet"])
        .env("SUPERCI_HOME", dir.join(".cli")).env("SUPERCI_PLANE", &served.url).env("SUPERCI_KEY", &served.run_key).env("SUPERCI_STAND_IN", &served.aws.url).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let run = loop { if let Some((k, _)) = served.store.under("run:").into_iter().next() { break k.trim_start_matches("run:").to_string() } std::thread::sleep(std::time::Duration::from_millis(50)) };
    let runner = loop { if let Some(r) = Runner::of_run(served, &run) { break r } std::thread::sleep(std::time::Duration::from_millis(50)) };
    runner.take();
    let ids: Vec<String> = (0..steps.len()).map(|i| format!("dddddddd-0000-0000-0000-{:012}", i + 1)).collect();
    let record = |done: usize| -> Vec<(&str, &str, u64, &str, Option<&str>, Option<u64>)> {
        steps.iter().enumerate().take(done + 1).map(|(i, (name, result))| if i < done { (ids[i].as_str(), *name, i as u64 + 1, "completed", Some(*result), Some(i as u64 + 1)) } else { (ids[i].as_str(), *name, i as u64 + 1, "inProgress", None, None) }).collect()
    };
    for (i, (name, _)) in steps.iter().enumerate() {
        runner.steps(&record(i));
        runner.lines(&ids[i], 1, &[format!("{name} going")]);
        runner.log(i as u64 + 1, &format!("2026-10-15T10:00:0{}.0000000Z {name} going", i % 10));
    }
    runner.steps(&record(steps.len()));
    runner.finish("succeeded");
    let _ = cli.wait_with_output();
}

pub fn played(served: &Served, dir: &std::path::Path) {
    std::fs::create_dir_all(dir.join(".github/workflows")).unwrap();
    std::fs::write(dir.join(".github/workflows/ci.yml"), "jobs:\n  tests:\n    runs-on: superci\n    steps:\n      - run: make test\n").unwrap();
    for args in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "t"]] { assert!(Command::new("git").current_dir(dir).args(args).status().unwrap().success()) }
    let cli = Command::new(env!("CARGO_BIN_EXE_superci")).current_dir(dir).args(["runs", "create", "--workflow=.github/workflows/ci.yml", "--quiet"])
        .env("SUPERCI_HOME", dir.join(".cli")).env("SUPERCI_PLANE", &served.url).env("SUPERCI_KEY", &served.run_key).env("SUPERCI_STAND_IN", &served.aws.url).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let run = loop { if let Some((k, _)) = served.store.under("run:").into_iter().next() { break k.trim_start_matches("run:").to_string() } std::thread::sleep(std::time::Duration::from_millis(50)) };
    let runner = loop { if let Some(r) = Runner::of_run(served, &run) { break r } std::thread::sleep(std::time::Duration::from_millis(50)) };
    let step = "dddddddd-0000-0000-0000-000000000004";
    runner.take();
    runner.steps(&[(step, "Run make test", 1, "inProgress", None, None)]);
    let lines: Vec<String> = (1..=12).map(|n| format!("\u{1b}[32mtest {n} passed\u{1b}[0m")).collect();
    runner.lines(step, 1, &lines);
    runner.log(1, &lines.iter().map(|l| format!("2026-10-15T10:00:01.0000000Z {l}")).collect::<Vec<_>>().join("\n"));
    runner.steps(&[(step, "Run make test", 1, "completed", Some("succeeded"), Some(1))]);
    runner.finish("succeeded");
    let _ = cli.wait_with_output();
}

/// A dashboard running for a test: ended when the test ends, a failed one too (`kill` ends it sooner).
pub struct Dashboard(std::process::Child);
// (Waited for as it ends: one still ending can write its sign-ins over what a test writes next.)
impl Dashboard { pub fn of(child: std::process::Child) -> Dashboard { Dashboard(child) } pub fn kill(&mut self) -> std::io::Result<()> { let _ = self.0.kill(); self.0.wait().map(|_| ()) }
    /// Asked to stop, as what runs it as a service asks: how it ended then.
    #[cfg(unix)]
    pub fn stops(&mut self) -> Option<i32> { unsafe { libc::kill(self.0.id() as libc::pid_t, libc::SIGTERM); } self.0.wait().ok().and_then(|ended| ended.code()) }
    pub fn id(&self) -> u32 { self.0.id() }
    /// Whether it is still running.
    pub fn running(&mut self) -> bool { matches!(self.0.try_wait(), Ok(None)) }
    /// How it stands, for a test it did not answer: how it ended (its exit, or the signal), or that it runs still
    /// after a second (it is given that long to be over, and its last words to be read).
    pub fn how(&mut self) -> String {
        for _ in 0..20 { if self.running() { std::thread::sleep(std::time::Duration::from_millis(50)) } }
        std::thread::sleep(std::time::Duration::from_millis(100));
        match self.0.try_wait() { Ok(Some(ended)) => format!("the dashboard's program ended: {ended}"), Ok(None) => "the dashboard's program runs still".into(), Err(e) => format!("the dashboard's program: {e}") }
    } }
impl Drop for Dashboard { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

/// A dashboard on this computer for `home`'s workspace, and its link (with the key that opens it).
pub fn dashboard(home: &std::path::Path) -> (Dashboard, String) { dashboard_with(home, &[]) }

/// The same, with these settings of its own.
pub fn dashboard_with(home: &std::path::Path, envs: &[(&str, &str)]) -> (Dashboard, String) {
    // (On a port the system gives it: one picked here could be taken by another before it is, many starting at once.)
    let mut child = command(home).args(["dashboard", "--no-browser", "--workspace=default"]).env("SUPERCI_PORT", "0").envs(envs.iter().copied())
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let link = lines.find_map(|l| l.split_whitespace().find(|w| w.starts_with("http://localhost")).map(str::to_string)).expect("the dashboard's link");
    // (What it prints later is read too: a closed pipe would end it, a full one stop it. What it says of itself is
    // passed on, for a test that fails.)
    std::thread::spawn(move || lines.for_each(drop));
    let errors = BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok);
    std::thread::spawn(move || errors.for_each(|l| eprintln!("dashboard: {l}")));
    (Dashboard(child), link)
}

/// A dashboard as `dashboard_with` starts it, and each line it wrote to its errors (a panic among them), kept for the
/// test to read.
pub fn dashboard_heard(home: &std::path::Path, envs: &[(&str, &str)]) -> (Dashboard, String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    // (On a port the system gives it: many start side by side in a sweep.)
    let mut child = command(home).args(["dashboard", "--no-browser", "--workspace=default"]).env("SUPERCI_PORT", "0").envs(envs.iter().copied())
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let link = lines.find_map(|l| l.split_whitespace().find(|w| w.starts_with("http://localhost")).map(str::to_string)).unwrap_or_else(|| {
        let mut said = String::new();
        let _ = std::io::Read::read_to_string(child.stderr.as_mut().unwrap(), &mut said);
        panic!("the dashboard gave no link: {said}")
    });
    std::thread::spawn(move || lines.for_each(drop));
    let heard = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let kept = heard.clone();
    let errors = BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok);
    std::thread::spawn(move || errors.for_each(|l| kept.lock().unwrap().push(l)));
    (Dashboard(child), link, heard)
}

/// What the dashboard answers for `path`, as its own page asks (with the cookie its link set): status and body.
pub fn part(link: &str, path: &str) -> (u16, String) {
    let (base, key) = link.split_once("/?k=").unwrap();
    let port = base.rsplit(':').next().unwrap();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();
    let mut r = agent.get(&format!("{base}{path}")).header("cookie", &format!("superci_local_{port}={key}")).header("sec-fetch-site", "same-origin").call().unwrap_or_else(|e| refused(base, e));
    (r.status().as_u16(), r.body_mut().read_to_string().unwrap_or_default())
}

/// A request to the dashboard not answered: what "localhost" is here and what answers on each, to see why.
fn refused(base: &str, e: ureq::Error) -> ! {
    use std::net::ToSocketAddrs;
    let port: u16 = base.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let each = ("localhost", port).to_socket_addrs().map(|a| a.map(|a| format!("{a}: {:?}", std::net::TcpStream::connect_timeout(&a, std::time::Duration::from_secs(2)).map(|_| "answers"))).collect::<Vec<_>>());
    let direct = ["127.0.0.1", "[::1]"].map(|h| format!("{h}: {:?}", std::net::TcpStream::connect(format!("{h}:{port}")).map(|_| "answers")));
    panic!("{base}: {e}; localhost is {each:?}; {direct:?}; /etc/hosts {:?}", std::fs::read_to_string("/etc/hosts"))
}

/// A page's words, without its markup.
pub fn words(html: &str) -> String {
    // (Without its styles and scripts.)
    let mut html = html.to_string();
    for (open, close) in [("<style", "</style>"), ("<script", "</script>")] {
        while let Some(a) = html.find(open) { let b = html[a..].find(close).map(|b| a + b + close.len()).unwrap_or(html.len()); html.replace_range(a..b, " "); }
    }
    let mut out = String::new();
    let mut tag = false;
    for c in html.chars() {
        match c { '<' => { tag = true; out.push(' ') } '>' => tag = false, c if !tag => out.push(c), _ => {} }
    }
    out.replace("&#39;", "'").replace("&amp;", "&").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A form of the dashboard's own pages sent (`fields`), as a browser sends it: status, where it leads, and the body.
pub fn post(link: &str, path: &str, fields: &[(&str, &str)]) -> (u16, String, String) {
    let (base, key) = link.split_once("/?k=").unwrap();
    let port = base.rsplit(':').next().unwrap();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(fields).finish();
    let mut r = agent.post(&format!("{base}{path}")).header("cookie", &format!("superci_local_{port}={key}")).header("sec-fetch-site", "same-origin")
        .header("content-type", "application/x-www-form-urlencoded").send(body).unwrap_or_else(|e| refused(base, e));
    let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    (r.status().as_u16(), to, r.body_mut().read_to_string().unwrap_or_default())
}

/// The same for a page reached with a GET, with where it leads.
pub fn get(link: &str, path: &str) -> (u16, String, String) {
    let (base, key) = link.split_once("/?k=").unwrap();
    let port = base.rsplit(':').next().unwrap();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();
    let mut r = agent.get(&format!("{base}{path}")).header("cookie", &format!("superci_local_{port}={key}")).header("sec-fetch-site", "same-origin").call().unwrap_or_else(|e| refused(base, e));
    let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    (r.status().as_u16(), to, r.body_mut().read_to_string().unwrap_or_default())
}

/// A workspace signed in to an AWS account with no control plane yet (the account's AWS: `account`).
pub fn aws_only(account: &superci_testkit::Aws) -> std::path::PathBuf {
    let home = temp("aws-only");
    let ws = home.join("workspaces/default");
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(ws.join("sign-ins.json"), serde_json::json!({ "aws": { "region": "us-east-1", "account_id": "111111111111", "who": "arn:aws:sts::111111111111:assumed-role/Admin/someone",
        "creds": { "access_key_id": "ASIAEXAMPLE", "secret_access_key": "example", "session_token": "example", "expires_at_ms": 4102444800000u64 }, "refresh_token": "", "dpop": { "private_b64": "", "kid": "" } } }).to_string()).unwrap();
    std::fs::write(home.join("aws-at"), &account.url).unwrap();
    home
}

/// A dashboard whose time the test moves on (`later`), with these settings of its own.
pub fn dashboard_in_time(home: &std::path::Path, envs: &[(&str, &str)]) -> (Dashboard, String) {
    let file = home.join("later-ms").display().to_string();
    dashboard_with(home, &[&[("SUPERCI_LATER", file.as_str())][..], envs].concat())
}

/// That dashboard's time moved on by `ms`: what it does after minutes, without waiting them.
pub fn later(home: &std::path::Path, ms: u64) {
    let file = home.join("later-ms");
    let was: u64 = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    std::fs::write(file, (was + ms).to_string()).unwrap();
}

/// The CLI run in `home`'s workspace with these settings of its own, ended if not over in `secs`: whether it did
/// well, and what it said (out, then errors).
pub fn superci_in_time(home: &std::path::Path, args: &[&str], envs: &[(&str, &str)], secs: u64) -> (bool, String) {
    let child = command(home).args(args).envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(child.wait_with_output()); });
    let out = match rx.recv_timeout(std::time::Duration::from_secs(secs)) {
        Ok(out) => out.unwrap(),
        Err(_) => { let _ = Command::new("kill").args(["-9", &pid.to_string()]).status(); panic!("{args:?}: not over in {secs} s") }
    };
    (out.status.success(), String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr))
}

/// `home`'s workspace keeping its control plane at `url` in place of the one served (a server in front of it).
pub fn kept_at(home: &std::path::Path, url: &str) {
    let file = home.join("workspaces/default/sign-ins.json");
    let mut kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    kept["plane"]["Aws"]["url"] = url.into();
    std::fs::write(file, kept.to_string()).unwrap();
}

/// A dashboard on this computer for `home`, started as `superci dashboard` is with these arguments (none: no
/// workspace named, as one started with several workspaces kept), and these settings of its own; its link.
pub fn dashboard_args(home: &std::path::Path, args: &[&str], envs: &[(&str, &str)]) -> (Dashboard, String) {
    let mut child = command(home).args([&["dashboard", "--no-browser"][..], args].concat()).env("SUPERCI_PORT", "0").envs(envs.iter().copied())
        .stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let link = lines.find_map(|l| l.split_whitespace().find(|w| w.starts_with("http://localhost")).map(str::to_string)).expect("the dashboard's link");
    std::thread::spawn(move || lines.for_each(drop));
    let errors = BufReader::new(child.stderr.take().unwrap()).lines().map_while(Result::ok);
    std::thread::spawn(move || errors.for_each(|l| eprintln!("dashboard: {l}")));
    (Dashboard(child), link)
}

/// One of Modal's calls answered as a recording has it (each answer protobuf, in base64): for what a real workspace
/// was not caught answering.
pub fn modal_answered(method: &str, answers: &[Vec<u8>]) -> String {
    use base64::Engine;
    let answers: Vec<String> = answers.iter().map(|a| base64::engine::general_purpose::STANDARD.encode(a)).collect();
    serde_json::json!({ "method": "POST", "url": format!("https://api.modal.com/modal.client.ModalClient/{method}"), "target": "", "asked": "", "status": 200, "headers": [],
        "answer": serde_json::json!({ "answers": answers }).to_string() }).to_string() + "\n"
}

/// A protobuf message's field: its number, and a number, a double or bytes (a string, another message).
pub enum Pb { N(u32, u64), D(u32, f64), B(u32, Vec<u8>) }

/// A protobuf message of these fields.
pub fn pb(fields: &[Pb]) -> Vec<u8> {
    let varint = |out: &mut Vec<u8>, mut n: u64| loop { let b = (n & 0x7f) as u8; n >>= 7; if n == 0 { out.push(b); break } out.push(b | 0x80) };
    let mut out = vec![];
    for f in fields {
        match f {
            Pb::N(k, n) => { varint(&mut out, (*k as u64) << 3); varint(&mut out, *n) }
            Pb::D(k, d) => { varint(&mut out, ((*k as u64) << 3) | 1); out.extend(d.to_le_bytes()) }
            Pb::B(k, b) => { varint(&mut out, ((*k as u64) << 3) | 2); varint(&mut out, b.len() as u64); out.extend(b) }
        }
    }
    out
}

/// Every call the stand-in was asked about `about` (a control plane's id, a region's address) made with `who`'s sign-in
/// (`modal:TOKEN_ID`, `aws:ACCESS_KEY_ID`): what is done for a control plane or runners in one account or workspace is
/// done with that one's sign-in, never the one in hand's. At least one such call, so the check holds something.
pub fn all_signed_by(served: &superci_testkit::Served, about: &str, cloud: &str, who: &str) {
    let calls: Vec<(String, String)> = served.aws.callers_about(about).into_iter().filter(|(w, _)| w.starts_with(cloud)).collect();
    assert!(!calls.is_empty(), "no {cloud} call about {about}");
    let wrong: Vec<&(String, String)> = calls.iter().filter(|(w, _)| w != who).collect();
    assert!(wrong.is_empty(), "made with another sign-in than {who}: {wrong:#?}");
}

/// A folder and all in it, copied (a workspace each dashboard has to itself: each may write what it reads).
pub fn copied(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map_while(Result::ok) {
        let (path, there) = (e.path(), to.join(e.file_name()));
        if path.is_dir() { copied(&path, &there) } else { std::fs::copy(&path, &there).unwrap(); }
    }
}

/// A tag's attributes (`name="value"`, as the dashboard writes them), its name first as `""`.
pub fn attributes(tag: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let name: String = tag.chars().take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/').collect();
    out.insert(String::new(), name.to_lowercase());
    let mut rest = &tag[name.len()..];
    while let Some(eq) = rest.find("=\"") {
        let key = rest[..eq].rsplit(|c: char| c.is_whitespace()).next().unwrap_or_default().to_lowercase();
        let Some(end) = rest[eq + 2..].find('"') else { break };
        out.insert(key, rest[eq + 2..eq + 2 + end].replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\""));
        rest = &rest[eq + 2 + end + 1..];
    }
    out
}

/// A page's address as the crawl keeps it: the dashboard's own (`/?…`), without what only says how it was asked
/// (its key, a fragment, a page of a list), its words in order.
pub fn kept_address(href: &str) -> Option<String> {
    let query = href.strip_prefix("/?").or_else(|| href.strip_prefix('?'))?;
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes()).into_owned()
        .filter(|(k, _)| !["k", "fragment", "went", "after", "w"].contains(&k.as_str())).collect();
    pairs.iter().any(|(k, _)| k == "p").then(|| format!("/?{}", url::form_urlencoded::Serializer::new(String::new()).extend_pairs(&pairs).finish()))
}

/// A word with its numbers as `N` (an id, a row's index): what a form is, not which one.
pub fn numbers_as_n(w: &str) -> String {
    let mut out = String::new();
    for c in w.chars() { if c.is_ascii_digit() { if !out.ends_with('N') { out.push('N') } } else { out.push(c) } }
    out
}

/// What a dashboard offers, found by following its own links from Overview: each page (`page · p[ · tab|inspect]`),
/// each form it sends (`form · METHOD path · action=…`) and each field of it (`field · path · action=… · name`), and
/// each link of its own elsewhere (`link · path`).
pub fn offered(link: &str) -> BTreeSet<String> { crawled(link).0 }

/// The same, with each page read, in the order read (the dashboard's own pages, as a person reaches them).
pub fn crawled(link: &str) -> (BTreeSet<String>, Vec<String>) {
    // (Each answer within a few seconds: a page that never ends is a finding, not a wait.)
    let (base, key) = link.split_once("/?k=").unwrap();
    let cookie = format!("superci_local_{}={key}", base.rsplit(':').next().unwrap());
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(std::time::Duration::from_secs(10))).build().into();
    crawled_by(&|path| agent.get(&format!("{base}{path}")).header("cookie", &cookie).header("sec-fetch-site", "same-origin").call()
        .map(|mut r| r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_else(|e| panic!("{path}: {e}")))
}

/// The same, by whoever asks (`get`: a page of it, as they have it).
pub fn crawled_by(get: &dyn Fn(&str) -> String) -> (BTreeSet<String>, Vec<String>) {
    let read = |path: &str| -> String {
        // (Read until it has read the control plane: the first look takes a moment.)
        let sep = if path.contains('?') { '&' } else { '?' };
        // (The whole page holds the loader that says so until its part comes: only the part is waited for. A job's log is
        // read by the page's own script: its loader stays.)
        let mut part = String::new();
        for _ in 0..40 {
            part = get(&format!("{path}{sep}fragment=1"));
            if !part.contains(r#"<span class="mini-spin"></span>Reading your control plane…"#) && !part.contains("data-loading=") { break }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        get(path) + &part
    };
    let (mut found, mut todo, mut seen, mut per_page, mut order) = (BTreeSet::new(), vec!["/?p=overview".to_string()], BTreeSet::new(), BTreeMap::<String, usize>::new(), vec![]);
    while let Some(path) = (!todo.is_empty()).then(|| todo.remove(0)) {
        if !seen.insert(path.clone()) || seen.len() > 150 { continue }
        order.push(path.clone());
        let began = std::time::Instant::now();
        let pairs: BTreeMap<String, String> = url::form_urlencoded::parse(path.trim_start_matches("/?").as_bytes()).into_owned().collect();
        let mut page = format!("page · {}", pairs.get("p").cloned().unwrap_or_default());
        for k in ["tab", "inspect"] { if let Some(v) = pairs.get(k) { page += &format!(" · {k}={v}") } }
        found.insert(page);
        let html = read(&path);
        // (Each tag in turn: a form's fields are the tags up to its end.)
        let mut form: Option<(String, String, BTreeSet<String>, BTreeSet<String>)> = None;
        let close = |f: (String, String, BTreeSet<String>, BTreeSet<String>), found: &mut BTreeSet<String>| {
            let (method, action, actions, names) = f;
            let actions: Vec<String> = if actions.is_empty() { vec![String::new()] } else { actions.into_iter().collect() };
            for a in &actions {
                found.insert(format!("form · {method} {action} · action={a}"));
                for n in &names { found.insert(format!("field · {action} · action={a} · {n}")); }
            }
        };
        let mut rest = html.as_str();
        while let Some(at) = rest.find('<') {
            rest = &rest[at + 1..];
            let end = rest.find('>').unwrap_or(rest.len());
            let tag = &rest[..end];
            if tag.starts_with("/form") { if let Some(f) = form.take() { close(f, &mut found) } continue }
            let a = attributes(tag);
            match a[""].as_str() {
                "form" => {
                    if let Some(f) = form.take() { close(f, &mut found) }
                    let action = a.get("action").cloned().unwrap_or_default();
                    let action = action.split('?').next().unwrap_or_default().to_string();
                    form = Some((a.get("method").map(|m| m.to_uppercase()).unwrap_or_else(|| "GET".into()), if action.is_empty() { "/".into() } else { action }, BTreeSet::new(), BTreeSet::new()));
                }
                "input" | "select" | "textarea" | "button" => {
                    if let (Some(f), Some(name)) = (form.as_mut(), a.get("name")) {
                        if name == "action" { if let Some(v) = a.get("value") { f.2.insert(v.clone()); } }
                        else { f.3.insert(numbers_as_n(name)); }
                    }
                }
                "a" => {
                    let Some(href) = a.get("href") else { continue };
                    // (A link's fragment stays in the browser, as a browser keeps it: the page is the one before it.)
                    let href = href.split('#').next().unwrap_or_default();
                    if let Some(next) = kept_address(href) {
                        // (Up to twelve of each page, a tab or a view of one being a page of its own.)
                        let kind: Vec<String> = url::form_urlencoded::parse(next.trim_start_matches("/?").as_bytes()).into_owned().filter(|(k, _)| ["p", "tab", "inspect"].contains(&k.as_str())).map(|(k, v)| format!("{k}={v}")).collect();
                        let n = per_page.entry(kind.join("&")).or_default();
                        if !seen.contains(&next) && !todo.contains(&next) && *n < 12 { *n += 1; todo.push(next) }
                    } else if href.starts_with('/') && !href.starts_with("//") {
                        found.insert(format!("link · {}", numbers_as_n(href.split('?').next().unwrap_or_default())));
                    }
                }
                _ => {}
            }
        }
        if let Some(f) = form.take() { close(f, &mut found) }
        eprintln!("{path}: {} ms", began.elapsed().as_millis());
    }
    let pages = order;
    (found, pages)
}

/// A CI with one of everything a page offers forms for, signed in to every cloud (the test kit's stand-ins): GitHub
/// and GitLab connected, a run played, its own AWS account and a second one, Modal's and Cloudflare's further
/// accounts, further runners, providers a route job reaches, three queues, one with limits. Its workspace, and what to remove after.
pub fn everything(served: &superci_testkit::Served) -> (std::path::PathBuf, std::path::PathBuf) {
    use superci_testkit::PLANE;
    served.connect_github();
    served.connect_gitlab();
    served.aws.put(&format!("/superci/{PLANE}/CONTAINERS"), "off");
    let (second, account) = ("2222222222222222222222222222222b", "222222222222");
    let launchers = serde_json::json!([{ "cloud": "modal", "url": format!("https://acmeorg--superci-runners-{PLANE}.modal.run") },
        { "cloud": "modal-acme-two", "url": format!("https://acme-two--superci-runners-{PLANE}.modal.run") }, { "cloud": "cf-globex", "url": format!("https://superci-runners-{PLANE}.globex.workers.dev") }]);
    served.aws.put(&format!("/superci/{PLANE}/LAUNCHERS"), &launchers.to_string());
    served.store.0.lock().unwrap().insert("settings".into(), serde_json::json!({ "version": 1, "launchers": launchers,
        "routing": { "order": [{ "cloud": "aws" }, { "cloud": "aws-acme" }, { "cloud": "cloudflare" }, { "cloud": "modal" }, { "cloud": "modal-acme-two" }, { "cloud": "cf-globex" }, { "cloud": "blacksmith" }, { "cloud": "github" }],
            "monthly_usd": 100.0, "public_repos": ["acme/site"], "images": { "rust-ci": { "reference": "ghcr.io/acme/ci:1" } }, "carriers": ["acme/app"] },
        "accounts": [{ "name": "aws-acme", "provider": "aws", "cloud_id": account }, { "name": "modal-acme-two", "provider": "modal", "cloud_id": "acme-two" }, { "name": "cf-globex", "provider": "cloudflare", "cloud_id": second }],
        "runners": [{ "name": "aws-acme", "account": "aws-acme" }, { "name": "aws-acme-on-demand", "account": "aws-acme", "on_demand": true }, { "name": "modal-acme-two", "account": "modal-acme-two" },
            { "name": "modal-acme-two-functions", "account": "modal-acme-two", "function": true }, { "name": "cf-globex", "account": "cf-globex" }],
        "queues": [{ "name": "standard", "order": ["aws", "aws-acme", "cloudflare", "modal", "blacksmith", "github"] }, { "name": "release", "order": ["aws-on-demand"], "max_jobs": 2, "monthly_usd": 40.0, "pins": ["acme/app"] },
            // (One whose providers only a route job reaches: its page has the window that writes one.)
            { "name": "vendor", "order": ["blacksmith", "github"] }] }).to_string());
    served.store.0.lock().unwrap().insert("aws:connection:aws-acme".into(), serde_json::json!({ "account_id": account, "region": "eu-west-1", "regions": ["eu-west-1", "eu-west-2"],
        "role_arn": format!("arn:aws:iam::{account}:role/superci-plane-{PLANE}"), "connected": true, "error": null, "name": "aws-acme" }).to_string());
    let checkout = temp("checkout");
    played(served, &checkout);
    let home = signed_in(served);
    let file = home.join("workspaces/default/sign-ins.json");
    let mut kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut other = kept["aws"].clone();
    (other["account_id"], other["creds"]["access_key_id"]) = ("222222222222".into(), "ASIATWO".into());
    kept["aws_more"] = serde_json::json!([other]);
    let session = |w: &str| serde_json::json!({ "token_id": format!("ak-{w}"), "token_secret": format!("as-{w}"), "workspace": w });
    (kept["modal"], kept["modal_more"]) = (session("acmeorg"), serde_json::json!([session("acme-two")]));
    std::fs::write(&file, kept.to_string()).unwrap();
    served.aws.second_account("aws:ASIATWO", "222222222222");
    (home, checkout)
}


/// A team's own server (`superci server --url=…`) running for a test, asked as whatever takes https for it in front
/// would ask: on its port here, by the name people open it at.
pub struct Team { pub child: Dashboard, pub url: String, pub port: u16, heard: std::sync::Arc<std::sync::Mutex<Vec<String>>> }

/// `home`'s workspace, served to a team at `url`.
pub fn team(home: &std::path::Path, url: &str, envs: &[(&str, &str)]) -> Team {
    // (Where nothing is in front of it, `http://localhost:PORT`: at that port.)
    let listen = format!("--listen=127.0.0.1:{}", url.strip_prefix("http://localhost:").unwrap_or("0"));
    let mut child = command(home).args(["server", &format!("--url={url}"), &listen, "--workspace=default"]).envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let heard = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    for out in [Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>, Box::new(child.stderr.take().unwrap())] {
        let kept = heard.clone();
        std::thread::spawn(move || BufReader::new(out).lines().map_while(Result::ok).for_each(|l| { eprintln!("server: {l}"); kept.lock().unwrap().push(l) }));
    }
    let mut t = Team { child: Dashboard(child), url: url.into(), port: 0, heard };
    let line = t.says("listening on ");
    t.port = line.rsplit(':').next().unwrap().trim_end_matches([')', '.']).parse().unwrap();
    // (Its last word as it starts: whom it serves, or its link.)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while Visitor::of(&t).ask("GET", "/health", None).status != 200 { assert!(std::time::Instant::now() < end, "the server does not answer: {:?}", t.heard()); std::thread::sleep(std::time::Duration::from_millis(50)) }
    t
}

impl Team {
    /// Every line it said, so far.
    pub fn heard(&self) -> Vec<String> { self.heard.lock().unwrap().clone() }
    /// The first line it said, or says within twenty seconds, with these words.
    pub fn says(&mut self, words: &str) -> String {
        for _ in 0..400 {
            if let Some(l) = self.heard().into_iter().find(|l| l.contains(words)) { return l }
            if !self.child.running() { break }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("waited for the server to say {words:?}; {}; it said: {:?}", self.child.how(), self.heard())
    }
    /// The link to set it up with, as a page of it.
    pub fn link(&mut self) -> String { let l = self.says("/setup?k="); l[l.find("/setup?k=").unwrap()..].trim().to_string() }
}

/// What it answered.
pub struct Answered { pub status: u16, pub headers: Vec<(String, String)>, pub body: String }
impl Answered {
    pub fn header(&self, name: &str) -> &str { self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).unwrap_or_default() }
    /// Where it sends the browser on to.
    pub fn to(&self) -> &str { assert_eq!(self.status, 303, "it sends nobody on: {}", self.words()); self.header("location") }
    pub fn json(&self) -> serde_json::Value { serde_json::from_str(&self.body).unwrap_or_else(|_| panic!("not JSON: {} {}", self.status, self.body)) }
    /// What a person reads of it.
    pub fn words(&self) -> String { words(&self.body) }
}

/// Somebody's browser at a team's server: what it holds, and what is added to each request on its way there (Tailscale's).
pub struct Visitor { port: u16, host: String, url: String, cookies: std::cell::RefCell<BTreeMap<String, String>>, pub adds: Vec<(String, String)> }

impl Visitor {
    pub fn of(t: &Team) -> Visitor { Visitor::to(t.port, &t.url) }
    /// At the server that listens on this port, by the address people open it at.
    pub fn to(port: u16, url: &str) -> Visitor { Visitor { port, host: url.split("://").nth(1).unwrap().into(), url: url.into(), cookies: Default::default(), adds: vec![] } }
    /// The same browser at the server started again.
    pub fn at(&mut self, t: &Team) { self.port = t.port }
    pub fn holds(&self) -> BTreeMap<String, String> { self.cookies.borrow().clone() }
    pub fn hold(&self, name: &str, value: &str) { self.cookies.borrow_mut().insert(name.into(), value.into()); }

    /// A request, with headers in place of those a page of the server's own would send.
    pub fn asks(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Answered {
        use std::io::{Read, Write};
        let mut all: Vec<(String, String)> = [("host", self.host.as_str()), ("sec-fetch-site", "same-origin")].iter().filter(|(k, _)| !headers.iter().any(|(h, _)| h == k)).chain(headers).filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let held = self.cookies.borrow().iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        if !held.is_empty() { all.push(("cookie".into(), held)) }
        all.extend(self.adds.clone());
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        let head: String = all.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let _ = s.write_all(&[format!("{method} {path} HTTP/1.1\r\n{head}content-length: {}\r\nconnection: close\r\n\r\n", body.len()).as_bytes(), body].concat());
        let mut out = vec![];
        let _ = s.read_to_end(&mut out);
        let out = String::from_utf8_lossy(&out).into_owned();
        let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
        let headers: Vec<(String, String)> = head.lines().skip(1).filter_map(|l| l.split_once(':')).map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_string())).collect();
        for c in headers.iter().filter(|(k, _)| k == "set-cookie").map(|(_, v)| v) {
            let (name, value) = c.split(';').next().unwrap().split_once('=').unwrap();
            if c.contains("Max-Age=0") { self.cookies.borrow_mut().remove(name); } else { self.cookies.borrow_mut().insert(name.into(), value.into()); }
        }
        Answered { status: head.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0), headers, body: body.to_string() }
    }
    pub fn ask(&self, method: &str, path: &str, form: Option<&[(&str, &str)]>) -> Answered {
        let body = form.map(|f| url::form_urlencoded::Serializer::new(String::new()).extend_pairs(f).finish()).unwrap_or_default();
        self.asks(method, path, if form.is_some() { &[("content-type", "application/x-www-form-urlencoded")] } else { &[] }, body.as_bytes())
    }
    /// A page of it, or wherever an address of its own leads (GitHub's page sends the browser there from another site).
    pub fn get(&self, path: &str) -> Answered { self.asks("GET", path.strip_prefix(&self.url).unwrap_or(path), &[("sec-fetch-site", if path.starts_with("http") { "cross-site" } else { "same-origin" })], b"") }
    /// What a button of a page of it sends.
    pub fn post(&self, path: &str, form: &[(&str, &str)]) -> Answered { self.ask("POST", path, Some(form)) }

    /// Signs in with GitHub or GitLab as somebody there; how that ended.
    pub fn signs_in(&self, served: &Served, with: &str, login: &str) -> Answered {
        let to = self.get(&format!("/signin/{with}")).to().to_string();
        self.get(&match with { "github" => served.github.signs_in(&to, login), "gitea" => served.gitea.signs_in(&to, login), _ => served.gitlab.signs_in(&to, login) })
    }
}
