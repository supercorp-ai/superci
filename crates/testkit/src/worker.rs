//! A SuperCI Worker as Cloudflare runs it: the module `./build.sh` makes, under `wrangler dev` (workerd, the runtime
//! Cloudflare runs it in, on this computer), its Durable Objects' storage and alarms as Cloudflare keeps them. What it
//! fetches from outside is answered by the test kit's stand-ins, and each runner's container by the test
//! (`worker-shim.mjs`: nothing of the Worker's own is changed). Where Node is and the Worker is built.
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::sweep::{Fault, Faults};
use crate::{Aws, GitHub};

/// The wrangler that runs the tests (its workerd: Cloudflare's runtime, as of this version), where none is on PATH.
pub(crate) const WRANGLER: &str = "wrangler@4.149.0";

/// Whether supercov measures this run (it sets `SUPERCOV_RUN_ID` in every process of a measured command).
fn measured() -> bool { std::env::var_os("SUPERCOV_RUN_ID").is_some() }

/// Whether a Worker is built from its crate here, to be measured (where the run is): one taken from an upload is run as
/// it was sent.
fn built_here(built: &Path, measured: bool) -> bool { measured && built.parent().and_then(Path::parent).is_some_and(|c| c.join("Cargo.toml").exists()) }

/// The command that starts wrangler: where supercov measures the run, the one on PATH (supercov's own, which reads
/// what the Worker runs, before the run's wrangler); else this version through npx.
fn wrangler(on_path: &str, measured: bool) -> Vec<String> {
    if measured && Command::new(on_path).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) { vec![on_path.into()] }
    else { vec!["npx".into(), "-y".into(), WRANGLER.into()] }
}

/// Where supercov measures this run: the Worker is built from the source here (supercov's copy, with its probes) once
/// for the run, before it starts, rather than taken as `./build.sh` left it (a build without probes has nothing to
/// read). (supercov runs each test in a process of its own, a few at once: the first builds, under a lock, the others
/// find it built.)
fn build_once(built: &Path, run: Option<std::ffi::OsString>, build: &str) {
    let Some(run) = run else { return };
    let crate_dir = built.parent().and_then(Path::parent).unwrap();
    let name = crate_dir.file_name().unwrap().to_string_lossy();
    let mark = std::env::temp_dir().join(format!("superci-worker-built-{}-{name}", run.to_string_lossy()));
    let lock = std::fs::File::create(mark.with_extension("lock")).unwrap();
    lock.lock().unwrap();
    if mark.exists() { return }
    let o = Command::new(build).arg("--release").current_dir(crate_dir).output().unwrap();
    assert!(o.status.success(), "{build}: {}", String::from_utf8_lossy(&o.stderr));
    std::fs::write(&mark, "").unwrap();
}

/// One HTTP request, its connection closed after: the status and the body.
pub fn http(url: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String) {
    let (status, body) = http_bytes(url, method, path, headers, body);
    (status, String::from_utf8_lossy(&body).into_owned())
}

/// The same, the body byte for byte.
fn http_bytes(url: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, Vec<u8>) {
    let host = url.trim_start_matches("http://");
    let mut s = TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let extra: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    s.write_all(format!("{method} {path} HTTP/1.1\r\nhost: {host}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n", body.len()).as_bytes()).unwrap();
    s.write_all(body).unwrap();
    // (To its end as its head says it: wrangler may keep the connection open for seconds after.)
    let (mut out, mut piece) = (Vec::new(), [0; 16_384]);
    loop {
        let n = s.read(&mut piece).unwrap_or(0);
        out.extend_from_slice(&piece[..n]);
        if n == 0 || whole(&out) { break }
    }
    let end = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(out.len());
    let (head, body) = (String::from_utf8_lossy(&out[..end]).to_ascii_lowercase(), out.get(end + 4..).unwrap_or_default());
    let status = head.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0);
    // (Chunked, as workerd sends a body it streams: its chunks put together.)
    (status, if head.contains("transfer-encoding: chunked") { unchunk(body) } else { body.to_vec() })
}

/// Whether an answer is there to its end: as long as its head says, or with its last chunk.
fn whole(got: &[u8]) -> bool {
    let Some(head) = got.windows(4).position(|w| w == b"\r\n\r\n") else { return false };
    let said = String::from_utf8_lossy(&got[..head]).to_ascii_lowercase();
    match said.split("content-length:").nth(1) {
        Some(n) => got.len() >= head + 4 + n.trim_start().split(|c: char| !c.is_ascii_digit()).next().and_then(|n| n.parse().ok()).unwrap_or(0),
        None => got.ends_with(b"\r\n0\r\n\r\n"),
    }
}

fn unchunk(mut s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(at) = s.windows(2).position(|w| w == b"\r\n") {
        let (size, rest) = (String::from_utf8_lossy(&s[..at]), &s[at + 2..]);
        let n = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if n == 0 { break }
        out.extend(&rest[..n.min(rest.len())]);
        s = rest.get(n + 2..).unwrap_or_default();
    }
    out
}

