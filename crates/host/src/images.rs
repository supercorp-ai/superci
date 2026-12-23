//! Images of one's own for jobs, on this computer. A job that names one is taken by its own process here (`ready`),
//! which reads what the image is made of, then waits until this computer has it. It is made in a VM no job runs in, by
//! a process of its own (`superci-host image --dir=…`, `make`): a job cancelled meanwhile leaves it at work, and other
//! jobs that name it wait for the same one.
//!
//! What is kept, in the CI's own folder (`images/<computer's id>/`), each under a fingerprint of what it is made of:
//! `<fingerprint>.img`, a disk with what its lines changed; `<fingerprint>.json`, what it is (`Kept`); `lines/<key>.img`,
//! the same disk after a line, so the next try goes on from there; `<fingerprint>.make/`, one being made. The one unused
//! for longest goes when room is needed (`tidy`); one a job has begun on never does: the job holds a lock on it.
use crate::faults::Step;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use superci_job::keep::Keep;
use superci_job::lines::{Broken, Folder};
use superci_job::serve::{Said, Work};

/// The metadata address's port a VM asks at what it is for (`superci_job::serve`).
pub const PORT: u16 = 84;
/// `superci-job` for the VMs here: Linux's of this computer's architecture, and on a Mac macOS's (a build without one
/// has none to give, and takes no such jobs: see `able`).
#[cfg(carries_job)]
const LINUX: &[u8] = include_bytes!(env!("VM_JOB"));
#[cfg(not(carries_job))]
const LINUX: &[u8] = b"";
#[cfg(carries_macos_job)]
const MACOS: &[u8] = include_bytes!(env!("VM_JOB_MACOS"));
#[cfg(not(carries_macos_job))]
const MACOS: &[u8] = b"";

pub fn program(macos: bool) -> &'static [u8] { [LINUX, MACOS][macos as usize] }

/// Whether this computer can take jobs with images of one's own, of each system.
pub fn able(macos: bool) -> bool { !program(macos).is_empty() }

/// How long making an image may take: a line without end does not hold a computer.
const LONGEST: Duration = Duration::from_secs(2 * 3600);
/// How large an image may grow (what its lines add).
const MOST_GB: u64 = 100;
/// A disk is kept after a line only when what was done since the last one took this long: a copy takes time and room
/// where the computer's disk cannot share it.
const WORTH: Duration = Duration::from_secs(if cfg!(target_os = "macos") { 1 } else { 10 });
/// What is unused this long goes, whatever room there is.
const OLD: Duration = Duration::from_secs(30 * 86_400);

/// What making an image is given (`order.json` in its folder): nothing of the job's own.
#[derive(Serialize, Deserialize)]
pub struct Order {
    folders: Vec<Folder>,
    /// The lines' keys, folder by folder (see `superci_job::lines::keys`).
    keys: Vec<Vec<String>>,
    /// The disk (a Mac's image) it is made on.
    base: PathBuf,
    /// Where it is kept once made.
    to: PathBuf,
    repo: String,
    cpu: u32,
    memory_mb: u64,
    kit: Option<String>,
    x64: bool,
    macos: bool,
    /// How large it may grow: what this computer has room for.
    most_gb: u64,
    /// The job it was begun for, by its key here: once that has ended, this counts by itself.
    job: String,
}

/// How far it is (`progress.json` there), for those who wait for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Progress {
    pub image: String,
    pub line: usize,
    pub of: usize,
    pub said: String,
    /// Why it was not made: which of its folders, and the line.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub broken: Option<(usize, Broken)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub made: bool,
}

/// What a kept image is, for its people. `base`: the file it was made on, without which it is of no use.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept { pub name: String, #[serde(default)] pub repo: String, pub commit: String, pub made_ms: u64, pub seconds: u64, #[serde(default)] pub base: PathBuf }

fn read<T: serde::de::DeserializeOwned>(at: &Path) -> Option<T> { std::fs::read(at).ok().and_then(|b| serde_json::from_slice(&b).ok()) }

/// Written whole or not at all: others read it meanwhile.
fn write(at: &Path, what: &impl Serialize) {
    let part = at.with_extension("part");
    let _ = std::fs::write(&part, serde_json::to_vec(what).unwrap_or_default()).and_then(|()| std::fs::rename(&part, at));
}

