//! A team's own server: the dashboard at an address of the team's (`superci server --url=https://ci.acme.dev`), on a
//! computer that is always on. People sign in to it with GitHub, GitLab or Tailscale, and each does there what their role
//! says; their own computers join it, and work as them.
//!
//! What it looks after is one workspace, as its folder has it. Who the CI's people are and what each may do is kept by its
//! control plane (`superci_core::people`), which this server asks with a key of its own, for each person as that person.
//! Here are the ways in (`ways`), who is signed in and how that was set up (`kept`), what is done while nobody looks
//! (`upkeep`), and the pages around the dashboard's (`pages`).
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use superci_core::crypto::{b64url, random_token, safe_eq};
use superci_core::github;
use superci_core::io::Response;
use superci_core::people::{Person, Role};

use crate::aws::Blocking;
use crate::cloudflare::plane_send;
use crate::dashboard::{lock, now_ms, Board, Dashboard, Req};
use crate::people::Found;
use crate::place::{self, Words};
use crate::plane_here::{self, Here, Serves};
use crate::plane::Plane;
use crate::store::Store;
use crate::view::{self, PlaneView};
use crate::wire::{self, Asked};
use crate::{asking, Result};

mod kept;
mod pages;
#[cfg(test)]
mod parts;
mod room;
mod upkeep;
mod ways;

use kept::{GitLab, Setup, State};
use room::Room;
use pages::Ci;
use ways::Came;

/// Where it listens unless told: this computer alone, so that a program here (Caddy, Tailscale) passes on what others ask.
pub const LISTENS: &str = "127.0.0.1:8977";
const SETUP: &str = "team.json";
const STATE: &str = "team-state.json";

const MINUTE: u64 = 60_000;
/// How long the link that begins set-up is good, and whoever opened it sets up; and how long someone has to sign in there
/// and come back.
const SET_UP_MS: u64 = 60 * MINUTE;
const COMES_BACK_MS: u64 = 10 * MINUTE;
/// How long somebody's pages are kept ready after they last asked for one.
const IDLE_MS: u64 = 30 * MINUTE;
/// How old what is known of the CI's people may be to draw a page by, and to do something by; and to go by at all, while
/// its control plane does not answer.
const LOOKS_MS: u64 = MINUTE;
const DOES_MS: u64 = 1_500;
const STANDS_MS: u64 = 24 * 60 * MINUTE;
/// How long a request may take to arrive, and how much somebody who is not signed in may send (so that strangers hold little
/// of its memory). How many are answered at once: `room`.
const ARRIVES: Duration = Duration::from_secs(15);
const STRANGERS_MOST: usize = 64 * 1024;
/// How much somebody may send the control plane here (GitHub's longest event is 25 MB), and how many may send it more than
/// what nearly all do, at once.
const EVENT_MOST: usize = 25 * 1024 * 1024;
const EVENT_LONG: usize = 1024 * 1024;
const LONG_AT_ONCE: usize = 4;
const LONG_WAITS: Duration = Duration::from_secs(5);

/// Why the CI's control plane does not go along.
enum Trouble {
    /// It is from before it kept people.
    Old,
    /// It does not take this server's key any more.
    Refused,
    /// It does not answer, or not yet.
    Quiet(String),
}

/// Setting up: the link that begins it, and the browser that does it, each with until when.
#[derive(Default)]
struct SettingUp { link: Option<(String, u64)>, by: Option<(String, u64)> }

/// A sign-in on its way, kept by the browser that makes it (nobody else can then use what it comes back with): what is to
/// come back with it, what it is, where it goes on to; what GitHub or GitLab was given of `verifier`, and which GitHub makes
/// an App.
#[derive(Serialize, Deserialize)]
struct Going { state: String, what: String, next: String, until_ms: u64, #[serde(default)] verifier: Option<String>, #[serde(default)] host: Option<String> }

/// Nobody can sign in yet: how whoever runs the server goes on.
fn not_set_up(status: u16, first: &str) -> Response {
    pages::said(status, "This dashboard is not set up yet", &format!("{first}Its server printed a link to set it up with. The link works once, and set-up ends after an hour without use. Start the server again for another link. With Docker: <code>docker compose restart superci</code>, then <code>docker compose logs superci</code>."), None)
}

/// Whoever asks.
enum Who {
    Nobody,
    /// Someone who was signed in and is not one of the CI's people any more.
    Gone,
    /// It is not known who the CI's people are: its control plane does not say.
    Unknown,
    /// Whoever sets this server up, before anybody can sign in to it.
    SettingUp,
    One(asking::Person),
}

pub struct Team {
    /// Where people open it, and what a browser there calls it by (`ci.acme.dev`).
    at: String,
    host: String,
    /// Whether this computer alone reaches it.
    alone: bool,
    store: Store,
    /// The workspace as this server itself looks after it. Whoever sets it up has this one; each person has one beside it.
    first: Board,
    boards: Mutex<HashMap<String, (Board, u64)>>,
    setup: Mutex<Setup>,
    state: Mutex<State>,
    setting_up: Mutex<SettingUp>,
    /// Which control plane it looks after, and why that does not go along, if so.
    plane: Mutex<Option<Plane>>,
    trouble: Mutex<Option<Trouble>>,
    /// Held by whoever makes or renews its key; and by whoever reads the CI's people, or lets one in or out (with when
    /// reading them last failed).
    keying: Mutex<()>,
    reading: Mutex<u64>,
    /// Held by whoever asks GitLab who is still in the group: it takes what it is asked with once.
    asking_gitlab: Mutex<()>,
    /// Whether the control plane was told where this dashboard is.
    told: AtomicBool,
    /// What an Admin is to know: GitHub or GitLab does not say who is still there.
    not_said: Mutex<Option<String>>,
    /// And that what this server keeps cannot be written, as long as it is so.
    not_kept: Mutex<Option<String>>,
    /// Why the control plane that is in its folder does not run, if so.
    not_here: Mutex<Option<String>>,
    /// When its address was last looked at from here.
    looked_out: std::sync::atomic::AtomicU64,
    /// People's pictures, by where each is.
    pictures: Mutex<HashMap<String, (u64, Option<(String, Vec<u8>)>)>>,
}

/// Serves a workspace's dashboard to its team, at `url`, until this program is stopped; and the CI's control plane, where
/// it is on this server (`plane_here`): for GitHub, GitLab and runners at `public`, another address that leads here, where
/// people open the dashboard at one the internet does not reach.
pub fn serve(d: Dashboard, url: &str, public: Option<&str>, listen: &str) -> Result<()> {
    let (at, host) = address(url)?;
    let public = match public { Some(p) => address(p)?.0, None => at.clone() };
    let to = listens_at(listen)?;
    let listener = TcpListener::bind(to).map_err(|e| format!("Nothing can listen on {to} here: {e}. (Another address: --listen=ADDR:PORT)"))?;
    let listener: &'static TcpListener = Box::leak(Box::new(listener));
    begins_in(&d, Serves { at: format!("{public}{}", plane_here::UNDER), listens: format!("http://{}{}", on_itself(listener.local_addr().unwrap_or(to)), plane_here::UNDER) })?;
    let team: &'static Team = Box::leak(Box::new(Team::new(d, at, host, to.ip().is_loopback())?));
    place::at(team);
    println!("SuperCI for your team, at {} (listening on {}).", team.at, listener.local_addr().unwrap_or(to));
    if team.at.starts_with("http://") && !on_this_computer(&team.at) {
        println!("This address is not https: whoever is on the way to it can read what people sign in with. Give it one that is.");
    }
    stops_when_asked();
    // (Asked from the start: what starts asks the control plane here, if it is.)
    std::thread::spawn(move || team.listens(listener));
    team.looks_here();
    team.starts();
    loop {
        let next = Instant::now() + Duration::from_millis(upkeep::hour() / 240);
        // (A command beside this server made a control plane here, or deleted it: seen within a second.)
        loop {
            let left = next.saturating_duration_since(Instant::now());
            if left.is_zero() { break }
            std::thread::sleep(left.min(Duration::from_secs(1)));
            if plane_here::changed() { break }
        }
        // (One round that breaks, said in the log, is not the end of the others.)
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| team.upkeep()));
    }
}

/// The control plane in the folder this dashboard keeps its own in, if it keeps anything, is this server's.
fn begins_in(d: &Dashboard, serves: Serves) -> Result<()> { d.keeps_in().map_or(Ok(()), |store| store.make().and_then(|()| plane_here::begins(store.dir(), serves))) }

/// Where a program on this computer reaches what listens there.
fn on_itself(to: SocketAddr) -> SocketAddr {
    let ip = match to.ip() { IpAddr::V4(a) if a.is_unspecified() => std::net::Ipv4Addr::LOCALHOST.into(), IpAddr::V6(a) if a.is_unspecified() => std::net::Ipv6Addr::LOCALHOST.into(), a => a };
    SocketAddr::new(ip, to.port())
}

