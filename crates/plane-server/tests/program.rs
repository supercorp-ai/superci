//! The program as whoever runs a server runs it: started in an empty folder, its first computer let in by the code it
//! prints, sent its jobs by GitHub, and kept through crashes, updates, a change of address and a lost key. The test plays
//! GitHub, a provider, the computer and the terminal.
#![cfg(unix)]
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use superci_testkit::{github::GitHub, sandboxes, serve, Served};

const AT: &str = "https://ci.acme.dev";
/// A computer's key, as a dashboard makes one.
const KEY: &str = "a-computers-own-key-of-forty-characters!";

fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64 }
fn comes_to(mut holds: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(30);
    loop { if holds() { return true } if Instant::now() > until { return false } std::thread::sleep(Duration::from_millis(40)) }
}

/// A server's folder, and the outside (GitHub, the providers).
struct Place { served: Served, dir: PathBuf }
impl Place {
    fn new() -> Place { let dir = std::env::temp_dir().join(format!("superci-program-{}", superci_core::crypto::random_id(12))); std::fs::create_dir_all(&dir).unwrap(); Place { served: serve(|_| {}), dir } }
    fn command(&self, at: &str, said: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_superci-control-plane"));
        c.args(said).env("SUPERCI_ADDRESS", at).env("SUPERCI_DATA", &self.dir).env("SUPERCI_LISTEN", "127.0.0.1:0").env("SUPERCI_STAND_IN", &self.served.aws.url).env_remove("SUPERCI_ADMIN_KEY_FILE").env_remove("SUPERCI_ENCRYPTION_KEY_FILE");
        c
    }
    /// A command beside the server: whether it did what it was told, and what it said.
    fn says(&self, said: &[&str]) -> (bool, String) { let o = self.command(AT, said).output().unwrap(); (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) }
    fn runs(&self) -> Plane { self.runs_at(AT) }
    fn runs_at(&self, at: &str) -> Plane { Plane::of(self.command(at, &[])) }
    fn db(&self) -> PathBuf { self.dir.join("plane.db") }
    fn sql(&self, does: &str) { let c = rusqlite::Connection::open(self.db()).unwrap(); c.busy_timeout(Duration::from_secs(10)).unwrap(); c.execute_batch(does).unwrap() }
}
impl Drop for Place { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); } }

/// The program while it runs, and what it said so far.
struct Plane { child: Child, port: u16, heard: Arc<Mutex<Vec<String>>> }
impl Drop for Plane { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }

struct Answered { status: u16, headers: BTreeMap<String, String>, body: String }
impl Answered { fn json(&self) -> Value { serde_json::from_str(&self.body).unwrap_or_default() } }

fn asks(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Answered {
    let none = Answered { status: 0, headers: BTreeMap::new(), body: String::new() };
    let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) else { return none };
    s.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
    let more: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    let _ = s.write_all(format!("{method} {path} HTTP/1.1\r\nhost: ci.acme.dev\r\ncontent-length: {}\r\n{more}\r\n", body.len()).as_bytes()).and_then(|()| s.write_all(body));
    let mut got = vec![];
    let _ = s.read_to_end(&mut got);
    let Some(head) = got.windows(4).position(|w| w == b"\r\n\r\n") else { return none };
    let said = String::from_utf8_lossy(&got[..head]).to_string();
    Answered { status: said.get(9..12).and_then(|n| n.parse().ok()).unwrap_or(0), headers: said.lines().skip(1).filter_map(|l| l.split_once(": ")).map(|(k, v)| (k.to_lowercase(), v.to_string())).collect(), body: String::from_utf8_lossy(&got[head + 4..]).to_string() }
}