/// A job taken, its image there: what its VM is to be started with.
pub struct Ready {
    pub taken: superci_core::listener::Taken,
    pub keep: Keep,
    /// The image, and the hold on it that keeps it from being tidied away.
    pub image: PathBuf,
    _held: std::fs::File,
    /// How GitHub's worker ended, once it has.
    code: std::sync::Arc<std::sync::Mutex<Option<i32>>>,
}

/// Takes the job this process is for and has its image made, unless it is there. `Err` within: there is no more to do
/// (the job was cancelled, refused, or its image cannot be made, and GitHub was told so); why, for this computer's log.
///
/// `job["own"]` (see `Vms::start`): `word`, the image as the label names it; `jit`, the runner's registration; `check`,
/// the control plane's link that says whether the job may run; `runner`, the version of the image's runner; `base`,
/// the disk (a Mac's image) this computer's jobs are made on, and `on`, its name as SuperCI's image; `store`, where
/// the CI's own images are kept.
pub fn ready(job: &Value, dir: &Path) -> Result<Result<Ready, String>, String> {
    use superci_core::listener::Stop;
    use superci_job::{net, take};
    let text = |k: &str| job["own"][k].as_str().unwrap_or_default();
    let macos = job["os"] == "macos";
    let arch = if job["x64"] == true { "x64" } else { crate::arch() };
    let word = text("word");
    let me = take::me(Some(text("runner")).filter(|v| !v.is_empty()).unwrap_or(superci_core::route::RUNNER_VERSION), if macos { "macos" } else { "linux" }, arch);
    let (began, most) = (Instant::now(), Duration::from_secs(job["max_minutes"].as_u64().unwrap_or(360) * 60));
    let Some(taken) = take::job(text("jit"), &me, &|| began.elapsed() > most)? else { return Ok(Err("GitHub had no job for it".into())) };
    let keep = Keep::start(&taken, &me);
    let http = net::Net::default();
    let facts = taken.facts();
    let say = |state: &str, p: &Progress| write(&dir.join("image.json"), &json!({ "title": facts.name, "state": state, "image": word, "progress": p }));
    println!("Job {} of {} is taken; its image is {word}.", facts.name, facts.repo);
    say("reading", &Progress::default());
    // (Told to GitHub, whatever becomes of that: with the job's own machine gone, GitHub ends it by itself, later.)
    let over = |stop: Stop| {
        let told = net::again(4, || net::done(taken.stop(&http, &stop)));
        keep.over();
        Ok(Err(format!("{}: {}{}", stop.title, stop.why, told.map_or_else(|e| format!(" (GitHub was not told: {e})"), |()| String::new()))))
    };
    if let Some(link) = Some(text("check")).filter(|c| !c.is_empty()) {
        if let Some(why) = net::done(taken.refused(&http, link)) { return over(Stop { title: "SuperCI did not run this job".into(), why, file: None }) }
    }
    let named = match superci_core::job_image::named(word) { Ok(n) => n, Err(e) => return over(Stop::new(e)) };
    let recipe = match take::recipe(&taken, &named) { Ok(r) => r, Err(s) => return over(s) };
    let base = PathBuf::from(text("base"));
    // (What this computer's jobs are made on: another one is another machine, which only the label can ask for.)
    let on = text("on");
    let lowest = recipe.parts.first();
    let stop = |why: String| lowest.map_or_else(|| Stop::new(why.clone()), |p| p.stop(p.file.from_at, &why));
    if recipe.base.name != on {
        let label = if recipe.base.os != "linux" { format!("os={}", recipe.base.os) } else { format!("os={}", recipe.base.name) };
        return over(stop(format!("This is made on {}, and the job's machine is {on}. Write {label}/image={word} in the job's label", recipe.base.name)))
    }
    if let (Some(day), false) = (&recipe.day, macos) { return over(stop(format!("This computer has the newest {on} only, not the one of {day}. Leave :{day} out, or run the job on AWS"))) }
    let store = PathBuf::from(text("store"));
    // (A pull request from a fork has a room of its own: what it makes is for its own jobs, and goes with it.)
    let own = facts.fork.map(|n| store.join("forks").join(superci_core::crypto::sha256_hex(format!("{} {n}", facts.repo).as_bytes())));
    let version = base.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let fingerprints = recipe.fingerprints(&version, arch);
    let Some(last) = fingerprints.last() else { return over(Stop::new(format!("{word} is no image of one's own"))) };
    let find = || own.iter().chain([&store]).find_map(|s| hold(s, last));
    let put = own.as_ref().unwrap_or(&store);
    std::fs::create_dir_all(put).step().map_err(|e| format!("{}: {e}", put.display()))?;
    let made = put.join(format!("{last}.make"));
    let mut said = Progress::default();
    let mut tries = 0;
    let (image, held) = loop {
        if let Some(found) = find() { break found }
        // (One is made at a time: whoever has its lock makes it, and all wait.)
        if !crate::held(&made) {
            if let Some(broken) = read::<Progress>(&made.join("progress.json")).filter(|_| tries > 0).and_then(|p| p.broken) {
                let _ = std::fs::remove_dir_all(&made);
                let (folder, b) = broken;
                return over(recipe.parts.get(folder).map_or_else(|| Stop::new(b.why.clone()), |p| p.stop(b.at, &b.why)))
            }
            if tries == 3 { return over(Stop::new(format!("This computer could not make {word}: {}", last_words(&made)))) }
            tries += 1;
            let whose = if recipe.parts.last().is_some_and(|p| p.own) { facts.repo.clone() } else { String::new() };
            let begun = begin(&made, &recipe, whose, &version, arch, put, last, job, dir);
            if let Err(s) = begun { return over(s) }
        }
        if let Some(p) = read::<Progress>(&made.join("progress.json")).filter(|p| *p != said) { say("making", &p); said = p }
        if keep.cancelled_within(Duration::from_millis(500)).is_some() {
            let told = net::again(4, || net::done(taken.cancel(&http)));
            keep.over();
            return Ok(Err(format!("cancelled while {word} was being made, which goes on{}", told.map_or_else(|e| format!(" (GitHub was not told: {e})"), |()| String::new()))))
        }
    };
    say("running", &said);
    println!("{word} is there.");
    Ok(Ok(Ready { taken, keep, image, _held: held, code: Default::default() }))
}