/// Ends when it is asked to (`systemctl stop`, `docker stop`): a container's first program is not ended by that unless it
/// says so itself. What it keeps is always whole: each file is written beside the one it then takes the place of. A control
/// plane here first ends what it is at (a machine being started, say), some seconds at the most; asked again, it ends at once.
fn stops_when_asked() {
    #[cfg(unix)]
    unsafe {
        static ASKED: AtomicBool = AtomicBool::new(false);
        extern "C" fn ends(_: libc::c_int) { if ASKED.swap(true, SeqCst) || !PLANE_HERE.load(SeqCst) { unsafe { libc::_exit(0) } } }
        std::thread::spawn(|| loop {
            std::thread::sleep(Duration::from_millis(50));
            if !ASKED.load(SeqCst) { continue }
            if plane_here::running().is_some_and(|h| !h.stops(plane_here::ENDS_WITHIN)) { println!("Stopped while the control plane was still at something: it goes on with that when it starts again.") }
            std::process::exit(0)
        });
        for asked in [libc::SIGTERM, libc::SIGINT] { libc::signal(asked, ends as extern "C" fn(libc::c_int) as libc::sighandler_t); }
    }
}

/// Whether a control plane runs here, for what may ask nothing else (see `stops_when_asked`).
static PLANE_HERE: AtomicBool = AtomicBool::new(false);

/// An address people open it at, as it is written everywhere, and its host as a browser says it.
fn address(url: &str) -> Result<(String, String)> {
    let not = |why: &str| format!("{url} is no address for a team's dashboard: {why}. Say one of its own, as --url=https://ci.acme.dev");
    let u = url::Url::parse(url.trim()).map_err(|_| not("it does not begin with https://"))?;
    if !["https", "http"].contains(&u.scheme()) { return Err(not("it does not begin with https://")) }
    if !["", "/"].contains(&u.path()) || u.query().is_some() || u.fragment().is_some() { return Err(not("something comes after its host")) }
    if !u.username().is_empty() || u.password().is_some() { return Err(not("a name or password is in it")) }
    let host = u.host_str().unwrap_or_default();
    let host = match u.port() { Some(p) => format!("{host}:{p}"), None => host.to_string() };
    Ok((format!("{}://{host}", u.scheme()), host))
}

/// Whether an address is this computer's own, which nobody is on the way to.
fn on_this_computer(at: &str) -> bool {
    match url::Url::parse(at).ok().as_ref().and_then(url::Url::host) { Some(url::Host::Domain(d)) => d == "localhost", Some(url::Host::Ipv4(a)) => a.is_loopback(), Some(url::Host::Ipv6(a)) => a.is_loopback(), None => false }
}

/// Where to listen: `127.0.0.1:8977`, `0.0.0.0:80`, or a port alone (on this computer alone).
fn listens_at(listen: &str) -> Result<SocketAddr> {
    let l = listen.trim();
    let whole = if l.bytes().all(|b| b.is_ascii_digit()) && !l.is_empty() { format!("127.0.0.1:{l}") } else { l.to_string() };
    whole.parse().map_err(|_| format!("{listen} is no address to listen on: say it as {LISTENS}, or 0.0.0.0:8977 for every one this computer has"))
}

thread_local!(/// What the sign-in whoever asks came with is called (`kept::id_of`): of the one request this thread answers.
    static LOOKS_FROM: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });

/// The network a connection is from. Empty where it is a private one's: a proxy's, which says whom it passes on, or that of
/// a computer beside this one.
fn network_at(peer: IpAddr) -> String { superci_core::io::network(&peer.to_string()) }

/// A place for one of that network; where that is not known, only all of them together are counted.
fn takes<'a>(room: &'a Room, from: &str) -> Option<Option<room::Place<'a>>> { if from.is_empty() { Some(None) } else { room.takes(from).map(Some) } }

/// Where a connection is from, as whoever passes a request on writes it: nowhere, where its network (`whom`) says nothing.
fn asked_from(whom: &str, peer: IpAddr) -> String { if whom.is_empty() { String::new() } else { peer.to_canonical().to_string() } }

/// The place a request takes that something passed on, once it says from where (`from`, empty until then): none is needed
/// by one who is signed in, nor where the connection has its network's already.
fn passes<'a>(room: &'a Room, from: &mut String, asked: &Asked, signed_in: bool) -> Option<Option<room::Place<'a>>> {
    if !from.is_empty() { return Some(None) }
    *from = asked.network();
    if signed_in { Some(None) } else { takes(room, from) }
}

/// The places a new connection takes: one of all, and one of its network's.
fn comes<'a>(room: &'a Room, from: &str) -> Option<(room::Place<'a>, Option<room::Place<'a>>)> { room.takes("").zip(takes(room, from)) }

/// Where someone goes on to: a page of this server's own, else its first.
fn on_to(next: &str) -> String {
    let fits = next.starts_with('/') && !next.starts_with("//") && next.len() < 500 && !next.contains('\\') && !next.chars().any(char::is_control) && !["/signin", "/setup/open"].iter().any(|p| next.starts_with(p));
    if fits { next.to_string() } else { "/".into() }
}

fn part(s: &str) -> String { url::form_urlencoded::byte_serialize(s.as_bytes()).collect() }
fn page(r: &Response) -> bool { r.header("content-type").is_some_and(|t| t.starts_with("text/html")) }
/// Why another of the same is not added.
fn already(with: &str) -> String { format!("People sign in with {} already. Remove that first, then add another", crate::people::with_name(with)) }
/// What a control plane said of a refusal.
fn why(v: &Value) -> String { v["error"].as_str().or(v.as_str()).unwrap_or("it did not say why").trim_end_matches('.').to_string() }

impl Team {
    fn new(mut d: Dashboard, at: String, host: String, alone: bool) -> Result<Team> {
        let store = d.keeps_in().ok_or("SuperCI keeps nothing on this computer (it has no home folder): say a folder in SUPERCI_HOME.")?;
        d.served_at(&at);
        let setup: Setup = store.beside(SETUP)?.unwrap_or_default();
        // (Who is signed in is no reason not to start: they sign in again.)
        let state: State = store.beside(STATE).unwrap_or_else(|e| { println!("{e}. Everybody signs in again."); None }).unwrap_or_default();
        d.asks_with(setup.key.as_ref().map(|k| (k.value.clone(), k.at.clone())));
        Ok(Team { at, host, alone, store, first: Board::new(d), boards: Mutex::default(), setup: Mutex::new(setup), state: Mutex::new(state), setting_up: Mutex::default(), plane: Mutex::default(), trouble: Mutex::default(),
            keying: Mutex::default(), reading: Mutex::default(), asking_gitlab: Mutex::default(), told: AtomicBool::new(false), not_said: Mutex::default(), not_kept: Mutex::default(), not_here: Mutex::default(), looked_out: Default::default(), pictures: Mutex::default() })
    }

    /// As it starts: its key, whom it knows, and, where nobody can sign in yet, the link that begins set-up.
    fn starts(&self) {
        self.its_key(true);
        let known = self.knows_people(0);
        let (ways, was) = { let s = lock(&self.setup); (s.ways(), s.url.clone()) };
        if ways.is_empty() || lock(&self.plane).is_none() || (known && !self.has_an_admin_but("")) { println!("Set it up here, within an hour (this link works once):\n\n  {}\n", self.sets_up()) }
        match &*lock(&self.trouble) {
            Some(Trouble::Old) => println!("Its control plane is from before it kept people: update it first."),
            Some(Trouble::Refused) => println!("Its control plane does not take this server's key."),
            Some(Trouble::Quiet(w)) => println!("Its control plane does not answer now: {w}."),
            None => {}
        }
        if !ways.is_empty() && was != self.at { println!("{}", self.moved_from(&was)) }
    }

    /// Said when people open it at another address than those they sign in with were told.
    fn moved_from(&self, was: &str) -> String {
        let s = lock(&self.setup);
        let github = s.github.as_ref().map(|g| format!("On GitHub, the App {} still sends people to {was}: change its callback URL to {}{}.", g.slug, self.at, ways::GITHUB_DONE));
        let gitlab = s.gitlab.as_ref().map(|g| format!("On {}, change the application's redirect URI to {}{}.", g.host, self.at, ways::GITLAB_DONE));
        [github, gitlab].into_iter().flatten().collect::<Vec<_>>().join(" ")
    }

    /// Whether anybody else than `id` is an Admin.
    fn has_an_admin_but(&self, id: &str) -> bool { lock(&self.state).people.as_ref().is_some_and(|k| k.people.iter().any(|p| p.role == Some(Role::Admin) && p.id != id)) }

    /// The control plane in this server's folder runs, and its dashboards know it.
    fn looks_here(&self) {
        let here = plane_here::looks();
        PLANE_HERE.store(plane_here::running().is_some(), SeqCst);
        match here {
            Ok(here) => {
                *lock(&self.not_here) = None;
                // (Deleted: this server's key to it is to nothing now, not to one that somebody else looks after.)
                let over = here.is_none() && lock(&self.setup).key.as_ref().is_some_and(|k| k.label.starts_with(Plane::ON_IT));
                if over { self.has_key(None) }
                self.first.with(|d| d.runs_here(here))
            }
            Err(e) => { if lock(&self.not_here).replace(e.clone()).as_ref() != Some(&e) { eprintln!("The control plane does not run: {e}") } }
        }
    }

