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
use superci_testkit::{github::GitHub, sandboxes, serve, Releases, Served};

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
    // (What needs none of it is done all the same.)
    let o = p.command(AT, &["version"]).env_remove("SUPERCI_ADDRESS").output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains(env!("CARGO_PKG_VERSION")), "{o:?}");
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
    assert!(plane.said("a code host could not be told yet"), "{:?}", plane.heard());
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

// ---- Newer versions, taken by the program itself (a release has one for Linux alone)

/// A server whose program is of an early version, and a release's page.
struct Early { p: Place, out: Releases, program: PathBuf, port: u16 }
impl Early {
    fn new() -> Early {
        let p = Place::new();
        let program = std::env::temp_dir().join(format!("superci-early-{}", superci_core::crypto::random_id(12)));
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let e = Early { p, out: Releases::new(), program, port };
        e.image("0.0.1");
        e
    }
    fn a(version: &str) -> Vec<u8> { Releases::of_version(Path::new(env!("CARGO_BIN_EXE_superci-control-plane")), version) }
    /// Its image is pulled: the program it starts with is of that version.
    fn image(&self, version: &str) {
        let _ = std::fs::remove_file(&self.program);
        std::fs::write(&self.program, Early::a(version)).unwrap();
        std::fs::set_permissions(&self.program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    fn command(&self, said: &[&str], envs: &[(&str, &str)]) -> Command {
        let like = self.p.command(AT, said);
        let mut c = Command::new(&self.program);
        c.args(said).env_remove("SUPERCI_ADMIN_KEY_FILE").env_remove("SUPERCI_ENCRYPTION_KEY_FILE").env_remove("SUPERCI_UPDATES");
        like.get_envs().filter_map(|(k, v)| Some((k, v?))).for_each(|(k, v)| { c.env(k, v); });
        c.env("SUPERCI_LISTEN", format!("127.0.0.1:{}", self.port)).envs(self.out.envs()).env("SUPERCI_TRIAL_S", "40").envs(envs.iter().copied());
        c
    }
    fn runs(&self) -> Plane { Plane::of(self.command(&[], &[])) }
    /// Where its folder keeps the program of a version, and one put there by hand (`starts`: whether it may be started).
    fn kept(&self, version: &str) -> PathBuf { self.p.dir.join(format!("program/superci-control-plane-{version}")) }
    fn keeps(&self, version: &str, starts: bool) {
        let (at, program) = (self.kept(version), Early::a(version));
        std::fs::write(at.with_file_name(format!("superci-control-plane-{version}.sig")), self.out.signature(&program)).unwrap();
        std::fs::write(&at, program).unwrap();
        std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(if starts { 0o700 } else { 0o600 })).unwrap();
    }
    /// What its folder says of versions.
    fn notes(&self, say: Value) { std::fs::write(self.p.dir.join("program/notes.json"), say.to_string()).unwrap() }
    /// One that does not come to run: what it said as it ended.
    fn ends(&self) -> String { let o = self.command(&[], &[]).output().unwrap(); let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)); assert!(!o.status.success(), "{said}"); said }
    fn folder(&self) -> Vec<String> { let mut all: Vec<String> = std::fs::read_dir(self.p.dir.join("program")).into_iter().flatten().flatten().map(|f| f.file_name().into_string().unwrap()).collect(); all.sort(); all }
}
impl Drop for Early { fn drop(&mut self) { let _ = std::fs::remove_file(&self.program); } }
impl Plane {
    fn is(&self, version: &str) -> bool { comes_to(|| self.get("/health").json()["version"] == version) }
    fn told(&self, version: &str) -> Answered { self.keyed("POST", "/update", json!({ "version": version })) }
    fn stands(&self) -> Value { self.keyed("GET", "/update", json!({})).json() }
    fn has_github(&self) -> bool { self.keyed("GET", "/config", json!({})).body.contains("GITHUB_APP") }
}