impl Ready {
    /// What the job's VM asks for, served: the job, for GitHub's worker there. Where it is served on this computer, and
    /// its word.
    pub fn serve(&self, job: &Value) -> Result<(std::net::SocketAddr, String), String> {
        let jit = job["own"]["jit"].as_str().unwrap_or_default().to_string();
        let served = superci_job::serve::serve(Work::Do { job: self.taken.job.clone(), jit }, self.keep.clone(), Box::new(|_| Err("only where an image is made".into())), program(job["os"] == "macos")).step().map_err(|e| e.to_string())?;
        let code = self.code.clone();
        std::thread::spawn(move || for (said, answer) in served.hears.iter() {
            if let Said::Ended(c) = said { *code.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(c) }
            let _ = answer.send(Ok(()));
        });
        Ok((served.at, served.word))
    }

    /// The job's VM has ended: where GitHub's worker did not end the job itself, GitHub is told that it failed, and why.
    pub fn done(&self, ended: Result<String, String>) -> Result<String, String> {
        // (What the VM said last is heard before this: it goes off only once it was answered.)
        let code = *self.code.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let did = code.is_some_and(|c| superci_job::worker::DID.contains(&c));
        if !did {
            let http = superci_job::net::Net::default();
            let why = match (&ended, code) {
                (_, Some(c)) => format!("GitHub's runner stopped by itself in the job's machine (code {c})"),
                (Ok(how), None) => format!("The job's machine went off before the job was done ({how})"),
                (Err(e), None) => format!("The job's machine did not start: {e}"),
            };
            let stop = superci_core::listener::Stop { title: "The job's machine".into(), why, file: None };
            // (A job GitHub ended meanwhile, as one cancelled, takes no such word: no matter.)
            if let Err(e) = superci_job::net::again(4, || superci_job::net::done(self.taken.stop(&http, &stop))) { println!("GitHub was not told how the job ended: {e}") }
        }
        self.keep.over();
        ended
    }
}

/// What becomes of a job's image here, for the computer's own app: its name, whether it is read, made or there
/// (`reading`, `making`, `running`), and the line it is at. None: a job without one.
pub fn state(dir: &Path) -> Option<Value> { read(&dir.join("image.json")) }