    /// A new link to begin set-up with, in place of the one before it.
    fn sets_up(&self) -> String {
        let k = random_token(24);
        lock(&self.setting_up).link = Some((k.clone(), now_ms() + SET_UP_MS));
        format!("{}/setup?k={k}", self.at)
    }

    // ---- What is asked of the control plane, and what is kept here

    /// Something asked of the CI's control plane with this server's key: for itself, or for a person as them.
    fn asks(&self, method: &str, path: &str, body: &Value, who: Option<&str>) -> (u16, Value) {
        let Some(own) = lock(&self.setup).key.clone() else { return (503, json!({ "error": "This server has no key to the CI's control plane yet" })) };
        plane_send(method, &own.at, &match who { Some(id) => format!("{}|{id}", own.value), None => own.value.clone() }, path, body)
    }

    /// The CI's people as they were at most so long ago, read again if need be. Whether they are known: while the control
    /// plane does not answer, as they last were, for a day.
    fn knows_people(&self, most_ms: u64) -> bool {
        let old = || lock(&self.state).people.as_ref().map(|k| now_ms().saturating_sub(k.at_ms));
        let fits = || old().is_some_and(|age| age <= most_ms);
        if fits() { return true }
        // (One at a time: the others have what it read. One that just failed is not asked again at once.)
        let mut failed = lock(&self.reading);
        if !fits() && now_ms().saturating_sub(*failed) > 3_000 && !self.is_told_who() { *failed = now_ms() }
        old().is_some_and(|age| age <= STANDS_MS)
    }
    fn reads_people(&self) -> bool { let _one = lock(&self.reading); self.is_told_who() }

    /// Asks who they are, with `reading` held: nobody comes in or goes out by this server meanwhile, whom an answer on its
    /// way would not have yet.
    fn is_told_who(&self) -> bool {
        // (Nothing to ask with: why that is stays said, see `its_key`.)
        if lock(&self.setup).key.is_none() { return false }
        let trouble = match self.asks("GET", "/people", &Value::Null, None) {
            (200, v) => match serde_json::from_value::<Vec<Person>>(v["people"].clone()) {
                Ok(people) => {
                    let known = kept::Known { people, access: serde_json::from_value(v["access"].clone()).unwrap_or_default(), at_ms: now_ms() };
                    self.has_people(known);
                    None
                }
                Err(_) => Some(Trouble::Old),
            },
            (401, _) => Some(Trouble::Refused),
            (status @ (500.. | 429), v) => Some(Trouble::Quiet(format!("{} ({status})", why(&v)))),
            _ => Some(Trouble::Old),
        };
        let read = trouble.is_none();
        *lock(&self.trouble) = trouble;
        read
    }

    /// Keeps whom the control plane said the CI's people are. Whoever is out has nothing left here to come back with: let in
    /// again, they sign in again. (Written when something changed, and now and then: a day is counted from what is written.)
    fn has_people(&self, known: kept::Known) {
        let without_time = |k: &kept::Known| k.people.iter().map(|p| Person { last_ms: 0, ..p.clone() }).collect::<Vec<_>>();
        let mut s = lock(&self.state);
        let same = s.people.as_ref().is_some_and(|k| k.access == known.access && known.at_ms < s.written_ms + 10 * MINUTE && without_time(k) == without_time(&known));
        s.keeps_only(|id| known.people.iter().any(|p| p.id == id && p.role.is_some()));
        s.people = Some(known);
        if !same { self.keeps_state(&mut s) }
    }

    fn keeps_state(&self, s: &mut State) {
        s.written_ms = now_ms();
        let not = self.store.put_beside(STATE, s).err();
        if let Some(e) = &not { println!("{e}") }
        *lock(&self.not_kept) = not;
    }
    fn keeps_setup(&self, s: &Setup) -> Result<()> { self.store.put_beside(SETUP, s) }

    /// One of the CI's people, as last read.
    fn one(&self, id: &str) -> Option<Person> { lock(&self.state).people.as_ref().and_then(|k| k.people.iter().find(|p| p.id == id).cloned()) }

    /// What the CI is called.
    fn called(&self) -> String { Some(self.store.about().name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| "SuperCI".into()) }

    /// How far set-up is with the CI itself.
    fn ci(&self) -> Ci {
        let Some(plane) = lock(&self.plane).clone() else { return Ci::None };
        match &*lock(&self.trouble) {
            Some(Trouble::Old) => Ci::Old,
            Some(Trouble::Refused) => Ci::Quiet("it does not take this server's key".into()),
            Some(Trouble::Quiet(w)) => Ci::Quiet(w.clone()),
            None => Ci::There { called: self.called(), place: plane.place() },
        }
    }

    // ---- Who asks

    /// A cookie of this server's, as its browser holds it: under a name no other site near it can set.
    fn cookie(&self, what: &str) -> String { format!("{}superci-team{what}", if self.at.starts_with("https://") { "__Host-" } else { "" }) }
    /// Given to a browser, for so long (0: taken away).
    fn gives(&self, r: Response, what: &str, holds: &str, for_ms: u64) -> Response {
        r.with_header("set-cookie", &format!("{}={holds}; Path=/; Max-Age={}; HttpOnly; SameSite=Lax{}", self.cookie(what), for_ms / 1000, if self.at.starts_with("https://") { "; Secure" } else { "" }))
    }

    /// Whoever asks: by what their browser holds, as the control plane last said they may, at most so long ago.
    fn whoever(&self, asked: &Asked, local: bool, most_ms: u64) -> Who {
        let now = now_ms();
        let session = asked.cookie(&self.cookie("")).and_then(|held| lock(&self.state).who(held, now).cloned());
        let Some(session) = session else {
            let by = asked.cookie(&self.cookie("-setup"));
            // (Each use gives it its hour again: set-up waits for somebody at GitHub, or for a cloud.)
            let mut s = lock(&self.setting_up);
            let Some(until) = by.and_then(|by| s.by.as_mut().filter(|(held, until)| now < *until && safe_eq(held.as_bytes(), by.as_bytes())).map(|(_, until)| until)) else { return Who::Nobody };
            *until = now + SET_UP_MS;
            return Who::SettingUp
        };
        // (Tailscale says with each request who asks: somebody else on that device is somebody else here.)
        if session.with == "tailscale" && self.tailscale(asked, local).ok().flatten().is_none_or(|c| c.id != session.person) { return Who::Nobody }
        if !self.knows_people(most_ms) { return Who::Unknown }
        match self.one(&session.person).and_then(|p| p.role.map(|role| (p, role))) {
            // (Out since they signed in, and in again.)
            Some(_) if session.out => Who::Nobody,
            Some((p, role)) => Who::One(asking::Person { picture: self.pictured(&p).unwrap_or_default(), id: p.id, name: p.name, role }),
            None => Who::Gone,
        }
    }

    fn signs_out(&self, asked: &Asked) {
        let Some(held) = asked.cookie(&self.cookie("")) else { return };
        let mut s = lock(&self.state);
        if s.sign_out(held).is_some() { self.keeps_state(&mut s) }
    }

    /// Whom Tailscale says asks (none: it says nobody), or why it is not gone by here.
    fn tailscale(&self, asked: &Asked, local: bool) -> Result<Option<Came>> {
        if !self.host.split(':').next().unwrap_or_default().ends_with(".ts.net") { return Err(format!("Tailscale says who somebody is at an address of your tailnet's: https://NAME.TAILNET.ts.net. This server is at {}.", self.at)) }
        // (Whatever else reaches it could say it is anybody.)
        if !self.alone || !local { return Err("Tailscale says who somebody is where it passes on what they ask: with this server listening on 127.0.0.1, and `tailscale serve` in front of it.".into()) }
        Ok(ways::tailscale(|n| asked.header(n).map(str::to_string)))
    }

    /// Whether a change is asked for by a page of this server's own, and not by another site a person has open.
    fn from_here(&self, asked: &Asked) -> bool {
        match asked.header("sec-fetch-site") { Some(from) => from == "same-origin", None => asked.header("origin").is_some_and(|o| o.eq_ignore_ascii_case(&self.at)) }
    }

    /// Somebody's own pages: made as they first ask, dropped once they have been away for a while.
    fn board(&self, id: &str) -> Board {
        let now = now_ms();
        let mut boards = lock(&self.boards);
        boards.retain(|k, (_, at)| k == id || now < *at + IDLE_MS);
        let its = boards.entry(id.to_string()).or_insert_with(|| (self.first.beside(id), now));
        its.1 = now;
        its.0.clone()
    }

    // ---- A request

