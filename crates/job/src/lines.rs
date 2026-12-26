//! An image made: its file's lines, one after the other, on this machine, as the user jobs run as. Not in a container:
//! what a line does to the machine is the image. Each line that ended well is written down in the image and kept by
//! whoever asked for it (a copy of the disk, on a person's own computer), so the next try begins after it.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use superci_core::dockerfile::{self, Does, Line, What};
use superci_core::git::{Entry, Kind};

use crate::faults::Step;
use crate::image::{Image, Made, Ran};
use crate::machine::{self, User};
use crate::report::said;

/// One folder of what an image is made of, as the machine that makes it is told of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub name: String,
    pub commit: String,
    /// What it makes: a build that stopped goes on only with the same.
    pub fingerprint: String,
    pub entries: Vec<Entry>,
    /// Where its file is, as an error of it says it, and whether that is in the job's own repository.
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub own: bool,
}

/// Whoever has an image made: where its files come from, and who hears how it goes.
pub trait Place {
    /// What a file of the folder holds, by its hash.
    fn file(&self, id: &str) -> Result<Box<dyn Read>, String>;
    /// An Xcode of the Mac the image is made on, as a tar of what is in the app.
    fn xcode(&self, version: &str) -> Result<Box<dyn Read>, String> { Err(format!("Xcode {version} is copied from a Mac, and this is none")) }
    /// Whether that Xcode is where it would be copied to already, on a machine that has several.
    fn has_xcode(&self, version: &str, to: &Path) -> bool { let _ = (version, to); false }
    /// A line begins: the which of how many, and how it reads.
    fn begins(&self, line: usize, of: usize, said: &str);
    fn output(&self, text: &str);
    /// A line ended well, and is written down in the image.
    fn done(&self, line: usize) -> Result<(), String> { let _ = line; Ok(()) }
    /// Whether to go no further (the job was cancelled, or this took too long).
    fn stopped(&self) -> bool { false }
}

/// Why an image could not be made, at which line of its file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Broken { pub at: usize, pub why: String }

/// The most kept of what a line said, to find its error in.
const TAIL: usize = 32 << 10;

/// What the disk is after each line of a folder's file, as a name: the same for the same lines on the same image with
/// the same files, whatever stands after them. So a build goes on from the last line that is as it was, though the
/// folder is another now. `below`: the fingerprint of what the folder is made on.
pub fn keys(folder: &Folder, file: &dockerfile::File, below: &str) -> Vec<String> {
    // (A name with a variable in it is known only where the line is run: then all the folder's files count.)
    let of = |p: &String| -> Vec<&Entry> { if p.contains('$') { folder.entries.iter().collect() } else { crate::copy::named(&folder.entries, p).into_iter().map(|(e, _)| e).collect() } };
    file.lines.iter().scan(below.to_string(), |on, line| {
        let mut said = format!("superci line 1\n{on}\n{:?}\n", line.does);
        if let Does::Copy { what, .. } = &line.does {
            what.iter().filter_map(|w| if let What::Path(p) = w { Some(p) } else { None }).flat_map(of).for_each(|e| said.push_str(&format!("{:?} {} {}\n", e.kind, e.id, e.path)));
        }
        *on = superci_core::crypto::sha256_hex(said.as_bytes());
        Some(on.clone())
    }).collect()
}

/// A folder's file, read from where its files are (each under its hash).
pub fn file(folder: &Folder, place: &dyn Place) -> Result<(dockerfile::File, String), Broken> {
    let broken = |why: String| Broken { at: 1, why };
    let own = folder.entries.iter().find(|e| e.path == "Dockerfile").ok_or_else(|| broken("it has no Dockerfile".into()))?;
    let mut text = String::new();
    place.file(&own.id).map_err(broken)?.read_to_string(&mut text).map_err(said).map_err(broken)?;
    let file = dockerfile::read(&text).map_err(|w| Broken { at: w.at, why: w.why })?;
    Ok((file, text))
}

/// Does the lines of `folder` after the first `done`, which the disk has already. `kept`: where the image says what it
/// is (`image::FILE`).
pub fn make(folder: &Folder, done: usize, place: &dyn Place, user: &User, kept: &Path) -> Result<(), Broken> {
    let broken = |at: usize| move |why: String| Broken { at, why };
    let (file, text) = self::file(folder, place)?;
    let mut image = Image::read(kept);
    // (Lines the disk has may be from an earlier folder of this name: how long they took stays, whose they are is new.)
    let before = if done > 0 { image.parts.pop().map(|p| p.lines).unwrap_or_default() } else { vec![] };
    let system = kept.with_extension("system");
    if done == 0 && image.parts.is_empty() {
        // (What the system has before the first line: what the lines install is what is there besides.)
        let _ = kept.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&system, serde_json::to_vec(&crate::installed::all(Path::new(ROOT), &user.home)).unwrap_or_default()));
    }
    let files = superci_core::crypto::sha256_hex(folder.entries.iter().map(|e| format!("{:?} {} {}\n", e.kind, e.id, e.path)).collect::<String>().as_bytes());
    let from = text.lines().nth(file.from_at - 1).unwrap_or_default().split_whitespace().nth(1).unwrap_or_default().to_string();
    image.parts.push(Made { name: folder.name.clone(), commit: folder.commit.clone(), fingerprint: folder.fingerprint.clone(), from, files, lines: before });
    // (A folder that sets nothing on what it is made on: `WORKDIR` goes on from there, as in Docker.)
    let writes = |image: &Image| image.write(kept).map_err(|e| format!("{}: {e}", kept.display()));
    writes(&image).map_err(broken(file.from_at))?;
    let (mut wanted, last) = (crate::services::wanted(), image.parts.len() - 1);
    for (n, line) in file.lines.iter().enumerate().skip(done) {
        place.begins(n + 1, file.lines.len(), &line.said);
        let began = Instant::now();
        one(line, file.escape, folder, place, user, &mut image).map_err(broken(line.at))?;
        if matches!(line.does, Does::Run(_)) {
            let now = crate::services::wanted();
            crate::services::since(&mut image.starts, &wanted, &now);
            wanted = now;
        }
        image.parts[last].lines.push(Ran { said: line.said.clone(), seconds: began.elapsed().as_secs_f32() });
        writes(&image).step().and_then(|()| place.done(n + 1)).map_err(broken(line.at))?;
    }
    // (Of a disk whose system was not read, nothing is said.)
    if let Some(before) = std::fs::read(&system).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        image.installed = crate::installed::since(&before, crate::installed::all(Path::new(ROOT), &user.home));
        let _ = image.write(kept);
    }
    Ok(())
}

