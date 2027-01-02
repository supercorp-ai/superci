//! `superci-control-plane`: a SuperCI control plane on a server of somebody's own, for a CI that is not looked after in a
//! cloud. It takes GitHub's and GitLab's jobs and starts machines for them; it shows no pages: a dashboard, wherever that
//! is, asks it by its address with a key. All it keeps is in one folder (`records`), the keys there sealed (`seal`).
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use superci_core::io::Clock;

mod copies;
mod door;
mod files;
mod here;
mod records;
mod seal;
mod updates;

use records::Records;
use seal::Seal;

pub type Result<T> = std::result::Result<T, String>;
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The version this program is. (In a debug build, for tests of one version after another: what is written at the end of
/// its file, where that is.)
pub fn version() -> &'static str {
    #[cfg(debug_assertions)]
    {
        static SAID: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        let said = || std::env::current_exe().and_then(std::fs::read).ok().and_then(|all| String::from_utf8_lossy(&all[all.len().saturating_sub(64)..]).rsplit_once("\nsuperci-is:").map(|(_, v)| v.trim().to_string()));
        if let Some(v) = SAID.get_or_init(said) { return v }
    }
    VERSION
}
/// Held by the one server of a folder.
const LOCK: &str = ".runs";
/// How long a server waits for the one before it to end (a new container started as the old one is stopped).
const TAKES_OVER: Duration = Duration::from_secs(30);
const HELP: &str = "superci-control-plane: a SuperCI control plane on your own server

  superci-control-plane                 Runs it
  superci-control-plane code            A code that lets one more computer in, good once and for an hour
  superci-control-plane leave           A token to move this CI to another control plane with, good for an hour
  superci-control-plane copy [FILE]     Copies all it keeps to one file
  superci-control-plane restore COPY    Puts a copy in its place (while it is stopped)
  superci-control-plane new-key         Goes on without what the lost key sealed (while it is stopped)
  superci-control-plane version

What it goes by (environment):
  SUPERCI_ADDRESS              Where it is reached, as https://ci.acme.dev
  SUPERCI_DATA                 The folder it keeps everything in (/data)
  SUPERCI_LISTEN               Where it listens (0.0.0.0:8978)
  SUPERCI_ENCRYPTION_KEY_FILE  The file with the key its secrets are sealed with (key in its folder, made at the first start)
  SUPERCI_ADMIN_KEY_FILE       A file with a key that may do everything, for automation
  SUPERCI_UPDATES              image: it is updated with its image alone, and not from a dashboard
";

pub struct Now;
impl Clock for Now { fn now_ms(&self) -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) } }

/// What whoever runs it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Said { pub at: String, pub dir: PathBuf, listen: String, key_file: Option<PathBuf>, admin_key: Option<String>,
    /// Whether its version is its image's alone; and how another version of this program started it, if one did.
    pub by_image: bool, pub started: Option<updates::Started> }