    fn listens(&'static self, listener: &TcpListener) -> ! {
        // (Where a control plane answers here too, a connection is one of many more, and one for the dashboard then one of
        // as many as there are without.)
        static ROOM: Room = Room::new();
        static DOOR: Room = Room::of(room::AT_A_PLANES);
        loop {
            // (One that broke before it was taken is none.)
            std::iter::repeat_with(|| listener.accept()).flatten().for_each(|(stream, peer)| {
                let from = network_at(peer.ip());
                let here = plane_here::running();
                let Some(taken) = comes(if here.is_some() { &DOOR } else { &ROOM }, &from) else { return };
                // (No thread for it: that one connection is closed.)
                let _ = std::thread::Builder::new().stack_size(if here.is_some() { plane_here::STACK } else { 2 << 20 }).spawn(move || { let _taken = taken; self.one_of(stream, peer.ip(), from, &ROOM, here.map(|h| (h, &DOOR))) });
            });
        }
    }

    /// One connection. `from`: the network it is from (empty: something passes it on, which says from where with each).
    /// `here`: the control plane that answers here, and how many may ask for it.
    fn one_of(&'static self, mut stream: TcpStream, peer: IpAddr, mut from: String, room: &Room, here: Option<(Arc<Here>, &Room)>) {
        static LONG: Room = Room::of((LONG_AT_ONCE, LONG_AT_ONCE));
        let local = peer.to_canonical().is_loopback();
        let whom = from.clone();
        let (mut its, mut dashboards, mut long) = (None, None, None);
        let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
        let known = |a: &Asked| a.cookie(&self.cookie("")).is_some_and(|held| lock(&self.state).who(held, now_ms()).is_some());
        let most = |a: &Asked| {
            if let Some((_, door)) = &here {
                if a.is_under(plane_here::UNDER) {
                    its = passes(door, &mut from, a, false);
                    if a.may_be_over(EVENT_LONG) {
                        // (Waited for a little: each is there for a moment only.)
                        let until = Instant::now() + LONG_WAITS;
                        long = loop { match LONG.takes("") { Some(t) => break Some(t), None if Instant::now() > until => return None, None => std::thread::sleep(Duration::from_millis(50)) } };
                    }
                    return its.as_ref().map(|_| EVENT_MOST)
                }
                dashboards = Some(comes(room, &from)?);
            }
            let signed_in = known(a);
            its = passes(room, &mut from, a, signed_in);
            its.as_ref().map(|_| if signed_in { wire::BODY_MOST } else { STRANGERS_MOST })
        };
        let came = wire::read(&mut stream, ARRIVES, most);
        let there = here.filter(|_| matches!(&came, wire::Came::Asked(a) if a.is_under(plane_here::UNDER)));
        let (r, bare) = match came {
            wire::Came::Asked(a) if let Some((h, _)) = &there => return self.answers_there(stream, a, h, &asked_from(&whom, peer), !from.is_empty()),
            wire::Came::Asked(a) => (self.whole(|| self.answer(&a, local, &from)), a.method == "HEAD"),
            wire::Came::NotNow => (self.leaves(pages::said(429, "Too many at once", "This dashboard answers only so many from one network at a time. Try again in a moment.", Some(("/", "Try again"))), None), false),
            wire::Came::TooLong => (self.leaves(pages::said(413, "Too long to send", "What was sent is longer than this dashboard takes (2 MB), or you are signed out. Nothing has changed.", Some(("/", "Back"))), None), false),
            wire::Came::Nothing => return,
        };
        wire::write(&mut stream, &r, bare);
    }

    /// What was asked of the control plane here, answered by it. `peer`: where the connection is from, where that says
    /// something; `outside`: whoever asks is somewhere else than on this server's own network.
    fn answers_there(&self, mut stream: TcpStream, asked: Asked, h: &Here, peer: &str, outside: bool) {
        let bare = asked.method == "HEAD";
        let (mut r, left) = h.answers(asked.under(plane_here::UNDER, peer));
        if outside { h.is_heard() }
        // (It is at the dashboard's address, and answers programs: nothing of its is a page there.)
        for (k, v) in [("x-content-type-options", "nosniff"), ("content-security-policy", "default-src 'none'; frame-ancestors 'none'; sandbox"), ("x-robots-tag", "noindex")] { r = r.with_header(k, v) }
        h.holds(&left);
        wire::write(&mut stream, &r, bare);
        // (Whoever asked has the whole answer, and goes on.)
        drop(stream);
        h.goes_on(left);
    }