/// A job's script told where its VM asks: first thing, in the variable the control plane's script goes by.
pub fn told(script: &str, word: &str) -> String {
    let line = format!("export SUPERCI_JOB=http://169.254.169.254:{PORT}/{word}\n");
    match script.split_once('\n') { Some((first, rest)) if first.starts_with("#!") => format!("{first}\n{line}{rest}"), _ => format!("{line}{script}") }
}

/// A kept image, and a hold on it: it stays until that is let go of. (Held first, then looked for: `tidy` takes the
/// same lock before it takes one away.)
fn hold(store: &Path, fingerprint: &str) -> Option<(PathBuf, std::fs::File)> {
    let (image, about) = (store.join(format!("{fingerprint}.img")), store.join(format!("{fingerprint}.json")));
    let f = std::fs::File::open(&about).ok()?;
    f.lock_shared().ok()?;
    if !image.exists() || !about.exists() { return None }
    // (Used now: what `tidy` goes by.)
    let _ = std::fs::File::options().append(true).open(&image).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    Some((image, f))
}

/// The last a build said before it stopped without a word of its own.
fn last_words(made: &Path) -> String {
    let log = std::fs::read_to_string(made.join("make.log")).unwrap_or_default();
    log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it stopped").trim().to_string()
}

/// Begins making an image: its files fetched here (with the job's own sign-in, which the making is not given), then a
/// process of its own.
#[allow(clippy::too_many_arguments)]
fn begin(made: &Path, recipe: &superci_core::listener::Recipe, repo: String, base: &str, arch: &str, put: &Path, last: &str, job: &Value, dir: &Path) -> Result<(), superci_core::listener::Stop> {
    use superci_core::listener::Stop;
    let failed = |e: String| Stop::new(format!("This computer could not begin to make it: {e}"));
    // (Its lock first, beside the folder: two jobs that find none being made at the same moment do not both begin.)
    let lock = std::fs::File::create(made.with_extension("lock")).step().map_err(|e| failed(e.to_string()))?;
    lock.lock().step().map_err(|e| failed(e.to_string()))?;
    if crate::held(made) || put.join(format!("{last}.img")).exists() { return Ok(()) }
    let _ = std::fs::remove_dir_all(made);
    crate::os::private_dir(made).step().map_err(|e| failed(e.to_string()))?;
    let files = made.join("files");
    let folders = superci_job::take::folders(recipe, base, arch, &files)?;
    let below: Vec<&str> = std::iter::once(base).chain(folders.iter().map(|f| f.fingerprint.as_str())).collect();
    let keys = folders.iter().zip(&recipe.parts).zip(below).map(|((f, p), below)| superci_job::lines::keys(f, &p.file, below)).collect();
    let order = Order {
        folders, keys, base: PathBuf::from(job["own"]["base"].as_str().unwrap_or_default()), to: put.join(format!("{last}.img")), repo,
        cpu: job["cpu"].as_u64().unwrap_or(2) as u32, memory_mb: job["memory_mb"].as_u64().unwrap_or(4096), kit: job["kit"].as_str().map(str::to_string), x64: job["x64"] == true, macos: job["os"] == "macos",
        most_gb: job["own"]["most_gb"].as_u64().unwrap_or(MOST_GB),
        job: dir.file_name().unwrap_or_default().to_string_lossy().into_owned(),
    };
    write(&made.join("order.json"), &order);
    spawn(made).map_err(failed)
}

/// Starts the process that makes the image in `made`, apart from this one; its lock is held as long as it or its VM
/// runs (as a job's is: see `Vms::job_process`).
fn spawn(made: &Path) -> Result<(), String> {
    let said = |e: std::io::Error| e.to_string();
    let log = std::fs::File::create(made.join("make.log")).step().map_err(said)?;
    // (This very program, though an update put another in its place since: on Linux its own file is found still.)
    let me = if cfg!(target_os = "linux") { "/proc/self/exe".into() } else { std::env::current_exe().step().map_err(said)? };
    let mut c = std::process::Command::new(me);
    c.arg("image").arg(format!("--dir={}", made.display()));
    let lock = std::fs::File::create(made.join("lock")).step().map_err(said)?;
    #[cfg(unix)]
    lock.lock().step().map_err(said)?;
    #[cfg(windows)]
    let lock = { drop(lock); std::process::Stdio::null() };
    let child = crate::os::spawn_apart(c.stdin(lock).stdout(log.try_clone().step().map_err(said)?).stderr(log)).step().map_err(said)?;
    let _ = std::fs::write(made.join("pid"), child.id().to_string());
    // (On Windows it takes its lock itself: waited for, so that nobody takes it for ended before it has begun.)
    #[cfg(windows)]
    for _ in 0..100 { if crate::held(made) { break } std::thread::sleep(Duration::from_millis(50)); }
    // (Waited for by a thread of this process, while there is one: it is its child.)
    std::thread::spawn(move || { let mut child = child; let _ = child.wait(); });
    Ok(())
}

