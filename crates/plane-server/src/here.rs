//! The control plane as it runs here: the same one that runs in a cloud, over this server's own file (`records`).
//!
//! Requests are answered side by side, as in AWS Lambda, each with what one before it cached (`Cache`); the store's writes
//! are atomic. One sweep at a time goes over the jobs: each minute, and as soon as something asks for one. What an answer
//! leaves for after it is done once it is sent. What breaks in one of these ends that one alone.
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::executor::block_on;
use serde_json::{json, Value};
use superci_core::io::{self, Clock, Http, Request, Response, Timer};
use superci_core::plane::{Cache, Config, ControlPlane};
use superci_core::runner_service::HOLD_MS;
use superci_core::{keeps, people};

use crate::copies::{self, MOVE_TOKEN};
use crate::records::{lock, Records};
use crate::updates::{Asked, Started, Updater};
use crate::{version, Now, Result, Said};

const MINUTE: u64 = 60_000;
/// When the next sweep is, where nothing asks for one sooner.
fn in_a_minute() -> u64 { now_ms() + MINUTE }
/// How soon a sweep that failed is made again; and from when on one that has not ended is said to be stuck: ten minutes.
const AGAIN_MS: u64 = 10_000;
const STUCK_MS: u64 = 600_000;
/// How long the token that lets a CI leave for another control plane is good: an hour (`superci-control-plane leave`).
pub const LEAVES_MS: u64 = 3_600_000;
/// How many of the things answers left for after them are done at once, for each answer.
const LEFT_AT_ONCE: usize = 4;
/// The stack of each thread the control plane runs on. (One that runs out of it ends the whole program, not itself alone.
/// What is not used of it takes no memory.)
pub const STACK: usize = 16 << 20;
/// How long an answer to it may be: a long job's log.
const ANSWER_MOST: u64 = 64 << 20;
/// How long what is under way may go on once it is asked to stop (Docker gives it ten seconds).
pub const ENDS_WITHIN: Duration = Duration::from_secs(8);
/// The name of whoever runs the server's own key, which has no end (`SUPERCI_ADMIN_KEY_FILE`).
const ADMIN_KEY: &str = "ADMIN_KEY";

pub fn now_ms() -> u64 { Now.now_ms() }

/// The client: one that follows redirects, and one that gives them back as they are (see `Request::no_follow`).
struct Asks(ureq::Agent, ureq::Agent);

/// Something done beside what goes on, with so much room.
fn beside(stack: usize, does: impl FnOnce() + Send + 'static) -> Result<()> { std::thread::Builder::new().stack_size(stack).spawn(does).map(|_| ()).map_err(|e| format!("this computer has no room for another thread: {e}")) }
/// The room of what only asks or waits.
const SMALL: usize = 2 << 20;

/// What a thread that was begun says at its end, or why it says nothing.
async fn said_by<T>(begun: Result<()>, its: futures::channel::oneshot::Receiver<Result<T>>) -> Result<T> { its.await.unwrap_or_else(|_| Err(begun.err().unwrap_or_else(|| "a request broke off".into()))) }

impl Asks {
    fn new() -> Asks {
        // (By the certificate authorities this computer goes by, a company's own among them.)
        let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
        let agent = |redirects: u32| ureq::Agent::config_builder().tls_config(tls.clone()).http_status_as_error(false).max_redirects(redirects).timeout_global(Some(Duration::from_secs(25))).max_idle_connections(64).max_idle_connections_per_host(16).build().into();
        Asks(agent(10), agent(0))
    }

    /// A request made at `url`, where what it is for is reached.
    fn asks(agent: &ureq::Agent, url: &str, r: &Request) -> io::Result<Response> {
        let mut builder = ureq::http::Request::builder().method(r.method.as_str()).uri(url);
        for (k, v) in &r.headers { if url == r.url || !k.eq_ignore_ascii_case("host") { builder = builder.header(k.as_str(), v.as_str()) } }
        let request = builder.body(r.body.clone()).map_err(|e| e.to_string())?;
        let mut response = agent.run(request).map_err(|e| format!("{} {}: {e}", r.method, r.url))?;
        let headers = response.headers().iter().filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string()))).collect();
        Ok(Response { status: response.status().as_u16(), headers, body: response.body_mut().with_config().limit(ANSWER_MOST).read_to_vec().map_err(|e| e.to_string())? })
    }
}

#[async_trait(?Send)]
impl Http for Asks {
    /// On a thread of its own, so that requests asked for side by side are made so.
    async fn send(&self, r: Request) -> io::Result<Response> {
        let agent = if r.no_follow { &self.1 } else { &self.0 }.clone();
        let (done, answer) = futures::channel::oneshot::channel();
        let begun = beside(SMALL, move || { let _ = done.send(Asks::asks(&agent, &io::stand_in(&r.url), &r)); });
        said_by(begun, answer).await
    }
}

