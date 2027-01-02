//! Its program brought to a newer version, when an Admin says so on a dashboard: taken from SuperCI's release, checked by
//! its signature, and tried before it takes over.
//!
//! What a server starts is always the program it was given (its image's). That one runs a newer one only where one is kept
//! in its folder, is whole, and is signed: it then only looks after it, as its first process (`starts`). So an image that is
//! pulled and is newer wins, and nothing of Docker's is asked for.
//!
//! A new version is on trial first: it opens what is kept and says at `/ready` that it works, while it answers nobody else
//! and starts nothing. Until then what it wrote can be thrown away: if it does not work, what was kept before is put back,
//! and the one before goes on. Once it runs there is no way back by itself.
//!
//! What one version says to another, and what both read, only grows: `SUPERCI_STARTED` (`trial`, `live`), a line `live` on
//! its input when its trial is over, the end of its input when whoever looks after it is gone, `/ready`, the code it ends
//! with to have another started (`ANOTHER`), and the folder (`program/notes.json`, `program/superci-control-plane-VERSION`).
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use superci_core::updates::{self, compare, is_version};

use crate::here::Here;
use crate::records::{self, lock};
use crate::{files, holds, version, Result, Said, TAKES_OVER};

const NAME: &str = "superci-control-plane";
const NOTES: &str = "notes.json";
/// What was kept, as it was before the version on trial.
const BEFORE: &str = "before.db";
/// What it is started with by another version.
pub const STARTED: &str = "SUPERCI_STARTED";
/// What it ends with to be started again, as its folder has it then.
pub const ANOTHER: i32 = 86;
/// How long a new version has to say that it works; and how long what is under way has to end before it is tried.
const TRIAL: Duration = Duration::from_secs(90);
const ENDS_FIRST: Duration = Duration::from_secs(30);
/// How much a release's program may be.
const MOST: u64 = 256 << 20;
/// What updates it on its server, where it does not do so itself.
const BY_HAND: &str = "docker compose pull && docker compose up -d";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Started { Trial, Live }
impl Started {
    pub fn of(said: &str) -> Option<Started> { match said { "trial" => Some(Started::Trial), "live" => Some(Started::Live), _ => None } }
    fn word(self) -> &'static str { match self { Started::Trial => "trial", Started::Live => "live" } }
}