/// Where a machine's files are.
const ROOT: &str = if cfg!(windows) { "C:\\" } else { "/" };

fn one(line: &Line, escape: char, folder: &Folder, place: &dyn Place, user: &User, image: &mut Image) -> Result<(), String> {
    let env = machine::with(machine::environment(user), &image.env);
    let value = |name: &str| env.iter().find(|(k, _)| crate::image::same(k, name)).map(|(_, v)| v.clone());
    let dir = image.dir.clone().unwrap_or_else(|| user.home.clone());
    let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    match &line.does {
        Does::Env(pairs) => {
            // (All of one line are known by what was before it, as in Docker.)
            let set = pairs.iter().map(|(k, v)| dockerfile::expand(v, escape, &value).map(|v| (k, v))).collect::<Result<Vec<_>, _>>()?;
            set.into_iter().for_each(|(k, v)| image.set(k, v));
            Ok(())
        }
        Does::Workdir(to) => {
            let to = dir.join(dockerfile::expand(to, escape, &value)?);
            crate::copy::folder(&to, user).map_err(|e| at(&to, e))?;
            image.dir = Some(to);
            Ok(())
        }
        Does::Copy { what, to, mode } => {
            let to = dockerfile::expand(to, escape, &value)?;
            let (to, is_folder) = crate::copy::into(&to, &dir);
            what.iter().try_for_each(|w| {
                if place.stopped() { return Err("stopped".into()) }
                match w {
                    What::Text { name, text, expand } => {
                        let text = if *expand { dockerfile::expand_text(text, escape, &value)? } else { text.clone() };
                        let to = if is_folder { to.join(name) } else { to.clone() };
                        crate::copy::put(Kind::File, text.as_bytes(), &to, user).and_then(|()| moded(&to, *mode)).map_err(|e| at(&to, e))
                    }
                    What::Path(p) => {
                        let p = dockerfile::expand(p, escape, &value)?;
                        let found = crate::copy::named(&folder.entries, &p);
                        if found.is_empty() { return Err(format!("there is no {p} in the image's folder")) }
                        if !is_folder && found.iter().filter(|(_, under)| under.is_none()).count() > 1 { return Err(format!("{p} is several files: a folder to put them in ends with a slash")) }
                        found.into_iter().try_for_each(|(e, under)| {
                            let to = match under { Some(u) => to.join(u), None if is_folder => to.join(e.path.rsplit('/').next().unwrap_or(&e.path)), None => to.clone() };
                            crate::copy::put(e.kind, place.file(&e.id)?, &to, user).and_then(|()| if e.kind == Kind::Link { Ok(()) } else { moded(&to, *mode) }).map_err(|e| at(&to, e))
                        })
                    }
                    What::Xcode(version) if place.has_xcode(version, &to) => Ok(()),
                    // (What this image is made on has it there by the same line: macOS lets nobody write over an app that
                    // was opened, and it is the same one.)
                    What::Xcode(version) if to.join("Contents/version.plist").exists() && image.parts.iter().flat_map(|p| &p.lines).any(|l| l.said == line.said) => { place.output(&format!("Xcode {version} is there already\n")); Ok(()) }
                    What::Xcode(version) => {
                        crate::copy::folder(&to, user).map_err(|e| at(&to, e))?;
                        let say = |bytes: u64| place.output(&format!("Xcode {version}: {:.1} GB copied\n", bytes as f64 / 1e9));
                        unpack(&mut Counted { from: place.xcode(version)?, bytes: 0, last: Instant::now(), every: FAR, say: &say }, &to, user)
                    }
                }
            })
        }
        Does::Run(script) => run(script, &env, &dir, user, place),
    }
}

/// How often it is said how far a copy is.
const FAR: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 20 });

/// What is read from `from`, and how much of it so far, said now and then: a copy takes minutes.
struct Counted<'a> { from: Box<dyn Read>, bytes: u64, last: Instant, every: Duration, say: &'a dyn Fn(u64) }
impl Read for Counted<'_> {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.from.read(b)?;
        self.bytes += n as u64;
        if self.last.elapsed() >= self.every { (self.say)(self.bytes); self.last = Instant::now() }
        Ok(n)
    }
}