/// Told to from a dashboard, it takes a newer version, tries it, and is it from then on: started again, updated again, and
/// until its image has come as far.
#[test]
fn it_brings_itself_to_a_newer_version() {
    if cfg!(not(target_os = "linux")) { return }
    let e = Early::new();
    let mut plane = e.runs().connected();
    let id = plane.id();
    for v in ["0.0.2", "0.0.3"] { e.out.has(v, &Early::a(v)) }
    assert!(plane.is("0.0.1") && plane.stands() == json!({ "can": true, "why": null, "to": null, "step": null, "failed": null }), "{}", plane.stands());
    // (Nobody without a key is told that there is such a thing.)
    assert_eq!((plane.get("/update").status, asks(plane.port, "POST", "/update", &[], b"{}").status), (404, 404));
    assert_eq!(["latest", "", "0.0.1", "0.0.0"].map(|v| plane.told(v).status), [400, 400, 409, 409]);
    {
        let _held = e.out.held();
        assert_eq!(plane.told("0.0.2").status, 200);
        let now = plane.stands();
        assert_eq!((&now["to"], &now["step"]), (&json!("0.0.2"), &json!("taking")));
        let twice = plane.told("0.0.3");
        assert!(twice.status == 409 && twice.body.contains("going to 0.0.2 already"), "{}", twice.body);
    }
    assert!(plane.is("0.0.2"), "{:?}", plane.heard());
    assert!(plane.id() == id && plane.has_github() && plane.stands()["failed"].is_null() && plane.child.try_wait().unwrap().is_none());
    assert!(comes_to(|| e.folder() == ["notes.json", "superci-control-plane-0.0.2", "superci-control-plane-0.0.2.sig"]), "{:?}", e.folder());
    // (A command beside it is that version's too.)
    let o = e.command(&["code"], &[]).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("--code="), "{o:?}");
    // And from that one to the next.
    assert_eq!(plane.told("0.0.3").status, 200);
    assert!(plane.is("0.0.3") && plane.has_github(), "{:?}", plane.heard());
    assert!(comes_to(|| e.folder() == ["notes.json", "superci-control-plane-0.0.3", "superci-control-plane-0.0.3.sig"]), "{:?}", e.folder());
    // Asked to stop, it stops as it did; whoever looks after it gone, it goes too; started again, it is that version.
    assert_eq!(plane.stops(1).0, Some(0));
    let mut plane = e.runs();
    assert!(plane.is("0.0.3"));
    plane.child.kill().unwrap();
    plane.child.wait().unwrap();
    assert!(comes_to(|| TcpStream::connect(("127.0.0.1", e.port)).is_err()));
    // One in its folder that is no longer as it was signed is not started.
    let kept = e.p.dir.join("program/superci-control-plane-0.0.3");
    let whole = std::fs::read(&kept).unwrap();
    std::fs::write(&kept, [&whole[..], b"!"].concat()).unwrap();
    let mut plane = e.runs();
    assert!(plane.is("0.0.1") && plane.said("is not as SuperCI signed it") && plane.has_github(), "{:?}", plane.heard());
    assert_eq!(plane.stops(1).0, Some(0));
    std::fs::write(&kept, whole).unwrap();
    // Told that its image says which, it is that, and takes none.
    let mut plane = Plane::of(e.command(&[], &[("SUPERCI_UPDATES", "image")]));
    let no = plane.told("0.0.4");
    assert!(plane.is("0.0.1") && plane.stands()["can"] == false && no.status == 409 && no.body.contains("docker compose pull"), "{}", no.body);
    assert_eq!(plane.stops(1).0, Some(0));
    let o = e.command(&[], &[("SUPERCI_UPDATES", "off")]).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("SUPERCI_UPDATES: off is not known here"), "{o:?}");
    // Its image past it: that one runs, by itself, and the other is taken away.
    e.image("0.0.4");
    let mut plane = e.runs();
    assert!(plane.is("0.0.4") && plane.id() == id && plane.has_github());
    assert_eq!(e.folder(), ["notes.json"]);
    assert_eq!(plane.stops(1).0, Some(0));
}