// (A debug build may be pointed elsewhere, for its tests.)
fn or_tests(name: &str, is: &str) -> String { let _ = name; #[cfg(debug_assertions)] if let Some(v) = std::env::var(name).ok().filter(|v| !v.is_empty()) { return v } is.into() }
fn seconds(name: &str, are: Duration) -> Duration { or_tests(name, "").parse().map_or(are, Duration::from_secs) }

/// The release's file for this server. None: a release has none for it.
fn asset() -> Option<String> { asset_for(std::env::consts::OS, &or_tests("SUPERCI_CPU", std::env::consts::ARCH)) }
fn asset_for(os: &str, cpu: &str) -> Option<String> {
    let cpu = match cpu { "x86_64" => "x64", "aarch64" => "arm64", _ => return None };
    (os == "linux").then(|| format!("{NAME}-linux-{cpu}"))
}

/// What its folder says of versions: the one that runs in place of the program it was given, the one being tried, and what
/// became of the last that did not work.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
struct Notes {
    #[serde(default, skip_serializing_if = "Option::is_none")] runs: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")] trying: Option<Trying>,
    #[serde(default, skip_serializing_if = "Option::is_none")] failed: Option<Failed>,
}
/// `begun`: it was started. One found so by a program that starts was broken off.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Trying { version: String, #[serde(default)] begun: bool }
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Failed { version: String, why: String, at_ms: u64 }

fn folder(dir: &Path) -> PathBuf { dir.join("program") }
fn program(dir: &Path, version: &str) -> PathBuf { folder(dir).join(format!("{NAME}-{version}")) }
fn signature(program: &Path) -> PathBuf { PathBuf::from(format!("{}.sig", program.display())) }

impl Notes {
    fn of(dir: &Path) -> Notes { std::fs::read(folder(dir).join(NOTES)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn keep(&self, dir: &Path) -> Result<()> { puts(&folder(dir).join(NOTES), serde_json::to_string(self).unwrap_or_default().as_bytes()) }
}

/// A file with this in it, in the place of the one there was, if one: whole, or not at all.
fn puts(at: &Path, what: &[u8]) -> Result<()> {
    let part = PathBuf::from(format!("{}.part", at.display()));
    let _ = std::fs::remove_file(&part);
    files::write_new(&part, what)?;
    std::fs::rename(&part, at).map_err(|e| format!("{} could not be written: {e}", at.display()))
}

/// The program of that version in its folder, as SuperCI signed it.
fn kept(dir: &Path, version: &str) -> Result<PathBuf> {
    let at = program(dir, version);
    let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{} cannot be read: {e}", p.display()));
    if !is_version(version) || !updates::signed(&or_tests("SUPERCI_SIGNED_BY", updates::SIGNED_BY), &read(&at)?, &read(&signature(&at))?) { return Err(format!("{} is not as SuperCI signed it", at.display())) }
    Ok(at)
}

/// The newer one that runs in place of this program, where there is one: which, and where it is.
fn newer(said: &Said) -> Option<(String, PathBuf)> {
    let runs = Notes::of(&said.dir).runs.filter(|v| !said.by_image && compare(version(), v).is_lt())?;
    kept(&said.dir, &runs).map_err(|e| is_not_started(&runs, &e)).ok().map(|at| (runs, at))
}
/// (This program goes on in its place, as far as it can with what that one kept.)
fn is_not_started(runs: &str, why: &str) { eprintln!("The control plane was updated to {runs}, and that program is not started: {why}. {BY_HAND} brings its image to it.") }

/// Everything of other versions taken away.
fn keeps_only(dir: &Path, version: Option<&str>) {
    let stays: Vec<PathBuf> = version.map(|v| program(dir, v)).into_iter().flat_map(|p| [signature(&p), p]).collect();
    for f in std::fs::read_dir(folder(dir)).into_iter().flatten().flatten().map(|f| f.path()) {
        if f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(NAME)) && !stays.contains(&f) { let _ = std::fs::remove_file(f); }
    }
}

// ---- Taking one

/// How it stands with a newer version, for whoever asks (`superci_core::updates::Updates`).
pub struct Updater { said: Said, here: Mutex<std::sync::Weak<Here>>, now: Mutex<Option<(String, &'static str)>>, failed: Mutex<Option<Failed>> }

impl Updater {
    pub fn of(said: &Said) -> Arc<Updater> { Arc::new(Updater { said: said.clone(), here: Mutex::default(), now: Mutex::default(), failed: Mutex::new(Notes::of(&said.dir).failed.filter(|f| compare(version(), &f.version).is_lt())) }) }
    pub fn is_of(&self, here: &Arc<Here>) { *lock(&self.here) = Arc::downgrade(here) }

    /// Why it takes none itself, if so.
    fn cannot(&self) -> Option<String> {
        if self.said.by_image { return Some("Its version is its image's (SUPERCI_UPDATES=image)".into()) }
        if asset().is_none() { return Some("There is no newer program for this kind of computer in SuperCI's releases".into()) }
        None
    }

    /// Takes it, has it say who it is, and leaves the rest to whoever starts next. Only why not, where it does not.
    fn takes(&self, to: &str) -> Result<std::convert::Infallible> {
        let here = lock(&self.here).upgrade().ok_or("it is stopping")?;
        let dir = &self.said.dir;
        let (at, url) = (program(dir, to), format!("{}/v{to}/{}", or_tests("SUPERCI_RELEASES", updates::RELEASES), asset().unwrap_or_default()));
        std::fs::create_dir_all(folder(dir)).map_err(|e| format!("{} could not be made: {e}", folder(dir).display()))?;
        puts(&signature(&at), &downloaded(&format!("{url}.sig"), 4096)?)?;
        puts(&at, &downloaded(&url, MOST)?)?;
        kept(dir, to).map_err(|_| format!("What {url} gave is not signed by SuperCI: it was not started"))?;
        says_it_is(&at, to)?;
        *lock(&self.now) = Some((to.into(), "starting"));
        println!("The control plane goes from {} to {to}.", version());
        // (From here on it takes nothing more: whatever comes of it, one is started anew.)
        let ready = here.stops(seconds("SUPERCI_ENDS_FIRST_S", ENDS_FIRST)).then_some(()).ok_or_else(|| "something it was at did not end in time. Try again in a few minutes".to_string())
            .and_then(|()| { let to = folder(dir).join(BEFORE); let _ = std::fs::remove_file(&to); here.records.copy_to(&to) })
            .and_then(|()| Notes { trying: Some(Trying { version: to.into(), begun: false }), failed: None, ..Notes::of(dir) }.keep(dir));
        if let Err(why) = ready { self.fails(to, why); }
        starts_another(&self.said)
    }
    fn fails(&self, to: &str, why: String) {
        eprintln!("The control plane was not updated to {to}: {why}");
        let failed = Some(Failed { version: to.into(), why, at_ms: crate::here::now_ms() });
        if let Err(e) = (Notes { trying: None, failed: failed.clone(), ..Notes::of(&self.said.dir) }).keep(&self.said.dir) { eprintln!("{e}") }
        keeps_only(&self.said.dir, Notes::of(&self.said.dir).runs.as_deref());
        *lock(&self.failed) = failed;
    }
}

/// What the releases have at an address.
fn downloaded(url: &str, most: u64) -> Result<Vec<u8>> {
    let not = |e: &dyn std::fmt::Display| format!("{url} could not be downloaded: {e}");
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    // (A new connection for each of its two files: one the server closed after the first is never taken again.)
    let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(300))).max_idle_connections(0).build().into();
    agent.get(url).call().map_err(|e| not(&e))?.body_mut().with_config().limit(most).read_to_vec().map_err(|e| not(&e))
}

/// A program just taken, asked what it is: it starts here at all, and is the version that was asked for.
fn says_it_is(at: &Path, to: &str) -> Result<()> {
    // (A disk that keeps no such thing may start it all the same: trying says.)
    #[cfg(unix)]
    let _ = std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let o = std::process::Command::new(at).arg("version").env_remove(STARTED).stdin(std::process::Stdio::null()).output().map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => format!("the disk its folder is on starts no programs (it is mounted noexec). On its server, {BY_HAND} updates it"),
        _ => format!("the new program does not start here: {e}"),
    })?;
    let says = String::from_utf8_lossy(&o.stdout).trim().to_string();
    if says != format!("{NAME} {to}") { return Err(format!("what was downloaded says it is {:?}, and not {to}", says.chars().take(80).collect::<String>())) }
    Ok(())
}

