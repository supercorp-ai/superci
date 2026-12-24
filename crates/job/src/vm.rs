//! In a VM on a person's own computer: what it was started for is asked of the computer (`serve`), done, and told.
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use superci_core::listener::Task;

use crate::faults::Step;
use crate::image::{self, Image};
use crate::lines::{Folder, Place};
use crate::machine::User;
use crate::report::said as why;
use crate::serve::Said;
use crate::worker::{Boss, Steps};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Work { Make { folders: Vec<Folder>, done: (usize, usize) }, Do(Task), Shell { term: String, size: (u16, u16) } }

/// How soon a computer that did not answer is asked again.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 2000 });

struct Home { at: String, agent: ureq::Agent, folder: Mutex<usize>, stopped: Arc<AtomicBool> }

impl Home {
    fn new(at: &str) -> Home { Home { at: at.trim_end_matches('/').into(), agent: crate::net::agent(Duration::from_secs(3600)), folder: Mutex::new(0), stopped: Default::default() } }

    fn get(&self, what: &str) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut r = self.agent.get(format!("{}/{what}", self.at)).call().step().map_err(why)?;
        if r.status() == 200 { return Ok(r) }
        Err(Some(r.body_mut().read_to_string().unwrap_or_default()).filter(|t| !t.is_empty()).unwrap_or(format!("the computer answered {}", r.status().as_u16())))
    }

    fn say(&self, said: Said) -> Result<(), String> {
        let body = serde_json::to_vec(&said).expect("plain JSON");
        let mut r = self.agent.post(format!("{}/said", self.at)).header("content-type", "application/json").send(&body[..]).step().map_err(why)?;
        if r.status() == 200 { Ok(()) } else { Err(r.body_mut().read_to_string().unwrap_or_default()) }
    }

    fn folder(&self) -> usize { *self.folder.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// Hears, on a thread of its own, that the job was cancelled; `then` with the time it has left.
    fn listen(&self, then: impl Fn(Duration) + Send + 'static) {
        let home = Home::new(&self.at);
        std::thread::spawn(move || loop {
            let heard = home.get("word").and_then(|mut r| r.body_mut().read_to_string().map_err(why)).map(|t| serde_json::from_str::<Value>(&t).unwrap_or_default());
            if let Some(s) = heard.as_ref().ok().and_then(|v| v["cancelled"].as_u64()) { return then(Duration::from_secs(s)) }
            if heard.is_err() { std::thread::sleep(AGAIN) }
        });
    }
}

/// A computer that does not answer is asked again, and its word is heard then.
#[test]
fn a_cancel_is_heard_of_a_computer_that_did_not_answer_at_first() {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let at = crate::net::stands(move |_, _| match asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) { 0 => (500, "down"), 1 => (200, "{\"cancelled\":null}"), _ => (200, "{\"cancelled\":7}") });
    let (tell, heard) = std::sync::mpsc::channel();
    Home::new(&at).listen(move |left| tell.send(left).unwrap());
    assert_eq!(heard.recv_timeout(Duration::from_secs(20)).unwrap(), Duration::from_secs(7));
}

fn whole(r: ureq::http::Response<ureq::Body>) -> Box<dyn Read> { Box::new(r.into_body().into_with_config().limit(u64::MAX).reader()) }

impl Place for Home {
    fn file(&self, id: &str) -> Result<Box<dyn Read>, String> { self.get(&format!("file/{id}")).map(whole) }
    fn xcode(&self, version: &str) -> Result<Box<dyn Read>, String> { self.get(&format!("xcode/{version}")).map(whole) }
    fn begins(&self, line: usize, of: usize, said: &str) { println!("{line}/{of} {said}"); let _ = self.say(Said::Line { folder: self.folder(), line, of, said: said.into() }); }
    fn output(&self, text: &str) { print!("{text}"); let _ = self.say(Said::Output(text.into())); }
    fn done(&self, line: usize) -> Result<(), String> { let _still = Still::hold(); self.say(Said::Done { folder: self.folder(), line }) }
    fn stopped(&self) -> bool { self.stopped.load(Ordering::Relaxed) }
}

/// The image's own disk held still: all that was written is on it, and nothing more is until this goes, so a copy
/// taken by the computer meanwhile is a whole one. (Linux: the disk superci-init mounted for it. macOS: written out; a
/// copy of a running Mac's disk is whole by itself.)
struct Still { #[cfg(target_os = "linux")] disk: Option<std::fs::File> }

/// Where superci-init has the disk an image is made on.
pub const DISK: &str = "/run/superci/disk";

impl Still {
    fn hold() -> Still {
        #[cfg(unix)]
        unsafe { libc::sync() }
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let disk = std::fs::File::open(DISK).ok().filter(|f| unsafe { libc::ioctl(f.as_raw_fd(), FREEZE as _, 0) } == 0);
            Still { disk }
        }
        #[cfg(not(target_os = "linux"))]
        Still {}
    }
}

/// `FIFREEZE` and `FITHAW` (linux/fs.h).
#[cfg(target_os = "linux")]
const FREEZE: u32 = 0xC004_5877;
#[cfg(target_os = "linux")]
const THAW: u32 = 0xC004_5878;