impl Plane {
    fn of(mut c: Command) -> Plane {
        let mut child = c.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let heard: Arc<Mutex<Vec<String>>> = Arc::default();
        let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
        for its in [Box::new(out) as Box<dyn Read + Send>, Box::new(err)] { let heard = heard.clone(); std::thread::spawn(move || BufReader::new(its).lines().map_while(Result::ok).for_each(|l| heard.lock().unwrap().push(l))); }
        let mut p = Plane { child, port: 0, heard };
        assert!(comes_to(|| { let at = p.heard().iter().find_map(|l| l.split_once("it listens at 127.0.0.1:")?.1.split_once(')')?.0.parse().ok()); p.port = at.unwrap_or(0); at.is_some() }), "{:?}", p.heard());
        p
    }
    fn heard(&self) -> Vec<String> { self.heard.lock().unwrap().clone() }
    fn said(&self, what: &str) -> bool { comes_to(|| self.heard().iter().any(|l| l.contains(what))) }
    fn code(&self) -> String { assert!(self.said("--code="), "{:?}", self.heard()); self.heard().iter().find_map(|l| Some(l.split_once("--code=")?.1.trim().to_string())).unwrap() }
    fn get(&self, path: &str) -> Answered { asks(self.port, "GET", path, &[], b"") }
    fn id(&self) -> String { let r = self.get("/health"); r.json()["plane"].as_str().unwrap_or_else(|| panic!("{} {}: {:?}", r.status, r.body, self.heard())).to_string() }
    /// Asked by the computer that is let in.
    fn keyed(&self, method: &str, path: &str, body: Value) -> Answered { asks(self.port, method, path, &[("authorization", &format!("Bearer {KEY}"))], body.to_string().as_bytes()) }
    fn joins(&self, code: &str) -> Answered { asks(self.port, "POST", "/join/code", &[], json!({ "code": code, "name": format!("DEVICE_KEY_{}_ABC", now() / 1000 + 86_400), "key": KEY }).to_string().as_bytes()) }
    /// GitHub and a provider connected, as a dashboard does it.
    fn connected(self) -> Plane {
        assert_eq!(self.joins(&self.code()).status, 200);
        let r = self.keyed("POST", "/config", json!({ "GITHUB_APP": GitHub::app().to_string(), "SANDBOX_KEY_DAYTONA": sandboxes::KEY }));
        assert_eq!(r.status, 200, "{}", r.body);
        self
    }
    fn sent(&self, (body, signature): (Vec<u8>, String)) -> u16 { asks(self.port, "POST", "/webhook", &[("x-github-event", "workflow_job"), ("x-hub-signature-256", &signature), ("x-forwarded-for", "192.0.2.7")], &body).status }
    /// Asked to stop once or more: how it ended, and after how long.
    fn stops(&mut self, times: usize) -> (Option<i32>, Duration) {
        let began = Instant::now();
        // SAFETY: a signal to the program this test started.
        for i in 0..times { if i > 0 { std::thread::sleep(Duration::from_millis(300)) } unsafe { libc::kill(self.child.id() as libc::pid_t, libc::SIGTERM); } }
        (self.child.wait().unwrap().code(), began.elapsed())
    }
}

fn copies(p: &Place) -> Vec<String> { let mut all: Vec<String> = std::fs::read_dir(p.dir.join("copies")).into_iter().flatten().flatten().map(|f| f.file_name().into_string().unwrap()).collect(); all.sort(); all }
fn mode(of: &Path) -> u32 { std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(of).unwrap().permissions()) & 0o777 }