/// An app's insides, as the system's own `tar` puts them down (its links, rights and attributes as they were).
fn unpack(from: &mut dyn Read, to: &Path, user: &User) -> Result<(), String> {
    let mut c = std::process::Command::new("/usr/bin/tar");
    c.args(["-x", "-p", "-f", "-", "-C"]).arg(to).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    user.runs(&mut c);
    let mut child = c.spawn().map_err(|e| format!("tar: {e}"))?;
    // (What it says is read as it says it: of thousands of files it could not put down, the first few.)
    let said = child.stderr.take().map(|e| std::thread::spawn(move || {
        let mut lines = std::io::BufRead::lines(std::io::BufReader::new(e)).map_while(Result::ok);
        let first = lines.by_ref().take(3).collect::<Vec<_>>().join("; ");
        lines.for_each(drop);
        first
    }));
    let copied = child.stdin.take().map(|mut i| std::io::copy(from, &mut i));
    let ended = child.wait().ok();
    let said = said.and_then(|t| t.join().ok()).unwrap_or_default();
    if ended.is_some_and(|e| e.success()) { return copied.transpose().map(|_| ()).map_err(|e| format!("the app came only in part: {e}")) }
    Err(format!("the app could not be put there ({}): {said}", ended.map(|e| e.to_string()).unwrap_or_default()))
}

/// The program that reads a script, and how: PowerShell, as GitHub's own steps on Windows.
#[cfg(windows)]
fn shell(script: &str, at: &Path) -> (std::process::Command, String) {
    let shell = if std::process::Command::new("pwsh").arg("-Version").output().is_ok() { "pwsh" } else { "powershell" };
    let mut c = std::process::Command::new(shell);
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &format!(". '{}'", at.display())]);
    (c, format!("$ErrorActionPreference = 'stop'\r\n{script}\r\nif ((Test-Path -LiteralPath variable:\\LASTEXITCODE)) {{ exit $LASTEXITCODE }}\r\n"))
}
/// The program that reads a script, and how: `bash -e`, as GitHub's own steps. A script that begins with `#!` is run by
/// what it names.
#[cfg(not(windows))]
fn shell(script: &str, at: &Path) -> (std::process::Command, String) {
    if script.starts_with("#!") { return (std::process::Command::new(at), script.into()) }
    let mut c = std::process::Command::new("/bin/bash");
    c.arg("-e").arg(at);
    (c, script.into())
}

/// Whether a line's program ended well. (3010 is Windows' word for "done, once the machine starts again": GitHub's
/// runners cannot do that in a job either.)
#[cfg(windows)]
fn well(code: Option<i32>, place: &dyn Place) -> bool {
    if code == Some(3010) { place.output("It asks for a restart, which a job's machine does not have: gone on without.\n") }
    matches!(code, Some(0 | 3010))
}
#[cfg(not(windows))]
fn well(code: Option<i32>, _: &dyn Place) -> bool { code == Some(0) }

/// How a script's name ends.
const SCRIPT: &str = if cfg!(windows) { "ps1" } else { "sh" };

fn run(script: &str, env: &BTreeMap<String, String>, dir: &Path, user: &User, place: &dyn Place) -> Result<(), String> {
    let at = temp(SCRIPT);
    let (mut c, text) = shell(script, &at);
    crate::copy::put(Kind::Program, text.as_bytes(), &at, user).step().map_err(|e| format!("{}: {e}", at.display()))?;
    let ended = watch(&mut c, env, dir, user, place);
    let _ = std::fs::remove_file(&at);
    let (code, tail) = ended?;
    if well(code, place) { return Ok(()) }
    let how = code.map_or("was ended".to_string(), |c| format!("ended with code {c}"));
    let hint = if tail.contains("Cannot connect to the Docker daemon") { ". Docker does not run while an image is made: a job pulls its Docker images itself, and SuperCI keeps them for the next" } else { "" };
    // (bash names the script it was given: none of the person's.)
    let named = |e: String| { let e = e.replace(&format!("{}: ", at.display()), ""); if script.trim_end().contains('\n') { e } else { e.replacen("line 1: ", "", 1) } };
    Err(match error(&tail).map(named) { Some(e) => format!("{e} (it {how}){hint}"), None => format!("it {how}, and said nothing{hint}") })
}

/// What `--chmod` says of a copied file. (Nothing on Windows, which has no such modes.)
fn moded(at: &Path, mode: Option<u32>) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(m) = mode { return std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(m)) }
    let _ = (at, mode);
    Ok(())
}

/// Where a script is put. (Not root's own such folder on a Mac, which the image's user may not enter.)
#[cfg(unix)]
fn temporary() -> PathBuf { "/tmp".into() }
#[cfg(not(unix))]
fn temporary() -> PathBuf { std::env::temp_dir() }

