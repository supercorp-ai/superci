//! A control plane on this server: the same one that runs in a cloud, in the process that serves the team's dashboard
//! (`superci server`), for a CI that has no cloud account of its own. What it keeps is one file in the workspace's folder
//! (`records`); whether that file is there is what says whether there is a control plane here.
//!
//! Requests are answered side by side, as in AWS Lambda, each with what one before it cached (`Cache`); the store's writes
//! are atomic. One sweep at a time goes over the jobs: each minute, and as soon as something asks for one. What an answer
//! leaves for after it is done once it is sent. What breaks in one of these ends that one alone.
//!
//! It answers under `/control-plane` at the server's address. This server and the commands run beside it reach it on this computer
//! (`reached`): its public address may well lead nowhere from in here.
use std::cell::RefCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::executor::block_on;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use superci_core::io::{self, Clock, Http, Request, Response, Timer};
use superci_core::plane::{Cache, Config, ControlPlane};
use superci_core::runner_service::HOLD_MS;

use crate::dashboard::{lock, now_ms};
use crate::plane::Plane;
use crate::Result;

pub mod records;
use records::Records;

/// Where it is under the server's address.
pub const UNDER: &str = "/control-plane";
/// What the server says of itself to the commands run beside it (`Serves`), and the lock it holds while it runs.
const SERVES: &str = "server.json";
const LOCK: &str = ".server-runs";
/// How long a server waits for the one before it to end (a new container started as the old one is stopped).
const TAKES_OVER: Duration = Duration::from_secs(30);
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MINUTE: u64 = 60_000;
/// How soon a sweep that failed is made again; and from when on one that has not ended is said to be stuck.
const AGAIN_MS: u64 = 10_000;
const STUCK_MS: u64 = 10 * MINUTE;
/// How many of the things answers left for after them are done at once, for each answer.
const LEFT_AT_ONCE: usize = 4;
/// The stack of each thread the control plane runs on. (One that runs out of it ends the whole program, not itself alone.
/// What is not used of it takes no memory.)
pub const STACK: usize = 16 << 20;
/// How long an answer to it may be: a long job's log.
const ANSWER_MOST: u64 = 64 << 20;
/// How long what is under way may go on once the server is asked to stop (Docker gives it ten seconds).
pub const ENDS_WITHIN: Duration = Duration::from_secs(8);

/// Where a server's control plane is (or would be): its public address, and where it is reached on this computer.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Serves { pub at: String, pub listens: String }

impl Serves {
    /// This control plane, as the dashboard and the commands know it.
    pub fn plane(&self, plane_id: &str) -> Plane { Plane::Server { url: self.at.clone(), plane_id: plane_id.into(), label: "superci".into(), listens: self.listens.clone() } }
}

// ---- Reached on this computer

/// Each control plane here that this program knows: its address, where that is reached on this computer, and its folder.
static REACHED: Mutex<Vec<(String, String, PathBuf)>> = Mutex::new(vec![]);

/// From here on, what this program asks of that address is asked on this computer, and its settings are in that folder.
pub fn reaches(at: &str, listens: &str, dir: &Path) {
    let mut all = lock(&REACHED);
    all.retain(|(a, ..)| a != at);
    all.push((at.into(), listens.into(), dir.into()));
}
/// An address, or where it is reached on this computer.
pub fn reached(url: &str) -> String {
    let under = |at: &str| url.strip_prefix(at).filter(|rest| rest.is_empty() || rest.starts_with(['/', '?'])).map(str::to_string);
    lock(&REACHED).iter().find_map(|(at, listens, _)| under(at).map(|rest| format!("{listens}{rest}"))).unwrap_or_else(|| url.to_string())
}

/// The folder of one of those.
fn folder(at: &str) -> Result<PathBuf> { lock(&REACHED).iter().find(|(a, ..)| a == at).map(|(.., dir)| dir.clone()).ok_or_else(|| format!("The control plane at {at} is not in this folder.")) }

// ---- Its settings, written where it keeps them

pub fn put(at: &str, name: &str, value: Option<&str>) -> Result<()> { folder(at).and_then(|dir| Records::open(&dir)).and_then(|r| r.set(name, value)) }
pub fn names(at: &str) -> Vec<String> { folder(at).and_then(|dir| Records::open(&dir)).and_then(|r| r.settings()).unwrap_or_default().into_iter().map(|(name, _)| name).collect() }
/// Takes away those of its settings that are no use any more.
pub fn forgets<I: Iterator<Item = String>>(at: &str, which: impl FnOnce(Vec<String>) -> I) { which(names(at)).for_each(|name| { let _ = put(at, &name, None); }) }
/// A whole copy of all it keeps, made while it runs.
pub fn backup(at: &str, to: &Path) -> Result<()> { folder(at).and_then(|dir| Records::open(&dir)).and_then(|r| r.copy_to(to)) }

// ---- The server of a folder