/// From an empty folder to a job that ran, and on through a crash in the middle of it.
#[test]
fn a_ci_lives_on_a_server_of_its_own() {
    let p = Place::new();
    let plane = p.runs();
    let (id, code) = (plane.id(), plane.code());
    assert!(plane.said("Keep it somewhere safe too") && plane.get("/ready").status == 200);
    // Nobody is in before the code is used, and nobody else by it after.
    assert_eq!((plane.keyed("GET", "/config", json!({})).status, plane.joins("another").status), (401, 404));
    let plane = plane.connected();
    assert_eq!(asks(plane.port, "POST", "/join/code", &[], json!({ "code": code, "name": format!("DEVICE_KEY_{}_XYZ", now() / 1000 + 86_400), "key": "b".repeat(40) }).to_string().as_bytes()).status, 404);
    // What was put is named, and given back to nobody.
    let names = plane.keyed("GET", "/config", json!({}));
    assert!(names.body.contains("SANDBOX_KEY_DAYTONA") && !names.body.contains(sandboxes::KEY), "{}", names.body);

    // A job: a machine is started for it at the provider, in answer to GitHub's word.
    let boxes = || p.served.github.sandboxes.machines("daytona");
    let (job, queued) = p.served.github.queue("build", "superci/provider=daytona", now());
    assert_eq!(plane.sent((queued.0.clone(), format!("sha256={}", "0".repeat(64)))), 401);
    assert!(boxes().is_empty());
    assert_eq!(plane.sent(queued.clone()), 202, "{:?}", plane.heard());
    assert!(comes_to(|| boxes().len() == 1), "{:?}", plane.heard());
    // (Ended before the machine's id is kept, it is deleted by the sweep, every ten minutes: not waited for here.)
    let kept = || rusqlite::Connection::open(p.db()).and_then(|c| c.query_row("SELECT count(*) FROM records WHERE key = ?1 AND value LIKE '%\"machine_id\":\"%'", [format!("job:{job}")], |r| r.get::<_, i64>(0)));
    assert!(comes_to(|| kept() == Ok(1)), "{:?}", plane.heard());

    // It ends without a word, and is started again: nothing was lost, nothing is done twice, and no other code is given.
    let first = plane.heard();
    drop(plane);
    let plane = p.runs();
    assert_eq!((plane.id(), plane.sent(queued)), (id, 202));
    let runner = p.served.github.runner_names().pop().unwrap();
    assert_eq!(plane.sent(p.served.github.start_on(job, &runner)), 202);
    assert_eq!(plane.sent(p.served.github.finish(job, "success", "hello", now())), 202);
    assert!(comes_to(|| boxes().is_empty()), "its machine is still there: {:?}", plane.heard());
    assert_eq!(p.served.github.runner_names().len(), 1);
    assert!(comes_to(|| plane.keyed("GET", "/status", json!({})).body.contains("Build and Test")));
    assert!(!plane.heard().iter().any(|l| l.contains("--code=")), "{:?}", plane.heard());

    // Nothing that opens something is in what it said, or in its files as it is; those are their owner's alone.
    let all: Vec<u8> = std::fs::read_dir(&p.dir).unwrap().flatten().chain(std::fs::read_dir(p.dir.join("copies")).unwrap().flatten()).filter(|f| f.path().is_file()).flat_map(|f| std::fs::read(f.path()).unwrap()).collect();
    for hidden in [sandboxes::KEY, KEY, "PRIVATE KEY"] { assert!(!all.windows(hidden.len()).any(|w| w == hidden.as_bytes()) && !first.iter().chain(&plane.heard()).any(|l| l.contains(hidden)), "{hidden}") }
    assert!(copies(&p).len() == 1);
    for file in [p.db(), p.dir.join("key"), p.dir.join("copies").join(&copies(&p)[0])] { assert_eq!(mode(&file), 0o600, "{}", file.display()) }
}

/// What it cannot start with is said, and nothing of it is touched.
#[test]
fn it_does_not_start_with_what_it_cannot_read() {
    let p = Place::new();
    let mut plane = p.runs();
    // (A key in a file of whoever runs it, in place of a code.)
    let id = plane.id();
    assert_eq!(plane.stops(1).0, Some(0));
    let was = std::fs::read(p.db()).unwrap();
    // (From a newer SuperCI: what is at byte 60 is the layout's number.)
    let mut newer = was.clone();
    newer[60..64].copy_from_slice(&99u32.to_be_bytes());
    let mut damaged = was.clone();
    damaged[4096..].fill(7);
    for (bytes, why) in [(newer, "is from a newer SuperCI than this one"), (damaged, "Put a copy in its place: superci-control-plane restore COPY"), (b"not a database, and longer than its first hundred bytes would be, so that it is read as one: no".to_vec(), "plane.db is damaged: ")] {
        std::fs::write(p.db(), &bytes).unwrap();
        let (did, said) = p.says(&[]);
        assert!(!did && said.contains(why) && std::fs::read(p.db()).unwrap() == bytes, "{why}: {said}");
    }
    std::fs::write(p.db(), &was).unwrap();
    // Without its key, or with another.
    let key = std::fs::read(p.dir.join("key")).unwrap();
    std::fs::write(p.dir.join("key"), "o".repeat(40)).unwrap();
    assert!(p.says(&[]).1.contains("the key is not the one"));
    std::fs::write(p.dir.join("key"), key).unwrap();
    let file = p.dir.join("admin");
    std::fs::write(&file, KEY).unwrap();
    let mut c = p.command(AT, &[]);
    c.env("SUPERCI_ADMIN_KEY_FILE", &file);
    let plane = Plane::of(c);
    assert_eq!((plane.id(), plane.keyed("GET", "/config", json!({})).status), (id, 200));
    assert!(!plane.heard().iter().any(|l| l.contains("--code=")));
}