    /// An answer, or that something broke on the way to it: the next one is answered all the same.
    fn whole(&self, answers: impl FnOnce() -> Response) -> Response {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(answers)).unwrap_or_else(|_| self.leaves(pages::said(500, "Something went wrong", "The server's log says what.", Some(("/", "Back"))), None))
    }

    /// A request, answered. `local`: it came from this computer itself; `from`: the network whoever asks is in.
    fn answer(&'static self, asked: &Asked, local: bool, from: &str) -> Response {
        let Some(url) = asked.url() else { return Response::text(400, "Bad request") };
        if url.path() == "/health" { return Response::json(&json!({ "ok": true })) }
        // (Whether all of it works, for whatever watches over this server.)
        if url.path() == "/ready" {
            let wrong = plane_here::running().and_then(|h| h.wrong()).or_else(|| lock(&self.not_here).clone());
            return match wrong { None => Response::json(&json!({ "ok": true })), Some(_) => Response::json(&json!({ "ok": false, "error": "The control plane on this server does not work as it should. The server's log says why." })).with_status(503) }
        }
        // (An answer to another name would let another site's page be this one. A proxy says the name it was asked by.)
        if !asked.header("host").is_some_and(|h| h.eq_ignore_ascii_case(&self.host)) {
            return self.leaves(pages::said(421, "This is another address", &format!("This dashboard is at <strong>{}</strong>. If you are there already, whatever is in front of it does not pass on the name it was asked by (the Host header).", superci_core::page::esc(&self.at)), Some((&self.at, "Go there"))), None)
        }
        let get = ["GET", "HEAD"].contains(&asked.method.as_str());
        if !get && asked.method != "POST" { return Response::text(405, "Not that way") }
        let path = url.path().to_string();
        // A computer that takes jobs, given this address in place of the control plane's: said when that is on this server too,
        // and it goes on there. (One in a cloud is not said to anyone who asks.)
        if !get && url.as_str().ends_with("/hosts/join") {
            if let Some(at) = plane_here::running().map(|h| h.plane().url().to_string()) { return Response::json(&json!({ "error": format!("That is your team's dashboard. Its control plane is at {at}"), "plane": at })).with_status(409) }
            return crate::dashboard::not_the_control_plane("That is your team's dashboard. Open it there, then Providers, Your computers, Add a computer")
        }
        // A teammate's computer that asks to join: nobody's browser.
        if !get && ["/join", "/join/poll"].contains(&path.as_str()) { return self.joins(&path, &asked.body, from) }
        if !get && !self.from_here(asked) { return self.leaves(pages::said(403, "This did not come from the dashboard", "Another site asked for it, or a browser that does not say. Nothing has changed.", Some(("/", "Back"))), None) }
        let query: Vec<(String, String)> = url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
        let form: Vec<(String, String)> = if get { vec![] } else { url::form_urlencoded::parse(&asked.body).into_owned().collect() };
        let r = self.answered(asked, local, get, &url, &query, &form);
        // (A form that goes on to a GitHub of the team's own.)
        let host = form.iter().find(|(k, _)| k == "host" && ["/github/start", "/setup/github"].contains(&path.as_str())).and_then(|(_, h)| github::host_of(h).ok().flatten());
        self.leaves(r, host.as_deref())
    }

    fn answered<'q>(&'static self, asked: &Asked, local: bool, get: bool, url: &url::Url, query: &'q [(String, String)], form: &'q [(String, String)]) -> Response {
        let path = url.path();
        let q = |k: &str| -> &'q str { query.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or_default() };
        let field = |k: &str| -> &'q str { form.iter().find(|(n, _)| n == k).map(|(_, v)| v.trim()).unwrap_or_default() };
        let next = on_to(q("next"));
        match (get, path) {
            // Beginning set-up, with the link this server printed.
            (true, "/setup") if !q("k").is_empty() => {
                let good = lock(&self.setting_up).link.as_ref().is_some_and(|(k, until)| now_ms() < *until && safe_eq(k.as_bytes(), q("k").as_bytes()));
                return if good { pages::opens(q("k")) } else { pages::said(410, "This link is over", "It works once, for an hour. Start the server again: it prints another.", None) }
            }
            (false, "/setup/open") => return self.begins_set_up(field("k"), field("name").trim()),
            (true, "/signin") => return self.sign_in_page(asked, local, &next),
            (true, "/signin/github") => return self.goes_to_github(&next),
            (true, "/signin/gitlab") => return self.goes_to_gitlab(&next),
            (true, ways::GITHUB_MADE | ways::GITHUB_DONE | ways::GITLAB_DONE) => return self.comes_from_there(asked, local, path, &q),
            (false, "/signin/tailscale") => return match self.tailscale(asked, local) {
                Ok(Some(c)) if lock(&self.setup).tailscale => self.lets_in(asked, c, "tailscale", &next, matches!(self.whoever(asked, local, DOES_MS), Who::SettingUp)),
                _ => pages::said(403, "Tailscale does not say who you are", "Open this page on a device signed in to your tailnet.", Some(("/signin", "Back"))),
            },
            (false, "/signin/end") => {
                self.signs_out(asked);
                return self.gives(Response::redirect("/signin"), "", "", 0)
            }
            _ => {}
        }
        let looks = get && !["1"].contains(&q("fragment"));
        let who = self.whoever(asked, local, if get { LOOKS_MS } else { DOES_MS });
        let person = match who {
            Who::SettingUp => None,
            Who::One(p) => Some(p),
            // A page is signed in for first; a part of one, or a press, is told that it is not let in.
            Who::Nobody if looks && path != "/favicon.ico" && !path.starts_with("/picture/") => {
                let to = match url.query() { Some(q) => format!("{path}?{q}"), None => path.to_string() };
                return Response::redirect(&if to == "/" { "/signin".into() } else { format!("/signin?next={}", part(&to)) })
            }
            // (Set-up left for longer than its hour: nobody can sign in yet.)
            Who::Nobody if lock(&self.setup).ways().is_empty() => return not_set_up(403, "Nothing has changed. "),
            Who::Nobody => return pages::said(403, "You are signed out", "Nothing has changed.", Some(("/signin", "Sign in"))),
            Who::Gone => {
                self.signs_out(asked);
                return self.gives(pages::said(403, "You are not one of this CI's people any more", "Ask an Admin to add you.", Some(("/signin", "Sign in again"))), "", "", 0)
            }
            Who::Unknown => return pages::said(503, "The CI does not answer", "Its control plane has not said for a day who its people are. Your runners do not depend on this page. Try again in a moment.", Some(("/", "Try again"))),
        };
        if let (Some(held), Some(_)) = (asked.cookie(&self.cookie("")), &person) {
            LOOKS_FROM.with(|l| *l.borrow_mut() = kept::id_of(held));
            let mut s = lock(&self.state);
            if s.is_used(held, now_ms()) { self.keeps_state(&mut s) }
        }
        // Signed out somewhere else than here: in one place, or in all the others.
        if let (false, "/signin/elsewhere", Some(p)) = (get, path, &person) {
            let mut s = lock(&self.state);
            if s.sign_out_at(&p.id, field("id"), &LOOKS_FROM.with(|l| l.borrow().clone())) { self.keeps_state(&mut s) }
            return Response::redirect("/?p=settings&tab=access")
        }
        // Its own pages.
        if get && path.starts_with("/picture/") { return self.shows_picture(&path["/picture/".len()..]) }
        if path == "/setup" || path.starts_with("/setup/") {
            if person.as_ref().is_some_and(|p| p.role != Role::Admin) { return pages::said(403, asking::only(Role::Admin), "Nothing has changed.", Some(("/", "Back"))) }
            return self.set_up(asked, local, get, path, person, &field)
        }
        // Setting it up goes one way: once the CI is there, on to its next step; while it is to be updated or does not
        // answer, its control plane's page is there to do that on.
        if person.is_none() && get && path == "/" {
            let ci = self.ci();
            let of = |name: &str| query.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()).unwrap_or_default();
            if matches!(ci, Ci::There { .. }) || (!matches!(ci, Ci::None) && !["planes", "providers", "provider"].contains(&of("p"))) {
                return if of("fragment").is_empty() { Response::redirect("/setup") } else { Response::new(200, "text/html; charset=utf-8", r#"<div data-go="/setup"></div>"#) }
            }
        }
        // The dashboard's, on their own board (its control planes in step with the others').
        let id = person.as_ref().map(|p| p.id.clone());
        let board = match &id { Some(id) => self.board(id), None => self.first.clone() };
        // (A page waits for nobody: what it missed, the next one takes in. A change is on everybody's once it is made.)
        let now = |b: &mut Dashboard| { if id.is_some() { self.first.with(|f| b.in_step_with(f)) } b.has() };
        let has = || if get { board.at_once(now) } else { Some(board.with(now)) };
        let before = has();
        let r = board.answer(person, &Req::new(if get { "GET" } else { "POST" }, path, query.to_vec(), asked.body.clone()));
        let after = has();
        // (Another control plane, or the first there is: it is asked for a key.)
        let changed = matches!((&before, &after), (Some(a), Some(b)) if a.planes != b.planes);
        if changed || (id.is_none() && (lock(&self.trouble).is_some() || lock(&self.setup).key.is_none())) { self.its_key(false) }
        // (Who they are and what each may do holds from the next page on, theirs too.)
        if !get && path.starts_with("/people/") && r.status < 400 { self.reads_people(); }
        r
    }

    /// An answer as it leaves: what a browser may do with it. `github`: another GitHub a form on it goes on to.
    fn leaves(&self, mut r: Response, github: Option<&str>) -> Response {
        r.headers.retain(|(k, _)| !["x-superci-said", "content-security-policy", "x-frame-options", "x-content-type-options", "x-robots-tag", "referrer-policy", "cross-origin-opener-policy"].contains(&k.to_ascii_lowercase().as_str()));
        let mut can = "default-src 'none'; frame-ancestors 'none'".to_string();
        if page(&r) {
            let nonce = random_token(16);
            r.body = r.body_text().replace("<script>", &format!(r#"<script nonce="{nonce}">"#)).into_bytes();
            let own = lock(&self.setup).github.as_ref().and_then(|g| g.host.clone());
            let forms: String = [own.as_deref(), github].into_iter().flatten().map(|h| format!(" https://{h}")).collect();
            can = format!("default-src 'none'; script-src-elem 'nonce-{nonce}'; script-src-attr 'unsafe-inline'; style-src 'unsafe-inline'; img-src 'self' data:; font-src data:; connect-src 'self'; form-action 'self' https://github.com{forms}; frame-ancestors 'none'; base-uri 'none'");
        }
        r.with_header("content-security-policy", &can).with_header("x-frame-options", "DENY").with_header("x-content-type-options", "nosniff").with_header("x-robots-tag", "noindex").with_header("referrer-policy", "same-origin").with_header("cross-origin-opener-policy", "same-origin")
    }

    // ---- Signing in

    fn sign_in_page(&self, asked: &Asked, local: bool, next: &str) -> Response {
        if let Who::One(_) | Who::SettingUp = self.whoever(asked, local, LOOKS_MS) { return Response::redirect(next) }
        let setup = lock(&self.setup).clone();
        if setup.ways().is_empty() { return not_set_up(200, "") }
        pages::sign_in(200, &self.called(), &setup, next, self.tailscale(asked, local).ok().flatten().as_ref(), "")
    }

    /// Off to sign in elsewhere: what is to come back is kept by the browser that goes.
    fn goes(&self, to: impl FnOnce(&str, &str) -> Response, what: &str, next: &str, host: Option<String>) -> Response {
        let (state, verifier) = (random_token(24), random_token(48));
        let r = to(&state, &verifier);
        let going = Going { state, what: what.into(), next: next.into(), until_ms: now_ms() + COMES_BACK_MS, verifier: (what != "app" && what != "install").then_some(verifier), host };
        self.gives(r, "-signin", &b64url(serde_json::to_string(&going).unwrap_or_default().as_bytes()), COMES_BACK_MS)
    }
    fn goes_to_github(&self, next: &str) -> Response {
        let Some(g) = lock(&self.setup).github.clone() else { return Response::redirect("/signin") };
        self.goes(|state, verifier| Response::redirect(&g.link(&self.at, state, verifier)), "github", next, None)
    }
    fn goes_to_gitlab(&self, next: &str) -> Response {
        let Some(g) = lock(&self.setup).gitlab.clone() else { return Response::redirect("/signin") };
        self.goes(|state, verifier| Response::redirect(&g.link(&self.at, state, verifier)), "gitlab", next, None)
    }

    /// Back from GitHub or GitLab, in the browser that went there.
    fn comes_from_there<'q>(&self, asked: &Asked, local: bool, path: &str, q: &dyn Fn(&str) -> &'q str) -> Response {
        let over = |r: Response| self.gives(r, "-signin", "", 0);
        let held = asked.cookie(&self.cookie("-signin")).and_then(|c| { use base64::Engine; base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(c).ok() }).and_then(|b| serde_json::from_slice::<Going>(&b).ok());
        let Some(going) = held.filter(|g| now_ms() < g.until_ms && !q("state").is_empty() && safe_eq(g.state.as_bytes(), q("state").as_bytes())) else {
            return over(pages::said(400, "This sign-in is over", "It took longer than ten minutes, or was begun in another browser.", Some(("/signin", "Start again"))))
        };
        let next = on_to(&going.next);
        let who = self.whoever(asked, local, DOES_MS);
        let setting_up = matches!(who, Who::SettingUp);
        let may_set_up = setting_up || matches!(&who, Who::One(p) if p.role == Role::Admin);
        let not = |why: &str| {
            let (heading, back) = if setting_up || (may_set_up && going.what != "github" && going.what != "gitlab") { ("This did not work", ("/setup", "Back to set-up")) } else { ("You are not signed in", ("/signin", "Back")) };
            over(pages::said(400, heading, &superci_core::page::esc(why), Some(back)))
        };
        // (Busy: what this browser holds is kept, and the page it is on comes back with the same.)
        let or_waits = |e: ways::Not| match e {
            ways::Not::Busy(e) => pages::waits(&e),
            ways::Not::Said(e) => not(&e),
            ways::Not::Ended => not("GitLab does not take the code it came back with: start again"),
        };
        if !q("error").is_empty() { return not(&format!("{} said: {}.", if path == ways::GITLAB_DONE { "GitLab" } else { "GitHub" }, Some(q("error_description")).filter(|d| !d.is_empty()).unwrap_or(q("error")).chars().take(200).collect::<String>().trim_end_matches('.'))) }
        let http = Blocking::new();
        match (path, going.what.as_str()) {
            (ways::GITHUB_MADE, "app") if may_set_up && self.has_way("github") => not(&already("github")),
            (ways::GITHUB_MADE, "app") if may_set_up => {
                let g = match ways::made(&http, going.host.as_deref(), q("code")) { Ok(g) => g, Err(e) => return or_waits(e) };
                let by = if let Who::One(p) = &who { Some(p.id.as_str()) } else { None };
                if let Err(e) = self.adds(|s| s.github = Some(g.clone()), &g.from(), !g.owner_is_org, by) { return not(&e) }
                // (Now on to where it is installed: GitHub sends them back from there signed in.)
                self.goes(|state, _| Response::redirect(&g.install_link(state)), "install", "/setup", None)
            }
            (ways::GITHUB_DONE, "github" | "install") => {
                // (Added by an Admin who is signed in already: they stay who they are.)
                if going.what == "install" && !setting_up && may_set_up { return over(Response::redirect("/setup")) }
                let Some(g) = lock(&self.setup).github.clone() else { return not("People do not sign in with GitHub here any more") };
                match g.came(&http, &self.at, q("code"), going.verifier.as_deref(), now_ms()) { Ok(c) => over(self.lets_in(asked, c, "github", if going.what == "install" { "/" } else { &next }, setting_up)), Err(e) => or_waits(e) }
            }
            (ways::GITLAB_DONE, "gitlab") => {
                let (Some(g), Some(verifier)) = (lock(&self.setup).gitlab.clone(), going.verifier.as_deref()) else { return not("People do not sign in with GitLab here any more") };
                match g.came(&http, &self.at, ways::With::Code { code: q("code"), verifier }) { Ok(c) => match if setting_up { Ok(c) } else { self.of_the_group(&g, c) } { Ok(c) => over(self.lets_in(asked, c, "gitlab", &next, setting_up)), Err(e) => not(&e) }, Err(e) => or_waits(e) }
            }
            _ => not("What came back is not what was asked for"),
        }
    }

    /// Somebody who said who they are, let in as the control plane says they may be, and on to where they were going. Whoever
    /// sets this server up becomes its first Admin, and that is the end of setting it up.
    fn lets_in(&self, asked: &Asked, came: Came, with: &str, next: &str, setting_up: bool) -> Response {
        let said = |v: &Value| serde_json::from_value::<Person>(v["person"].clone()).ok();
        let one = lock(&self.reading);
        let (mut status, mut v) = self.asks("POST", "/people/seen", &came.seen(true), None);
        if setting_up && status < 500 && said(&v).is_none_or(|p| p.role != Some(Role::Admin)) {
            (status, v) = self.asks("POST", "/people", &json!({ "id": came.id, "name": came.name, "login": came.login, "picture": came.picture, "role": "admin" }), None);
        }
        let person = match (status, said(&v)) {
            (200, Some(p)) => p,
            (403, _) => {
                if self.one(&came.id).is_some_and(|p| p.role.is_some()) { self.is_out(&came.id) }
                let setup = lock(&self.setup).clone();
                return pages::sign_in(403, &self.called(), &setup, next, None, came.first.as_deref().unwrap_or(&format!("{}. ({} on {})", why(&v), if came.login.is_empty() { &came.name } else { &came.login }, crate::people::with_name(with))))
            }
            (401, _) => return pages::said(503, "Nobody can sign in now", "The CI's control plane does not take this server's key any more. Start the server again: it asks for another.", Some(("/signin", "Try again"))),
            _ => return pages::said(503, "The CI does not answer", &superci_core::page::esc(&format!("Its control plane is asked who may come in: {}.", why(&v))), Some(("/signin", "Try again"))),
        };
        println!("{} signed in with {} ({})", person.name, crate::people::with_name(with), person.role.map_or("", Role::name));
        let held = {
            let now = now_ms();
            let mut s = lock(&self.state);
            if let Some(token) = came.renews { s.renewals.insert(person.id.clone(), kept::Renewal { token, asked_ms: now }); s.unproven.remove(&person.id); }
            // (Known at once, before everyone is read again.)
            if let Some(k) = s.people.as_mut() { k.people.retain(|p| p.id != person.id); k.people.push(person.clone()); }
            // (In the place of what this browser had.)
            if let Some(had) = asked.cookie(&self.cookie("")) { s.sign_out(had); }
            let held = s.sign_in(&person.id, &person.name, with, &kept::browser_of(asked.header("user-agent").unwrap_or_default()), now);
            self.keeps_state(&mut s);
            held
        };
        drop(one);
        // (With an Admin who signs in, whoever set it up is done, and so is the link.)
        if setting_up || person.role == Some(Role::Admin) { *lock(&self.setting_up) = SettingUp::default() }
        { let mut s = lock(&self.setup); if s.url != self.at && with != "tailscale" { s.url = self.at.clone(); if let Err(e) = self.keeps_setup(&s) { println!("{e}") } } }
        self.says_where();
        let r = self.gives(Response::redirect(next), "", &held, kept::SESSION_MS);
        if setting_up { self.gives(r, "-setup", "", 0) } else { r }
    }

    // ---- Setting it up

    fn begins_set_up(&self, k: &str, name: &str) -> Response {
        // (A name it cannot have is said before the link is used up.)
        if let Some(e) = Some(name).filter(|n| !n.is_empty()).and_then(|n| superci_core::spec::valid_name(n).err()) { return pages::said(400, "That cannot be its name", &superci_core::page::esc(&e), Some((&format!("/setup?k={}", superci_core::page::esc(k)), "Back"))) }
        let held = random_token(32);
        {
            let mut s = lock(&self.setting_up);
            if !s.link.as_ref().is_some_and(|(link, until)| now_ms() < *until && safe_eq(link.as_bytes(), k.as_bytes())) { return pages::said(410, "This link is over", "It works once, for an hour. Start the server again: it prints another.", None) }
            *s = SettingUp { link: None, by: Some((held.clone(), now_ms() + SET_UP_MS)) };
        }
        if !name.is_empty() { self.names(name) }
        self.its_key(false);
        // (The browser holds it for longer than it may be good for: that is known here.)
        self.gives(Response::redirect("/setup"), "-setup", &held, kept::SESSION_MS)
    }

    /// What the CI is to be called once it is made. (One that is there has its own.)
    fn names(&self, name: &str) { if matches!(self.ci(), Ci::None) { self.first.with(|b| b.is_to_be_called(name)) } }

    fn set_up<'q>(&self, asked: &Asked, local: bool, get: bool, path: &str, person: Option<asking::Person>, field: &dyn Fn(&str) -> &'q str) -> Response {
        let back = || Response::redirect("/setup");
        let not = |why: &str| pages::said(400, "This did not work", &superci_core::page::esc(why), Some(("/setup", "Back to set-up")));
        let who = person.as_ref().map(|p| p.id.clone());
        let who = who.as_deref();
        match (get, path) {
            (true, "/setup") => {
                // (Each look asks again for what set-up waits for.)
                if person.is_none() { if plane_here::running().is_some() { self.looks_here() } self.its_key(false); if lock(&self.setup).key.is_some() { self.knows_people(DOES_MS); } }
                let (setup, ci, tailscale) = (lock(&self.setup).clone(), self.ci(), self.tailscale(asked, local));
                let org = if setup.github.is_none() { self.its_organization() } else { String::new() };
                match person { None => pages::set_up(&ci, &setup, &self.at, &org, tailscale), Some(p) => self.board(&p.id.clone()).framed(Some(p), "How people sign in", "settings", &pages::ways_page(&setup, &self.at, &org, tailscale)) }
            }
            // (Whoever came in from there would be nobody's to ask about any more: it is ended first, and they with it.)
            (false, "/setup/github" | "/setup/gitlab") if self.has_way(&path["/setup/".len()..]) => not(&already(&path["/setup/".len()..])),
            (false, "/setup/name") => match superci_core::spec::valid_name(field("name").trim()) { Ok(()) => { self.names(field("name").trim()); Response::redirect("/") } Err(e) => not(&e) },
            (false, "/setup/end") => { *lock(&self.setting_up) = SettingUp::default(); self.gives(pages::said(200, "Set-up has ended", "Start the server again for another link.", None), "-setup", "", 0) }
            (false, "/setup/github") => {
                let host = match github::host_of(field("host")) { Ok(h) => h, Err(e) => return not(&e) };
                let org = field("org").trim_start_matches('@');
                if !github::valid_login(org) { return not("Say your organization as GitHub's addresses have it: acme") }
                let owner = match crate::dashboard::github_owner(host.as_deref(), org) { Ok(o) => o, Err(e) => return not(&e) };
                let manifest = ways::manifest(&self.at, &self.called(), &owner);
                self.goes(|state, _| superci_core::page::manifest_form(&github::manifest_target(host.as_deref(), &owner, state), &manifest), "app", "/setup", host.clone())
            }
            (false, "/setup/gitlab") => {
                let host = field("host").trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
                let g = GitLab { host, group: field("group").trim_matches('/').to_string(), client_id: field("client_id").into(), client_secret: field("client_secret").into() };
                if !matches!(github::host_of(&g.host), Ok(Some(_))) { return not("Say where your GitLab is: gitlab.com, or gitlab.acme.dev") }
                if !ways::valid_group(&g.group) { return not("Say your group as GitLab's addresses have it: acme, or acme/platform") }
                if g.client_id.is_empty() || g.client_secret.is_empty() { return not("The application's ID and its secret are both on its page on GitLab") }
                if let Err(e) = g.is_known(&Blocking::new(), &self.at) { return not(&e) }
                let from = g.from();
                match self.adds(|s| s.gitlab = Some(g), &from, false, who) { Ok(()) => back(), Err(e) => not(&e) }
            }
            (false, "/setup/gitlab/group") if who.is_some() => {
                let group = field("group").trim_matches('/');
                if !ways::valid_group(group) { return not("Say your group as GitLab's addresses have it: acme, or acme/platform") }
                match self.group_is_now(group, who.unwrap_or_default()) { Ok(()) => back(), Err(e) => not(&e) }
            }
            (false, "/setup/tailscale") => match self.tailscale(asked, local) {
                Ok(Some(c)) => match self.adds(|s| s.tailscale = true, c.from.as_deref().unwrap_or_default(), false, who) { Ok(()) => back(), Err(e) => not(&e) },
                Ok(None) => not("Tailscale does not say who you are. Open this page on a device signed in to your tailnet"),
                Err(e) => not(&e),
            },
            (false, "/setup/remove") => match self.removes(field("with"), who) { Ok(()) => back(), Err(e) => not(&e) },
            _ => pages::said(404, "Not here", "", Some(("/setup", "Back to set-up"))),
        }
    }

    /// The organization the CI's jobs come from, to begin with.
    fn its_organization(&self) -> String {
        let (_, v) = self.asks("GET", "/status?light=1", &Value::Null, None);
        v["app"]["owner"].as_str().filter(|o| github::valid_login(o)).unwrap_or_default().to_string()
    }

    fn has_way(&self, with: &str) -> bool { lock(&self.setup).ways().contains(&with) }

    /// One more way to sign in, and who comes in by themselves from there: listed for an Admin to change (nobody of a
    /// tailnet's domain, until one says so). `who`: the Admin who adds it (none: it is being set up). (The CI is told first,
    /// so that a refusal changes nothing; but an App that GitHub just made is kept before anything else can go wrong.)
    fn adds(&self, what: impl FnOnce(&mut Setup), from: &str, personal: bool, who: Option<&str>) -> Result<()> {
        let keeps = || { let mut s = lock(&self.setup); what(&mut s); s.url = self.at.clone(); self.keeps_setup(&s) };
        if from.starts_with("github:") { keeps()?; self.lets_come(from, personal, who) } else { self.lets_come(from, personal, who)?; keeps() }
    }
    fn lets_come(&self, from: &str, personal: bool, who: Option<&str>) -> Result<()> {
        self.knows_people(DOES_MS);
        let known = lock(&self.state).people.as_ref().and_then(|k| k.access.from.get(from).copied());
        if from.is_empty() || known.is_some_and(|l| l.owner.is_some() || l.member.is_some()) { return Ok(()) }
        let level = if from.starts_with("tailscale:") { json!({ "owner": null, "member": null }) } else { json!({ "owner": "admin", "member": if personal { Value::Null } else { "viewer".into() } }) };
        let mut levels = serde_json::Map::new();
        levels.insert(from.to_string(), level);
        match self.asks("POST", "/people/access", &json!({ "from": levels }), who) { (200, _) => { self.reads_people(); Ok(()) } (_, v) => Err(why(&v)) }
    }

    /// One way less: whoever signed in with it is signed out, and whoever came in by themselves from there is out, with
    /// their keys, also those whose role an Admin said since: nobody would be asked about them any more. `who`: the Admin
    /// who ends it. None: it is being set up, and also the only one there is can go. (The CI is told first: refused there,
    /// nothing has changed, and broken off half way it is done again.)
    fn removes(&self, with: &str, who: Option<&str>) -> Result<()> {
        let ways = lock(&self.setup).ways();
        if !ways.contains(&with) { return Err("People do not sign in with that here".into()) }
        let Some(known) = self.knows_people(DOES_MS).then(|| lock(&self.state).people.clone()).flatten() else { return Err("The CI does not say who its people are now. Try again in a moment".into()) };
        if who.is_some() {
            // (An Admin who signs in with another way: else nobody could change anything here.)
            let signs = |id: &str| match id.split(':').next() { Some("gh") => "github", Some("gl") => "gitlab", _ => "tailscale" };
            let left = |id: &str| signs(id) != with && ways.contains(&signs(id));
            if !known.people.iter().any(|p| p.role == Some(Role::Admin) && left(&p.id)) { return Err("Nobody who signs in another way is an Admin yet: make one of them that first".into()) }
        }
        let its = |f: &str| f.split_once(':').is_some_and(|(w, _)| w == with);
        let told = |(status, v): (u16, Value)| if status == 200 || status == 404 { Ok(()) } else { Err(why(&v)) };
        let mut by_hand: Vec<&Person> = known.people.iter().filter(|p| p.role.is_some() && p.by_hand && p.from.as_deref().is_some_and(its)).collect();
        // (Whoever does it goes last, and the rest is done as them.)
        by_hand.sort_by_key(|p| Some(p.id.as_str()) == who);
        let themself = by_hand.pop_if(|p| Some(p.id.as_str()) == who);
        for p in by_hand { told(self.asks("DELETE", &format!("/people/{}", p.id), &json!({}), who))? }
        let none: serde_json::Map<String, Value> = known.access.from.keys().chain(known.people.iter().filter_map(|p| p.from.as_ref())).filter(|f| its(f)).map(|f| (f.clone(), json!({ "owner": null, "member": null }))).collect();
        if !none.is_empty() { told(self.asks("POST", "/people/access", &json!({ "from": none }), who))? }
        if let Some(p) = themself { told(self.asks("DELETE", &format!("/people/{}", p.id), &json!({}), None))? }
        { let mut s = lock(&self.setup); match with { "github" => s.github = None, "gitlab" => s.gitlab = None, _ => s.tailscale = false } self.keeps_setup(&s)? }
        { let mut s = lock(&self.state); s.end(|x| x.with == with); if with == "gitlab" { s.renewals.clear(); s.nobody_ms = None } self.keeps_state(&mut s) }
        self.reads_people();
        Ok(())
    }

    // ---- Teammates' computers, and people's pictures

    /// A computer that asks to work as a teammate (`superci join`): asked of the control plane for it, which it then asks
    /// itself.
    fn joins(&self, path: &str, body: &[u8], from: &str) -> Response {
        let Some(own) = lock(&self.setup).key.clone() else { return Response::json(&json!({ "error": format!("The dashboard at {} is not set up yet", self.at) })).with_status(503) };
        let mut body: Value = serde_json::from_slice::<serde_json::Map<String, Value>>(body).unwrap_or_default().into();
        body["from"] = from.into();
        let (status, mut v) = self.asks("POST", path, &body, None);
        if status == 200 { (v["at"], v["plane"], v["plane_id"], v["called"]) = (format!("{}/join", self.at).into(), own.at.into(), own.plane_id.into(), self.called().into()) }
        Response::json(&v).with_status(status)
    }

    /// Where a page has somebody's picture from: this server, which has it from where they sign in.
    fn pictured(&self, p: &Person) -> Option<String> { self.may_be_fetched(&p.picture).then(|| format!("/picture/{}", p.id)) }

    /// Whether a picture is where those of the places people sign in with are.
    fn may_be_fetched(&self, picture: &str) -> bool {
        let Ok(u) = url::Url::parse(picture) else { return false };
        let of = |host: &str| u.host_str() == Some(host);
        let s = lock(&self.setup);
        let own = s.github.as_ref().and_then(|g| g.host.as_deref()).is_some_and(|h| of(h) || of(&format!("avatars.{h}")));
        u.scheme() == "https" && u.port().is_none() && u.username().is_empty() && (["avatars.githubusercontent.com", "secure.gravatar.com", "lh3.googleusercontent.com"].into_iter().any(of) || own || s.gitlab.as_ref().is_some_and(|g| of(&g.host)))
    }

    fn shows_picture(&self, id: &str) -> Response {
        // (A browser keeps it for a day, in place of not at all.)
        let kept = |mut r: Response| { r.headers.retain(|(k, _)| k != "cache-control"); r.with_header("cache-control", "private, max-age=86400") };
        let Some(p) = self.one(id).filter(|p| self.may_be_fetched(&p.picture)) else { return Response::text(404, "No picture") };
        let (now, known) = (now_ms(), lock(&self.pictures).get(&p.picture).cloned());
        let found = match known.filter(|(until, _)| now < *until) {
            Some((_, found)) => found,
            None => {
                let found = upkeep::fetched(&p.picture);
                let mut all = lock(&self.pictures);
                all.retain(|_, (until, _)| now < *until);
                // (One that did not come is asked for again in an hour.)
                if all.len() < 2_000 { all.insert(p.picture.clone(), (now + if found.is_some() { 24 * 60 * MINUTE } else { 60 * MINUTE }, found.clone())); }
                found
            }
        };
        match found { Some((kind, bytes)) => kept(Response::new(200, &kind, bytes)), None => kept(Response::new(200, "image/svg+xml", pages::letter(&p.name))) }
    }
}