/// Where a build begins: the disk kept after the last line that is as it was, or of the last folder made before; how
/// many folders that has whole, and how many lines of the next.
fn from(order: &Order) -> (Option<PathBuf>, (usize, usize)) {
    let own = order.to.parent().unwrap_or(&order.to);
    // (A fork's pull request finds what the others kept too, and never the other way round.)
    let stores: Vec<&Path> = std::iter::once(own).chain(own.parent().filter(|p| p.file_name().is_some_and(|n| n == "forks")).and_then(Path::parent)).collect();
    let find = |name: String| stores.iter().map(|s| s.join(&name)).find(|p| p.exists());
    for (n, f) in order.folders.iter().enumerate().rev() {
        if let Some(p) = find(format!("{}.img", f.fingerprint)) { return (Some(p), (n + 1, 0)) }
        for (l, key) in order.keys.get(n).map_or(&[][..], Vec::as_slice).iter().enumerate().rev() {
            if let Some(p) = find(format!("lines/{key}.img")) { return (Some(p), (n, l + 1)) }
        }
    }
    (None, (0, 0))
}

/// Makes the image whose order is in `dir` (`superci-host image`), to its end: made and kept, or why not, in its
/// `progress.json`.
pub fn make(dir: &Path) -> Result<String, String> {
    let order: Order = read(&dir.join("order.json")).ok_or("no order.json")?;
    let began = Instant::now();
    let name = order.folders.last().map(|f| f.name.clone()).unwrap_or_default();
    let (start, done) = from(&order);
    let own = dir.join("own.raw");
    match &start {
        Some(p) => { let _ = std::fs::File::options().append(true).open(p).and_then(|f| f.set_modified(std::time::SystemTime::now())); crate::os::copy(p, &own).step().map_err(|e| format!("its disk: {e}"))? }
        None => { crate::os::sparse(&own, order.most_gb.clamp(1, MOST_GB) << 30).step().map_err(|e| format!("its disk: {e}"))?; }
    }
    let lines = order.to.parent().unwrap_or(dir).join("lines");
    let _ = std::fs::create_dir_all(&lines);
    let served = superci_job::serve::serve(Work::Make { folders: order.folders.clone(), done, files: dir.join("files") }, Keep::default(), Box::new(|v| Err(format!("Xcode {v} is copied from a Mac, and this computer is none"))), program(order.macos)).step().map_err(|e| e.to_string())?;
    let address = format!("http://169.254.169.254:{PORT}/{}", served.word);
    let heard = std::sync::Arc::new(std::sync::Mutex::new((Progress { image: name.clone(), ..Progress::default() }, Instant::now())));
    let (h, own2, dir2, keys) = (heard.clone(), own.clone(), dir.to_path_buf(), order.keys.clone());
    let folders: Vec<String> = order.folders.iter().map(|f| f.name.clone()).collect();
    std::thread::spawn(move || {
        let mut log = std::fs::File::create(dir2.join("log.txt")).ok();
        let mut room = 20 << 20usize;
        for (said, answer) in served.hears.iter() {
            let mut h = h.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (p, kept) = &mut *h;
            match said {
                Said::Began => *kept = Instant::now(),
                Said::Line { folder, line, of, said } => {
                    let line_said = format!("{} {line}/{of}  {said}\n", folders.get(folder).map_or("", String::as_str));
                    if let Some(f) = &mut log { let _ = std::io::Write::write_all(f, line_said.as_bytes()); }
                    (p.image, p.line, p.of, p.said) = (folders.get(folder).cloned().unwrap_or_default(), line, of, said);
                    write(&dir2.join("progress.json"), &*p);
                }
                Said::Output(text) => if text.len() <= room { room -= text.len(); if let Some(f) = &mut log { let _ = std::io::Write::write_all(f, text.as_bytes()); } },
                Said::Done { folder, line } => if let Some(key) = keys.get(folder).and_then(|k| k.get(line - 1)).filter(|_| kept.elapsed() >= WORTH) {
                    // (Not kept, for want of room or whatever else: the next try does the line again.)
                    if let Err(e) = crate::os::copy(&own2, &lines.join(format!("{key}.img"))) { println!("line {line} is not kept: {e}") }
                    *kept = Instant::now();
                },
                Said::Broken { folder, broken } => { p.broken = Some((folder, broken)); write(&dir2.join("progress.json"), &*p) }
                Said::Made => p.made = true,
                Said::Ended(_) => {}
            }
            drop(h);
            let _ = answer.send(Ok(()));
        }
    });
    let ended = vm(&order, &own, start.is_some(), &address, served.at, dir);
    let (mut p, _) = heard.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    if !p.made {
        let _ = std::fs::remove_file(&own);
        let ended = ended.map_err(|e| format!("its VM: {e}"))?;
        if p.broken.is_none() && p.line > 0 {
            // (No word of its own: the line itself ended the machine, or its time is over.)
            let folder = order.folders.iter().position(|f| f.name == p.image).unwrap_or(0);
            let why = if ended.over { "it was not done after two hours".to_string() } else { format!("the machine went off at this line ({}). A line cannot restart it", p.said) };
            let at = crate::images::line_at(dir, &order.folders[folder], p.line);
            p.broken = Some((folder, Broken { at, why }));
            write(&dir.join("progress.json"), &p);
        }
        return match &p.broken { Some((_, b)) => Err(format!("line {}: {}", b.at, b.why)), None => Err(format!("its VM {}: {}", ended.status, ended.console.lines().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" · "))) }
    }
    let last = order.folders.last().ok_or("an image of nothing")?;
    write(&order.to.with_extension("json"), &Kept { name: last.name.clone(), repo: order.repo.clone(), commit: last.commit.clone(), made_ms: crate::now_ms(), seconds: began.elapsed().as_secs(), base: order.base.clone() });
    std::fs::rename(&own, &order.to).step().map_err(|e| e.to_string())?;
    write(&dir.join("progress.json"), &p);
    let _ = std::fs::copy(dir.join("log.txt"), order.to.with_extension("log"));
    Ok(format!("{name} is made, in {} s", began.elapsed().as_secs()))
}