/// The same, as the library asks it.
pub struct Asked(pub Arc<Updater>);
impl updates::Updates for Asked {
    fn stands(&self) -> Value { self.0.stands() }
    fn begins(&self, to: &str) -> Result<()> { self.0.begins(to) }
}

impl Updater {
    fn stands(&self) -> Value {
        let (why, now, failed) = (self.cannot(), lock(&self.now).clone(), lock(&self.failed).clone());
        json!({ "can": why.is_none(), "why": why, "to": now.as_ref().map(|n| &n.0), "step": now.as_ref().map(|n| n.1), "failed": failed })
    }
    fn begins(self: &Arc<Self>, to: &str) -> Result<()> {
        if let Some(why) = self.cannot() { return Err(format!("{why}. On its server, {BY_HAND} updates it")) }
        let mut now = lock(&self.now);
        if let Some((to, _)) = &*now { return Err(format!("It is going to {to} already")) }
        *lock(&self.failed) = None;
        let (its, of) = (self.clone(), to.to_string());
        // (Said to be under way once it is: what it says of it waits for this.)
        std::thread::spawn(move || { let Err(why) = its.takes(&of); its.fails(&of, why); *lock(&its.now) = None; });
        *now = Some((to.into(), "taking"));
        Ok(())
    }
}

// ---- Whoever starts

/// This program ends, and its folder says which one goes on: by whoever looks after it, or itself in its own place.
fn starts_another(said: &Said) -> ! {
    if said.started.is_some() { std::process::exit(ANOTHER) }
    eprintln!("The control plane could not start again by itself: {}", becomes(&std::env::current_exe().unwrap_or_default()));
    std::process::exit(1)
}
/// The same process goes on as that program, told what this one was. Only why not, where it does not.
fn becomes(program: &Path) -> std::io::Error {
    let mut c = std::process::Command::new(program);
    c.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    return std::os::unix::process::CommandExt::exec(&mut c);
    #[cfg(not(unix))]
    c.status().map_or_else(|e| e, |s| std::process::exit(s.code().unwrap_or(1)))
}