/// What an answer left for after it.
#[derive(Default)]
pub struct Left { url: String, what: Vec<String>, pub hold: bool }

/// The control plane that runs here.
pub struct Here {
    pub plane_id: String,
    said: Said,
    pub records: Arc<Records>,
    http: Asks,
    /// What earlier requests cached, for the next ones: one request has one of them to itself.
    caches: Mutex<Vec<Cache>>,
    /// When the next sweep is, at the latest.
    next: Mutex<u64>,
    wakes: Condvar,
    /// How many requests, sweeps and things left for later are under way.
    at_work: AtomicUsize,
    ends: AtomicBool,
    /// Whether it is on trial still (see `updates`): it answers nobody, and looks after nothing.
    tried: AtomicBool,
    updater: Arc<Updater>,
    /// When the last sweep ended, and what is wrong since.
    swept_ms: AtomicU64,
    wrong: Mutex<Option<String>>,
    /// The address it had before, until GitHub and GitLab are told of this one.
    was_at: Mutex<Option<String>>,
    /// Whether anything from another network was answered, and why its public address seems to lead nowhere while not.
    heard: AtomicBool,
    unreached: Mutex<Option<String>>,
}

/// Something under way, until this is dropped.
struct Work<'a>(&'a AtomicUsize);
impl Drop for Work<'_> { fn drop(&mut self) { self.0.fetch_sub(1, SeqCst); } }

/// The timer of one request or sweep.
struct Of<'a> { here: &'a Here, later: RefCell<Vec<String>> }

#[async_trait(?Send)]
impl Timer for Of<'_> {
    async fn wake_in(&self, ms: u64) -> io::Result<()> { self.here.sweeps_in(ms); Ok(()) }
    async fn woken(&self) -> bool {
        let (mut next, now) = (lock(&self.here.next), now_ms());
        let due = *next <= now;
        if due { *next = in_a_minute() }
        due
    }
    /// On a thread of its own: what is done beside it goes on.
    async fn pause(&self, ms: u64) {
        let (done, waited) = futures::channel::oneshot::channel();
        let _ = beside(SMALL, move || { std::thread::sleep(Duration::from_millis(ms)); let _ = done.send(()); });
        let _ = waited.await;
    }
    /// Once the answer has left the control plane (see `Left::hold`), so that nothing of it is kept busy meanwhile.
    async fn hold(&self, _ms: u64) {}
    fn later(&self, what: &str) -> bool { self.later.borrow_mut().push(what.to_string()); true }
}