/// The runners' containers, as the test has them: each operation the Worker asked (`start`, `keep`, `destroy`) with
/// what it gave, and how each goes (done, unless an answer for it was queued: `{"throw": "why"}`). Each counted as a
/// call among the stand-ins' (`Faults`): a sweep fails it (Cloudflare's container service failing) or drops it.
#[derive(Clone)]
pub struct Containers { pub url: String, ops: Arc<Mutex<Vec<(String, Value)>>>, answers: Arc<Mutex<VecDeque<(String, Value)>>> }

impl Containers {
    fn serve(faults: Faults) -> Containers {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let c = Containers { url: format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port()), ops: Arc::default(), answers: Arc::default() };
        let me = c.clone();
        std::thread::spawn(move || listener.incoming().flatten().for_each(|stream| {
            let mut r = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if r.read_line(&mut line).is_err() { return }
            let op = line.split_whitespace().nth(1).unwrap_or_default().trim_start_matches('/').to_string();
            let mut len = 0;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).is_err() || h.trim().is_empty() { break }
                if let Some((k, v)) = h.split_once(':') { if k.eq_ignore_ascii_case("content-length") { len = v.trim().parse().unwrap_or(0) } }
            }
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            me.ops.lock().unwrap().push((op.clone(), serde_json::from_slice(&body).unwrap_or_default()));
            let answer = match faults.call(format!("container {op}")) {
                Some(true) => return,
                Some(false) => json!({ "throw": "Cloudflare's container service failed" }),
                None => { let mut a = me.answers.lock().unwrap(); a.iter().position(|(o, _)| *o == op).and_then(|i| a.remove(i)).map(|(_, v)| v).unwrap_or(json!({})) }
            };
            let answer = answer.to_string();
            let mut stream = stream;
            let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).as_bytes());
        }));
        c
    }

    /// The next `op` goes as `answer` says.
    pub fn answer(&self, op: &str, answer: Value) { self.answers.lock().unwrap().push_back((op.to_string(), answer)) }

    pub fn ops(&self, op: &str) -> Vec<Value> { self.ops.lock().unwrap().iter().filter(|(o, _)| o == op).map(|(_, v)| v.clone()).collect() }
}

/// What a Worker is: the module worker-build made (`build/index.js`), its Durable Objects' bindings and migrations
/// (`wrangler.toml` lines), its plain settings (`[vars]` lines).
pub struct Setup<'a> { pub built: PathBuf, pub bindings: &'a str, pub vars: &'a str }

/// A Worker running under `wrangler dev`, with its settings as its secrets; the stand-ins it reaches.
pub struct Worker { child: Child, pub url: String, dir: PathBuf, uploaded: Option<PathBuf>, pub aws: Aws, pub github: GitHub, pub containers: Containers }

impl Drop for Worker {
    fn drop(&mut self) {
        // (Where supercov measures the run it reads what the Worker ran every so often: what its last requests ran too.)
        std::thread::sleep(Duration::from_secs(3 * u64::from(measured())));
        // (wrangler and the workerd it started, as one group.)
        unsafe { libc::kill(-(self.child.id() as i32), libc::SIGTERM); }
        crate::within(Duration::from_secs(5), || matches!(self.child.try_wait(), Ok(Some(_))));
        unsafe { libc::kill(-(self.child.id() as i32), libc::SIGKILL); }
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
        self.uploaded.iter().for_each(|dir| { let _ = std::fs::remove_dir_all(dir); });
    }
}

/// wrangler started by `spawn` on a port `port` gives (its output into `log`), once it says it is ready or that its
/// port was taken: a port found free can be taken by another test's process before workerd binds it, so it is started
/// again on another, four more times at most, rather than failing a test on a port it never chose.
fn started(log: &std::path::Path, mut port: impl FnMut() -> u16, mut spawn: impl FnMut(u16, std::fs::File) -> Child, ready: Duration) -> (Child, u16) {
    let read = || std::fs::read_to_string(log).unwrap_or_default();
    let mut tries = 0;
    loop {
        let at = port();
        let mut child = spawn(at, std::fs::File::create(log).unwrap());
        crate::within(ready, || { let said = read(); said.contains("Ready on") || said.contains("Address already in use") });
        if !read().contains("Address already in use") || tries == 4 { return (child, at) }
        tries += 1;
        unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL); }
        let _ = child.wait();
    }
}

impl Worker {
    /// Started with these settings (as its secrets), where Node and the built Worker are (`None`, said, elsewhere).
    pub fn start(setup: &Setup, settings: &[(String, String)]) -> Option<Worker> { crate::needed(Worker::start_with(setup, settings, "npx"), "The built Worker or Node", crate::skips()) }