/// Whatever is wrong with a newer version, the one before goes on with all it had, and says why.
#[test]
fn a_version_that_does_not_work_changes_nothing() {
    if cfg!(not(target_os = "linux")) { return }
    let e = Early::new();
    let plane = Plane::of(e.command(&[], &[("SUPERCI_TRIAL_S", "3")])).connected();
    let id = plane.id();
    // (What one on trial writes is thrown away with it.)
    let spoils = "echo spoiled > \"$SUPERCI_DATA/plane.db\"; echo spoiled > \"$SUPERCI_DATA/plane.db-wal\"";
    e.out.has_signed("0.1.1", &Early::a("0.1.1"), b"something else");
    e.out.has("0.1.2", &Early::a("0.1.9"));
    e.out.has("0.1.3", b"#!/nowhere/sh\n");
    e.out.has("0.1.4", b"#!/etc/passwd\n");
    e.out.has("0.1.5", &Releases::that_does("0.1.5", &format!("{spoils}; echo 'It cannot read what is kept.' >&2; echo >&2; exit 3")));
    e.out.has("0.1.6", &Releases::that_does("0.1.6", &format!("{spoils}; exit 4")));
    e.out.has("0.1.7", &Releases::that_does("0.1.7", &format!("{spoils}; exec sleep 60")));
    // (A release whose signature is none, and one that has no program for it.)
    e.out.has_instead("0.1.10", ".sig", Some(&[b'x'; 5000]));
    e.out.has_instead("0.1.11", ".sig", Some(b"x"));
    for (v, why) in [("0.1.0", "could not be downloaded"), ("0.1.10", "could not be downloaded"), ("0.1.11", "could not be downloaded"), ("0.1.1", "is not signed by SuperCI"), ("0.1.2", "says it is"), ("0.1.3", "does not start here"), ("0.1.4", "noexec"), ("0.1.5", "It cannot read what is kept"), ("0.1.6", "it did not start (it ended with 4)"), ("0.1.7", "did not say within 3 seconds")] {
        assert_eq!(plane.told(v).status, 200, "{v}");
        assert!(comes_to(|| plane.stands()["failed"]["version"] == v), "{v}: {} {:?}", plane.stands(), plane.heard());
        let now = plane.stands();
        assert!(now["failed"]["why"].as_str().unwrap().contains(why) && now["step"].is_null() && now["can"] == true, "{v}: {now}");
        assert!(plane.is("0.0.1") && plane.id() == id && plane.has_github() && plane.get("/ready").status == 200, "{v}");
        assert!(e.folder().iter().all(|f| f == "notes.json"), "{v}: {:?}", e.folder());
    }
    // Something in the way in its folder: of the signature, of the program, and of the folder itself.
    let failed = |v: &str, why: &str| {
        assert_eq!(plane.told(v).status, 200, "{v}");
        assert!(comes_to(|| plane.stands()["failed"]["version"] == v), "{v}: {} {:?}", plane.stands(), plane.heard());
        assert!(plane.stands()["failed"]["why"].as_str().unwrap().contains(why) && plane.is("0.0.1") && plane.has_github(), "{v}: {}", plane.stands());
    };
    for (v, ending) in [("0.1.12", ".sig"), ("0.1.13", "")] {
        let way = e.kept(&format!("{v}{ending}"));
        e.out.has(v, &Early::a(v));
        std::fs::create_dir_all(way.join("x")).unwrap();
        failed(v, "could not be written");
        std::fs::remove_dir_all(way).unwrap();
    }
    let (folder, aside) = (e.p.dir.join("program"), e.p.dir.join("aside"));
    std::fs::rename(&folder, &aside).unwrap();
    std::fs::write(&folder, "").unwrap();
    failed("0.1.14", "could not be made");
    assert!(plane.said("notes.json.part could not be written"), "{:?}", plane.heard());
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&aside, &folder).unwrap();
    // A good one after all that.
    e.out.has("0.1.8", &Early::a("0.1.8"));
    assert_eq!(plane.told("0.1.8").status, 200);
    assert!(plane.is("0.1.8") && plane.stands()["failed"].is_null() && plane.has_github(), "{:?}", plane.heard());
}

/// The server goes down, or is stopped, while a new version is tried: started again, it is as it was.
#[test]
fn a_trial_that_is_broken_off_is_put_back() {
    if cfg!(not(target_os = "linux")) { return }
    for stopped in [true, false] {
        let e = Early::new();
        let mut plane = e.runs().connected();
        let id = plane.id();
        e.out.has("0.2.0", &Releases::that_does("0.2.0", "echo spoiled > \"$SUPERCI_DATA/plane.db\"; echo 'It is tried.' >&2; exec sleep 300"));
        assert_eq!(plane.told("0.2.0").status, 200);
        assert!(plane.said("It is tried."), "{:?}", plane.heard());
        if stopped { assert_eq!(plane.stops(1).0, Some(0)) } else { plane.child.kill().unwrap(); plane.child.wait().unwrap(); }
        let plane = e.runs();
        assert!(plane.is("0.0.1") && plane.id() == id && plane.has_github(), "{:?}", plane.heard());
        assert!(plane.stands()["failed"]["why"].as_str().unwrap().contains("went down while it was tried"), "{}", plane.stands());
    }
}