fn temp(end: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    temporary().join(format!("superci-line-{}-{}.{end}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)))
}

/// What a program says, as a log has it: its lines, whole; of one that writes itself anew (how far a download is) what
/// it says every `ANEW`; and of one not ended yet what there is, once no more came for `QUIET`.
struct Log { line: Vec<u8>, back: bool, again: bool, open: bool, heard: Instant, passed: Instant, quiet: Duration, anew: Duration }
const QUIET: Duration = Duration::from_secs(1);
const ANEW: Duration = Duration::from_secs(10);

impl Log {
    fn new(quiet: Duration, anew: Duration) -> Log { Log { line: vec![], back: false, again: false, open: false, heard: Instant::now(), passed: Instant::now(), quiet, anew } }

    fn hears(&mut self, b: &[u8]) -> String {
        self.heard = Instant::now();
        let mut out = vec![];
        b.iter().for_each(|&c| {
            // (Windows ends its lines with both.)
            if c == b'\r' { self.back = true; return }
            if std::mem::take(&mut self.back) && c != b'\n' {
                if self.open || !self.line.is_empty() && self.passed.elapsed() >= self.anew { out.append(&mut self.line); out.push(b'\n'); self.passed = Instant::now(); }
                self.line.clear();
                (self.open, self.again) = (false, true);
            }
            self.line.push(c);
            if c == b'\n' { out.append(&mut self.line); (self.open, self.again) = (false, false) }
        });
        String::from_utf8_lossy(&out).into_owned()
    }

    /// What there is of a line not ended yet, when it is time.
    fn waits(&mut self) -> String {
        if if self.again { self.passed.elapsed() < self.anew } else { self.heard.elapsed() < self.quiet } { return String::new() }
        // (A letter of which only a part came waits for the rest.)
        let whole = match std::str::from_utf8(&self.line) { Err(e) if e.error_len().is_none() => e.valid_up_to(), _ => self.line.len() };
        if whole > 0 { (self.open, self.passed) = (true, Instant::now()) }
        String::from_utf8_lossy(&self.line.drain(..whole).collect::<Vec<_>>()).into_owned()
    }

    /// The last of it, its line ended.
    fn ends(&mut self) -> String {
        if !std::mem::take(&mut self.open) && self.line.is_empty() { return String::new() }
        format!("{}\n", String::from_utf8_lossy(&std::mem::take(&mut self.line)))
    }
}

/// Runs a program to its end, passing on what it says; how it ended, and the last of what it said. What it leaves
/// running is ended: an image holds files, not programs.
fn watch(c: &mut std::process::Command, env: &BTreeMap<String, String>, dir: &Path, user: &User, place: &dyn Place) -> Result<(Option<i32>, String), String> {
    let (mut said, says) = std::io::pipe().step().map_err(crate::report::said)?;
    c.env_clear().envs(env).current_dir(dir).stdin(std::process::Stdio::null()).stdout(says.try_clone().step().map_err(crate::report::said)?).stderr(says);
    user.runs(c);
    let mut child = c.spawn().map_err(|e| format!("{}: {e}", c.get_program().to_string_lossy()))?;
    // (This side's ends of the pipe go with the command, so the reading ends when the program's do.)
    *c = std::process::Command::new("");
    let (send, hear) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut b = vec![0; 16 << 10];
        let _ = std::iter::from_fn(|| said.read(&mut b).ok().filter(|n| *n > 0).map(|n| b[..n].to_vec())).try_for_each(|b| send.send(b));
    });
    let mut tail: Vec<u8> = vec![];
    let log = std::cell::RefCell::new(Log::new(QUIET, ANEW));
    let pass = |text: String| if !text.is_empty() { place.output(&text) };
    // (Whether it said something in that time; none once nothing more can come.)
    let mut hears = |wait: Duration| match hear.recv_timeout(wait) {
        Ok(b) => {
            pass(log.borrow_mut().hears(&b));
            tail.extend(&b);
            if tail.len() > 2 * TAIL { tail.drain(..tail.len() - TAIL); }
            Some(true)
        }
        Err(e) => (e == std::sync::mpsc::RecvTimeoutError::Timeout).then_some(false),
    };
    let ended = loop {
        match hears(Duration::from_millis(50)) { Some(true) => {} quiet => { if quiet.is_none() { std::thread::sleep(Duration::from_millis(50)) } pass(log.borrow_mut().waits()) } }
        if place.stopped() { end(&mut child); let _ = child.wait(); return Err("stopped".into()) }
        if let Some(e) = child.try_wait().step().map_err(crate::report::said)? { break e }
    };
    end(&mut child);
    // (What it said last, to the pipe's end: on a busy machine it comes a while after the program ended, and is often
    // why it failed. A program that got away with the pipe is not waited for.)
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until && hears(Duration::from_millis(500)) == Some(true) {}
    pass(log.borrow_mut().ends());
    Ok((ended.code(), String::from_utf8_lossy(&tail).into_owned()))
}

/// Ends a line's program and all it started.
fn end(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL); }
    #[cfg(target_os = "linux")]
    if REAPER.load(std::sync::atomic::Ordering::Relaxed) { orphans() }
    #[cfg(windows)]
    { let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &child.id().to_string()]).output(); }
    #[cfg(not(any(unix, windows)))]
    let _ = child;
}

/// Whether programs whose parent ended are given to this one (see `reaper`).
#[cfg(target_os = "linux")]
static REAPER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Has what a line leaves behind, in a session of its own too, come to this program: so it is found and ended.
pub fn reaper() {
    #[cfg(target_os = "linux")]
    REAPER.store(unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } == 0, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(target_os = "linux")]
fn orphans() {
    let me = std::process::id().to_string();
    // (Those ended may have had others: until there are none, or a second is over.)
    for _ in 0..50 {
        let mine: Vec<i32> = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|d| {
            let pid = d.file_name().to_string_lossy().parse::<i32>().ok()?;
            let stat = std::fs::read_to_string(d.path().join("stat")).ok()?;
            let mut after = stat.rsplit(") ").next().unwrap_or_default().split(' ');
            (after.next() != Some("Z") && after.next() == Some(&me)).then_some(pid)
        }).collect();
        if mine.is_empty() { return }
        mine.into_iter().for_each(|pid| unsafe { libc::kill(pid, libc::SIGKILL); libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG); });
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The error in what a line said: its last line that says it is one, else its last.
fn error(tail: &str) -> Option<String> {
    let plain = colourless(tail);
    let lines: Vec<&str> = plain.split(['\n', '\r']).map(str::trim).filter(|l| !l.is_empty()).collect();
    let says = |l: &&&str| { let l = l.to_ascii_lowercase(); ["error", "fatal", "e: ", "failed", "not found", "no such", "denied"].iter().any(|w| l.contains(w)) };
    let found = lines.iter().rev().take(40).find(|l| l.to_ascii_lowercase().starts_with("error") || l.starts_with("E: ") || l.starts_with("fatal")).or_else(|| lines.iter().rev().take(40).find(says)).or(lines.last())?;
    Some(if found.chars().count() > 300 { format!("{}…", found.chars().take(300).collect::<String>()) } else { found.to_string() })
}