/// What of the dashboard is different here: see `place`.
impl place::Place for Team {
    fn workspaces(&self) -> bool { false }
    fn sets_up(&self) -> bool { asking::who().is_none() }
    fn before_it_is_there(&self) -> String { pages::is_called(&self.called()) }
    fn foot(&self) -> String { pages::foot() }
    fn look_again(&self, page: &str, v: &PlaneView) -> Option<u32> { view::look_again(page, v) }
    fn notice(&self) -> String {
        let Some(who) = asking::who() else { return pages::next_step(&self.ci()) };
        if who.role != Role::Admin { return String::new() }
        if let Some(Trouble::Refused) = &*lock(&self.trouble) { return pages::warns("The control plane does not take this server's key any more. Start the server again: it asks for another.", "/?p=settings&tab=access", "Access") }
        if let Some(e) = &*lock(&self.not_kept) { return pages::warns(&format!("This server cannot keep who signs in or out: {e}. All of that is forgotten when it starts again."), "/?p=settings&tab=access", "Access") }
        let here = lock(&self.not_here).clone().map(|e| format!("The control plane on this server does not run: {e}.")).or_else(|| { let h = plane_here::running()?; h.wrong().map(|e| format!("The control plane on this server cannot do its work now: {e}.")).or_else(|| h.unreached()) });
        if let Some(e) = here { return pages::warns(&e.replace("..", "."), "/?p=planes", "Control plane") }
        let was = lock(&self.setup).url.clone();
        if was != self.at { return pages::warns(&self.moved_from(&was), "/setup", "How people sign in") }
        self.nobody_said().or_else(|| lock(&self.not_said).clone()).map(|w| pages::warns(&w, "/setup", "How people sign in")).unwrap_or_default()
    }
    fn words(&self) -> Words {
        Words {
            stopped: "<strong>The dashboard does not answer.</strong> This is what it showed at {at}. It goes on by itself once it does.",
            stopped_at_once: "The dashboard does not answer. Try again in a moment.",
            refused: "<strong>You are signed out.</strong> <a href='/signin'>Sign in again</a>. This is what the page showed at {at}.",
            sign_in: "on its page under Providers",
            sign_in_again: "Sign in to it again on its page under Providers.",
            here: "This server",
            its_key: "this server's key",
            key_again: "Start the server again: it asks for another.",
            signed_in: "Signed in on this server.",
            pasted: "It is read here and not kept.",
            ..Words::default()
        }
    }
    fn signs_in(&self) -> Vec<&'static str> { lock(&self.setup).ways() }
    fn ways(&self) -> String { pages::ways(&lock(&self.setup)) }
    fn signed_in(&self) -> String {
        let Some(p) = asking::who() else { return String::new() };
        let now = now_ms();
        pages::signed_in(&lock(&self.state).places(&p.id, now), &LOOKS_FROM.with(|l| l.borrow().clone()), now)
    }
    fn picture(&self, id: &str) -> Option<String> { self.one(id).and_then(|p| self.pictured(&p)) }
    fn comes_back(&self) -> bool { false }
    /// (Signed out of where it runs, a control plane is known here by this server's key alone: read, not changed.)
    fn put_setting(&self, plane: &Plane, _name: &str, _value: Option<&str>) -> Result<()> { Err(format!("Sign in where this control plane runs first ({}): on its page under Providers.", plane.place())) }