/// What it is at has some time to end before another is tried; where it does not, the update is another time's.
#[test]
fn what_it_is_at_is_not_cut_off_by_an_update() {
    if cfg!(not(target_os = "linux")) { return }
    let e = Early::new();
    let plane = Plane::of(e.command(&[], &[("SUPERCI_ENDS_FIRST_S", "1")])).connected();
    e.out.has("0.3.0", &Early::a("0.3.0"));
    let asked = Arc::new(AtomicUsize::new(0));
    let counts = asked.clone();
    e.p.served.github.during("POST", "/actions/runners", move || if counts.fetch_add(1, SeqCst) == 0 { std::thread::sleep(Duration::from_secs(8)) });
    let ((body, signature), port) = (e.p.served.github.queue("build", "superci/provider=daytona", now()).1, plane.port);
    std::thread::spawn(move || asks(port, "POST", "/webhook", &[("x-github-event", "workflow_job"), ("x-hub-signature-256", &signature)], &body));
    assert!(comes_to(|| asked.load(SeqCst) > 0), "{:?}", plane.heard());
    assert_eq!(plane.told("0.3.0").status, 200);
    assert!(comes_to(|| plane.stands()["failed"]["why"].as_str().is_some_and(|w| w.contains("did not end in time"))), "{} {:?}", plane.stands(), plane.heard());
    assert!(plane.is("0.0.1") && plane.has_github());
}

/// What its folder says of versions is weighed each time it starts: a program that is not there, or does not start, leaves
/// it as it was; and what it can neither put back nor note is said, and nothing is run on it.
#[test]
fn what_its_folder_says_is_weighed_as_it_starts() {
    if cfg!(not(target_os = "linux")) { return }
    let e = Early::new();
    let mut plane = e.runs().connected();
    let id = plane.id();
    assert_eq!(plane.stops(1).0, Some(0));
    let (folder, db) = (e.p.dir.join("program"), e.p.db());
    std::fs::create_dir_all(&folder).unwrap();
    let to = |begun: bool| json!({ "trying": { "version": "0.4.0", "begun": begun } });
    // One to be tried that is not there, and one that does not start.
    for why in ["cannot be read", "does not start"] {
        e.notes(to(false));
        let mut plane = e.runs();
        assert!(plane.is("0.0.1") && plane.id() == id && plane.stands()["failed"]["why"].as_str().unwrap().contains(why), "{why}: {}", plane.stands());
        assert_eq!(plane.stops(1).0, Some(0));
        e.keeps("0.4.0", false);
    }
    // One it was brought to, that does not start any more: this one goes on, and does what it is told beside it too.
    e.notes(json!({ "runs": "0.4.0" }));
    let mut plane = e.runs();
    assert!(plane.is("0.0.1") && plane.has_github() && plane.said("The control plane was updated to 0.4.0, and that program is not started"), "{:?}", plane.heard());
    let o = e.command(&["code"], &[]).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("--code=") && String::from_utf8_lossy(&o.stderr).contains("that program is not started"), "{o:?}");
    assert_eq!(plane.stops(1).0, Some(0));
    // What was kept before cannot be put back: the folder is another's, or something is in the way.
    std::fs::copy(&db, folder.join("before.db")).unwrap();
    std::fs::remove_file(e.p.dir.join(".runs")).unwrap();
    std::fs::create_dir(e.p.dir.join(".runs")).unwrap();
    e.notes(to(true));
    assert!(e.ends().contains("cannot be written"));
    std::fs::remove_dir(e.p.dir.join(".runs")).unwrap();
    std::fs::remove_file(&db).unwrap();
    std::fs::create_dir_all(db.join("x")).unwrap();
    assert!(e.ends().contains("could not be put back"));
    std::fs::remove_dir_all(&db).unwrap();
    // Nor can it be noted that one is tried.
    e.keeps("0.4.0", true);
    e.notes(to(false));
    std::fs::create_dir_all(folder.join("notes.json.part/x")).unwrap();
    assert!(e.ends().contains("notes.json.part could not be written"));
    std::fs::remove_dir_all(folder.join("notes.json.part")).unwrap();
    // (With room again, it is tried, and is the one.)
    let plane = e.runs();
    assert!(plane.is("0.4.0") && plane.id() == id && plane.has_github(), "{:?}", plane.heard());
}