    pub(crate) fn start_with(setup: &Setup, settings: &[(String, String)], npx: &str) -> Option<Worker> {
        if !setup.built.exists() { eprintln!("the Worker is not built (./build.sh): skipped"); return None }
        if !Command::new(npx).arg("--version").output().is_ok_and(|o| o.status.success()) { eprintln!("no Node here: skipped"); return None }
        let measured = built_here(&setup.built, measured());
        if measured { build_once(&setup.built, std::env::var_os("SUPERCOV_RUN_ID"), "worker-build") }
        let aws = Aws::serve();
        let github = GitHub::default();
        *aws.github.lock().unwrap() = Some(github.clone());
        *github.aws.lock().unwrap() = Some(aws.clone());
        let containers = Containers::serve(aws.faults.clone());
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("superci-worker-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut shim = include_str!("worker-shim.mjs").replace("\"BUILT\"", &format!("{:?}", setup.built.display().to_string()));
        // (The control plane's Durable Object only for a Worker that has it: an export that is none is refused.)
        if !std::fs::read_to_string(&setup.built).unwrap_or_default().contains(" as PlaneObject") {
            let (before, rest) = shim.split_once("// PLANE {").unwrap();
            shim = format!("{before}{}", rest.split_once("// } PLANE").unwrap().1);
        }
        std::fs::write(dir.join("shim.mjs"), shim).unwrap();
        std::fs::write(dir.join("wrangler.toml"), format!("name = \"superci-test\"\nmain = \"shim.mjs\"\ncompatibility_date = \"2026-09-01\"\n\n{}\n[vars]\nSUPERCI_STAND_IN = \"{}\"\nSUPERCI_CONTAINERS = \"{}\"\n{}\n",
            setup.bindings, aws.url, containers.url, setup.vars)).unwrap();
        // (Its secrets, as `wrangler dev` reads them beside its settings.)
        std::fs::write(dir.join(".dev.vars"), dev_vars(settings)).unwrap();
        use std::os::unix::process::CommandExt;
        let wrangler = wrangler("wrangler", measured);
        let (child, port) = started(&dir.join("log"), crate::free_port, |port, log| Command::new(&wrangler[0]).args(&wrangler[1..])
            .args(["dev", "-c", "wrangler.toml", "--local", "--ip", "127.0.0.1", "--port", &port.to_string(), "--inspector-port", &crate::free_port().to_string(), "--persist-to"])
            .arg(dir.join("state")).current_dir(&dir).env("WRANGLER_SEND_METRICS", "false").env("NO_COLOR", "1").env("CI", "1")
            .stdin(Stdio::null()).stdout(log.try_clone().unwrap()).stderr(log).process_group(0).spawn().unwrap(), Duration::from_secs(120));
        let w = Worker { child, url: format!("http://127.0.0.1:{port}"), dir, uploaded: None, aws, github, containers };
        w.until_within("wrangler did not start", Duration::from_secs(5), || w.log().contains("Ready on"));
        // ("Ready on" is wrangler's; the Worker's module may still be loading, and its first request on a busy machine
        // waited past a test's minute. A test gets it once it answers.)
        w.until_within("the Worker did not answer", Duration::from_secs(180), || answers(&w.url));
        *w.aws.plane_url.lock().unwrap() = w.url.clone();
        Some(w)
    }

    /// A control plane's script as it was uploaded (`Aws::scripts`), with these settings: its modules laid out as the
    /// upload names them, and the plain settings the upload gives it.
    pub fn start_uploaded((content_type, body): &(String, Vec<u8>), settings: &[(String, String)]) -> Option<Worker> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("superci-uploaded-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let (metadata, modules) = crate::uploads::modules(content_type, body);
        modules.iter().for_each(|m| std::fs::write(dir.join(&m.name), &m.bytes).unwrap());
        let vars: String = metadata["bindings"].as_array().into_iter().flatten().filter(|b| b["type"] == "plain_text").map(|b| format!("{} = {}\n", b["name"].as_str().unwrap(), b["text"])).collect();
        let started = Worker::start(&Setup { built: dir.join(&modules[0].name), bindings: crate::cloudflare::BINDINGS, vars: &vars }, settings);
        // (wrangler watches them: there until it ends.)
        started.map(|mut w| { w.uploaded = Some(dir); w })
    }

    /// What wrangler and the Worker said.
    pub fn log(&self) -> String { std::fs::read_to_string(self.dir.join("log")).unwrap_or_default() }

    pub fn get(&self, path: &str) -> (u16, String) { http(&self.url, "GET", path, &[], b"") }

    /// What is at an address, byte for byte.
    pub fn bytes(&self, path: &str) -> (u16, Vec<u8>) { http_bytes(&self.url, "GET", path, &[], b"") }