    fn person(&self, with: &str, login: &str) -> Result<Found> {
        let setup = lock(&self.setup).clone();
        match (with, setup.github, setup.gitlab) {
            ("github", Some(g), _) if g.owner_is_org => {
                let http = Blocking::new();
                let asks = g.asks(&http, now_ms())?;
                let found = crate::people::find(with, &g.api(), g.host.as_deref().unwrap_or("github.com"), login, Some(asks.token()))?;
                // (An organization's own App is for its members: GitHub lets nobody else sign in with it.)
                if asks.membership(&found.login)?.is_none() { return Err(format!("{} is not in {} on GitHub, and only its members can sign in here. Invite them there first.", found.login, g.owner)) }
                Ok(found)
            }
            ("github", Some(g), _) => crate::people::find(with, &g.api(), g.host.as_deref().unwrap_or("github.com"), login, None),
            ("gitlab", _, Some(g)) => crate::people::find(with, &format!("https://{}/api/v4", g.host), &g.host, login, None),
            ("tailscale", ..) if setup.tailscale => crate::people::anyone(with, login),
            _ => Err(format!("People do not sign in with {} here yet.", crate::people::with_name(with))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_one_of_its_own_and_written_one_way() {
        for (typed, at, host) in [("https://ci.acme.dev", "https://ci.acme.dev", "ci.acme.dev"), (" https://CI.acme.dev/ ", "https://ci.acme.dev", "ci.acme.dev"), ("https://ci.acme.dev:443", "https://ci.acme.dev", "ci.acme.dev"), ("http://localhost:8977", "http://localhost:8977", "localhost:8977"), ("https://ci.tail1.ts.net:8443/", "https://ci.tail1.ts.net:8443", "ci.tail1.ts.net:8443")] {
            assert_eq!(address(typed), Ok((at.to_string(), host.to_string())), "{typed}");
        }
        for (typed, why) in [("ci.acme.dev", "https://"), ("ftp://ci.acme.dev", "https://"), ("https://acme.dev/ci", "after its host"), ("https://acme.dev/?a=1", "after its host"), ("https://ann:pw@acme.dev", "password"), ("https://:pw@acme.dev", "password"), ("https://acme.dev/#a", "after its host"), ("https://", "https://"), ("", "https://")] {
            assert!(address(typed).is_err_and(|e| e.contains(why)), "{typed}");
        }
        assert_eq!((listens_at("8977").unwrap().to_string(), listens_at("0.0.0.0:80").unwrap().to_string(), listens_at("[::1]:81").unwrap().to_string()), ("127.0.0.1:8977".into(), "0.0.0.0:80".into(), "[::1]:81".to_string()));
        for (at, here) in [("http://localhost:8977", true), ("http://127.0.0.1:80", true), ("http://[::1]:8977", true), ("http://ci.acme.dev", false), ("http://localhost.acme.dev", false), ("http://10.0.0.4:8977", false)] { assert_eq!(on_this_computer(at), here, "{at}") }
        assert!(listens_at("").is_err() && listens_at("ci.acme.dev:80").is_err() && listens_at("99999").is_err() && listens_at(LISTENS).is_ok());
    }

    #[test]
    fn someone_goes_on_only_to_a_page_of_this_servers() {
        for there in ["/", "/?p=runs&c=abc", "/join?code=BCDF-GHJK", "/setup", &format!("/{}", "a".repeat(498))] { assert_eq!(on_to(there), there) }
        for not in ["", "https://elsewhere.dev", "//elsewhere.dev", "/\\elsewhere.dev", "/a\nb", "/signin?next=/signin", "javascript:x", &format!("/{}", "a".repeat(499))] { assert_eq!(on_to(not), "/", "{not}") }
    }

    /// Nothing begins at an address that is none; one that keeps nothing has no control plane beside it; and who asks is
    /// said where that is somebody.
    #[test]
    fn a_server_begins_only_where_it_can() {
        assert!(serve(Dashboard::new(), "https://ci.acme.dev", Some("ci"), "127.0.0.1:0").unwrap_err().contains("is no address"));
        assert_eq!(begins_in(&Dashboard::new(), Serves { at: "https://ci.acme.dev".into(), listens: String::new() }), Ok(()));
        let peer: IpAddr = "::ffff:203.0.113.9".parse().unwrap();
        assert_eq!((asked_from(&network_at(peer), peer), asked_from("", peer)), ("203.0.113.9".to_string(), String::new()));
    }

    /// What listens everywhere is reached on this computer by its own address, and anything else where it listens.
    #[test]
    fn a_program_here_reaches_what_listens_here() {
        for (listens, at) in [("0.0.0.0:80", "127.0.0.1:80"), ("[::]:80", "[::1]:80"), ("10.0.0.7:80", "10.0.0.7:80"), ("[fd00::7]:80", "[fd00::7]:80")] { assert_eq!(super::on_itself(listens.parse().unwrap()).to_string(), at) }
    }
}