/// The server this program is: its folder, where it is, and the control plane that runs in it, if there is one.
struct Runs { dir: PathBuf, serves: Serves, here: Mutex<Option<Arc<Here>>>, looking: Mutex<()>, seen: Mutex<Which>, _only: std::fs::File }
/// Which file its records are in (`Records::which`).
type Which = Option<(u64, Option<std::time::SystemTime>)>;
static RUNS: OnceLock<Runs> = OnceLock::new();

/// This program serves that folder from here on: what is in it is started. Another server that serves it already is waited
/// for (the one this takes the place of); where that goes on and there is a control plane, this one does not start, for two
/// would each do every job. (Without one it starts all the same, and sets none up.)
pub fn begins(dir: &Path, serves: Serves) -> Result<()> {
    let at = dir.join(LOCK);
    let only = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&at).map_err(|e| format!("{} cannot be written: {e}", at.display()))?;
    let until = Instant::now() + if Records::are_in(dir) { TAKES_OVER } else { Duration::ZERO };
    let held = loop { match only.try_lock() { Ok(()) => break None, Err(e) if Instant::now() > until => break Some(e), Err(_) => std::thread::sleep(Duration::from_millis(200)) } };
    match held {
        None => {}
        Some(_) if !Records::are_in(dir) => return Ok(()),
        Some(why) => return Err(not_ours(dir, why)),
    }
    std::fs::write(dir.join(SERVES), json!(serves).to_string()).map_err(|e| format!("{} cannot be written: {e}", dir.join(SERVES).display()))?;
    reaches(&serves.at, &serves.listens, dir);
    let _ = RUNS.set(Runs { dir: dir.into(), serves, here: Mutex::default(), looking: Mutex::default(), seen: Mutex::default(), _only: only });
    looks().map(|_| ())
}

/// Why a folder with a control plane in it is not served by this program.
fn not_ours(dir: &Path, why: std::fs::TryLockError) -> String {
    match why {
        std::fs::TryLockError::WouldBlock => format!("Another server runs the control plane in {} already. Stop that one first.", dir.display()),
        std::fs::TryLockError::Error(e) => format!("{} cannot be locked: {e}. A control plane needs a disk of this computer's own, not one shared over a network.", dir.join(LOCK).display()),
    }
}

/// The server that serves this folder now, where a control plane can be: none while none does.
pub fn serves(dir: &Path) -> Option<Serves> {
    let only = std::fs::OpenOptions::new().write(true).open(dir.join(LOCK)).ok()?;
    if only.try_lock().is_ok() { return None }
    serde_json::from_slice(&std::fs::read(dir.join(SERVES)).ok()?).ok()
}

/// The control plane that runs in this server.
pub fn running() -> Option<Arc<Here>> { RUNS.get().and_then(|r| lock(&r.here).clone()) }

/// Whether one was made or deleted since the last look, or both.
pub fn changed() -> bool { RUNS.get().is_some_and(|r| Records::which(&r.dir) != *lock(&r.seen)) }

/// Starts the control plane that is in the folder, and stops one that is not there any more (a command made or deleted
/// it). Which there is now.
pub fn looks() -> Result<Option<Plane>> {
    let Some(r) = RUNS.get() else { return Ok(None) };
    let _one = lock(&r.looking);
    // (Which file, before it is read: one made anew meanwhile is looked at again.)
    let which = Records::which(&r.dir);
    // (Another file in its place, as a copy put back: the one that runs ends first, so that what it wrote last goes into
    // its own file and not into that one.)
    let ends = |h: &Here| { *lock(&r.here) = None; h.stops(ENDS_WITHIN); };
    if let Some(was) = running().filter(|h| h.file != which) { ends(&was) }
    let now = running();
    let there = Records::are_in(&r.dir).then(|| Records::open(&r.dir).and_then(|x| x.about("plane_id").map_err(|e| x.broken().map_or(e, |b| instead(&b))))).transpose();
    // (One that cannot be read, or started, is looked at again with the rest of the upkeep.)
    *lock(&r.seen) = which.filter(|_| !matches!(there, Ok(Some(None))));
    let there = there?.flatten();
    if let Some(was) = now.as_ref().filter(|h| there.as_ref() != Some(&h.plane_id)) { ends(was) }
    match (there, now) {
        (None, _) => Ok(None),
        (Some(id), Some(h)) if h.plane_id == id => Ok(Some(h.plane())),
        (Some(_), _) => {
            let h = Here::start(&r.dir, &r.serves)?;
            let plane = h.plane();
            *lock(&r.here) = Some(h);
            Ok(Some(plane))
        }
    }
}

/// Sets one up in the folder of a server that runs, and waits until it answers.
pub fn makes(dir: &Path, step: &dyn Fn(usize)) -> Result<Plane> {
    let serves = serves(dir).ok_or("No server serves this workspace now: a control plane runs in one (`superci server --url=…`, or its container).")?;
    step(0);
    let plane = serves.plane(&make(dir)?);
    reaches(&serves.at, &serves.listens, dir);
    step(1);
    looks()?;
    // (A server beside this program looks every second.)
    answers_within(&plane, Duration::from_secs(60)).map(|()| plane)
}