/// Which line of its file a folder's `n`th one is.
fn line_at(dir: &Path, folder: &Folder, n: usize) -> usize {
    let text = folder.entries.iter().find(|e| e.path == "Dockerfile").and_then(|e| std::fs::read_to_string(dir.join("files").join(&e.id)).ok()).unwrap_or_default();
    superci_core::dockerfile::read(&text).ok().and_then(|f| f.lines.get(n.saturating_sub(1)).map(|l| l.at)).unwrap_or(1)
}

/// What a VM an image is made in runs, as root: this program's other half, fetched from this computer.
fn script(address: &str) -> String {
    format!("exec 2>&1\nmkdir -p /run/superci\ncurl -fsS --retry 3 -m 60 -o /run/superci/superci-job http://169.254.169.254:{PORT}/program && chmod 755 /run/superci/superci-job && /run/superci/superci-job vm {address}\n")
}

fn vm(order: &Order, own: &Path, more: bool, address: &str, at: std::net::SocketAddr, dir: &Path) -> Result<crate::vm::Ended, String> {
    if order.macos { return Err("macOS images are made on a Mac".into()) }
    let mut config = json!({
        "root": { "base": crate::vm::disk_device(0), "own": crate::vm::disk_device(1), "image": if more { "more" } else { "new" } },
        "run": ["/bin/bash", "-c", script(address)],
        "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
    });
    if crate::image::boots_systemd(&order.base.to_string_lossy()) { config["boot"] = "systemd".into() }
    crate::vm::run(&crate::vm::Kit::find(order.kit.as_deref()).step()?, crate::vm::Boot {
        cpus: order.cpu, memory_mb: order.memory_mb, kernel: crate::kernel::beside(&order.base), disks: vec![(order.base.clone(), true), (own.to_path_buf(), false)],
        config: config.to_string().into_bytes(), forward: vec![(PORT, at)], dir: dir.to_path_buf(), most: LONGEST, rosetta: order.x64,
    })
}