/// A command (`code`, `copy`…) is the newer program's too, where one runs in this one's place.
pub fn hands_on(said: &Said) { if let Some((runs, at)) = newer(said) { is_not_started(&runs, &becomes(&at).to_string()) } }

/// Runs the control plane: as this program, or looking after a newer one in its folder. `itself`: as this program.
pub fn starts(said: &Said, itself: impl Fn(&Said) -> Result<()>) -> Result<()> {
    if said.started.is_some() { return itself(said) }
    #[cfg(unix)]
    loop {
        let runs = tries(said)?.or_else(|| newer(said).and_then(|(runs, at)| its::begins(&at, Started::Live).map_err(|e| is_not_started(&runs, &e)).ok()));
        // (Asked to end before there was anything to pass that on to.)
        let Some(child) = runs else { if its::is_asked_to_end() { return Ok(()) } break };
        match child.ends() { ANOTHER => {} code => std::process::exit(code) }
    }
    // (Its image has come to that version, or past it.)
    if Notes::of(&said.dir).runs.is_some_and(|v| compare(&v, version()).is_le()) {
        let _ = Notes { runs: None, ..Notes::of(&said.dir) }.keep(&said.dir);
        keeps_only(&said.dir, None);
    }
    itself(said)
}

/// The version on trial, if there is one: it runs once it has said that it works. Otherwise what was kept before it is in
/// its place again, and why is noted.
#[cfg(unix)]
fn tries(said: &Said) -> Result<Option<its::Child>> {
    let (dir, mut notes) = (&said.dir, Notes::of(&said.dir));
    let Some(t) = notes.trying.clone() else { return Ok(None) };
    let tried = (|| {
        if t.begun { return Err("its server went down while it was tried".to_string()) }
        let program = kept(dir, &t.version)?;
        notes.trying = Some(Trying { begun: true, ..t.clone() });
        notes.keep(dir)?;
        let mut child = its::begins(&program, Started::Trial)?;
        child.works(&said.listen, seconds("SUPERCI_TRIAL_S", TRIAL))?;
        Notes { runs: Some(t.version.clone()), trying: None, failed: None }.keep(dir)?;
        child.goes_live();
        Ok(child)
    })();
    match tried {
        Ok(child) => {
            println!("The control plane runs {} now.", t.version);
            let _ = std::fs::remove_file(folder(dir).join(BEFORE));
            keeps_only(dir, Some(&t.version));
            Ok(Some(child))
        }
        Err(why) => {
            eprintln!("The control plane does not work as {}: {why}. It goes on as it was.", t.version);
            puts_back(dir)?;
            (notes.trying, notes.failed) = (None, Some(Failed { version: t.version, why, at_ms: crate::here::now_ms() }));
            notes.keep(dir)?;
            keeps_only(dir, notes.runs.as_deref());
            Ok(None)
        }
    }
}

/// What was kept before the trial, in its place again. (Whatever the one on trial wrote, nothing was done by it.)
fn puts_back(dir: &Path) -> Result<()> {
    let before = folder(dir).join(BEFORE);
    if !before.exists() { return Ok(()) }
    let _only = holds(dir, TAKES_OVER)?;
    let at = dir.join(records::FILE);
    // (With what SQLite keeps beside it, which belongs to that file alone.)
    for more in ["-wal", "-shm"] { let _ = std::fs::remove_file(format!("{}{more}", at.display())); }
    std::fs::rename(&before, &at).map_err(|e| format!("{} could not be put back: {e}", at.display()))
}