#[cfg(target_os = "linux")]
impl Drop for Still {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        self.disk.iter().for_each(|d| unsafe { libc::ioctl(d.as_raw_fd(), THAW as _, 0); });
    }
}

#[cfg(unix)]
use crate::shell::open as shell;
#[cfg(not(unix))]
fn shell(_: &str, _: &User, term: &str, size: (u16, u16)) -> Result<(), String> { Err(format!("no shell of {term} {size:?} here")) }

/// Empties the folder for temporary files: what a line left there is no part of the image (a job's machine starts with
/// none, wherever it runs).
fn tidied() {
    std::fs::read_dir("/tmp").into_iter().flatten().flatten().for_each(|e| { let _ = crate::copy::gone(&e.path()); });
}

/// The line GitHub's own listener says a job's start and end with: what a computer's app and its steps' lines go by.
fn told(what: &str) { println!("{}: {what}", crate::time::now()); }

struct Told(Arc<Mutex<Option<Instant>>>, fn() -> bool);
impl Boss for Told {
    fn cancelled(&self) -> Option<Instant> { *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }
    fn leaving(&self) -> bool { (self.1)() }
}

/// Does what this VM was started for, asked at `at`. `runner`: the runner's folder; `leaving`: whether the machine
/// is told to go off.
pub fn run(at: &str, user: &str, runner: &Path, leaving: fn() -> bool) -> Result<(), String> {
    let home = Home::new(at);
    let text = home.get("work")?.body_mut().with_config().limit(256 << 20).read_to_string().step().map_err(why)?;
    let user = home.say(Said::Began).and_then(|()| User::find(user)).step()?;
    match serde_json::from_str::<Work>(&text).map_err(|e| format!("what this VM is for is not understood: {e}"))? {
        Work::Make { folders, done } => {
            crate::lines::reaper();
            let stopped = home.stopped.clone();
            home.listen(move |_| stopped.store(true, Ordering::Relaxed));
            let made = folders.iter().enumerate().skip(done.0).try_for_each(|(n, f)| {
                *home.folder.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = n;
                let lines = if n == done.0 { done.1 } else { 0 };
                crate::lines::make(f, lines, &home, &user, Path::new(image::FILE)).map(|()| tidied()).map_err(|broken| Said::Broken { folder: n, broken })
            });
            if let Err(broken) = made { return home.say(broken) }
            home.say(Said::Has(Image::read(Path::new(image::FILE)).has())).step()?;
            let still = Still::hold();
            home.say(Said::Made).step()?;
            // (The machine goes off with its disk still, so nothing is half written on it: only the kernel is asked.)
            #[cfg(target_os = "linux")]
            if still.disk.is_some() { unsafe { libc::reboot(libc::LINUX_REBOOT_CMD_POWER_OFF); } }
            drop(still);
            Ok(())
        }
        Work::Shell { term, size } => shell(at, &user, &term, size),
        Work::Do(task) => {
            let image = Image::read(Path::new(image::FILE));
            let by = Arc::new(Mutex::new(None));
            let (told, b) = (Told(by.clone(), leaving), by);
            home.listen(move |left| { b.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert(Instant::now() + left); });
            let name = task.name();
            if let Some(down) = crate::services::up(&image.starts) { self::told(&down) }
            self::told(&format!("Running job: {name}"));
            let gitlab = || {
                let mut what = vec![];
                home.get(crate::serve::RUNNER).and_then(|r| whole(r).read_to_end(&mut what).map_err(why)).and_then(|_| crate::gitlab::put(&what, Path::new("/opt/superci")))
            };
            let ended = Steps::start(&task, &user, runner, &image, gitlab).map(|w| w.finish(&told));
            let code = ended.unwrap_or_else(|e| { eprintln!("superci-job: {e}"); -1 });
            self::told(&format!("Job {name} completed with result: {}", crate::worker::result(code)));
            home.say(Said::Ended(code))
        }
    }
}

/// A computer that does not answer for a moment is asked again, until it says that the job is cancelled; one that says
/// what this program does not know is told so.
#[test]
fn a_cancel_is_heard_whatever_the_computer_answered_before() {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let at = crate::net::stands(move |_, _| [(500, ""), (200, "no JSON"), (200, r#"{"cancelled":null}"#), (200, r#"{"cancelled":7}"#)][asked.fetch_add(1, Ordering::Relaxed).min(3)]);
    let (tell, heard) = std::sync::mpsc::channel();
    let home = Home::new(&at);
    assert_eq!(home.get("word").unwrap_err(), "the computer answered 500");
    home.listen(move |left| tell.send(left).unwrap());
    assert_eq!(heard.recv_timeout(Duration::from_secs(9)).unwrap(), Duration::from_secs(7));
    let why = run(&crate::net::stands(|_, _| (200, r#"{"else":{}}"#)), "nobody", Path::new("/nowhere"), || false).unwrap_err();
    assert!(why.starts_with("what this VM is for is not understood: "), "{why}");
}