fn answers_within(plane: &Plane, long: Duration) -> Result<()> {
    let until = Instant::now() + long;
    loop {
        if crate::cloudflare::health(plane.url()).is_some_and(|h| h["plane"] == plane.plane_id()) { return Ok(()) }
        if Instant::now() > until { return Err("The server did not start it within a minute: its log says why.".into()) }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Takes one away with all it kept.
pub fn takes_away(at: &str) -> Result<()> {
    let dir = folder(at)?;
    if let Some(r) = RUNS.get().filter(|r| r.dir == dir) {
        let _one = lock(&r.looking);
        if let Some(h) = lock(&r.here).take() { h.stops(ENDS_WITHIN); }
        return unmake(&dir)
    }
    unmake(&dir)
}

// ---- Its files

/// What to do about one that is damaged.
fn instead(broken: &str) -> String { format!("{broken}. Put a copy of it in its place (`superci planes backup` makes them).") }

/// Which version used them last, said otherwise (for the tests of an update).
#[doc(hidden)]
pub fn was_version(dir: &Path, version: &str) -> Result<()> { Records::open(dir).and_then(|r| r.note("version", version)) }

/// A new one in this folder (or the one that is there): its id. The server on the folder starts it.
fn make(dir: &Path) -> Result<String> {
    let records = Records::make(dir)?;
    if let Some(id) = records.about("plane_id")? { return Ok(id) }
    let id = crate::cloudflare::new_plane_id();
    records.note("plane_id", &id)?;
    Ok(id)
}

fn unmake(dir: &Path) -> Result<()> {
    let its = |n: &str| n.starts_with("plane") && (n.ends_with(".db") || n.ends_with(".db-wal") || n.ends_with(".db-shm") || n.ends_with(".tmp"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(its)).collect();
    // (The one that says it is there last: broken off before that, it is taken away again.)
    files.sort_by_key(|p| p.ends_with(records::FILE));
    files.iter().try_for_each(|f| std::fs::remove_file(f).map_err(|e| format!("{} could not be removed: {e}", f.display())))
}

// ---- Running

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
        let agent = |redirects: u32| ureq::Agent::config_builder().http_status_as_error(false).max_redirects(redirects).timeout_global(Some(Duration::from_secs(25))).max_idle_connections(64).max_idle_connections_per_host(16).build().into();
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
        let begun = beside(SMALL, move || { let _ = done.send(Asks::asks(&agent, &crate::aws::stand_in(&r.url), &r)); });
        said_by(begun, answer).await
    }
}

struct Now;
impl Clock for Now { fn now_ms(&self) -> u64 { now_ms() } }

/// What an answer left for after it.
#[derive(Default)]
pub struct Left { url: String, what: Vec<String>, pub hold: bool }

/// The control plane that runs here.
pub struct Here {
    pub plane_id: String,
    serves: Serves,
    file: Which,
    records: Records,
    http: Asks,
    /// What earlier requests cached, for the next ones: one request has one of them to itself.
    caches: Mutex<Vec<Cache>>,
    /// When the next sweep is, at the latest.
    next: Mutex<u64>,
    wakes: Condvar,
    /// How many requests, sweeps and things left for later are under way.
    at_work: AtomicUsize,
    ends: AtomicBool,
    /// When the last sweep ended, and what is wrong since.
    swept_ms: AtomicU64,
    wrong: Mutex<Option<String>>,
    /// The address it had before, until GitHub and GitLab are told of this one.
    was_at: Mutex<Option<String>>,
    /// Another version ran here before this one: what it has beside it in other clouds is to be updated, and from when on
    /// that is tried.
    newer: Mutex<Option<u64>>,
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
        if due { *next = now + MINUTE }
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
    /// Starts the one in this folder. One from a newer SuperCI, or a damaged file, is not started, and why is said.
    fn start(dir: &Path, serves: &Serves) -> Result<Arc<Here>> {
        let file = Records::which(dir);
        let records = Records::open(dir)?;
        if let Some(broken) = records.broken() { return Err(instead(&broken)) }
        let plane_id = records.about("plane_id")?.ok_or_else(|| format!("{} has no control plane in it", dir.join(records::FILE).display()))?;
        let newer = kept_before(dir, &records).and_then(|()| records.about("to_update"))?.is_some_and(|v| !v.is_empty()).then(now_ms);
        // (What the sweep goes by until the first request says it.)
        let was_at = block_on(io::put_json(&records, "plane_url", &serves.at)).and_then(|()| records.about("at"))?.filter(|was| *was != serves.at);
        if was_at.is_none() { records.note("at", &serves.at)? }
        let here = Arc::new(Here { plane_id, serves: serves.clone(), file, records, http: Asks::new(), caches: Mutex::default(), next: Mutex::new(0), wakes: Condvar::new(), at_work: AtomicUsize::new(0), ends: AtomicBool::new(false),
            swept_ms: AtomicU64::new(now_ms()), wrong: Mutex::default(), was_at: Mutex::new(was_at), newer: Mutex::new(newer), heard: AtomicBool::new(false), unreached: Mutex::default() });
        // (Its signing key is made by one request, before any two could each make one.)
        std::thread::scope(|s| { let _ = std::thread::Builder::new().stack_size(STACK).spawn_scoped(s, || here.answers(Request::new("GET", "/.well-known/jwks.json"))); });
        let sweeps = here.clone();
        beside(STACK, move || sweeps.sweeps()).map(|()| here)
    }

    pub fn plane(&self) -> Plane { self.serves.plane(&self.plane_id) }

    /// Its settings as they are now, whoever wrote them.
    fn config(&self, more: Option<(String, String)>) -> Result<Config> {
        let mut c = Config::new(self.plane_id.clone());
        c.read_settings(&self.records.settings()?.into_iter().chain(more).collect::<Vec<_>>());
        c.own_cloud = "server".into();
        c.public_url = Some(self.serves.at.clone());
        Ok(c)
    }

    /// Does something as the control plane, with a cache of its own. (One that broke leaves none.)
    fn does<T>(&self, more: Option<(String, String)>, what: impl AsyncFnOnce(&ControlPlane) -> T) -> Result<(T, Vec<String>)> {
        self.at_work.fetch_add(1, SeqCst);
        let _work = Work(&self.at_work);
        let config = self.config(more)?;
        let cache = lock(&self.caches).pop().unwrap_or_default();
        let timer = Of { here: self, later: RefCell::default() };
        let done = {
            let plane = ControlPlane { store: &self.records, http: &self.http, clock: &Now, timer: &timer, config: &config, cache: &cache, containers: None };
            catch_unwind(AssertUnwindSafe(|| block_on(what(&plane)))).map_err(|_| "something broke (the log says what)".to_string())?
        };
        lock(&self.caches).push(cache);
        Ok((done, timer.later.into_inner()))
    }

    /// A request answered: its path is the control plane's own (`/webhook`). What is left for after the answer is for
    /// `goes_on`, once that is sent.
    pub fn answers(&self, mut r: Request) -> (Response, Left) {
        if self.ends.load(SeqCst) { return (Response::text(503, "The control plane is stopping. Try again in a moment.").with_header("retry-after", "10"), Left::default()) }
        // (Only the path and what follows it count: where it is, it knows itself.)
        r.url = format!("http://local{}", r.url);
        let url = r.url.clone();
        match self.does(None, async |p| p.handle(r).await) {
            Ok((answer, what)) => { let hold = answer.header("x-superci-hold").is_some(); (answer, Left { url, what, hold }) }
            Err(e) => { eprintln!("The control plane could not answer {}: {e}", url.split('?').next().unwrap_or_default().trim_start_matches("http://local")); (Response::text(500, &e), Left::default()) }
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
                    let left = next.saturating_sub(now_ms());
                    if left == 0 { break }
                    // (A clock set back is no reason to wait longer than a minute.)
                    next = self.wakes.wait_timeout(next, Duration::from_millis(left.min(MINUTE))).unwrap_or_else(std::sync::PoisonError::into_inner).0;
                    if *next > now_ms() + MINUTE { *next = now_ms() + MINUTE }
                }
                *next = now_ms() + MINUTE;
            }
            self.sweep();
        }
    }

    fn sweep(&self) {
        self.tells_where();
        let swept = self.does(None, async |p| p.alarm().await).and_then(|(done, left)| { self.goes_on(Left { url: "http://local/".into(), what: left, hold: false }); done })
            .and_then(|()| self.records.note("swept_ms", &now_ms().to_string()));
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
        }).and_then(|(done, _)| done).and_then(|()| self.records.note("at", &self.serves.at));
        match told {
            Ok(()) => { *lock(&self.was_at) = None; println!("The control plane was at {was} and is at {} now: GitHub and GitLab send its jobs there. Your own computers join again, and AWS is connected again, if you have those.", self.serves.at) }
            Err(e) => eprintln!("The control plane is at {} now, and GitHub or GitLab could not be told yet: {e}", self.serves.at),
        }
    }

    // ---- What the server asks of it now and then

    /// Whether what it has in other clouds (launchers, roles) is to be updated now: after the first start of another
    /// version, and again ten minutes after a try that did not end well (`is_updated`: this one did, or was `refused` and why).
    pub fn is_newer(&self) -> bool { lock(&self.newer).as_mut().filter(|at| now_ms() >= **at).map(|at| *at = now_ms() + 10 * MINUTE).is_some() }
    pub fn is_updated(&self, refused: Option<String>) {
        if let Some(why) = refused { println!("What the control plane has with providers is not updated yet ({why}). It is tried again."); return }
        *lock(&self.newer) = None;
        if let Err(e) = self.records.note("to_update", "") { eprintln!("The control plane: {e}") }
    }

    /// Something from another network was answered: its address leads here.
    pub fn is_heard(&self) { if !self.heard.swap(true, SeqCst) { *lock(&self.unreached) = None } }
    /// Looks whether its public address leads here, until something came from outside. (From some networks a server cannot
    /// reach its own address, and others can: it is said as what it is, a look from here.)
    pub fn looks_for_itself(&self) {
        if self.heard.load(SeqCst) { return }
        let asked = format!("{}/health", self.serves.at);
        let found = Asks::asks(&self.http.1, &asked, &Request::new("GET", &asked));
        let here = found.as_ref().is_ok_and(|r| serde_json::from_slice::<Value>(&r.body).is_ok_and(|v| v["plane"] == self.plane_id.as_str()));
        let why = match found { Ok(_) if here => None, Ok(r) => Some(format!("it answered {} and not as this control plane", r.status)), Err(_) => Some("nothing answered".to_string()) };
        let mut now = lock(&self.unreached);
        if let (Some(w), None) = (&why, &*now) { eprintln!("The control plane's address {} was asked from here, and {w}.", self.serves.at) }
        *now = why;
    }
    pub fn unreached(&self) -> Option<String> { lock(&self.unreached).as_ref().map(|w| format!("Nothing has come to the control plane from outside yet, and from this server its address {} does not lead here: {w}. GitHub and GitLab send jobs to that address: whatever takes https for this server passes on everything under it.", self.serves.at)) }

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