/// Another version in its place copies what was kept first; and a copy is put back with the server stopped.
#[test]
fn another_version_and_a_copy_put_back() {
    let p = Place::new();
    let mut plane = p.runs().connected();
    let id = plane.id();
    assert!(comes_to(|| copies(&p).len() == 1));
    let to = p.dir.join("mine.db").display().to_string();
    // (Beside the one that runs.)
    assert!(p.says(&["copy", &to]).0 && p.says(&["restore", &to]).1.contains("already. Stop that one first"));
    plane.keyed("POST", "/config", json!({ "NAME": "AcmeCI" }));
    assert_eq!(plane.stops(1).0, Some(0));
    p.sql("UPDATE about SET value = '0.0.1' WHERE name = 'version';");
    let mut plane = p.runs();
    assert!(plane.said(&format!("The control plane was 0.0.1 and is {} now.", env!("CARGO_PKG_VERSION"))), "{:?}", plane.heard());
    assert_eq!(plane.id(), id);
    assert!(copies(&p).iter().any(|n| n.starts_with("before-")) && plane.keyed("GET", "/config", json!({})).body.contains("NAME"));
    assert_eq!(plane.stops(1).0, Some(0));
    let (did, said) = p.says(&["restore", &to]);
    assert!(did && said.contains("before-the-restore.db"), "{said}");
    let mut plane = p.runs();
    let names = plane.keyed("GET", "/config", json!({})).body;
    assert!(plane.id() == id && names.contains("GITHUB_APP") && !names.contains("NAME\""), "{names}");
    assert_eq!(plane.stops(1).0, Some(0));
    // Its key lost: what it sealed goes, and a new code lets its owner in again.
    std::fs::remove_file(p.dir.join("key")).unwrap();
    assert!(p.says(&[]).1.contains("new-key goes on without") && p.says(&["new-key"]).0);
    let plane = p.runs();
    assert_eq!((plane.id(), plane.joins(&plane.code()).status), (id, 200));
    assert!(!plane.keyed("GET", "/config", json!({})).body.contains("GITHUB_APP"));
}