impl Said {
    fn of(env: &dyn Fn(&str) -> Option<String>) -> Result<Said> {
        let said = |name: &str| env(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
        let at = address(&said("SUPERCI_ADDRESS").ok_or("SUPERCI_ADDRESS says where this control plane is reached, as https://ci.acme.dev: your code hosts send jobs there.")?)?;
        let admin_key = said("SUPERCI_ADMIN_KEY_FILE").map(|file| {
            let key = std::fs::read_to_string(&file).map_err(|e| format!("SUPERCI_ADMIN_KEY_FILE: {file} cannot be read: {e}"))?.trim().to_string();
            if key.len() < 32 { return Err(format!("SUPERCI_ADMIN_KEY_FILE: the key in {file} is too short: 32 characters at least (openssl rand -hex 32 makes one).")) }
            Ok(key)
        }).transpose()?;
        let by_image = match said("SUPERCI_UPDATES").as_deref() { None => false, Some("image") => true, Some(other) => return Err(format!("SUPERCI_UPDATES: {other} is not known here. image says that it is updated with its image alone.")) };
        let started = said(updates::STARTED).as_deref().and_then(updates::Started::of);
        Ok(Said { by_image, started, at, dir: said("SUPERCI_DATA").unwrap_or_else(|| "/data".into()).into(), listen: said("SUPERCI_LISTEN").unwrap_or_else(|| "0.0.0.0:8978".into()), key_file: said("SUPERCI_ENCRYPTION_KEY_FILE").map(PathBuf::from), admin_key })
    }

    /// The key of what is kept: made at the first start, where no file is named for it.
    fn seal(&self) -> Result<Seal> {
        let at = seal::at(&self.dir, self.key_file.as_deref());
        if let Some(seal) = Seal::read(&at)? { return Ok(seal) }
        if self.key_file.is_some() { return Err(format!("SUPERCI_ENCRYPTION_KEY_FILE: {} is not there. openssl rand -hex 32 makes a key for it.", at.display())) }
        if Records::are_in(&self.dir) { return Err(format!("The key {} is not there, and what this control plane keeps is sealed with it. Put it back; if it is lost, superci-control-plane new-key goes on without what it sealed.", at.display())) }
        let made = Seal::make(&at)?;
        println!("The key that seals this control plane's secrets is {}. Keep it somewhere safe too, apart from the copies: without it they give back jobs, people and queues, and no keys.", at.display());
        Ok(made)
    }

    /// What is kept here, where there is something; for a command.
    fn records(&self) -> Result<Records> {
        if !Records::are_in(&self.dir) { return Err(format!("There is no control plane in {} yet: start it first.", self.dir.display())) }
        self.seal().and_then(|seal| Records::open(&self.dir, seal)).map_err(|e| self.key_said(e))
    }
    /// (A damaged one is given back by a copy.)
    fn copy_said(&self, e: String) -> String { if e.contains(records::DAMAGED) { format!("{e}. Put a copy in its place: superci-control-plane restore COPY (they are in {}).", copies::folder(&self.dir).display()) } else { e } }
    fn key_said(&self, e: String) -> String { if e == records::OTHER_KEY { format!("{}: {e}. Put the right one there; if it is lost, superci-control-plane new-key goes on without what it sealed.", seal::at(&self.dir, self.key_file.as_deref()).display()) } else { e } }
}

/// An address of its own, without a path: GitHub, GitLab, machines and dashboards all come by it.
fn address(said: &str) -> Result<String> {
    let not = || format!("SUPERCI_ADDRESS: {said} is no address of its own, as https://ci.acme.dev is.");
    let url = url::Url::parse(said).map_err(|_| not())?;
    let its = url.origin().ascii_serialization();
    if !matches!(url.scheme(), "https" | "http") || url.as_str() != format!("{its}/") { return Err(not()) }
    Ok(its)
}

/// The folder, held by this program alone for as long as what this gives back is kept.
fn holds(dir: &Path, waits: Duration) -> Result<std::fs::File> {
    let at = dir.join(LOCK);
    let only = std::fs::create_dir_all(dir).and_then(|()| std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&at)).map_err(|e| format!("{} cannot be written: {e}", dir.display()))?;
    let until = Instant::now() + waits;
    loop {
        match only.try_lock() {
            Ok(()) => return Ok(only),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(Duration::from_millis(200)),
            Err(why) => return Err(not_held(dir, why)),
        }
    }
}
fn not_held(dir: &Path, why: std::fs::TryLockError) -> String {
    match why {
        std::fs::TryLockError::WouldBlock => format!("A control plane runs in {} already. Stop that one first.", dir.display()),
        std::fs::TryLockError::Error(e) => format!("{} cannot be locked: {e}. A control plane needs a disk of this computer's own, not one shared over a network.", dir.display()),
    }
}