impl Here {
    /// Starts the one these records are of, or a new one. Of another version than the one before it, they are copied first.
    pub fn start(said: &Said, records: Records) -> Result<Arc<Here>> {
        if let Some(broken) = records.broken() { return Err(broken) }
        let plane_id = match records.about("plane_id")? { Some(id) => id, None => { let id = superci_core::crypto::random_id(12); records.note("plane_id", &id)?; id } };
        copies::before_another_version(&said.dir, &records)?;
        // (What the sweep goes by until the first request says it.)
        let was_at = block_on(io::put_json(&records, "plane_url", &said.at)).and_then(|()| records.about("at"))?.filter(|was| *was != said.at);
        if was_at.is_none() { records.note("at", &said.at)? }
        let here = Arc::new(Here { plane_id, said: said.clone(), records: Arc::new(records), http: Asks::new(), caches: Mutex::default(), next: Mutex::new(0), wakes: Condvar::new(), at_work: AtomicUsize::new(0), ends: AtomicBool::new(false), tried: AtomicBool::new(said.started == Some(Started::Trial)), updater: Updater::of(said),
            swept_ms: AtomicU64::new(now_ms()), wrong: Mutex::default(), was_at: Mutex::new(was_at), heard: AtomicBool::new(false), unreached: Mutex::default() });
        here.updater.is_of(&here);
        // (Its signing key is made by one request, before any two could each make one.)
        std::thread::scope(|s| { let _ = std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, || here.answers(Request::new("GET", "/.well-known/jwks.json"))); });
        let sweeps = here.clone();
        beside(STACK, move || sweeps.sweeps()).map(|()| here)
    }

    /// Its settings as they are now, whoever wrote them.
    fn config(&self, more: Option<(String, String)>) -> Result<Config> {
        let now = now_ms();
        let mut c = Config::new(self.plane_id.clone());
        // (The token to leave with is good for an hour from when it was made on this server.)
        let settings = self.records.settings()?.into_iter().filter(|(name, _, set_ms)| name != MOVE_TOKEN || now < set_ms + LEAVES_MS).map(|(name, value, _)| (name, value));
        c.read_settings(&settings.chain(more).collect::<Vec<_>>());
        if let Some(key) = &self.said.admin_key { c.device_keys.push((u64::MAX, key.clone())); c.device_key_names.push((ADMIN_KEY.into(), key.clone())) }
        c.own_cloud = "server".into();
        c.public_url = Some(self.said.at.clone());
        c.keeps = Some(self.records.clone());
        c.version = version().into();
        c.updates = Some(Arc::new(Asked(self.updater.clone())));
        Ok(c)
    }

    /// Its address.
    pub fn at(&self) -> &str { &self.said.at }

    pub fn is_tried(&self) -> bool { self.tried.load(SeqCst) }
    /// It works, and is the one that runs here from now on.
    pub fn goes_live(&self) {
        let mut next = lock(&self.next);
        self.tried.store(false, SeqCst);
        *next = 0;
        self.wakes.notify_all();
    }

    /// Whether nobody looks after it yet: no computer's key that is good, and no people.
    pub fn is_nobodys(&self) -> Result<bool> {
        let now = now_ms();
        Ok(self.config(None)?.device_keys.iter().all(|(until, _)| *until <= now) && block_on(people::all(&*self.records))?.is_empty())
    }

    /// Does something as the control plane, with a cache of its own. (One that broke leaves none.)
    fn does<T>(&self, more: Option<(String, String)>, what: impl AsyncFnOnce(&ControlPlane) -> T) -> Result<(T, Vec<String>)> {
        self.at_work.fetch_add(1, SeqCst);
        let _work = Work(&self.at_work);
        let config = self.config(more)?;
        let cache = lock(&self.caches).pop().unwrap_or_default();
        let timer = Of { here: self, later: RefCell::default() };
        let done = {
            let plane = ControlPlane { store: &*self.records, http: &self.http, clock: &Now, timer: &timer, config: &config, cache: &cache, containers: None };
            catch_unwind(AssertUnwindSafe(|| block_on(what(&plane)))).map_err(|_| "something broke (the log says what)".to_string())?
        };
        lock(&self.caches).push(cache);
        Ok((done, timer.later.into_inner()))
    }

    /// A request answered. What is left for after the answer is for `goes_on`, once that is sent.
    pub fn answers(&self, r: Request) -> (Response, Left) {
        if self.ends.load(SeqCst) { return (Response::text(503, "The control plane is stopping. Try again in a moment.").with_header("retry-after", "10"), Left::default()) }
        let url = r.url.clone();
        match self.does(None, async |p| p.handle(r).await) {
            Ok((answer, what)) => { let hold = answer.header("x-superci-hold").is_some(); (answer, Left { url, what, hold }) }
            Err(e) => { eprintln!("The control plane could not answer {}: {e}", url.split('?').next().unwrap_or_default()); (Response::text(500, &e), Left::default()) }
        }
    }

    /// An answer that says to wait is held so long before it goes (or until the control plane stops); any other goes at once.
    pub fn holds(&self, left: &Left) {
        let until = Instant::now() + Duration::from_millis(if left.hold { HOLD_MS } else { 0 });
        loop {
            if self.ends.load(SeqCst) || Instant::now() >= until { return }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// What an answer left for after it, some at once; one may leave another.
    pub fn goes_on(&self, left: Left) {
        let (url, mut what) = (left.url, left.what);
        while !what.is_empty() {
            let some: Vec<String> = what.drain(..what.len().min(LEFT_AT_ONCE)).collect();
            let done = self.does(None, async |p| { futures::future::join_all(some.iter().map(async |w| if let Err(e) = p.later(&url, w).await { eprintln!("The control plane: {w}: {e}") })).await; });
            // (Broken off: the sweep finds what was not done.)
            match done { Ok(((), more)) => what.extend(more), Err(e) => eprintln!("The control plane: {}: {e}", some.join(", ")) }
        }
    }

    // ---- The sweep

    fn sweeps_in(&self, ms: u64) {
        let mut next = lock(&self.next);
        *next = (*next).min(now_ms() + ms);
        self.wakes.notify_all();
    }

    fn sweeps(&self) {
        loop {
            {
                let mut next = lock(&self.next);
                loop {
                    if self.ends.load(SeqCst) { return }
                    let left = if self.is_tried() { MINUTE } else { next.saturating_sub(now_ms()) };
                    if left == 0 { break }
                    // (A clock set back is no reason to wait longer than a minute.)
                    next = self.wakes.wait_timeout(next, Duration::from_millis(left.min(MINUTE))).unwrap_or_else(std::sync::PoisonError::into_inner).0;
                    *next = (*next).min(in_a_minute());
                }
                *next = in_a_minute();
            }
            self.sweep();
        }
    }

    fn sweep(&self) {
        self.tells_where();
        let swept = self.does(None, async |p| p.alarm().await).and_then(|(done, left)| { self.goes_on(Left { url: "http://local/".into(), what: left, hold: false }); done })
            .and_then(|()| self.records.note("swept_ms", &now_ms().to_string()));
        copies::each_day(&self.said.dir, &self.records, now_ms());
        match &swept { Ok(()) => self.swept_ms.store(now_ms(), SeqCst), Err(e) => { eprintln!("The control plane could not look after its jobs: {e}"); self.sweeps_in(AGAIN_MS) } }
        *lock(&self.wrong) = swept.err();
    }

    /// Why it is not to be relied on now, if so: a sweep that failed (a disk that takes nothing more), or one that never ends.
    pub fn wrong(&self) -> Option<String> {
        if let Some(w) = &*lock(&self.wrong) { return Some(w.clone()) }
        (now_ms() > self.swept_ms.load(SeqCst) + STUCK_MS).then(|| "it has not looked after its jobs for ten minutes".to_string())
    }

    /// The server is at another address than it was: GitHub's App and GitLab's projects are told, until they have been.
    /// (One whose jobs went on to another control plane tells nobody.)
    fn tells_where(&self) {
        let Some(was) = lock(&self.was_at).clone() else { return };
        let key = superci_core::crypto::random_token(32);
        let own = (format!("DEVICE_KEY_{}_HERE", now_ms() / 1000 + 600), key.clone());
        let told = self.does(Some(own), async |p| -> Result<()> {
            if p.store.get_many(&["moved_to".into(), "standby".into()]).await?.iter().any(Option::is_some) { return Ok(()) }
            let r = p.handle(Request::new("POST", "http://local/move/claim").with_header("authorization", &format!("Bearer {key}")).with_body(json!({ "from": was }).to_string())).await;
            all_told(&r)
        }).and_then(|(done, _)| done).and_then(|()| self.records.note("at", &self.said.at));
        match told {
            Ok(()) => { *lock(&self.was_at) = None; println!("The control plane was at {was} and is at {} now: your code hosts send its jobs there. Your own computers join again, and AWS is connected again, if you have those.", self.said.at) }
            Err(e) => eprintln!("The control plane is at {} now, and a code host could not be told yet: {e}", self.said.at),
        }
    }

    // ---- What the server asks of it now and then

    /// Something from another network was answered: its address leads here.
    pub fn is_heard(&self) { if !self.heard.swap(true, SeqCst) { *lock(&self.unreached) = None } }
    /// Looks for itself now and then, for as long as it runs.
    pub fn looks_now_and_then(&self, first: Duration, then: Duration) { let mut wait = first; while self.goes_on_for(wait) { self.looks_for_itself(); wait = then } }
    /// Waits so long, or until it ends: whether it still runs.
    fn goes_on_for(&self, wait: Duration) -> bool {
        let _next = self.wakes.wait_timeout_while(lock(&self.next), wait, |_| !self.ends.load(SeqCst));
        !self.ends.load(SeqCst)
    }
    /// Looks whether its public address leads here, until something came from outside. (From some networks a server cannot
    /// reach its own address, and others can: it is said in the log as what it is, a look from here.)
    pub fn looks_for_itself(&self) {
        if self.is_tried() || self.heard.load(SeqCst) { return }
        let asked = format!("{}/health", self.said.at);
        let found = Asks::asks(&self.http.1, &asked, &Request::new("GET", &asked));
        let here = found.as_ref().is_ok_and(|r| serde_json::from_slice::<Value>(&r.body).is_ok_and(|v| v["plane"] == self.plane_id.as_str()));
        let why = match found { Ok(_) if here => None, Ok(r) => Some(format!("it answered {} and not as this control plane", r.status)), Err(_) => Some("nothing answered".to_string()) };
        let mut now = lock(&self.unreached);
        if let (Some(w), None) = (&why, &*now) { eprintln!("The control plane's address {} was asked from this server, and {w}. Your code hosts send jobs there: whatever takes https for it passes on everything to this program. (Nothing is wrong if only this server cannot reach it.)", self.said.at) }
        *now = why;
    }
    #[cfg(test)]
    pub fn was_heard(&self) -> bool { self.heard.load(SeqCst) }
    #[cfg(test)]
    fn unreached(&self) -> Option<String> { lock(&self.unreached).clone() }

    // ---- Its end

    /// Takes nothing more, and waits until what is under way has ended, at most so long. Whether it has.
    pub fn stops(&self, within: Duration) -> bool {
        self.ends.store(true, SeqCst);
        { let _next = lock(&self.next); self.wakes.notify_all(); }
        let until = Instant::now() + within;
        while self.at_work.load(SeqCst) > 0 { if Instant::now() > until { return false } std::thread::sleep(Duration::from_millis(20)) }
        if let Err(e) = self.records.settles() { eprintln!("The control plane: {e}") }
        true
    }
}

/// Whether GitHub and GitLab were all told of its address, in its answer to that.
fn all_told(r: &Response) -> Result<()> {
    let said: Value = serde_json::from_slice(&r.body).unwrap_or_default();
    match (r.status, said["github_failed"].as_array().filter(|f| !f.is_empty())) { (200, None) => Ok(()), (200, Some(f)) => Err(f.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; ")), _ => Err(r.body_text()) }
}

/// A code for a computer with no key yet, and what whoever runs the server types on it.
pub fn lets_one_in(records: &Records, at: &str) -> Result<String> { block_on(keeps::new_code(records, now_ms())).map(|code| format!("npx @superci/cli join {at} --code={code}")) }

#[cfg(test)]
pub mod tests {
    use super::*;
    use io::Store;

    use crate::files::tests::Folder;
    use crate::records;
    use crate::seal::Seal;

    fn said(f: &Folder, url: &str) -> Said { Said::of(&|n| match n { "SUPERCI_ADDRESS" => Some(url.to_string()), "SUPERCI_DATA" => Some(f.0.display().to_string()), _ => None }).unwrap() }
    fn records(f: &Folder) -> Records { Records::make(&f.0, Seal::of(&"k".repeat(32)).unwrap()).unwrap() }
    fn started(f: &Folder, url: &str) -> Result<Arc<Here>> { Here::start(&said(f, url), records(f)) }
    pub fn begun(f: &Folder, url: &str) -> Arc<Here> { started(f, url).unwrap() }
    /// One on trial still.
    pub fn tried(f: &Folder, url: &str) -> Arc<Here> { Here::start(&Said { started: Some(Started::Trial), ..said(f, url) }, records(f)).unwrap() }
    fn until(holds: impl Fn() -> bool) -> bool { let end = Instant::now() + Duration::from_secs(20); loop { if holds() { return true } if Instant::now() > end { return false } std::thread::sleep(Duration::from_millis(20)) } }
    /// Somebody at an address here, who answers each request with the next of these, word for word; and what was asked.
    fn talks(answers: Vec<Vec<u8>>) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let (heard, hears) = std::sync::mpsc::channel();
        std::thread::spawn(move || for a in answers { let Ok((mut s, _)) = l.accept() else { return }; let mut b = [0; 4096]; let n = s.read(&mut b).unwrap_or(0); let _ = heard.send(String::from_utf8_lossy(&b[..n]).to_lowercase()); let _ = s.write_all(&a); });
        (url, hears)
    }
    fn somebody(answers: Vec<String>) -> String { talks(answers.into_iter().map(|a| format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{a}", a.len()).into_bytes()).collect()).0 }
    /// Something done to its file by somebody else.
    fn sql(f: &Folder, does: &str) { rusqlite::Connection::open(f.0.join(records::FILE)).unwrap().execute_batch(does).unwrap() }
    /// Nothing named so is noted any more.
    fn no_note(f: &Folder, name: &str) { sql(f, &format!("DROP TRIGGER IF EXISTS no; CREATE TRIGGER no BEFORE INSERT ON about WHEN NEW.name = '{name}' BEGIN SELECT RAISE(ABORT, 'no note of {name}'); END;")) }

    /// What goes wrong in a sweep is said until one goes well; one that never ends is said too.
    #[test]
    fn a_disk_that_takes_nothing_is_said_until_it_does() {
        let f = Folder::new();
        let here = begun(&f, "https://wrong.test");
        assert!(until(|| here.records.about("swept_ms").unwrap().is_some()) && here.wrong().is_none());
        let db = rusqlite::Connection::open(f.0.join(records::FILE)).unwrap();
        db.execute_batch("CREATE TRIGGER full BEFORE INSERT ON about BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;").unwrap();
        here.sweep();
        assert!(here.wrong().unwrap().contains("database or disk is full"));
        // (Looked at again well before the minute is over.)
        assert!(*lock(&here.next) <= now_ms() + AGAIN_MS);
        db.execute_batch("DROP TRIGGER full;").unwrap();
        here.sweep();
        assert!(here.wrong().is_none());
        here.swept_ms.store(now_ms() - 9 * MINUTE, SeqCst);
        assert!(here.wrong().is_none());
        here.swept_ms.store(now_ms() - 10 * MINUTE - 1, SeqCst);
        assert!(here.wrong().unwrap().contains("for ten minutes"));
        // Its records gone altogether: a request is answered that it could not be.
        db.execute_batch("DROP TABLE settings;").unwrap();
        let (r, left) = here.answers(Request::new("GET", "https://ci.test/health"));
        assert!(r.status == 500 && left.what.is_empty() && !left.hold);
        here.goes_on(Left { url: "https://ci.test/".into(), what: vec!["a".into()], hold: false });
        assert!(here.stops(ENDS_WITHIN));
    }

    /// One that breaks midway takes nothing else with it, and what was left undone is said.
    #[test]
    fn what_breaks_in_it_breaks_nothing_else() {
        let f = Folder::new();
        let here = begun(&f, "https://breaks.test");
        assert!(here.does(None, async |_| -> () { panic!("as a test") }).unwrap_err().contains("something broke"));
        assert!(until(|| here.at_work.load(SeqCst) == 0));
        here.goes_on(Left { url: "https://ci.test/".into(), what: (0..9).map(|i| format!("nothing known {i}")).collect(), hold: false });
        assert_eq!(here.answers(Request::new("GET", "https://ci.test/health")).0.status, 200);
        here.holds(&Left::default());
        // Held no longer than until it stops; what is under way is waited for so long, and no longer.
        let holder = here.clone();
        let held = std::thread::spawn(move || { let began = Instant::now(); holder.holds(&Left { hold: true, ..Left::default() }); began.elapsed() });
        here.at_work.fetch_add(1, SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!held.is_finished(), "an answer that says to wait was not held");
        assert!(!here.stops(Duration::from_millis(50)));
        here.at_work.fetch_sub(1, SeqCst);
        assert!(here.stops(ENDS_WITHIN) && held.join().unwrap() < Duration::from_secs(10));
        let (r, _) = here.answers(Request::new("GET", "https://ci.test/health"));
        assert_eq!((r.status, r.header("retry-after")), (503, Some("10")));
    }

    /// Woken before its time, or when its time is come; and a clock set back keeps nobody waiting.
    #[test]
    fn it_sweeps_when_it_is_asked_to() {
        let f = Folder::new();
        let here = begun(&f, "https://wakes.test");
        let swept = || here.records.about("swept_ms").unwrap();
        assert!(until(|| swept().is_some() && here.at_work.load(SeqCst) == 0));
        *lock(&here.next) = now_ms() + 100 * MINUTE;
        let was = swept();
        let t = Of { here: &here, later: RefCell::default() };
        block_on(async { t.wake_in(5).await.unwrap(); t.hold(1).await; });
        assert!(until(|| swept() != was));
        let soon = || { let next = *lock(&here.next); next > now_ms() && next <= in_a_minute() };
        assert!(until(soon) && !block_on(t.woken()));
        *lock(&here.next) = 0;
        assert!(block_on(t.woken()) && soon());
        // A pause is as long as it was said to be.
        let began = Instant::now();
        block_on(t.pause(60));
        assert!(began.elapsed() >= Duration::from_millis(60));
        // What is left for after an answer is, and nothing of it is done before.
        assert!(t.later("a") && *t.later.borrow() == ["a"]);
        // (Its clock was an hour and more ahead, and is right again.)
        *lock(&here.next) = now_ms() + 100 * MINUTE;
        assert!(until(|| { here.wakes.notify_all(); *lock(&here.next) <= now_ms() + MINUTE }));
        assert!(here.stops(ENDS_WITHIN));
    }

    /// Whether its address leads here is looked at from here, and is no matter once somebody came by it.
    #[test]
    fn an_address_that_leads_elsewhere_is_said_until_somebody_comes_by_it() {
        let f = Folder::new();
        let id = { let r = records(&f); r.note("plane_id", "abc").unwrap(); "abc" };
        let url = somebody(vec![format!(r#"{{"plane":"{id}"}}"#), r#"{"plane":"another"}"#.into(), "a page".into()]);
        let here = begun(&f, &url);
        here.looks_for_itself();
        assert_eq!(here.unreached(), None);
        for why in ["it answered 200 and not as this control plane", "it answered 200 and not as this control plane", "nothing answered"] { here.looks_for_itself(); assert!(here.unreached().unwrap().contains(why), "{why}: {:?}", here.unreached()) }
        here.is_heard();
        assert_eq!(here.unreached(), None);
        here.looks_for_itself();
        here.is_heard();
        assert_eq!(here.unreached(), None);
        // (Now and then, until it ends: not all the time.)
        here.heard.store(false, SeqCst);
        let began = Instant::now();
        assert!(here.goes_on_for(Duration::from_millis(200)) && began.elapsed() >= Duration::from_millis(200));
        std::thread::scope(|s| {
            let looks = s.spawn(|| here.looks_now_and_then(Duration::from_millis(1), Duration::from_millis(20)));
            assert!(until(|| here.unreached().is_some()) && !looks.is_finished());
            assert!(here.stops(ENDS_WITHIN));
        });
    }

    /// A start that its file stops midway is said as that, and none runs.
    #[test]
    fn a_start_its_file_stops_is_said() {
        let no = |f: &Folder, why: &str| { let e = started(f, "https://starts.test").err().unwrap(); assert!(e.contains(why), "{e}") };
        let f = Folder::new();
        drop(records(&f));
        for name in ["plane_id", "version", "at"] { no_note(&f, name); no(&f, &format!("no note of {name}")) }
        sql(&f, "DROP TRIGGER no; CREATE TRIGGER no BEFORE INSERT ON records BEGIN SELECT RAISE(ABORT, 'no record'); END;");
        no(&f, "no record");
        sql(&f, "UPDATE about SET value = x'00' WHERE name = 'plane_id';");
        no(&f, "Invalid column type");
        // One damaged in what it keeps, while what it is called can still be read.
        let h = Folder::new();
        let r = records(&h);
        block_on(r.put_many((0..3_000).map(|i| (format!("job:{i:06}"), "x".repeat(200), None)).collect())).unwrap();
        r.settles().unwrap();
        drop(r);
        let file = h.0.join(records::FILE);
        let mut bytes = std::fs::read(&file).unwrap();
        let half = bytes.len() / 2;
        bytes[half..half + 20_000].fill(0xAA);
        std::fs::write(&file, bytes).unwrap();
        no(&h, " is damaged: ");
    }

    /// Nobody looks after a new one; a computer let in, whoever holds the standing key, or people do.
    #[test]
    fn whose_it_is_is_known() {
        let f = Folder::new();
        let here = begun(&f, "https://whose.test");
        assert!(here.is_nobodys().unwrap());
        let line = lets_one_in(&here.records, here.at()).unwrap();
        let code = line.strip_prefix("npx @superci/cli join https://whose.test --code=").unwrap();
        let name = format!("DEVICE_KEY_{}_ABC", now_ms() / 1000 + 86_400);
        let join = |code: &str, key: &str| here.answers(Request::new("POST", "https://whose.test/join/code").with_body(json!({ "code": code, "name": name, "key": key }).to_string())).0;
        assert_eq!(join("another", &"a".repeat(40)).status, 404);
        assert_eq!(serde_json::from_slice::<Value>(&join(code, &"a".repeat(40)).body).unwrap()["plane"], here.plane_id.as_str());
        assert!(!here.is_nobodys().unwrap() && join(code, &"b".repeat(40)).status == 404);
        // (One whose only key has ended is nobody's again: the code is its way back in.)
        here.records.set(&[(name.clone(), None), ("DEVICE_KEY_1_OLD".into(), Some("c".repeat(40)))]).unwrap();
        assert!(here.is_nobodys().unwrap() && here.stops(ENDS_WITHIN));
        let admin = Said { admin_key: Some("s".repeat(32)), ..said(&f, "https://whose.test") };
        let here = Here::start(&admin, records(&f)).unwrap();
        let asks = |key: &str| here.answers(Request::new("GET", "https://whose.test/config").with_header("authorization", &format!("Bearer {key}"))).0.status;
        assert_eq!((here.is_nobodys().unwrap(), asks(&"s".repeat(32)), asks(&"t".repeat(32))), (false, 200, 401));
        assert!(here.stops(ENDS_WITHIN));
        // People alone, who sign in: theirs. And where its file does not say, it is not taken for nobody's.
        let here = begun(&f, "https://whose.test");
        let person: people::Person = serde_json::from_value(json!({ "id": "gh:1", "name": "Ada", "role": "admin", "added_ms": 1 })).unwrap();
        block_on(io::put_json(&*here.records, "person:gh:1", &person)).unwrap();
        assert!(!here.is_nobodys().unwrap());
        sql(&f, "ALTER TABLE records RENAME TO gone;");
        assert!(here.is_nobodys().is_err());
        sql(&f, "ALTER TABLE settings RENAME TO gone_too;");
        assert!(here.is_nobodys().is_err() && here.stops(ENDS_WITHIN));
    }

    /// The token to leave with is good for an hour from when it was made here.
    #[test]
    fn leaving_takes_a_token_made_within_the_hour() {
        let f = Folder::new();
        let here = begun(&f, "https://leaves.test");
        here.records.set(&[(MOVE_TOKEN.into(), Some("m".repeat(32)))]).unwrap();
        assert_eq!(here.config(None).unwrap().move_token, Some("m".repeat(32)));
        sql(&f, &format!("UPDATE settings SET set_ms = {}", now_ms() - 59 * MINUTE));
        assert_eq!(here.config(None).unwrap().move_token, Some("m".repeat(32)));
        sql(&f, &format!("UPDATE settings SET set_ms = {}", now_ms() - 60 * MINUTE));
        assert_eq!(here.config(None).unwrap().move_token, None);
        assert!(here.stops(ENDS_WITHIN));
    }

    /// What it notes of itself and cannot is said, and it goes on.
    #[test]
    fn what_it_cannot_note_stops_nothing() {
        let f = Folder::new();
        let here = begun(&f, "https://notes.test");
        assert!(until(|| here.records.about("swept_ms").unwrap().is_some() && here.at_work.load(SeqCst) == 0));
        // One that waits beside another that took its place tells nobody where it is; nor does one that cannot tell which it is.
        let told = || { *lock(&here.was_at) = Some("https://before.test".into()); here.tells_where(); lock(&here.was_at).is_none() };
        block_on(here.records.put("standby", "1".into())).unwrap();
        assert!(told());
        // What was left for later, and is no record any more.
        block_on(here.records.put("route:bad", "{".into())).unwrap();
        here.goes_on(Left { url: "https://ci.test/".into(), what: vec!["route bad".into()], hold: false });
        sql(&f, "ALTER TABLE records RENAME TO gone;");
        assert!(!told());
        // (Its last words cannot be put into its one file now: they stay beside it.)
        let other = rusqlite::Connection::open(f.0.join(records::FILE)).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(here.stops(ENDS_WITHIN));
    }

    #[test]
    fn who_could_not_be_told_is_said() {
        let of = |status: u16, body: Value| all_told(&Response::json(&body).with_status(status));
        assert_eq!((of(200, json!({})), of(200, json!({ "github_failed": [] }))), (Ok(()), Ok(())));
        assert_eq!(of(200, json!({ "github_failed": ["acme: not found", "beta: no"] })), Err("acme: not found; beta: no".into()));
        assert!(of(500, json!({})).is_err());
    }

    /// What it asks of others: redirects followed or given back, a stand-in asked under its own name, and what breaks said.
    #[test]
    fn what_it_asks_is_asked_as_said() {
        let ok = |more: &[u8]| [&b"HTTP/1.1 200 OK\r\nconnection: close\r\n"[..], more].concat();
        let http = Asks::new();
        let (url, heard) = talks(vec![ok(b"x-plain: a\r\nx-not: \xff\r\ncontent-length: 2\r\n\r\nhi"), ok(b"content-length: 0\r\n\r\n")]);
        let r = Asks::asks(&http.0, &url, &Request::new("GET", &url).with_header("host", "named.test")).unwrap();
        assert!(r.body == b"hi" && r.header("x-plain") == Some("a") && r.header("x-not").is_none() && heard.recv().unwrap().contains("host: named.test"));
        Asks::asks(&http.0, &url, &Request::new("GET", "https://api.test/a").with_header("host", "named.test").with_header("x-a", "b")).unwrap();
        let asked = heard.recv().unwrap();
        assert!(!asked.contains("named.test") && asked.contains("x-a: b"), "{asked}");

        let (to, _to) = talks(vec![ok(b"content-length: 5\r\n\r\nthere")]);
        let on = || format!("HTTP/1.1 302 Found\r\nlocation: {to}/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").into_bytes();
        let (url, _url) = talks(vec![on(), on()]);
        let (mut stays, follows) = (Request::new("GET", &url), Request::new("GET", &url));
        stays.no_follow = true;
        assert_eq!((block_on(http.send(stays)).unwrap().status, block_on(http.send(follows)).unwrap().body), (302, b"there".to_vec()));

        let (url, _url) = talks(vec![ok(b"content-length: 9\r\n\r\ncut")]);
        assert!(block_on(http.send(Request::new("GET", &url))).is_err());
        assert!(block_on(http.send(Request::new("GET", &url).with_header("not a name", "x"))).is_err());
        // No room for a thread, and one that ended without a word.
        let full = beside(1 << 60, || {});
        assert!(full.as_ref().is_err_and(|e| e.contains("no room for another thread")));
        for (begun, why) in [(full, "no room"), (Ok(()), "broke off")] { let (_, its) = futures::channel::oneshot::channel::<Result<()>>(); assert!(block_on(said_by(begun, its)).unwrap_err().contains(why)) }
    }
}