/// Started at another address: GitHub is told, until it has been, and everything goes on.
#[test]
fn at_another_address_github_is_told() {
    let p = Place::new();
    let mut plane = p.runs().connected();
    let id = plane.id();
    assert_eq!(plane.stops(1).0, Some(0));
    p.served.github.fail("PATCH", "/app/hook/config", 500, "An error");
    let mut plane = p.runs_at("https://hooks.acme.dev/");
    assert!(plane.said("GitHub or GitLab could not be told yet"), "{:?}", plane.heard());
    p.served.github.fail_none();
    assert_eq!(plane.stops(1).0, Some(0));
    let plane = p.runs_at("https://hooks.acme.dev");
    assert!(plane.said("The control plane was at https://ci.acme.dev and is at https://hooks.acme.dev now"), "{:?}", plane.heard());
    assert_eq!(plane.id(), id);
    assert!(plane.get("/.well-known/openid-configuration").body.contains(r#""issuer":"https://hooks.acme.dev""#));
}

/// Leaving takes a token made on the server itself: no key of the CI's does, not even to put one.
#[test]
fn only_the_server_lets_its_ci_leave() {
    let p = Place::new();
    let plane = p.runs().connected();
    let export = |token: &str| asks(plane.port, "POST", "/move/export", &[("authorization", &format!("Bearer {KEY}")), ("x-move-token", token)], b"{}");
    assert_eq!(plane.keyed("POST", "/config", json!({ "MOVE_TOKEN": "m".repeat(40) })).status, 403);
    assert!(!export(&"m".repeat(40)).body.contains("PRIVATE KEY"));
    let (did, said) = p.says(&["leave"]);
    let token = said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap().to_string();
    assert!(did && export(&token).body.contains("PRIVATE KEY"), "{did}");
    // (Once.)
    assert!(!export(&token).body.contains("PRIVATE KEY"));
}

/// What comes from the internet is held within bounds: nothing of it is a page, and nobody takes all of it.
#[test]
fn what_is_sent_to_it_is_held_within_bounds() {
    let p = Place::new();
    let plane = p.runs();
    let r = plane.get("/health");
    assert!(r.headers["content-security-policy"].contains("sandbox") && r.headers["x-content-type-options"] == "nosniff" && !r.headers.contains_key("set-cookie"), "{:?}", r.headers);
    let head = asks(plane.port, "HEAD", "/health", &[], b"");
    assert_eq!((head.status, head.body.as_str()), (200, ""));
    for path in ["/status", "/people", "/settings", "/config", "/status?x=/health", "//status", "/../status", "/nothing"] { let r = plane.get(path); assert!([401, 403, 404].contains(&r.status), "{path}: {} {}", r.status, r.body) }
    assert_eq!(plane.get("http://elsewhere.dev/health").status, 400);
    // A long body is taken, one longer than any event of GitHub's is not, and one in parts is put together.
    let send = |length: usize| asks(plane.port, "POST", "/webhook", &[], &vec![b'a'; length]).status;
    assert_eq!((send(2 << 20), send((25 << 20) + 1)), (401, 413));
    let opens = |bytes: &str| { let mut s = TcpStream::connect(("127.0.0.1", plane.port)).unwrap(); s.write_all(bytes.as_bytes()).unwrap(); s };
    let mut out = String::new();
    let _ = opens("POST /webhook HTTP/1.1\r\nhost: ci.acme.dev\r\ntransfer-encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n").read_to_string(&mut out);
    assert_eq!(out.get(9..12), Some("401"));

    // Of the long ones only so many are taken in at once: another waits a little, and is told to come again.
    let long: Vec<_> = (0..4).map(|_| opens(&format!("POST /webhook HTTP/1.1\r\nhost: ci.acme.dev\r\ncontent-length: {}\r\n\r\n{{", 2 << 20))).collect();
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    assert_eq!((send(2 << 20), send(9)), (429, 401));
    assert!(began.elapsed() >= Duration::from_secs(4), "{:?}", began.elapsed());
    drop(long);
    assert!(comes_to(|| send(2 << 20) == 401), "{:?}", plane.heard());

    // One network has as many connections as that, and no more; the others are answered meanwhile.
    let begins = || opens("POST /webhook HTTP/1.1\r\nhost: ci.acme.dev\r\nx-forwarded-for: 203.0.113.9\r\ncontent-length: 9\r\n\r\n{");
    let mut open: Vec<_> = (0..256).map(|_| begins()).collect();
    let from = |network: &str| asks(plane.port, "GET", "/health", &[("x-forwarded-for", network)], b"").status;
    assert!(comes_to(|| { let s = from("203.0.113.9"); if s != 429 { open.push(begins()) } s == 429 }), "{:?}", plane.heard());
    assert_eq!(from("198.51.100.7"), 200);
    drop(open);
    assert!(comes_to(|| from("203.0.113.9") == 200), "{:?}", plane.heard());
}

/// What keeps it from its work is said to whatever watches over it, until it is right again.
#[test]
fn a_disk_that_takes_no_more_is_said_until_it_does() {
    let p = Place::new();
    let mut plane = p.runs();
    assert_eq!((plane.get("/ready").status, plane.stops(1).0), (200, Some(0)));
    p.sql("CREATE TRIGGER full BEFORE INSERT ON about WHEN NEW.name = 'swept_ms' BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;");
    let plane = p.runs();
    assert!(comes_to(|| plane.get("/ready").status == 503) && plane.said("database or disk is full"), "{:?}", plane.heard());
    assert!(!plane.get("/ready").body.contains("disk"), "why is for its log alone");
    p.sql("DROP TRIGGER full;");
    assert!(comes_to(|| plane.get("/ready").status == 200), "{:?}", plane.heard());
}

/// Asked to stop, it ends what it is at; what takes longer is left for its next start; and asked twice, it ends at once.
#[test]
fn it_stops_when_it_is_asked_to() {
    let p = Place::new();
    let mut plane = p.runs().connected();
    let asked = Arc::new(AtomicUsize::new(0));
    let slow = Arc::new(AtomicUsize::new(2));
    let (counts, takes) = (asked.clone(), slow.clone());
    p.served.github.during("POST", "/actions/runners", move || { counts.fetch_add(1, SeqCst); std::thread::sleep(Duration::from_secs(takes.load(SeqCst) as u64)) });
    for (takes, times, least, most) in [(2, 1, 0, 7), (20, 1, 7, 13), (20, 2, 0, 6)] {
        slow.store(takes, SeqCst);
        let before = asked.load(SeqCst);
        let (body, signature) = p.served.github.queue("build", "superci/provider=daytona", now()).1;
        let port = plane.port;
        std::thread::spawn(move || asks(port, "POST", "/webhook", &[("x-github-event", "workflow_job"), ("x-hub-signature-256", &signature)], &body));
        assert!(comes_to(|| asked.load(SeqCst) > before), "{:?}", plane.heard());
        let (ended, took) = plane.stops(times);
        assert!(ended == Some(0) && (least..most).contains(&took.as_secs()), "{takes} s, asked {times} times: {took:?} {ended:?}");
        if (takes, times) == (20, 1) { assert!(plane.said("Stopped while it was still at something"), "{:?}", plane.heard()) }
        plane = p.runs();
    }
}