/// A text without a terminal's colours.
fn colourless(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' { out.push(c); continue }
        if chars.next() == Some('[') { let _ = chars.find(|c| ('@'..='~').contains(c)); }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn what_a_program_says_is_passed_on_as_a_log_has_it() {
        let (long, now) = (Duration::from_secs(3600), Duration::ZERO);
        let mut log = Log::new(long, long);
        // Lines as they are, whichever system's; one in parts is said once it is whole.
        assert_eq!((log.hears(b"one\ntwo\r\nth").as_str(), log.hears("r\u{e9}e\n".as_bytes()).as_str()), ("one\ntwo\n", "thr\u{e9}e\n"));
        assert_eq!((log.waits().as_str(), log.ends().as_str()), ("", ""));
        // (One not ended waits while its program may say more of it.)
        assert_eq!((log.hears(b"Pass").as_str(), log.waits().as_str(), log.hears(b"word?\n").as_str()), ("", "", "Password?\n"));
        // One that writes itself anew: its last word, and what was between now and then.
        assert_eq!(log.hears(b"10%\r20%\r30%\r\nthere\n"), "30%\nthere\n");
        assert_eq!((log.hears(b"10%\r20").as_str(), log.waits().as_str(), log.ends().as_str()), ("", "", "20\n"));
        log.anew = now;
        assert_eq!(log.hears(b"\r10%\r20%\r30"), "10%\n20%\n");
        assert_eq!((log.waits().as_str(), log.hears(b"%\r40%\n").as_str()), ("30", "%\n40%\n"));
        // One not ended, once it is quiet; a letter cut in two waits for its other half. (Nothing said is no line.)
        log.quiet = now;
        assert_eq!((log.waits().as_str(), log.ends().as_str()), ("", ""));
        assert_eq!((log.hears(b"Password? \xc3").as_str(), log.waits().as_str(), log.waits().as_str()), ("", "Password? ", ""));
        assert_eq!((log.hears(b"\xa9").as_str(), log.waits().as_str(), log.ends().as_str(), log.ends().as_str()), ("", "\u{e9}", "\n", ""));
        // (What is no text at all waits for nothing.)
        assert_eq!((log.hears(b"\xff").as_str(), log.waits().as_str(), log.ends().as_str()), ("", "\u{fffd}", "\n"));
        // (What was said without an end has one when it is over.)
        assert_eq!((log.hears(b"Sure? ").as_str(), log.waits().as_str(), log.ends().as_str()), ("", "Sure? ", "\n"));
    }

    /// Whoever has an image made here: the folder's files, the Xcodes it has (how each is read), and what it was told.
    #[derive(Default)]
    struct Desk { files: BTreeMap<String, Vec<u8>>, xcodes: Vec<(String, fn() -> Box<dyn Read>)>, here: bool, stops: bool, full: bool, told: std::cell::RefCell<String> }
    impl Place for Desk {
        fn file(&self, id: &str) -> Result<Box<dyn Read>, String> { self.files.get(id).map(|b| Box::new(std::io::Cursor::new(b.clone())) as Box<dyn Read>).ok_or(format!("{id} is not to be had")) }
        fn xcode(&self, version: &str) -> Result<Box<dyn Read>, String> { self.xcodes.iter().find(|(v, _)| v == version).map(|(_, x)| x()).ok_or(format!("no Xcode {version}")) }
        fn has_xcode(&self, _: &str, _: &Path) -> bool { self.here }
        fn begins(&self, line: usize, of: usize, said: &str) { self.output(&format!("{line}/{of} {said}\n")) }
        fn output(&self, text: &str) { self.told.borrow_mut().push_str(text) }
        fn done(&self, _: usize) -> Result<(), String> { if self.full { Err("there is no room".into()) } else { Ok(()) } }
        fn stopped(&self) -> bool { self.stops }
    }

    /// A test's own folder on this disk, gone with it.
    struct Top(PathBuf);
    impl Top { fn new(name: &str) -> Top { let d = std::env::temp_dir().canonicalize().unwrap().join(format!("superci-{name}-{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap(); Top(d) } }
    impl Drop for Top { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    /// An image's folder with these files (each its own hash), and who has them.
    fn image(files: &[(&str, &str)]) -> (Folder, Desk) {
        let entries = files.iter().map(|(p, _)| Entry { path: p.to_string(), kind: if p.ends_with(".link") { Kind::Link } else { Kind::File }, id: p.to_string() }).collect();
        (Folder { name: "api".into(), commit: "c0ffee1".into(), fingerprint: "f".into(), entries, file: ".github/images/api/Dockerfile".into(), own: true }, Desk { files: files.iter().map(|(p, t)| (p.to_string(), t.as_bytes().to_vec())).collect(), ..Desk::default() })
    }
    fn me() -> User { User::find("runner").unwrap() }

    #[test]
    fn each_line_does_what_docker_has_it_do() {
        let top = Top::new("lines");
        let at = |p: &str| top.0.join(p);
        let read = |p: &str| std::fs::read_to_string(at(p)).unwrap_or_else(|e| panic!("{p}: {e}"));
        let text = format!("FROM superci/ubuntu-26.04\nENV A=1 B=${{A:-none}}\nWORKDIR {}\nCOPY --chmod=755 a.txt name\nCOPY . all/\nCOPY <<'as.txt' <<is.txt here/\n$B\nas.txt\n$B\nis.txt\nRUN <<EOF\n#!/bin/sh\necho by $0 > by\nEOF\nRUN echo $A$B > ab\n", at("in").display());
        let (folder, desk) = image(&[("Dockerfile", &text), ("a.txt", "a"), ("sub/b.txt", "b"), ("sub/l.link", "b.txt")]);
        let kept = at("image.json");
        assert_eq!(make(&folder, 0, &desk, &me(), &kept), Ok(()), "{}", desk.told.borrow());
        assert_eq!([read("in/name"), read("in/all/a.txt"), read("in/all/sub/l.link"), read("in/here/as.txt"), read("in/here/is.txt"), read("in/ab")], ["a", "a", "b", "$B\n", "none\n", "1none\n"].map(String::from));
        assert!(read("in/by").starts_with("by /tmp/superci-line-"));
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(at("in/name")).unwrap().permissions()) & 0o777, 0o755);
        let is = Image::read(&kept);
        assert_eq!((is.parts.len(), is.parts[0].lines.len(), is.parts[0].from.as_str(), is.dir), (1, 7, "superci/ubuntu-26.04", Some(at("in"))));
        // Gone on with after its fifth line, on a disk nobody read the system of: the first ones stay as they were done.
        std::fs::remove_file(kept.with_extension("system")).unwrap();
        for f in ["in/name", "in/by"] { std::fs::remove_file(at(f)).unwrap() }
        desk.told.borrow_mut().clear();
        assert_eq!(make(&folder, 5, &desk, &me(), &kept), Ok(()));
        assert!(!at("in/name").exists() && at("in/by").exists() && desk.told.borrow().starts_with("6/7 RUN"));
        // One that adds nothing to what it is made on.
        let (plain, desk) = image(&[("Dockerfile", "FROM superci/ubuntu-26.04\n")]);
        assert_eq!((make(&plain, 0, &desk, &me(), &kept), Image::read(&kept).parts.len(), desk.told.borrow().as_str()), (Ok(()), 2, ""));
    }

    #[test]
    fn a_line_that_cannot_be_done_is_said_with_its_place_and_why() {
        let top = Top::new("broken");
        let kept = top.0.join("image.json");
        let gone = User { ids: Some((u32::MAX, u32::MAX)), ..me() };
        let on = |line: &str, user: &User, change: fn(&mut Desk)| {
            let (folder, mut desk) = image(&[("Dockerfile", &format!("FROM superci/ubuntu-26.04\nWORKDIR {}\n{line}\n", top.0.display())), ("a.txt", "a"), ("b.txt", "b"), ("away.txt", "")]);
            desk.files.remove("away.txt");
            change(&mut desk);
            let Broken { at, why } = make(&folder, 0, &desk, user, &kept).unwrap_err();
            assert_eq!(at, if desk.full { 2 } else { 3 }, "{line}: {why}");
            why
        };
        let says = |line: &str| on(line, &me(), |_| {});
        for line in ["ENV A=\"${X:?needed}\"", "WORKDIR ${X:?needed}", "COPY a.txt ${X:?needed}", "COPY ${X:?needed} x", "COPY <<EOF x\n${X:?needed}\nEOF"] { assert!(says(line).contains("needed"), "{line}: {}", says(line)) }
        // (Known only by the value it has then: the file reads well.)
        for line in ["ENV A=${HOME:+${X:?needed}}", "WORKDIR ${HOME:+${X:?needed}}", "COPY a.txt ${HOME:+${X:?needed}}", "COPY ${HOME:+${X:?needed}} x", "COPY <<EOF x\n${HOME:+${X:?needed}}\nEOF"] { assert!(says(line).contains("needed"), "{line}: {}", says(line)) }
        for line in ["WORKDIR /dev/null/x", "COPY a.txt /dev/null/x", "COPY <<EOF /dev/null/x\na\nEOF"] { assert!(says(line).starts_with("/dev/null/x: "), "{line}: {}", says(line)) }
        assert_eq!([says("COPY c.txt x"), says("COPY away.txt x"), says("COPY *.txt x")], ["there is no c.txt in the image's folder", "away.txt is not to be had", "*.txt is several files: a folder to put them in ends with a slash"].map(String::from));
        // What a program wrote last is why; or how it ended, when it wrote nothing.
        assert_eq!([says("RUN exit 3"), says("RUN kill -9 $$"), says("RUN echo 'E: no such package'; echo bye; exit 4")], ["it ended with code 3, and said nothing", "it was ended, and said nothing", "E: no such package (it ended with code 4)"].map(String::from));
        assert!(says("RUN echo 'Cannot connect to the Docker daemon at x'; exit 1").contains("a job pulls its Docker images itself"));
        assert!(says("RUN <<EOF\necho a\nsuperci-none\nEOF").starts_with("line 2: superci-none: ") && says("RUN superci-none").starts_with("superci-none: "));
        let long = says("RUN for n in 1 2 3 4 5 6 7 8 9; do printf '%09999d\\n' 0; done; printf 'fatal %0400d\\n' 0; exit 1");
        assert!(long.starts_with("fatal 000") && long.contains("0… (it ended") && long.chars().count() < 340, "{long}");
        // The machine's own trouble: no such user, no room; and a job that was cancelled.
        assert!(on("RUN true", &gone, |_| {}).starts_with("/bin/bash: "));
        assert_eq!(on("RUN true", &me(), |d| d.full = true), "there is no room");
        assert_eq!([on("RUN sleep 50", &me(), |d| d.stops = true), on("COPY a.txt x", &me(), |d| d.stops = true)], ["stopped", "stopped"]);
        // A folder whose file is not there, cannot be read, or is not one of ours.
        let no = |files: &[(&str, &str)], change: fn(&mut Desk)| { let (folder, mut desk) = image(files); change(&mut desk); let b = make(&folder, 0, &desk, &me(), &kept).unwrap_err(); (b.at, b.why) };
        assert_eq!(no(&[("a.txt", "a")], |_| {}), (1, "it has no Dockerfile".into()));
        assert_eq!(no(&[("Dockerfile", "")], |d| d.files.clear()), (1, "Dockerfile is not to be had".into()));
        assert!(no(&[("Dockerfile", "")], |d| { d.files.insert("Dockerfile".into(), vec![0xff]); }).1.contains("UTF-8"));
        assert_eq!(no(&[("Dockerfile", "FROM superci/ubuntu-26.04\nEXPOSE 80\n")], |_| {}).0, 2);
        let (folder, desk) = image(&[("Dockerfile", "FROM superci/ubuntu-26.04\n")]);
        assert!(make(&folder, 0, &desk, &me(), Path::new("/dev/null/image.json")).unwrap_err().why.starts_with("/dev/null/image.json: "));
    }

    #[test]
    fn an_xcode_is_copied_once_and_only_from_a_mac() {
        fn app() -> Box<dyn Read> {
            let d = Top::new("app");
            std::fs::create_dir_all(d.0.join("Contents")).unwrap();
            std::fs::write(d.0.join("Contents/version.plist"), "27.3").unwrap();
            Box::new(std::io::Cursor::new(std::process::Command::new("/usr/bin/tar").args(["-c", "-f", "-", "-C"]).arg(&d.0).arg(".").output().unwrap().stdout))
        }
        struct Dead;
        impl Read for Dead { fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> { Err(std::io::Error::other("the line is dead")) } }
        let top = Top::new("xcode");
        let (to, kept) = (top.0.join("Xcode_27.3.app"), top.0.join("image.json"));
        let copies = |to: &Path, user: &User, change: fn(&mut Desk)| {
            let (folder, mut desk) = image(&[("Dockerfile", &format!("FROM superci/macos-26\nCOPY --from=mac Xcode_27.3.app {}\n", to.display()))]);
            desk.xcodes = vec![("27.3".into(), app)];
            change(&mut desk);
            let done = make(&folder, 0, &desk, user, &kept).map_err(|b| b.why);
            (done, desk.told.into_inner())
        };
        let (done, told) = copies(&to, &me(), |_| {});
        assert!(done == Ok(()) && told.contains("Xcode 27.3: 0.0 GB copied\n") && to.join("Contents/version.plist").exists(), "{done:?} {told}");
        // The same line on a disk that has it by that line; on a machine that has it anyway; and there by another way.
        assert!(copies(&to, &me(), |_| {}).1.ends_with("Xcode 27.3 is there already\n"));
        let anyway = copies(&top.0.join("none.app"), &me(), |d| d.here = true);
        assert!(anyway.0 == Ok(()) && !anyway.1.contains("copied"), "{}", anyway.1);
        std::fs::remove_file(&kept).unwrap();
        assert!(copies(&to, &me(), |_| {}).1.contains("GB copied"));
        // None to be had, nowhere to put it, a line that goes dead, and a user there is not.
        let new = |n: &str| top.0.join(n);
        assert_eq!(copies(&new("a.app"), &me(), |d| d.xcodes.clear()).0, Err("no Xcode 27.3".into()));
        assert!(copies(Path::new("/dev/null/x.app"), &me(), |_| {}).0.unwrap_err().starts_with("/dev/null/x.app: "));
        assert!(copies(&new("b.app"), &me(), |d| d.xcodes[0].1 = || Box::new(Dead)).0.is_err());
        assert!(copies(&new("c.app"), &User { ids: Some((u32::MAX, u32::MAX)), ..me() }, |_| {}).0.unwrap_err().starts_with("tar: "));
        // (A machine that is no Mac has none to give.)
        struct Linux;
        impl Place for Linux { fn file(&self, _: &str) -> Result<Box<dyn Read>, String> { Err("none".into()) } fn begins(&self, _: usize, _: usize, _: &str) {} fn output(&self, _: &str) {} }
        assert_eq!((Linux.xcode("27.3").err().unwrap().as_str(), Linux.has_xcode("27.3", &to), Linux.done(1), Linux.stopped(), Linux.file("a").is_err()), ("Xcode 27.3 is copied from a Mac, and this is none", false, Ok(()), false, true));
        Linux.begins(1, 1, "");
        Linux.output("");
    }

    /// What the system had is written down before the first line of the first image alone.
    #[test]
    fn what_a_system_had_is_from_before_the_first_image() {
        let top = Top::new("had");
        let (folder, desk) = image(&[("Dockerfile", "FROM superci/ubuntu-26.04\nRUN true\n")]);
        let kept = top.0.join("image.json");
        make(&folder, 0, &desk, &me(), &kept).unwrap();
        assert!(kept.with_extension("system").exists());
        std::fs::write(kept.with_extension("system"), "as it was").unwrap();
        make(&Folder { name: "next".into(), ..folder }, 0, &desk, &me(), &kept).unwrap();
        assert_eq!((std::fs::read_to_string(kept.with_extension("system")).unwrap().as_str(), Image::read(&kept).parts.len()), ("as it was", 2));
    }

    /// What a line leaves running is ended with it.
    #[test]
    fn what_a_line_leaves_running_is_ended() {
        let top = Top::new("left");
        let (folder, desk) = image(&[("Dockerfile", &format!("FROM superci/ubuntu-26.04\nWORKDIR {}\nRUN sleep 60 & echo $! > left\n", top.0.display()))]);
        assert_eq!(make(&folder, 0, &desk, &me(), &top.0.join("image.json")), Ok(()), "{}", desk.told.borrow());
        let left = std::fs::read_to_string(top.0.join("left")).unwrap();
        // (None of that number, or one that has ended and is not cleared away yet.)
        let runs = || { let o = std::process::Command::new("ps").args(["-o", "stat=", "-p", left.trim()]).output().unwrap(); let s = String::from_utf8_lossy(&o.stdout).trim().to_string(); !s.is_empty() && !s.starts_with('Z') };
        let until = Instant::now() + Duration::from_secs(10);
        while runs() { assert!(Instant::now() < until, "{left} still runs"); std::thread::sleep(Duration::from_millis(50)) }
    }

    /// (In a session of its own, which only a machine that made this program its parent ends.)
    #[test]
    fn a_program_that_gets_away_with_a_lines_output_is_not_waited_for() {
        let top = Top::new("away");
        let (folder, desk) = image(&[("Dockerfile", &format!("FROM superci/ubuntu-26.04\nWORKDIR {}\nRUN <<EOF\n#!/usr/bin/env python3\nimport os, time\nr, w = os.pipe()\nif os.fork() == 0:\n  os.setsid()\n  os.write(1, b\"on\\n\")\n  os.write(w, b\"x\")\n  t = time.time()\n  while time.time() < t + 12: os.write(1, b\"on\\n\"); time.sleep(0.002)\nelse: os.read(r, 1)\nEOF\n", top.0.display()))]);
        let began = Instant::now();
        assert_eq!(make(&folder, 0, &desk, &me(), &top.0.join("image.json")), Ok(()), "{}", desk.told.borrow());
        assert!(began.elapsed() < Duration::from_secs(12) && desk.told.borrow().contains("on\n"));
    }

    #[test]
    fn a_lines_key_is_of_its_words_and_the_files_it_names() {
        let of = |text: &str, files: &[(&str, &str)]| { let (folder, _) = image(files); keys(&folder, &dockerfile::read(text).unwrap(), "below") };
        let (one, two) = ([("a.txt", ""), ("b.txt", "")], [("a.txt", ""), ("c.txt", "")]);
        let text = "FROM superci/ubuntu-26.04\nCOPY a.txt x\nCOPY <<EOF y\nt\nEOF\nCOPY $A z\nRUN true\n";
        let (is, other) = (of(text, &one), of(text, &two));
        // (A name with a variable in it may be any file's.)
        assert_eq!((is.len(), &is[..2] == &other[..2], is[2] == other[2], is[3] == other[3]), (4, true, false, false));
    }

    #[test]
    fn the_error_in_what_a_program_said_is_found() {
        for (said, is) in [("a\nError: b\nc", Some("Error: b")), ("E: b\nc", Some("E: b")), ("fatal: b\nc", Some("fatal: b")), ("it failed\nc", Some("it failed")), ("a\nc\n", Some("c")), ("\n", None), ("\x1b[1;31mred\x1b[0m \x1bMup", Some("red up"))] { assert_eq!(error(said).as_deref(), is, "{said:?}") }
    }

    #[test]
    fn a_long_error_is_cut_at_300_letters() {
        // (A line that begins as an error's comes before a later one that has a word of one in it.)
        for first in ["Error: a", "E: a", "fatal: a"] { assert_eq!(error(&format!("{first}\nit failed\n")).as_deref(), Some(first)) }
        assert_eq!([300, 301].map(|n| error(&"x".repeat(n)).unwrap()), ["x".repeat(300), "x".repeat(300) + "\u{2026}"]);
    }

    #[test]
    fn an_app_is_put_down_whole_or_said_with_what_tar_says_of_it() {
        let top = std::env::temp_dir().join(format!("superci-unpack-{}", std::process::id()));
        for d in ["app/Contents", "to"] { std::fs::create_dir_all(top.join(d)).unwrap() }
        std::fs::write(top.join("app/Contents/version.plist"), "26.3").unwrap();
        let sent = std::process::Command::new("/usr/bin/tar").args(["-c", "-f", "-", "-C"]).arg(top.join("app")).arg(".").output().unwrap().stdout;
        let user = User::find("runner").unwrap();
        let put = |mut from: Box<dyn Read>, to: &str| unpack(&mut from, &top.join(to), &user);
        // (How far it is is said as it goes.)
        let far = std::cell::RefCell::new(vec![]);
        let mut whole = Counted { from: Box::new(std::io::Cursor::new(sent.clone())), bytes: 0, last: Instant::now(), every: Duration::ZERO, say: &|n| far.borrow_mut().push(n) };
        assert_eq!(unpack(&mut whole, &top.join("to"), &user), Ok(()));
        assert_eq!(far.borrow().last(), Some(&(sent.len() as u64)));
        assert_eq!(std::fs::read_to_string(top.join("to/Contents/version.plist")).unwrap(), "26.3");
        // No such thing, or nowhere to put it: tar's own words.
        let said = put(Box::new(std::io::Cursor::new(vec![b'x'; 4096])), "to").unwrap_err();
        assert!(said.starts_with("the app could not be put there (exit status: ") && said.contains("tar: "), "{said}");
        let said = put(Box::new(std::io::Cursor::new(sent.clone())), "nowhere").unwrap_err();
        assert!(said.contains("nowhere"), "{said}");
        // Cut off on its way, where what came is an archive of its own: not taken for the whole.
        struct Cut(std::io::Cursor<Vec<u8>>);
        impl Read for Cut { fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { match self.0.read(b)? { 0 => Err(std::io::Error::other("the line is dead")), n => Ok(n) } } }
        assert_eq!(put(Box::new(Cut(std::io::Cursor::new(sent))), "to"), Err("the app came only in part: the line is dead".into()));
        std::fs::remove_dir_all(&top).unwrap();
    }
}