/// The images being made whose job has ended (`jobs`: those that run here, by their keys): each its CPUs, its memory
/// and whether it is macOS. The computer has less room by that. (While its job waits for it, it has the job's.)
pub fn at_work(images: &Path, jobs: &dyn Fn(&str) -> bool) -> Vec<(u32, u64, bool)> {
    makes(images).into_iter().filter(|d| crate::held(d)).filter_map(|d| read::<Order>(&d.join("order.json"))).filter(|o| !jobs(&o.job)).map(|o| (o.cpu, o.memory_mb, o.macos)).collect()
}

/// The folders images are made in, of every CI and their forks.
fn makes(images: &Path) -> Vec<PathBuf> { stores(images).iter().flat_map(|s| list(s)).filter(|p| p.extension().is_some_and(|e| e == "make")).collect() }

fn list(dir: &Path) -> Vec<PathBuf> { std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect() }

/// Each folder with images: a CI's, and its forks' pull requests'.
fn stores(images: &Path) -> Vec<PathBuf> { list(images).into_iter().filter(|p| p.is_dir()).flat_map(|s| list(&s.join("forks")).into_iter().chain([s]).collect::<Vec<_>>()).collect() }

/// Ends what is being made for a CI this computer no longer serves, and takes away all it kept.
pub fn forget(store: &Path) {
    for d in list(store).into_iter().chain(list(&store.join("forks")).iter().flat_map(|f| list(f))).filter(|p| p.extension().is_some_and(|e| e == "make") && crate::held(p)) {
        if let Some(pid) = std::fs::read_to_string(d.join("pid")).ok().and_then(|p| p.parse().ok()) { crate::os::end(pid) }
    }
    let _ = std::fs::remove_dir_all(store);
}

/// What a computer says of a CI's images (`superci_core::hosts::Image`): those it keeps, the last used first, and those
/// it makes now. Not what a fork's pull request made: that is for its own jobs alone.
pub fn said(store: &Path) -> Vec<Value> {
    let mut all: Vec<(std::time::SystemTime, Value)> = vec![];
    for p in list(store) {
        let id = p.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        match p.extension().and_then(|e| e.to_str()) {
            Some("img") => {
                let (Some(k), Ok(m)) = (read::<Kept>(&p.with_extension("json")), p.metadata()) else { continue };
                all.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), json!({ "name": k.name, "repo": k.repo, "commit": k.commit, "id": id, "made_ms": k.made_ms, "seconds": k.seconds, "bytes": size(&p, &m) })));
            }
            Some("make") if crate::held(&p) => {
                let Some(o) = read::<Order>(&p.join("order.json")) else { continue };
                let (last, g) = (o.folders.last(), read::<Progress>(&p.join("progress.json")).unwrap_or_default());
                all.push((std::time::SystemTime::now(), json!({ "name": last.map(|f| &f.name), "repo": o.repo, "commit": last.map(|f| &f.commit), "id": id, "making": { "line": g.line, "of": g.of, "said": g.said } })));
            }
            _ => {}
        }
    }
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    all.into_iter().map(|a| a.1).collect()
}

/// What an image takes on this computer's disk (a Mac's image is a folder).
fn size(p: &Path, m: &std::fs::Metadata) -> u64 { if m.is_dir() { crate::size_of(p) } else { crate::os::on_disk(p, m) } }

/// What all the CIs' images take here, in GB.
pub fn kept_gb(images: &Path) -> u64 {
    stores(images).iter().flat_map(|s| list(s).into_iter().chain(list(&s.join("lines")))).filter(|p| p.extension().is_some_and(|e| e == "img")).filter_map(|p| p.metadata().ok().map(|m| size(&p, &m))).sum::<u64>() >> 30
}