    /// A request with these headers.
    pub fn call(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> (u16, String) { http(&self.url, method, path, headers, body) }

    /// How Cloudflare's containers are from now on (see the shim's `mode`): `{}` as they should be.
    pub fn containers_are(&self, mode: Value) { assert_eq!(http(&self.url, "POST", "/__test/containers", &[], mode.to_string().as_bytes()).0, 200) }

    /// A runner asked directly, as the Worker asks it (`start`, `stop`): its answer.
    pub fn runner(&self, name: &str, what: &str, body: Value) -> (u16, String) { http(&self.url, "POST", &format!("/__test/runner?name={name}&what={what}"), &[], body.to_string().as_bytes()) }

    /// A Durable Object's alarm, run now: a runner's (its time bound), or the control plane's (its upkeep).
    pub fn alarm(&self, runner: Option<&str>) -> (u16, String) {
        match runner { Some(name) => self.get(&format!("/__test/runner-alarm?name={name}")), None => self.get("/__test/plane-alarm") }
    }

    /// Waits for `what` to hold, saying the Worker's log when it does not.
    pub fn until(&self, what: &str, f: impl Fn() -> bool) { self.until_within(what, Duration::from_secs(30), f) }

    fn until_within(&self, what: &str, time: Duration, f: impl Fn() -> bool) {
        assert!(crate::within(time, f), "{what}:\n{}", self.log());
    }
}

/// Whether a Worker answers `/__test/ready` (within ten seconds a try: a request it has not answered by then is asked
/// again, never waited on for a minute).
fn answers(url: &str) -> bool {
    let addr: std::net::SocketAddr = url.trim_start_matches("http://").parse().unwrap();
    TcpStream::connect_timeout(&addr, Duration::from_secs(5)).ok().map(|mut s| {
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = s.write_all(format!("GET /__test/ready HTTP/1.1\r\nhost: {addr}\r\nconnection: close\r\n\r\n").as_bytes());
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        out
    }).is_some_and(|out| out.starts_with(b"HTTP/1.1 200"))
}

/// A Worker's secrets, as `wrangler dev` reads them.
fn dev_vars(settings: &[(String, String)]) -> String {
    settings.iter().map(|(k, v)| { assert!(!v.contains('\'')); format!("{k}='{v}'\n") }).collect()
}

/// A refusal of a start or stop: its status, and these among its words.
fn refused((status, text): (u16, String), words: &[&str]) {
    assert_eq!(status, 502, "{text}");
    words.iter().for_each(|word| assert_eq!(text.contains(word).then_some(*word), Some(*word), "{text}"));
}

/// What a run broke that must hold whatever fails: the Worker panicking (wasm's `unreachable`), the runtime saying
/// what it did not catch.
fn broke(w: &Worker) -> Vec<String> {
    w.log().lines().filter(|l| l.contains("panicked at") || l.contains("RuntimeError") || l.contains("Uncaught")).map(str::to_string).collect()
}

/// A Worker's scenario run clean, then once for each call it made (to the stand-ins, and to its runners' containers),
/// that one failing (answered with its service's error, and dropped), a Worker of its own each time: held to what must
/// hold whatever fails (nothing panics; and the scenario's own checks: what it returns). The clean run alone unless
/// `SUPERCI_SWEEP_FAULTS=1`, and this run's slice of the faults (`SUPERCI_SWEEP_SLICE`), as every sweep.
pub fn sweep(name: &str, start: impl Fn() -> Option<Worker>, scenario: impl Fn(&Worker) -> Vec<String>) {
    sweep_as(name, (std::env::var("SUPERCI_SWEEP_FAULTS").ok().as_deref() == Some("1")).then(crate::sweep::slice), start, scenario)
}

/// (`slice`: this run's slice of its faults, when it makes them.)
fn sweep_as(name: &str, slice: Option<(usize, usize)>, start: impl Fn() -> Option<Worker>, scenario: impl Fn(&Worker) -> Vec<String>) {
    let run = |fault: Fault| -> Option<(Vec<String>, usize)> {
        let w = start()?;
        w.aws.faults.arm(fault);
        let mut problems = scenario(&w);
        problems.extend(broke(&w));
        Some((problems, w.aws.faults.calls().len()))
    };
    let Some((problems, calls)) = run(Fault::None) else { return };
    assert!(problems.is_empty(), "{name}, clean: {}", problems.join("\n  "));
    let Some((k0, n)) = slice else { return };
    let faults: Vec<Fault> = (1..=calls).flat_map(|k| [Fault::Call(k), Fault::Dropped(k)]).enumerate().filter(|(i, _)| i % n == k0 - 1).map(|(_, f)| f).collect();
    let broken: Vec<String> = faults.into_iter().map_while(|f| run(f).map(|(problems, _)| (f, problems))).filter(|(_, problems)| !problems.is_empty()).map(|(f, problems)| format!("{f}: {}", problems.join("\n    "))).collect();
    assert!(broken.is_empty(), "{name}: {} of the faults broke it:\n  {}", broken.len(), broken.join("\n  "));
}

/// `build/index.js` of a crate (`CARGO_MANIFEST_DIR`).
pub fn built(crate_dir: &str) -> PathBuf { Path::new(crate_dir).join("build/index.js") }

/// A runner's container, each way Cloudflare's may go (the same runner in the control plane's Worker and in the
/// launcher's), asked as its Worker asks it: nothing to run; started, sized, kept running, started again, ended by its
/// time bound and when stopped; GitLab's runner; a start Cloudflare refuses however it says so; kept running only on
/// the fourth try, or not at all; answered at once rather than as a promise; no runner image; no container at all;
/// the class kept from before 0.5.0.
pub fn each_way_a_container_goes(w: &Worker) {
    let job = |extra: Value| { let mut b = json!({ "jit": "eyJqaXQiOnRydWV9", "max_minutes": 30, "cpu": 2, "ram_gb": 8, "disk_gb": 20 }); for (k, v) in extra.as_object().unwrap() { b[k] = v.clone() } b };
    // Nothing to run: refused.
    assert_eq!(w.runner("r0", "start", json!({})).0, 400);
    // Started: sized, its full image and the reason it is to fail in its environment; kept running for its time (at
    // most Cloudflare's six hours); started again, the one there first ended.
    let (status, said) = w.runner("r1", "start", job(json!({ "image_url": "https://images.example.com/full/0123456789abcdef", "fail": "a GPU is not here", "max_minutes": 500 })));
    assert_eq!(status, 200, "{said}");
    let start = w.containers.ops("start").pop().unwrap();
    start["options"]["env"]["SUPERCI_IMAGE"].as_str().expect("its image");
    assert_eq!(start["options"]["env"]["SUPERCI_FAIL"], "a GPU is not here");
    assert_eq!(start["options"]["instance"]["memoryMib"], 8192);
    assert_eq!(w.containers.ops("keep").pop().unwrap()["ms"], 360 * 60_000);
    w.containers.answer("destroy", json!({ "throw": "already gone" }));
    assert_eq!(w.runner("r1", "start", job(json!({}))).0, 200);
    assert_eq!(w.containers.ops("destroy").pop().unwrap()["reason"], "starting again");
    // A queue's check (base64 of its hook): in its environment; one that is not base64 fails the job instead.
    assert_eq!(w.runner("r2", "start", job(json!({ "check": "IyEv+mlu/2Jhc2gK==" }))).0, 200);
    let env = w.containers.ops("start").pop().unwrap()["options"]["env"].clone();
    assert_eq!((env["SUPERCI_CHECK"].as_str(), env.get("SUPERCI_FAIL")), (Some("IyEv+mlu/2Jhc2gK=="), None), "{env}");
    assert_eq!(w.runner("r3", "start", job(json!({ "check": "not base64!" }))).0, 200);
    let env = w.containers.ops("start").pop().unwrap()["options"]["env"].clone();
    assert_eq!((env.get("SUPERCI_CHECK"), env["SUPERCI_FAIL"].as_str().map(str::is_empty)), (None, Some(false)), "{env}");
    // Its time bound: what runs ends; stopped: ended once, then nothing more to end.
    assert_eq!(w.alarm(Some("r1")).0, 200);
    assert_eq!(w.containers.ops("destroy").pop().unwrap()["reason"], "time bound");
    assert_eq!(w.alarm(Some("r1")).0, 200);
    assert_eq!(w.runner("r1", "start", job(json!({}))).0, 200);
    assert_eq!(w.runner("r1", "stop", json!({})).0, 200);
    let ends = w.containers.ops("destroy").len();
    assert_eq!(w.runner("r1", "stop", json!({})).0, 200);
    assert_eq!(w.containers.ops("destroy").len(), ends, "nothing more to end");
    // A GitLab job's runner: its own script and settings.
    assert_eq!(w.runner("r2", "start", json!({ "gitlab": { "url": "https://gitlab.com", "token": "glrt-0123" }, "max_minutes": 30 })).0, 200);
    let start = w.containers.ops("start").pop().unwrap();
    assert_eq!(start["options"]["env"]["GL_TOKEN"], "glrt-0123");
    start["options"]["env"]["GL_RUNNER_FLAGS"].as_str().expect("its flags");
    // A job with an image of its own: its order and its own start script, from the runner image or from a kept disk
    // (which says itself what it was made on).
    let own = |from: Option<&str>| json!({ "order": "{\"image\":\"api\"}", "start": "echo begin", "from": from, "image_url": "https://images.example.com/full/0123456789abcdef", "max_minutes": 30, "cpu": 2, "ram_gb": 8, "disk_gb": 20 });
    assert_eq!(w.runner("own", "start", own(None)).0, 200);
    let options = w.containers.ops("start").pop().unwrap()["options"].clone();
    assert_eq!((options["entrypoint"][2].as_str(), options["env"]["SUPERCI_ORDER"].as_str(), options["containerSnapshot"].is_null()), (Some("echo begin"), Some("{\"image\":\"api\"}"), true), "{options}");
    options["image"].as_str().expect("the image it is made from");
    ["SUPERCI_IMAGE", "SUPERCI_DOCKER"].iter().for_each(|k| { options["env"][*k].as_str().expect(k); });
    // Its disk kept, once however often asked, and said again; started again, it is another's; one Cloudflare does not
    // keep: said why, at once or later.
    let (status, kept) = w.runner("own", "snapshot", json!({}));
    let said: Value = serde_json::from_str(&kept).unwrap();
    let id = said["snapshot"].as_str().map(String::from);
    assert_eq!((status, id.as_deref().map(|i| &i[..8]), said["bytes"].as_u64()), (200, Some("disk-of-"), Some(4096)), "{kept}");
    assert_eq!((w.runner("own", "snapshot", json!({})).1, w.containers.ops("snapshot").len()), (kept, 1));
    assert_eq!(w.runner("own", "start", own(id.as_deref())).0, 200);
    let options = w.containers.ops("start").pop().unwrap()["options"].clone();
    assert_eq!((options["containerSnapshot"]["id"].as_str(), options["image"].is_null()), (id.as_deref(), true), "{options}");
    w.containers.answer("snapshot", json!({ "throw": "the disk is too large" }));
    refused(w.runner("own", "snapshot", json!({})), &["the disk was not kept: the disk is too large"]);
    assert_eq!(w.containers.ops("snapshot").len(), 2);
    assert_eq!(w.runner("own", "start", own(None)).0, 200);
    w.containers_are(json!({ "throwSnapshot": "not on this account" }));
    assert_eq!(w.runner("own", "snapshot", json!({})).0, 500);
    // One that takes longer than is waited for: said without one, to ask again, and found then, kept once.
    w.containers_are(json!({ "slowSnapshot": true }));
    assert_eq!(w.runner("own", "start", own(None)).0, 200);
    let asked = w.containers.ops("snapshot").len();
    assert_eq!(w.runner("own", "snapshot", json!({})), (200, "{}".to_string()));
    w.containers_are(json!({}));
    let (status, kept) = w.runner("own", "snapshot", json!({}));
    assert_eq!((status, kept.contains("\"snapshot\":\"disk-of-"), w.containers.ops("snapshot").len() - asked), (200, true, 1), "{kept}");
    // Its storage failing meanwhile: failed.
    w.containers_are(json!({ "slowSnapshot": true }));
    assert_eq!(w.runner("own", "start", own(None)).0, 200);
    let failed = std::thread::scope(|s| {
        let asked = s.spawn(|| w.runner("own", "snapshot", json!({})).0);
        std::thread::sleep(Duration::from_secs(1));
        w.containers_are(json!({ "slowSnapshot": true, "failStorage": ["get"] }));
        asked.join().unwrap()
    });
    assert_eq!(failed, 500);
    // (Nor is a disk taken for kept, or for one of this start, where that cannot be written down.)
    assert_eq!(w.runner("own", "snapshot", json!({})).0, 500);
    // Started again while its disk is still being kept: what that becomes, said after, is not this start's.
    w.containers_are(json!({ "slowSnapshot": true }));
    assert_eq!(w.runner("own", "start", json!({ "order": "{\"image\":\"api\"}", "start": "echo begin" })).0, 200);
    assert_eq!(w.containers.ops("start").pop().unwrap()["options"]["env"].get("SUPERCI_IMAGE"), None, "no image to read a piece at a time");
    w.containers_are(json!({}));
    std::thread::sleep(Duration::from_millis(500));
    w.containers_are(json!({ "failStorage": ["put"] }));
    assert_eq!(w.runner("own", "snapshot", json!({})).0, 500);
    w.containers_are(json!({ "failStorage": ["delete"] }));
    assert_eq!(w.runner("own", "start", own(None)).0, 500);
    w.containers_are(json!({}));
    // A start Cloudflare refuses, however it says so: said, with what it said.
    [(json!({ "throw": "image not found" }), "image not found"), (json!({ "throw": "quota", "as": "string" }), "quota"),
        (json!({ "throw": "x", "as": "object" }), "\"said\""), (json!({ "throw": "x", "as": "nothing" }), "an error without a message")].into_iter().for_each(|(answer, said)| {
        w.containers.answer("start", answer);
        refused(w.runner("r3", "start", job(json!({}))), &["the container did not start", said]);
    });
    // Kept running only on the fourth try (Cloudflare busy right after a start); not at all; refused at once.
    (0..3).for_each(|_| w.containers.answer("keep", json!({ "throw": "temporarily unavailable" })));
    assert_eq!(w.runner("r4", "start", job(json!({}))).0, 200);
    (0..4).for_each(|_| w.containers.answer("keep", json!({ "throw": "temporarily unavailable" })));
    refused(w.runner("r4", "start", job(json!({}))), &["cannot be kept running: temporarily unavailable"]);
    // Answered at once rather than as a promise; no runner image named; no container at all.
    w.containers_are(json!({ "syncStart": true, "syncKeep": true }));
    assert_eq!(w.runner("r5", "start", job(json!({}))).0, 200);
    w.containers_are(json!({ "noImage": true }));
    refused(w.runner("r5", "start", job(json!({}))), &["names no runner image"]);
    w.containers_are(json!({ "noContainer": true }));
    assert_ne!(w.runner("r6", "start", job(json!({}))).0, 200);
    assert_eq!(w.alarm(Some("r6")).0, 200);
    // Refused at once (thrown, not as a promise): said, with what Cloudflare said; kept running not at all.
    w.containers_are(json!({ "throwStart": "no such image" }));
    refused(w.runner("r7", "start", job(json!({}))), &["the container did not start: no such image"]);
    w.containers_are(json!({ "throwKeep": "temporarily unavailable" }));
    refused(w.runner("r7", "start", job(json!({}))), &["cannot be kept running: temporarily unavailable"]);
    w.containers_are(json!({}));
    // A stop Cloudflare fails: said, for the one who asked to try again; an end at its time bound that fails: failed.
    assert_eq!(w.runner("r8", "start", job(json!({}))).0, 200);
    w.containers.answer("destroy", json!({ "throw": "busy" }));
    refused(w.runner("r8", "stop", json!({})), &["the container did not stop", "busy"]);
    w.containers.answer("destroy", json!({ "throw": "busy" }));
    assert_eq!(w.alarm(Some("r8")).0, 500);
    // Its time bound not set, or not taken off: failed, not taken for done. Asked with what is not JSON: the same.
    w.containers_are(json!({ "failStorage": ["setAlarm"] }));
    assert_eq!(w.runner("r9", "start", job(json!({}))).0, 500);
    w.containers_are(json!({ "failStorage": ["deleteAlarm"] }));
    assert_eq!(w.runner("r9", "stop", json!({})).0, 500);
    w.containers_are(json!({}));
    assert_eq!(http(&w.url, "POST", "/__test/runner?name=r9&what=start", &[], b"not json").0, 500);
    // The class kept from before 0.5.0: gone, said.
    assert_eq!(w.get("/__test/legacy").0, 410);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::CommandExt;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("superci-kit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A Worker with `sh` running in place of wrangler, this in its log.
    fn standing(name: &str, sh: &str, log: &str) -> Worker {
        let dir = temp(name);
        std::fs::write(dir.join("log"), log).unwrap();
        let aws = Aws::serve();
        let containers = Containers::serve(aws.faults.clone());
        let child = Command::new("sh").args(["-c", sh]).process_group(0).spawn().unwrap();
        Worker { child, url: "http://127.0.0.1:1".into(), dir, uploaded: None, aws, github: GitHub::default(), containers }
    }

    #[test]
    fn an_answer_is_read_to_its_end_and_no_further() {
        let to = |got: &str| whole(got.as_bytes());
        for all in ["HTTP/1.1 200 OK\r\nContent-Length: 2\r\nx: 9\r\n\r\nok", "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n2\r\nok\r\n0\r\n\r\n", "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n0\r\n\r\n"] {
            assert!(to(all) && !to(&all[..all.len() - 1]) && !to(&all[..20]), "{all}");
        }
    }

    #[test]
    fn a_worker_is_built_here_only_where_measured_and_from_its_crate() {
        let ours = Path::new(env!("CARGO_MANIFEST_DIR")).join("build/index.js");
        assert_eq!([built_here(&ours, true), built_here(&ours, false), built_here(Path::new("/no/such/upload/index.js"), true)], [true, false, false]);
    }

    #[test]
    fn wrangler_is_the_one_on_path_only_where_measured_and_there() {
        let npx = vec!["npx".to_string(), "-y".to_string(), WRANGLER.to_string()];
        assert_eq!(wrangler("true", false), npx);
        assert_eq!(wrangler("no-such-wrangler", true), npx);
        assert_eq!(wrangler("false", true), npx);
        assert_eq!(wrangler("true", true), ["true"]);
    }

    #[test]
    fn a_measured_worker_is_built_once_and_a_build_that_fails_says_so() {
        let dir = temp("build");
        let built = dir.join("crate/build/index.js");
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        let run = format!("kit-{}", std::process::id());
        build_once(&built, None, "no-such-build");
        assert!(catch_unwind(|| build_once(&built, Some(format!("{run}-1").into()), "false")).is_err());
        build_once(&built, Some(format!("{run}-2").into()), "true");
        // (Built: not again.)
        build_once(&built, Some(format!("{run}-2").into()), "no-such-build");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn chunks_are_put_together_as_far_as_they_go() {
        assert_eq!(unchunk(b""), b"");
        assert_eq!(unchunk(b"no line end"), b"");
        assert_eq!(unchunk(b"5\r\nhello\r\n1\r\n!\r\n0\r\n\r\n"), b"hello!");
        assert_eq!(unchunk(b"5\r\nhe"), b"he");
    }

    #[test]
    fn the_containers_stand_in_leaves_what_is_no_request_alone_and_answers_as_it_is_told() {
        let faults = Faults::default();
        let c = Containers::serve(faults.clone());
        let raw = |bytes: &[u8]| { let mut s = TcpStream::connect(c.url.trim_start_matches("http://")).unwrap(); s.write_all(bytes).unwrap(); s.shutdown(std::net::Shutdown::Write).unwrap(); let mut out = vec![]; let _ = s.read_to_end(&mut out); String::from_utf8_lossy(&out).into_owned() };
        assert_eq!(raw(b"\xff\xfe\r\n\r\n"), "");
        assert!(raw(b"POST /start HTTP/1.1\r\nno colon\r\nother: header\r\n\xff\r\n\r\n").contains("{}"));
        c.answer("start", json!({ "throw": "queued" }));
        assert!(raw(b"POST /keep HTTP/1.1\r\n\r\n").contains("{}"));
        assert!(raw(b"POST /start HTTP/1.1\r\n\r\n").contains("queued"));
        faults.arm(Fault::Call(1));
        assert!(raw(b"POST /start HTTP/1.1\r\n\r\n").contains("container service failed"));
        faults.arm(Fault::Dropped(1));
        assert_eq!(raw(b"POST /start HTTP/1.1\r\n\r\n"), "");
        assert_eq!(c.ops("keep").len(), 1);
    }

    /// Whether the child of the one started on `port` has ended, looked at once.
    fn gone_now(dir: &std::path::Path, port: u16) -> bool { let pid: i32 = std::fs::read_to_string(dir.join(format!("child-{port}"))).unwrap().trim().parse().unwrap(); (unsafe { libc::kill(pid, 0) }) != 0 }

    /// wrangler whose port was taken meanwhile is started again on another, until it is ready, or four more times.
    #[test]
    fn a_wrangler_whose_port_was_taken_is_started_again_on_another() {
        let dir = temp("ports");
        let log = dir.join("log");
        let (mut ports, mut spawned) = (20_000..30_000u16, vec![]);
        // (Each with a child of its own, as wrangler has workerd: its pid kept, to see it end with the one started.)
        let spawn = |says: &'static [&'static str]| { let (n, dir) = (std::cell::Cell::new(0), dir.clone()); move |port: u16, file: std::fs::File| {
            let said = says[n.get().min(says.len() - 1)];
            n.set(n.get() + 1);
            Command::new("sh").args(["-c", &format!("sleep 30 & echo $! > {}/child-{port}; echo '{said} {port}'; wait", dir.display())]).stdout(file).process_group(0).spawn().unwrap()
        } };
        let (mut child, port) = started(&log, || { let p = ports.next().unwrap(); spawned.push(p); p }, spawn(&["bind(): Address already in use", "bind(): Address already in use", "Ready on"]), Duration::from_secs(5));
        assert_eq!((port, std::fs::read_to_string(&log).unwrap().trim()), (20_002, "Ready on 20002"));
        // (Those started on a port taken ended with their children: workerd is wrangler's.)
        let gone = |port: u16| { let pid: i32 = std::fs::read_to_string(dir.join(format!("child-{port}"))).unwrap().trim().parse().unwrap(); crate::within(Duration::from_secs(5), || (unsafe { libc::kill(pid, 0) }) != 0) };
        assert!(gone(20_000) && gone(20_001) && !gone_now(&dir, 20_002), "the children of those started again are gone, the one kept runs");
        unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL); }
        let _ = child.wait();
        // (Taken every time: the fifth is handed back as it is, for its log to say why.)
        let (mut child, port) = started(&log, || 31_000, spawn(&["bind(): Address already in use"]), Duration::from_secs(5));
        assert_eq!((port, std::fs::read_to_string(&log).unwrap().contains("Address already in use")), (31_000, true));
        unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL); }
        let _ = child.wait();
        assert_eq!(spawned, [20_000, 20_001, 20_002]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_worker_is_not_started_where_it_is_not_built_or_there_is_no_node() {
        let dir = temp("start");
        let setup = Setup { built: dir.join("index.js"), bindings: "", vars: "" };
        assert!(Worker::start_with(&setup, &[], "true").is_none());
        std::fs::write(&setup.built, "").unwrap();
        assert!(Worker::start_with(&setup, &[], "no-such-npx").is_none());
        assert!(Worker::start_with(&setup, &[], "false").is_none());
        assert_eq!(dev_vars(&[("A".into(), "b".into())]), "A='b'\n");
        assert!(catch_unwind(|| dev_vars(&[("A".into(), "it's".into())])).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn waiting_says_the_log_and_ending_goes_on_to_what_ignores_being_asked() {
        // (It ignores SIGTERM: killed after five seconds.)
        let w = standing("wait", "trap '' TERM; sleep 60", "what it said");
        w.until("it holds", || true);
        let e = catch_unwind(AssertUnwindSafe(|| w.until_within("it does not", Duration::ZERO, || false))).unwrap_err();
        assert!(e.downcast_ref::<String>().unwrap().contains("it does not:\nwhat it said"));
        std::thread::sleep(Duration::from_millis(200));
        drop(w);
    }

    #[test]
    fn what_a_worker_said_of_its_failures_is_found() {
        let w = standing("broke", "exit 0", "fine\nthread panicked at x\nRuntimeError: y\nUncaught z\nfine\n");
        assert_eq!(broke(&w), ["thread panicked at x", "RuntimeError: y", "Uncaught z"]);
    }

    #[test]
    fn a_workers_sweep_runs_each_fault_and_says_what_broke() {
        const ALL: Option<(usize, usize)> = Some((1, 1));
        let n = std::sync::atomic::AtomicUsize::new(0);
        let start = || Some(standing(&format!("sweep-{}", n.fetch_add(1, std::sync::atomic::Ordering::SeqCst)), "exit 0", ""));
        let one_call = |w: &Worker| { w.aws.faults.call("a call".into()); vec![] };
        // No Worker here: nothing done.
        sweep_as("none", ALL, || None, one_call);
        sweep("clean", start, |_| vec![]);
        sweep_as("not faulted", None, start, one_call);
        sweep_as("no call", ALL, start, |_| vec![]);
        sweep_as("each", ALL, start, one_call);
        // None by the second start: no more.
        let first = std::sync::atomic::AtomicBool::new(true);
        sweep_as("gone", ALL, || first.swap(false, std::sync::atomic::Ordering::SeqCst).then(|| standing("sweep-gone", "exit 0", "")), one_call);
        let said = |p: Box<dyn std::any::Any + Send>| p.downcast_ref::<String>().cloned().unwrap_or_default();
        let e = catch_unwind(AssertUnwindSafe(|| sweep_as("clean breaks", ALL, start, |_| vec!["it broke".to_string()]))).unwrap_err();
        assert!(said(e).contains("clean breaks, clean: it broke"));
        let e = catch_unwind(AssertUnwindSafe(|| sweep_as("a fault breaks", ALL, start, |w| { w.aws.faults.call("a call".into()); if w.aws.faults.fired().is_empty() { vec![] } else { vec!["it broke".to_string()] } }))).unwrap_err();
        assert!(said(e).contains("a fault breaks: 2 of the faults broke it"));
    }
}