fn serves(said: &Said) -> Result<()> {
    let _only = holds(&said.dir, TAKES_OVER)?;
    let records = said.seal().and_then(|seal| Records::make(&said.dir, seal)).map_err(|e| said.copy_said(said.key_said(e)))?;
    let here = here::Here::start(said, records).map_err(|e| said.copy_said(e))?;
    let listener = std::net::TcpListener::bind(&said.listen).map_err(|e| format!("It cannot listen at {}: {e}", said.listen))?;
    let lets_in = if here.is_nobodys()? { Some(here::lets_one_in(&here.records, &said.at)?) } else { None };
    stops_when_asked(here.clone());
    if said.started.is_some() { updates::listens_to_it(here.clone()) }
    println!("SuperCI's control plane {} is at {} (it listens at {}).", version(), said.at, listener.local_addr().map_or(said.listen.clone(), |a| a.to_string()));
    if said.at.starts_with("http://") { eprintln!("Its address is http: keys go to it unprotected. Use https anywhere but on this computer.") }
    if let Some(line) = lets_in { println!("Nobody looks after it yet. On your computer, within an hour:\n\n  {line}\n") }
    let looks = here.clone();
    std::thread::spawn(move || looks.looks_now_and_then(Duration::from_secs(60), Duration::from_secs(600)));
    door::listens(&here, &listener)
}

/// Ends when it is asked to (`docker stop`, `systemctl stop`): a container's first program is not ended by that unless it
/// says so itself. It first ends what it is at (a machine being started, say), some seconds at the most; asked again, it
/// ends at once.
fn stops_when_asked(here: std::sync::Arc<here::Here>) {
    #[cfg(unix)]
    {
        use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
        static ASKED: AtomicBool = AtomicBool::new(false);
        // SAFETY: `_exit` may be called from a signal handler.
        extern "C" fn ends(_: libc::c_int) { if ASKED.swap(true, SeqCst) { unsafe { libc::_exit(0) } } }
        std::thread::spawn(move || {
            loop { std::thread::sleep(Duration::from_millis(50)); if ASKED.load(SeqCst) { break } }
            if !here.stops(here::ENDS_WITHIN) { println!("Stopped while it was still at something: it goes on with that when it starts again.") }
            std::process::exit(0)
        });
        // SAFETY: `ends` does only what a signal handler may.
        for asked in [libc::SIGTERM, libc::SIGINT] { unsafe { libc::signal(asked, ends as extern "C" fn(libc::c_int) as libc::sighandler_t); } }
    }
    #[cfg(not(unix))]
    let _ = here;
}

fn does(said: &[&str], env: &dyn Fn(&str) -> Option<String>) -> Result<()> {
    let all = || Said::of(env);
    match said {
        [] | ["serve"] => updates::starts(&all()?, serves),
        ["version" | "--version"] => { println!("superci-control-plane {}", version()); Ok(()) }
        ["help" | "--help" | "-h"] => { print!("{HELP}"); Ok(()) }
        ["code"] => { let s = all()?; println!("On the computer to let in, within an hour:\n\n  {}\n", here::lets_one_in(&s.records()?, &s.at)?); Ok(()) }
        ["leave"] => {
            let token = superci_core::crypto::random_token(32);
            all()?.records()?.set(&[(copies::MOVE_TOKEN.into(), Some(token.clone()))])?;
            println!("With this token all this control plane keeps is handed out, keys too. Give it only to your own dashboard, where it moves this CI to another control plane. It is good for an hour:\n\n  {token}\n");
            Ok(())
        }
        ["copy", to @ ..] if to.len() < 2 => { let s = all()?; println!("Copied to {}. The key it is sealed with is not in it.", copies::asked_for(&s.dir, &s.records()?, to.first().map(Path::new), Now.now_ms())?.display()); Ok(()) }
        ["restore", copy] => {
            let s = all()?;
            let _only = holds(&s.dir, Duration::ZERO)?;
            let was = s.seal().and_then(|seal| copies::puts_back(&s.dir, Path::new(copy), seal)).map_err(|e| s.key_said(e))?;
            println!("{copy} is in its place. Start the control plane again.{}", was.map(|w| format!(" What was there before is {}.", w.display())).unwrap_or_default());
            Ok(())
        }
        ["new-key"] => {
            let s = all()?;
            let _only = holds(&s.dir, Duration::ZERO)?;
            if !Records::are_in(&s.dir) { return Err(format!("There is no control plane in {} yet: start it first.", s.dir.display())) }
            let at = seal::at(&s.dir, s.key_file.as_deref());
            let seal = match Seal::read(&at)? { Some(seal) => seal, None if s.key_file.is_none() => Seal::make(&at)?, None => return Err(format!("SUPERCI_ENCRYPTION_KEY_FILE: {} is not there. openssl rand -hex 32 makes a key for it.", at.display())) };
            if Records::open(&s.dir, seal.clone()).is_ok() { return Err(format!("The key in {} is the right one: nothing is lost.", at.display())) }
            let (settings, records) = Records::without_the_sealed(&s.dir, seal)?;
            println!("The key is {} from now on. {settings} settings and {records} records sealed with the other one are gone: connect GitHub, GitLab and your providers again. Jobs, people and queues are as they were.", at.display());
            Ok(())
        }
        _ => Err(format!("There is no such command.\n\n{HELP}")),
    }
}