/// Takes away what is not used: what was left half made, what is unused for a month (a line's disk for a week), what was
/// made on a base this computer has no more, and then what is unused for longest until all of it is within `most` bytes
/// (the last used stays though it be larger alone: it would be made again for each job) and within `given`, what its
/// owner gave jobs and images less what the jobs running may use. What a job runs on stays.
pub fn tidy(images: &Path, most: u64, given: Option<u64>) {
    let now = std::time::SystemTime::now();
    let mut all: Vec<(std::time::SystemTime, u64, PathBuf)> = vec![];
    for s in stores(images) {
        for p in list(&s).into_iter().chain(list(&s.join("lines"))) {
            let Ok(m) = p.metadata() else { continue };
            let age = m.modified().ok().and_then(|t| now.duration_since(t).ok()).unwrap_or_default();
            match p.extension().and_then(|e| e.to_str()) {
                Some("img") => all.push((m.modified().unwrap_or(now), size(&p, &m), p)),
                // (Left by a build that ended, its error read by the jobs that waited; or by a copy cut short.)
                Some("make") if age > Duration::from_secs(600) && !crate::held(&p) => { let _ = std::fs::remove_dir_all(&p); let _ = std::fs::remove_file(p.with_extension("lock")); }
                Some("copy" | "part") if age > LONGEST => { let _ = std::fs::remove_file(&p); }
                _ => {}
            }
        }
    }
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut sum = 0;
    for (n, (at, size, p)) in all.into_iter().enumerate() {
        sum += size;
        let about = p.with_extension("json");
        let line = p.parent().is_some_and(|d| d.file_name().is_some_and(|n| n == "lines"));
        let of_use = line || read::<Kept>(&about).is_none_or(|k| k.base.exists());
        if of_use && (n == 0 || sum <= most) && given.is_none_or(|g| sum <= g) && now.duration_since(at).unwrap_or_default() < if line { OLD / 4 } else { OLD } { continue }
        // (One a job began on is held: it stays, and counts.)
        let held = std::fs::File::open(&about).ok();
        if held.as_ref().is_some_and(|f| f.try_lock().is_err()) { continue }
        if if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }.is_ok() { sum -= size }
        for e in ["json", "log"] { let _ = std::fs::remove_file(p.with_extension(e)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What goes: an image unused for longest while all are beyond what they may take, one whose base is gone, and a
    /// line's disk unused for a week. What stays: one a job runs on, and the last used however large, unless the
    /// computer's owner gave less.
    #[test]
    fn unused_images_make_room_and_one_in_use_stays() {
        let top = std::env::temp_dir().join(format!("superci-images-{}", std::process::id()));
        let (store, base) = (top.join("h1"), top.join("base.raw"));
        let ago = |days: u64| std::time::SystemTime::now() - Duration::from_secs(days * 86_400);
        let make = |name: &str, base: &Path, days: u64| {
            let p = store.join(format!("{name}.img"));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![7u8; 1 << 20]).unwrap();
            std::fs::File::options().append(true).open(&p).unwrap().set_modified(ago(days)).unwrap();
            write(&p.with_extension("json"), &Kept { name: "ios".into(), repo: "acme/app".into(), commit: "0f1e".into(), made_ms: 1, seconds: 2, base: base.to_path_buf() });
        };
        let left = || { let mut l: Vec<String> = list(&store).into_iter().chain(list(&store.join("lines"))).filter(|p| p.extension().is_some_and(|e| e == "img")).map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect(); l.sort(); l };
        let all = || { let _ = std::fs::remove_dir_all(&top); std::fs::create_dir_all(&top).unwrap(); std::fs::write(&base, "x").unwrap(); for (n, d) in [("new", 0), ("used", 2), ("old", 5), ("ancient", 40)] { make(n, &base, d) } make("gone", &top.join("no.raw"), 1); make("lines/fresh", &base, 3); make("lines/stale", &base, 9); };
        all();
        tidy(&top, u64::MAX, None);
        assert_eq!(left(), ["fresh", "new", "old", "used"]);
        assert_eq!(said(&store).iter().map(|i| i["id"].as_str().unwrap()).collect::<Vec<_>>(), ["new", "used", "old"], "the last used first");
        // Room for two of them.
        tidy(&top, 5 << 19, None);
        assert_eq!(left(), ["new", "used"]);
        // The last used stays though alone it is larger, but not beyond what the owner gave; one a job runs on stays.
        all();
        tidy(&top, 1, None);
        assert_eq!(left(), ["new"]);
        all();
        let held = hold(&store, "used").unwrap();
        tidy(&top, u64::MAX, Some(0));
        assert_eq!(left(), ["used"]);
        drop(held);
        forget(&store);
        assert!(!store.exists());
        let _ = std::fs::remove_dir_all(&top);
    }
}