/// Another version, looked after.
#[cfg(unix)]
mod its {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering::SeqCst};
    use std::time::Instant;

    /// What this program was asked to end with, and how often: passed on.
    static ASKED: AtomicI32 = AtomicI32::new(0);
    static TIMES: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn asked(signal: libc::c_int) { ASKED.store(signal, SeqCst); TIMES.fetch_add(1, SeqCst); }

    pub fn is_asked_to_end() -> bool { TIMES.load(SeqCst) > 0 }

    pub struct Child { runs: std::process::Child, last: Arc<Mutex<String>>, passed: usize }

    pub fn begins(program: &Path, how: Started) -> Result<Child> {
        // SAFETY: `asked` only writes to two numbers.
        for s in [libc::SIGTERM, libc::SIGINT] { unsafe { libc::signal(s, asked as extern "C" fn(libc::c_int) as libc::sighandler_t); } }
        // (In a group of its own: a terminal's Ctrl-C comes to it once, through this one.)
        let mut runs = Command::new(program).args(std::env::args_os().skip(1)).env(STARTED, how.word()).stdin(Stdio::piped()).stderr(Stdio::piped()).process_group(0)
            .spawn().map_err(|e| format!("{} does not start: {e}", program.display()))?;
        let last = Arc::new(Mutex::new(String::new()));
        let (says, its) = (runs.stderr.take(), last.clone());
        std::thread::spawn(move || for l in says.into_iter().flat_map(|s| BufReader::new(s).lines()).map_while(std::io::Result::ok) { let _ = writeln!(std::io::stderr(), "{l}"); if !l.trim().is_empty() { *lock(&its) = l } });
        Ok(Child { runs, last, passed: 0 })
    }

    impl Child {
        /// Its code, once it has ended; asked to end, it is asked too.
        fn ended(&mut self) -> Option<i32> {
            let times = TIMES.load(SeqCst);
            // SAFETY: the process is this one's own, and not waited for yet.
            while self.passed < times { self.passed += 1; unsafe { libc::kill(self.runs.id() as libc::pid_t, ASKED.load(SeqCst)); } }
            self.runs.try_wait().ok().flatten().map(|s| s.code().unwrap_or(1))
        }
        pub fn ends(mut self) -> i32 { loop { if let Some(code) = self.ended() { return code } std::thread::sleep(Duration::from_millis(50)) } }

        /// Waits until it says that it works, at most so long; and ends it where it does not.
        pub fn works(&mut self, listen: &str, within: Duration) -> Result<()> {
            let until = Instant::now() + within;
            let why = loop {
                if let Some(code) = self.ended() {
                    // (Asked to end meanwhile: so does this, and what it was about is put back when it starts again.)
                    if is_asked_to_end() { std::process::exit(0) }
                    std::thread::sleep(Duration::from_millis(200));
                    let last = lock(&self.last).chars().take(300).collect::<String>();
                    break if last.is_empty() { format!("it did not start (it ended with {code})") } else { format!("it did not start: {}", last.trim_end_matches('.')) }
                }
                if is_ready(listen) { return Ok(()) }
                if Instant::now() > until { break format!("it did not say within {} seconds that it works", within.as_secs()) }
                std::thread::sleep(Duration::from_millis(100));
            };
            let _ = self.runs.kill();
            let _ = self.runs.wait();
            Err(why)
        }
        pub fn goes_live(&mut self) { self.runs.stdin.iter_mut().for_each(|i| { let _ = i.write_all(b"live\n").and_then(|()| i.flush()); }) }
    }

    /// Whether it says at the address it listens at that it works.
    fn is_ready(listen: &str) -> bool {
        let says = |at: SocketAddr| TcpStream::connect_timeout(&at, Duration::from_secs(2)).and_then(|mut s| {
            let _ = s.set_read_timeout(Some(Duration::from_secs(5))).and_then(|()| s.write_all(format!("GET /ready HTTP/1.1\r\nhost: {at}\r\nconnection: close\r\n\r\n").as_bytes()));
            let mut got = [0; 12];
            s.read_exact(&mut got).map(|()| got == *b"HTTP/1.1 200")
        });
        reached(listen).is_some_and(|at| says(at).unwrap_or(false))
    }
    /// Where what listens there is reached from this computer.
    pub fn reached(listen: &str) -> Option<SocketAddr> {
        let at = listen.to_socket_addrs().ok()?.next()?;
        Some(SocketAddr::new(match at.ip() { IpAddr::V4(Ipv4Addr::UNSPECIFIED) => Ipv4Addr::LOCALHOST.into(), IpAddr::V6(Ipv6Addr::UNSPECIFIED) => Ipv6Addr::LOCALHOST.into(), ip => ip }, at.port()))
    }
}