/// A new version works, and that cannot be noted: it ends with the rest, and it is as before once there is room.
#[test]
fn one_that_works_and_cannot_be_noted_is_put_back() {
    if cfg!(not(target_os = "linux")) { return }
    let e = Early::new();
    let mut plane = e.runs().connected();
    let (id, way) = (plane.id(), e.p.dir.join("program/notes.json.part"));
    e.out.has("0.5.0", &Releases::that_does("0.5.0", &format!("mkdir -p '{}/x'; exec '{}'", way.display(), env!("CARGO_BIN_EXE_superci-control-plane"))));
    assert_eq!(plane.told("0.5.0").status, 200);
    let ended = plane.child.wait().unwrap();
    assert!(!ended.success() && plane.said("notes.json.part could not be written"), "{ended:?} {:?}", plane.heard());
    std::fs::remove_dir_all(way).unwrap();
    let plane = e.runs();
    assert!(plane.is("0.0.1") && plane.id() == id && plane.has_github() && plane.stands()["failed"]["why"].as_str().unwrap().contains("went down while it was tried"), "{}", plane.stands());
}

/// Asked to stop while it tries one that does not listen, it puts back what was kept, and stops.
#[test]
fn asked_to_stop_while_it_tries_one_it_stops() {
    if cfg!(not(target_os = "linux")) { return }
    let e = Early::new();
    let mut plane = Plane::of(e.command(&[], &[("SUPERCI_TRIAL_S", "3")])).connected();
    let id = plane.id();
    e.out.has("0.6.0", &Releases::that_does("0.6.0", "trap '' TERM; echo 'It is tried.' >&2; while :; do sleep 1; done"));
    assert_eq!(plane.told("0.6.0").status, 200);
    assert!(plane.said("It is tried."), "{:?}", plane.heard());
    let (ended, took) = plane.stops(1);
    assert!(ended == Some(0) && took < Duration::from_secs(20), "{ended:?} {took:?}");
    let plane = e.runs();
    assert!(plane.is("0.0.1") && plane.id() == id && plane.has_github() && plane.stands()["failed"]["why"].as_str().unwrap().contains("did not say within 3 seconds"), "{}", plane.stands());
}

/// Its own program is gone as it goes to another: that is said, and whoever starts it has it go on.
#[test]
fn without_its_own_program_it_ends_and_goes_on_when_it_is_started() {
    if cfg!(not(target_os = "linux")) { return }
    let e = Early::new();
    let mut plane = e.runs().connected();
    let id = plane.id();
    e.out.has("0.7.0", &Early::a("0.7.0"));
    std::fs::remove_file(&e.program).unwrap();
    assert_eq!(plane.told("0.7.0").status, 200);
    assert!(plane.child.wait().unwrap().code() == Some(1) && plane.said("could not start again by itself"), "{:?}", plane.heard());
    e.image("0.0.1");
    let plane = e.runs();
    assert!(plane.is("0.7.0") && plane.id() == id && plane.has_github(), "{:?}", plane.heard());
}

/// A computer no release has a program for: it says so, and takes none.
#[test]
fn where_no_release_has_a_program_it_is_said() {
    let p = Place::new();
    let mut c = p.command(AT, &[]);
    c.env("SUPERCI_CPU", "riscv64").env_remove("SUPERCI_UPDATES");
    let plane = Plane::of(c).connected();
    let (now, no) = (plane.stands(), plane.told("99.0.0"));
    assert!(now["can"] == false && now["why"].as_str().unwrap().contains("no newer program for this kind of computer") && no.status == 409 && no.body.contains("docker compose pull"), "{now} {}", no.body);
}

/// As another version starts it: on trial it answers nobody until it is told that it is over, and it ends with whoever
/// started it.
#[test]
fn started_by_another_version_it_goes_by_what_that_one_says() {
    let p = Place::new();
    let mut c = p.command(AT, &[]);
    c.env("SUPERCI_STARTED", "trial").stdin(Stdio::piped());
    let mut plane = Plane::of(c);
    let mut says = plane.child.stdin.take().unwrap();
    assert!(comes_to(|| plane.get("/ready").status == 200) && plane.get("/health").status == 503);
    // (A word of a later version's, which this one does not know.)
    says.write_all(b"something else\n").unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(plane.get("/health").status, 503);
    says.write_all(b"live\n").unwrap();
    assert!(comes_to(|| plane.get("/health").status == 200), "{:?}", plane.heard());
    drop(says);
    assert_eq!(plane.child.wait().unwrap().code(), Some(0));
    // Gone before it said anything.
    let mut c = p.command(AT, &[]);
    assert_eq!(c.env("SUPERCI_STARTED", "trial").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().code(), Some(0));
}