/// Before another version writes into them for the first time, its records are copied as they are, in the place of the copy
/// from the time before: whoever finds that the new version does not work for them can go back.
fn kept_before(dir: &Path, records: &Records) -> Result<()> {
    let was = records.about("version")?;
    if was.as_deref() == Some(VERSION) { return Ok(()) }
    // (Kept until it is done, whenever this server is started again.)
    if was.is_some() { records.note("to_update", VERSION)? }
    if let Some(was) = was.filter(|v| v.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))) {
        let (name, new) = (format!("plane-before-{VERSION}.db"), dir.join("plane-copy.tmp"));
        let _ = std::fs::remove_file(&new);
        // (No room for it is no reason not to start: it is said.)
        match records.copy_to(&new).and_then(|()| std::fs::rename(&new, dir.join(&name)).map_err(|e| e.to_string())) {
            Ok(()) => {
                for old in std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|f| f.file_name().to_str().is_some_and(|n| n.starts_with("plane-before-") && n != name)) { let _ = std::fs::remove_file(old.path()); }
                println!("SuperCI was {was} here and is {VERSION} now. What its control plane kept until now is copied to {}.", dir.join(name).display());
            }
            Err(e) => eprintln!("No copy of the control plane's records was made before this version uses them: {e}"),
        }
    }
    records.note("version", VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;
    use io::Store;

    struct Folder(PathBuf);
    impl Folder { fn new() -> Folder { let at = std::env::temp_dir().join(format!("superci-here-{}", superci_core::crypto::random_id(12))); std::fs::create_dir_all(&at).unwrap(); Folder(at) } }
    impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    fn at(url: &str) -> Serves { Serves { at: url.into(), listens: "http://127.0.0.1:9/control-plane".into() } }
    fn begun(f: &Folder, url: &str) -> Arc<Here> { make(&f.0).unwrap(); Here::start(&f.0, &at(url)).unwrap() }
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

    #[test]
    fn what_is_asked_of_its_address_is_asked_here() {
        let (one, two) = ("https://reached.test/control-plane", "https://reached.test/control-plane-2");
        reaches(one, "http://127.0.0.1:1/a", Path::new("/first"));
        reaches(one, "http://127.0.0.1:2/a", Path::new("/second"));
        for (asked, is) in [(one, "http://127.0.0.1:2/a"), ("https://reached.test/control-plane/health?x=1", "http://127.0.0.1:2/a/health?x=1"), ("https://reached.test/control-plane?x", "http://127.0.0.1:2/a?x"), (two, two), ("https://reached.test/", "https://reached.test/")] { assert_eq!(reached(asked), is) }
        assert_eq!(folder(one).unwrap(), Path::new("/second"));
        assert!(put(two, "A", None).unwrap_err().contains("is not in this folder") && backup(two, Path::new("/x")).is_err() && names(two).is_empty() && takes_away(two).is_err());
    }

    /// What goes wrong in a sweep is said until one goes well; one that never ends is said too.
    #[test]
    fn a_disk_that_takes_nothing_is_said_until_it_does() {
        let f = Folder::new();
        let here = begun(&f, "https://wrong.test/control-plane");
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
        here.swept_ms.store(now_ms() - STUCK_MS - 1, SeqCst);
        assert!(here.wrong().unwrap().contains("for ten minutes"));
        // Its records gone altogether: a request is answered that it could not be.
        db.execute_batch("DROP TABLE settings;").unwrap();
        let (r, left) = here.answers(Request::new("GET", "/health"));
        assert!(r.status == 500 && left.what.is_empty() && !left.hold);
        here.goes_on(Left { url: "http://local/".into(), what: vec!["a".into()], hold: false });
        assert!(here.stops(ENDS_WITHIN));
    }

    /// One that breaks midway takes nothing else with it, and what was left undone is said.
    #[test]
    fn what_breaks_in_it_breaks_nothing_else() {
        let f = Folder::new();
        let here = begun(&f, "https://breaks.test/control-plane");
        assert!(here.does(None, async |_| -> () { panic!("as a test") }).unwrap_err().contains("something broke"));
        assert!(until(|| here.at_work.load(SeqCst) == 0));
        here.goes_on(Left { url: "http://local/".into(), what: (0..9).map(|i| format!("nothing known {i}")).collect(), hold: false });
        assert_eq!(here.answers(Request::new("GET", "/health")).0.status, 200);
        here.holds(&Left::default());
        // Held no longer than until it stops; what is under way is waited for so long, and no longer.
        let holder = here.clone();
        let held = std::thread::spawn(move || { let began = Instant::now(); holder.holds(&Left { hold: true, ..Left::default() }); began.elapsed() });
        here.at_work.fetch_add(1, SeqCst);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!here.stops(Duration::from_millis(50)));
        here.at_work.fetch_sub(1, SeqCst);
        assert!(here.stops(ENDS_WITHIN) && held.join().unwrap() < Duration::from_secs(10));
        let (r, _) = here.answers(Request::new("GET", "/health"));
        assert_eq!((r.status, r.header("retry-after")), (503, Some("10")));
    }

    /// Woken before its time, or when its time is come; and a clock set back keeps nobody waiting.
    #[test]
    fn it_sweeps_when_it_is_asked_to() {
        let f = Folder::new();
        let here = begun(&f, "https://wakes.test/control-plane");
        let swept = || here.records.about("swept_ms").unwrap();
        assert!(until(|| swept().is_some() && here.at_work.load(SeqCst) == 0));
        *lock(&here.next) = now_ms() + 100 * MINUTE;
        let was = swept();
        let t = Of { here: &here, later: RefCell::default() };
        block_on(async { t.wake_in(5).await.unwrap(); t.pause(1).await; t.hold(1).await; });
        assert!(until(|| swept() != was));
        assert!(until(|| *lock(&here.next) > now_ms()) && !block_on(t.woken()));
        *lock(&here.next) = 0;
        assert!(block_on(t.woken()) && *lock(&here.next) > now_ms());
        // (Its clock was an hour and more ahead, and is right again.)
        *lock(&here.next) = now_ms() + 100 * MINUTE;
        assert!(until(|| { here.wakes.notify_all(); *lock(&here.next) <= now_ms() + MINUTE }));
        assert!(here.stops(ENDS_WITHIN));
    }

    /// Whether its address leads here is looked at from here, and is no matter once somebody came by it.
    #[test]
    fn an_address_that_leads_elsewhere_is_said_until_somebody_comes_by_it() {
        let f = Folder::new();
        let id = make(&f.0).unwrap();
        let url = somebody(vec![format!(r#"{{"plane":"{id}"}}"#), r#"{"plane":"another"}"#.into(), "a page".into()]);
        let here = Here::start(&f.0, &at(&url)).unwrap();
        here.looks_for_itself();
        assert_eq!(here.unreached(), None);
        for why in ["it answered 200 and not as this control plane", "it answered 200 and not as this control plane", "nothing answered"] { here.looks_for_itself(); assert!(here.unreached().unwrap().contains(why), "{why}: {:?}", here.unreached()) }
        here.is_heard();
        here.looks_for_itself();
        here.is_heard();
        assert_eq!(here.unreached(), None);
        assert!(here.stops(ENDS_WITHIN));
    }

    /// Another version's first start: a copy of what was there, once; and what it has elsewhere updated until that is done,
    /// however often the server is started meanwhile.
    #[test]
    fn another_version_copies_what_was_there_and_updates_until_that_is_done() {
        let f = Folder::new();
        let url = "https://version.test/control-plane";
        let here = begun(&f, url);
        assert!(!here.is_newer() && here.stops(ENDS_WITHIN));
        was_version(&f.0, "0.0.1").unwrap();
        for _ in 0..2 {
            let here = Here::start(&f.0, &at(url)).unwrap();
            assert!(here.is_newer() && !here.is_newer() && here.stops(ENDS_WITHIN));
        }
        let here = Here::start(&f.0, &at(url)).unwrap();
        here.is_updated(Some("no sign-in".into()));
        assert_eq!(here.records.about("to_update").unwrap().as_deref(), Some(VERSION));
        here.is_updated(None);
        assert!(!here.is_newer() && here.stops(ENDS_WITHIN) && !Here::start(&f.0, &at(url)).unwrap().is_newer());
        let copy = f.0.join(format!("plane-before-{VERSION}.db"));
        assert_eq!(rusqlite::Connection::open(&copy).unwrap().query_row("SELECT value FROM about WHERE name = 'version'", [], |r| r.get::<_, String>(0)).unwrap(), "0.0.1");
        // No copy can be made: it starts all the same. (A version no version is named like is copied under no name of its.)
        std::fs::remove_file(&copy).unwrap();
        std::fs::create_dir(&copy).unwrap();
        for was in ["0.0.2", "../0"] { was_version(&f.0, was).unwrap(); assert!(Here::start(&f.0, &at(url)).unwrap().stops(ENDS_WITHIN)) }
        std::fs::remove_dir(&copy).unwrap();
        assert_eq!(unmake(&f.0), Ok(()));
        assert!(!Records::are_in(&f.0) && Here::start(&f.0, &at(url)).is_err());
    }

    /// With no control plane named in it, or one taken away while it is looked for: nothing starts.
    #[test]
    fn a_file_with_no_control_plane_in_it_is_none() {
        let f = Folder::new();
        Records::make(&f.0).unwrap();
        assert!(Here::start(&f.0, &at("https://none.test/control-plane")).err().unwrap().contains("has no control plane in it"));
        assert_eq!((serves(&f.0).is_none(), running().is_none(), changed(), looks().unwrap().is_none()), (true, true, false, true));
        assert!(makes(&f.0, &|_| {}).unwrap_err().contains("No server serves this workspace now"));
        // One moved elsewhere tells nobody that its address is another now.
        let g = Folder::new();
        let here = begun(&g, "https://was.test/control-plane");
        block_on(here.records.put("moved_to", "https://other.test".into())).unwrap();
        assert!(here.stops(ENDS_WITHIN));
        let here = Here::start(&g.0, &at("https://is.test/control-plane")).unwrap();
        assert!(until(|| lock(&here.was_at).is_none()) && here.records.about("at").unwrap().as_deref() == Some("https://is.test/control-plane"));
        assert!(here.stops(ENDS_WITHIN));
    }

    /// A whole life of one in this program: another serves the folder, this one does; one made, made anew, stopped by its
    /// file's end, taken away. (The only test here that serves: a program serves one folder.)
    /// (Elsewhere a file that is open cannot be replaced.)
    #[cfg(unix)]
    #[test]
    fn a_server_runs_what_is_in_its_folder() {
        let f = Folder::new();
        let serves_at = |url: &str| Serves { at: url.into(), listens: url.into() };
        // Locked by another that says nothing of itself, and with no control plane there: this one starts, and sets none up.
        let other = std::fs::File::create(f.0.join(LOCK)).unwrap();
        assert!(serves(&f.0).is_none());
        other.lock().unwrap();
        assert!(serves(&f.0).is_none());
        begins(&f.0, serves_at("http://127.0.0.1:9")).unwrap();
        assert!(RUNS.get().is_none());
        other.unlock().unwrap();
        // Where nothing can be written, none begins.
        assert!(begins(&f.0.join("no-folder"), serves_at("http://127.0.0.1:9")).unwrap_err().contains("cannot be written"));
        std::fs::create_dir(f.0.join(SERVES)).unwrap();
        assert!(begins(&f.0, serves_at("http://127.0.0.1:9")).unwrap_err().contains(SERVES));
        std::fs::remove_dir(f.0.join(SERVES)).unwrap();

        // (Whoever listens there says what the one that runs is.)
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for s in l.incoming() {
            use std::io::{Read, Write};
            let mut s = s.unwrap();
            let _ = s.read(&mut [0; 4096]);
            let said = running().map_or("none".to_string(), |h| h.answers(Request::new("GET", "/health")).0.body_text());
            let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}", said.len()).as_bytes());
        });
        begins(&f.0, serves_at(&url)).unwrap();
        assert!(running().is_none() && !changed() && serves(&f.0).is_some_and(|s| s.at == url));
        // A file with nothing in it yet is looked at until there is.
        std::fs::write(f.0.join(records::FILE), "").unwrap();
        assert!(changed() && looks().unwrap().is_none() && changed());
        let steps = RefCell::new(vec![]);
        let plane = makes(&f.0, &|n| steps.borrow_mut().push(n)).unwrap();
        assert_eq!((running().unwrap().plane_id.as_str(), changed(), steps.take()), (plane.plane_id(), false, vec![0, 1]));
        assert_eq!(makes(&f.0, &|_| {}).unwrap().plane_id(), plane.plane_id());
        // A copy put back while it runs: from then on it is the copy that is used, and nothing written since comes into it.
        let (first, copy) = (running().unwrap(), f.0.join("copy.db"));
        block_on(first.records.put("job:1", "a".into())).unwrap();
        backup(&url, &copy).unwrap();
        block_on(first.records.put("job:2", "b".into())).unwrap();
        std::fs::rename(&copy, f.0.join(records::FILE)).unwrap();
        assert!(changed() && looks().unwrap().is_some_and(|p| p.plane_id() == plane.plane_id()) && !changed());
        let now = running().unwrap();
        assert!(first.ends.load(SeqCst) && !Arc::ptr_eq(&first, &now));
        assert_eq!(block_on(now.records.list("job:")).unwrap(), [("job:1".to_string(), "a".to_string())]);
        assert!(now.records.broken().is_none());
        drop((first, now));
        // Another one in the very same file, as where a new file is given the number of the one deleted just before.
        let its = |id: &str| { sql(&f, &format!("UPDATE about SET value = '{id}' WHERE name = 'plane_id';")); looks().unwrap().unwrap().plane_id().to_string() };
        assert_eq!((its("another"), running().unwrap().plane_id.as_str()), ("another".to_string(), "another"));
        assert_eq!(its(plane.plane_id()), plane.plane_id());
        // What is no use any more goes from its settings.
        for (name, value) in [("OLD_1", "a"), ("NAME", "Acme"), ("OLD_2", "b")] { put(&url, name, Some(value)).unwrap() }
        forgets(&url, |names| names.into_iter().filter(|n| n.starts_with("OLD_")));
        assert_eq!(names(&url), ["NAME"]);

        // Taken away here, with its files and no others.
        for left in ["plane.txt", "other.db"] { std::fs::write(f.0.join(left), "").unwrap() }
        for gone in ["plane-before-1.db", "plane-x.db-wal", "plane-x.db-shm", "plane-copy.tmp"] { std::fs::write(f.0.join(gone), "").unwrap() }
        let was = running().unwrap();
        takes_away(&url).unwrap();
        assert!(was.ends.load(SeqCst) && running().is_none());
        let mut left: Vec<String> = std::fs::read_dir(&f.0).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, [LOCK, "other.db", "plane.txt", SERVES]);
        takes_away(&url).unwrap();

        // One that cannot be made, or started, is said.
        std::fs::create_dir(f.0.join(records::FILE)).unwrap();
        assert!(makes(&f.0, &|_| {}).unwrap_err().contains("cannot be written"));
        assert!(takes_away(&url).unwrap_err().contains("could not be removed"));
        std::fs::remove_dir(f.0.join(records::FILE)).unwrap();
        make(&f.0).unwrap();
        no_note(&f, "version");
        assert!(makes(&f.0, &|_| {}).unwrap_err().contains("no note of version") && running().is_none());
        assert!(answers_within(&Serves { at: "http://127.0.0.1:9".into(), listens: String::new() }.plane("p1"), Duration::from_millis(300)).unwrap_err().contains("did not start it"));
    }

    #[test]
    fn why_a_folder_is_not_served_here_is_said() {
        assert!(not_ours(Path::new("/f"), std::fs::TryLockError::WouldBlock).contains("Another server runs the control plane in /f already"));
        assert!(not_ours(Path::new("/f"), std::fs::TryLockError::Error(std::io::Error::other("no locks here"))).contains("cannot be locked: no locks here. A control plane needs a disk"));
    }

    /// A start that its file stops midway is said as that, and none runs.
    #[test]
    fn a_start_its_file_stops_is_said() {
        let no = |f: &Folder, why: &str| { let e = Here::start(&f.0, &at("https://starts.test/control-plane")).err().unwrap(); assert!(e.contains(why), "{e}") };
        let f = Folder::new();
        make(&f.0).unwrap();
        for name in ["version", "at"] { no_note(&f, name); no(&f, &format!("no note of {name}")) }
        was_version(&f.0, "0.0.1").unwrap();
        no_note(&f, "to_update");
        no(&f, "no note of to_update");
        sql(&f, "DROP TRIGGER no; CREATE TRIGGER no BEFORE INSERT ON records BEGIN SELECT RAISE(ABORT, 'no record'); END;");
        no(&f, "no record");
        sql(&f, "DROP TABLE about;");
        no(&f, "no such table");
        assert!(kept_before(&f.0, &Records::open(&f.0).unwrap()).is_err() && make(&f.0).unwrap_err().contains("no such table"));
        let g = Folder::new();
        Records::make(&g.0).unwrap();
        no_note(&g, "plane_id");
        assert!(make(&g.0).unwrap_err().contains("no note of plane_id"));
        // One damaged in what it keeps, while what it is called can still be read.
        let h = Folder::new();
        make(&h.0).unwrap();
        let records = Records::open(&h.0).unwrap();
        block_on(records.put_many((0..3_000).map(|i| (format!("job:{i:06}"), "x".repeat(200), None)).collect())).unwrap();
        records.settles().unwrap();
        drop(records);
        let file = h.0.join(records::FILE);
        let mut bytes = std::fs::read(&file).unwrap();
        let half = bytes.len() / 2;
        bytes[half..half + 20_000].fill(0xAA);
        std::fs::write(&file, bytes).unwrap();
        no(&h, "Put a copy of it in its place");
    }

    /// What it notes of itself and cannot is said, and it goes on.
    #[test]
    fn what_it_cannot_note_stops_nothing() {
        let f = Folder::new();
        let here = begun(&f, "https://notes.test/control-plane");
        assert!(until(|| here.records.about("swept_ms").unwrap().is_some() && here.at_work.load(SeqCst) == 0));
        no_note(&f, "to_update");
        here.is_updated(None);
        // One that waits beside another that took its place tells nobody where it is; nor does one that cannot tell which it is.
        let told = || { *lock(&here.was_at) = Some("https://before.test".into()); here.tells_where(); lock(&here.was_at).is_none() };
        block_on(here.records.put("standby", "1".into())).unwrap();
        assert!(told());
        // What was left for later, and is no record any more.
        block_on(here.records.put("route:bad", "{".into())).unwrap();
        here.goes_on(Left { url: "http://local/".into(), what: vec!["route bad".into()], hold: false });
        sql(&f, "ALTER TABLE records RENAME TO gone;");
        assert!(!told());
        // (Its last words cannot be put into its one file now: they stay beside it.)
        here.records.write(|c| c.execute_batch("BEGIN IMMEDIATE")).unwrap();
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