fn main() -> std::process::ExitCode {
    // (Whatever it writes is its user's alone: keys, the database, and the copies of both.)
    // SAFETY: it changes a number of this process's, before any thread is there.
    #[cfg(unix)]
    unsafe { libc::umask(0o077); }
    let said: Vec<String> = std::env::args().skip(1).collect();
    let env = |name: &str| std::env::var(name).ok();
    // (What is asked of it is the newer one's to do, where one runs in its place; running it is another matter.)
    if said.first().is_some_and(|s| s != "serve") { if let Ok(s) = Said::of(&env) { updates::hands_on(&s) } }
    match does(&said.iter().map(String::as_str).collect::<Vec<_>>(), &env) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => { eprintln!("{e}"); std::process::ExitCode::FAILURE }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use files::tests::Folder;

    fn run(f: &Folder, more: &[(&str, &str)], said: &[&str]) -> Result<()> {
        does(said, &|n| more.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string()).or_else(|| match n { "SUPERCI_ADDRESS" => Some("https://ci.acme.dev".into()), "SUPERCI_DATA" => Some(f.0.display().to_string()), _ => None }))
    }

    #[test]
    fn an_address_is_one_of_its_own() {
        for (said, is) in [("https://ci.acme.dev", "https://ci.acme.dev"), ("https://ci.acme.dev/", "https://ci.acme.dev"), ("https://CI.acme.dev:8443", "https://ci.acme.dev:8443"), ("http://127.0.0.1:8978", "http://127.0.0.1:8978")] { assert_eq!(address(said).unwrap(), is) }
        for not in ["ci.acme.dev", "https://acme.dev/ci", "https://acme.dev/?a", "https://me@acme.dev", "ftp://acme.dev", ""] { assert!(address(not).unwrap_err().contains("is no address of its own"), "{not}") }
    }

    #[test]
    fn what_whoever_runs_it_says_is_read_and_what_is_wrong_said() {
        let f = Folder::new();
        let file = |name: &str, text: &str| { let at = f.0.join(name); std::fs::write(&at, text).unwrap(); at.display().to_string() };
        let of = |more: &[(&str, &str)]| Said::of(&|n| more.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string()));
        assert!(of(&[]).unwrap_err().starts_with("SUPERCI_ADDRESS says where") && of(&[("SUPERCI_ADDRESS", " ")]).is_err() && of(&[("SUPERCI_ADDRESS", "ci.acme.dev")]).is_err());
        let at = ("SUPERCI_ADDRESS", "https://ci.acme.dev");
        assert_eq!(of(&[at]).unwrap(), Said { at: at.1.into(), dir: "/data".into(), listen: "0.0.0.0:8978".into(), key_file: None, admin_key: None, by_image: false, started: None });
        let (long, short) = (file("long", &format!("{}\n", "a".repeat(32))), file("short", "abc"));
        assert_eq!(of(&[at, ("SUPERCI_ADMIN_KEY_FILE", &long)]).unwrap().admin_key, Some("a".repeat(32)));
        for (not, why) in [(short.as_str(), "is too short"), ("/no/such/file", "cannot be read")] { assert!(of(&[at, ("SUPERCI_ADMIN_KEY_FILE", not)]).unwrap_err().contains(why)) }
    }

    /// The commands of whoever runs the server, with no server running: each does its thing, or says why it cannot.
    #[test]
    fn its_commands_do_what_they_say_or_say_why_not() {
        let f = Folder::new();
        for said in [&["version"][..], &["help"]] { assert_eq!(run(&f, &[], said), Ok(())) }
        for said in [&["codes"][..], &["copy", "a", "b"], &["restore"]] { assert!(run(&f, &[], said).unwrap_err().contains("There is no such command")) }
        for said in ["code", "leave", "copy", "new-key"] { assert!(run(&f, &[], &[said]).unwrap_err().contains("There is no control plane in"), "{said}") }
        let s = Said::of(&|n| match n { "SUPERCI_ADDRESS" => Some("https://ci.acme.dev".into()), "SUPERCI_DATA" => Some(f.0.display().to_string()), _ => None }).unwrap();
        Records::make(&f.0, s.seal().unwrap()).unwrap().note("plane_id", "abc").unwrap();
        for said in ["code", "leave", "copy"] { assert_eq!(run(&f, &[], &[said]), Ok(()), "{said}") }
        assert!(run(&f, &[], &["new-key"]).unwrap_err().contains("is the right one"));
        let copy = f.0.join("a.db").display().to_string();
        assert_eq!(run(&f, &[], &["copy", &copy]), Ok(()));
        // While one runs, its file is not put away under it.
        let held = holds(&f.0, Duration::ZERO).unwrap();
        for said in [&["restore", &copy][..], &["new-key"]] { assert!(run(&f, &[], said).unwrap_err().contains("already. Stop that one first")) }
        drop(held);
        assert_eq!(run(&f, &[], &["restore", &copy]), Ok(()));
        // The key gone, or another: said with what to do, and nothing is made in its place by itself.
        std::fs::rename(f.0.join("key"), f.0.join("kept")).unwrap();
        for said in [&["code"][..], &[]] { assert!(run(&f, &[], said).unwrap_err().contains("new-key goes on without") && !f.0.join("key").exists()) }
        std::fs::write(f.0.join("key"), "o".repeat(40)).unwrap();
        for said in [&["code"][..], &["restore", &copy], &[]] { assert!(run(&f, &[], said).unwrap_err().contains("Put the right one there"), "{said:?}") }
        let named = ("SUPERCI_ENCRYPTION_KEY_FILE", "/no/such/key");
        for said in ["code", "new-key"] { assert!(run(&f, &[named], &[said]).unwrap_err().contains("openssl rand -hex 32")) }
        assert_eq!(run(&f, &[], &["new-key"]), Ok(()));
        std::fs::remove_file(f.0.join("key")).unwrap();
        assert!(run(&f, &[], &["new-key"]).is_ok() && f.0.join("key").exists() && run(&f, &[], &["code"]).is_ok());
    }

    /// What its file, its key's or its folder keep each of them from is said by it, and nothing is done by halves.
    #[test]
    fn what_keeps_a_command_from_its_work_is_said() {
        let commands = [&["serve"][..], &["code"], &["leave"], &["copy"], &["restore", "a.db"], &["new-key"]];
        for said in commands { assert!(does(said, &|_| None).unwrap_err().starts_with("SUPERCI_ADDRESS says where"), "{said:?}") }
        let f = Folder::new();
        let no = |said: &[&str], why: &str| { let e = run(&f, &[("SUPERCI_LISTEN", "127.0.0.1:0")], said).unwrap_err(); assert!(e.contains(why), "{said:?}: {e}") };
        let sql = |does: &str| rusqlite::Connection::open(f.0.join(records::FILE)).unwrap().execute_batch(does).unwrap();
        let s = Said::of(&|n| match n { "SUPERCI_ADDRESS" => Some("https://ci.acme.dev".into()), "SUPERCI_DATA" => Some(f.0.display().to_string()), _ => None }).unwrap();
        // (A key's file that leads nowhere: there is none, and none can be made there.)
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(f.0.join("no/such/key"), f.0.join("key")).unwrap();
            no(&[], "could not be written");
            std::fs::remove_file(f.0.join("key")).unwrap();
        }
        Records::make(&f.0, s.seal().unwrap()).unwrap().note("plane_id", "abc").unwrap();
        sql("CREATE TRIGGER no_code BEFORE INSERT ON records WHEN NEW.key LIKE 'pcode:%' BEGIN SELECT RAISE(ABORT, 'no code'); END; CREATE TRIGGER no_token BEFORE INSERT ON settings BEGIN SELECT RAISE(ABORT, 'no token'); END;");
        for said in [&["code"][..], &["serve"]] { no(said, "no code") }
        no(&["leave"], "no token");
        sql("DROP TRIGGER no_code; INSERT INTO records (key, value) VALUES ('person:gh:1', x'00');");
        no(&["serve"], "person cannot be opened");
        sql("DELETE FROM records WHERE key = 'person:gh:1'; UPDATE about SET value = x'00' WHERE name = 'plane_id';");
        no(&["serve"], "Invalid column type");
        sql("UPDATE about SET value = 'abc' WHERE name = 'plane_id';");
        let copy = f.0.join("a.db").display().to_string();
        assert_eq!(run(&f, &[], &["copy", &copy]), Ok(()));
        no(&["copy", &copy], "is there already");
        // Another key, and what the one that is lost sealed does not go.
        sql("DROP TRIGGER no_token; CREATE TRIGGER stays BEFORE DELETE ON about BEGIN SELECT RAISE(ABORT, 'it stays'); END;");
        std::fs::write(f.0.join("key"), "o".repeat(40)).unwrap();
        no(&["new-key"], "it stays");
        std::fs::write(f.0.join("key"), "short").unwrap();
        for said in [&["code"][..], &["new-key"]] { no(said, "is too short") }
        #[cfg(unix)]
        {
            std::fs::remove_file(f.0.join("key")).unwrap();
            std::os::unix::fs::symlink(f.0.join("no/such/key"), f.0.join("key")).unwrap();
            no(&["new-key"], "could not be written");
        }
        // A folder that is none.
        let file = f.0.join("a.db").display().to_string();
        assert!(run(&f, &[("SUPERCI_DATA", &file)], &["serve"]).unwrap_err().contains("cannot be written"));
    }

    #[test]
    fn why_a_folder_is_not_held_is_said() {
        assert!(not_held(Path::new("/f"), std::fs::TryLockError::Error(std::io::Error::other("no locks here"))).contains("cannot be locked: no locks here. A control plane needs a disk"));
        let f = Folder::new();
        std::fs::write(f.0.join("file"), "").unwrap();
        assert!(holds(&f.0.join("file"), Duration::ZERO).unwrap_err().contains("cannot be written"));
        let held = holds(&f.0, Duration::ZERO).unwrap();
        assert!(holds(&f.0, Duration::from_millis(300)).is_err());
        // The one before it is waited for, as it ends (an update, a restart).
        let ends = std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(300)); drop(held) });
        drop(holds(&f.0, TAKES_OVER).unwrap());
        ends.join().unwrap();
        // Where it cannot listen, it does not start.
        assert!(run(&f, &[("SUPERCI_LISTEN", "nowhere")], &["serve"]).unwrap_err().contains("It cannot listen at nowhere"));
    }
}