/// What looks after this one says by its input: that its trial is over; and by its end, that it is gone.
pub fn listens_to_it(here: Arc<Here>) {
    std::thread::spawn(move || {
        for said in std::io::stdin().lines().map_while(std::io::Result::ok) { if said.trim() == "live" { here.goes_live() } }
        // (What it says goes nowhere by then, and that is no reason to stay.)
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| here.stops(crate::here::ENDS_WITHIN)));
        std::process::exit(0)
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::Folder;

    #[test]
    fn a_release_has_a_program_for_linux_on_two_kinds_of_processor() {
        for (os, cpu, file) in [("linux", "x86_64", Some("superci-control-plane-linux-x64")), ("linux", "aarch64", Some("superci-control-plane-linux-arm64")), ("linux", "riscv64", None), ("macos", "aarch64", None)] {
            assert_eq!(asset_for(os, cpu).as_deref(), file, "{os} {cpu}");
        }
    }

    #[test]
    fn how_another_version_started_it_is_one_of_two_words() {
        for how in [Started::Trial, Started::Live] { assert_eq!(Started::of(how.word()), Some(how)) }
        assert_eq!(Started::of("later"), None);
    }

    /// Whole, or not at all: with something in the way of what is written first, or of where it goes, what was there stays.
    #[test]
    fn a_file_is_put_in_its_place_or_it_is_said() {
        let f = Folder::new();
        let at = f.0.join("notes.json");
        puts(&at, b"one").unwrap();
        puts(&at, b"two").unwrap();
        std::fs::create_dir_all(f.0.join("notes.json.part/x")).unwrap();
        assert!(puts(&at, b"three").unwrap_err().contains("could not be written"));
        assert_eq!(std::fs::read(&at).unwrap(), b"two");
        std::fs::create_dir_all(f.0.join("another/x")).unwrap();
        assert!(puts(&f.0.join("another"), b"one").unwrap_err().contains("could not be written") && f.0.join("another/x").exists());
    }

    /// One that cannot be read, or that is not SuperCI's, or whose name is no version, is not started; and what is of another
    /// version is taken away, where there is anything at all.
    #[test]
    fn only_what_superci_signed_is_kept_to_be_started() {
        let f = Folder::new();
        let (at, why) = (program(&f.0, "0.2.0"), |v: &str| kept(&f.0, v).unwrap_err());
        keeps_only(&f.0, None);
        assert!(why("0.2.0").contains("0.2.0 cannot be read: "));
        std::fs::create_dir_all(folder(&f.0)).unwrap();
        std::fs::write(&at, "a program").unwrap();
        assert!(why("0.2.0").contains("0.2.0.sig cannot be read: "));
        std::fs::write(signature(&at), "no signature").unwrap();
        std::fs::write(program(&f.0, "latest"), "a program").unwrap();
        assert!(why("0.2.0").contains("is not as SuperCI signed it") && why("latest").contains("is not as SuperCI signed it"));
        keeps_only(&f.0, Some("0.2.0"));
        assert!(at.exists() && signature(&at).exists() && !program(&f.0, "latest").exists());
    }

    #[test]
    fn one_that_is_stopping_takes_none() {
        let f = Folder::new();
        let said = Said { at: "https://ci.test".into(), dir: f.0.clone(), listen: "127.0.0.1:0".into(), key_file: None, admin_key: None, by_image: false, started: None };
        assert_eq!(Updater::of(&said).takes("0.2.0").unwrap_err(), "it is stopping");
        assert!(!folder(&f.0).exists());
    }

    /// It is asked on this computer, wherever it listens.
    #[cfg(unix)]
    #[test]
    fn what_listens_everywhere_is_reached_here() {
        for (listen, at) in [("0.0.0.0:8978", Some("127.0.0.1:8978")), ("[::]:8978", Some("[::1]:8978")), ("127.0.0.2:81", Some("127.0.0.2:81")), ("nowhere", None)] {
            assert_eq!(its::reached(listen).map(|a| a.to_string()).as_deref(), at, "{listen}");
        }
    }
}
