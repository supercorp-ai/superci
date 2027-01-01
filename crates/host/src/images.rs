//! Images of one's own for jobs, on this computer. A job that names one is taken by its own process here (`ready`),
//! which reads what the image is made of, then waits until this computer has it. It is made in a VM no job runs in, by
//! a process of its own (`superci-host image --dir=…`, `make`): a job cancelled meanwhile leaves it at work, and other
//! jobs that name it wait for the same one.
//!
//! What is kept, in the CI's own folder (`images/<computer's id>/`), each under a fingerprint of what it is made of:
//! `<fingerprint>.img`, a disk with what its lines changed (a Mac's: a folder, as the one it is made on);
//! `<fingerprint>.json`, what it is (`Kept`); `lines/<key>.img`,
//! the same disk after a line, so the next try goes on from there; `<fingerprint>.make/`, one being made. The one unused
//! for longest goes when room is needed (`tidy`); one a job has begun on never does: the job holds a lock on it.
use crate::faults::Step;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use superci_core::kept_images::Has;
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

/// Whether this computer can take jobs with images of one's own, of each system. (Where a test's program stands in for
/// VMs, it can.)
pub fn able(macos: bool) -> bool { program(macos).len() + stood_in() > 0 }
#[cfg(debug_assertions)]
fn stood_in() -> usize { std::env::var_os("SUPERCI_HOST_BOOT").is_some().into() }
#[cfg(not(debug_assertions))]
fn stood_in() -> usize { 0 }

/// How long making an image may take: a line without end does not hold a computer.
const LONGEST: Duration = Duration::from_secs(2 * 3600);
fn longest() -> Duration { said_ms("SUPERCI_HOST_LONGEST_MS", LONGEST) }
/// How large an image may grow (what its lines add).
const MOST_GB: u64 = 100;
/// A disk is kept after a line only when what was done since the last one took this long: a copy takes time and room
/// where the computer's disk cannot share it.
const WORTH: Duration = Duration::from_secs(if cfg!(target_os = "macos") { 1 } else { 10 });
fn worth() -> Duration { said_ms("SUPERCI_HOST_WORTH_MS", WORTH) }
/// (Another time than ours, in a debug build where a test says so.)
#[cfg(debug_assertions)]
fn said_ms(name: &str, ours: Duration) -> Duration { std::env::var(name).ok().and_then(|v| v.parse().ok()).map_or(ours, Duration::from_millis) }
#[cfg(not(debug_assertions))]
fn said_ms(_: &str, ours: Duration) -> Duration { ours }
/// What is unused this long goes, whatever room there is.
const OLD: Duration = Duration::from_secs(30 * 86_400);

/// The macOS before the newest that images are made on too (`superci/macos-26-base`): the last of each version, by its
/// build, and where Apple has it. (Its own list names the newest alone.)
const OLDER: [(u32, &str, &str); 1] = [(26, "25G83", "https://updates.cdn-apple.com/2026SummerFCS/fullrestores/140-75212/A2A24B94-1FC1-45A3-93F7-C51B02AF1F4D/UniversalMac_26.6.2_25G83_Restore.ipsw")];
/// What making one of them takes on the disk (Apple's download beside the installed one), in GB.
const OLDER_GB: u64 = 60;

/// The macOS version of an image by its folder's name, a build ("26C62-2": macOS 27; Apple numbers them so since 26).
fn mac_version(image: &Path) -> Option<u32> {
    let name = image.file_name().unwrap_or_default().to_string_lossy().into_owned();
    name.split(|c: char| !c.is_ascii_digit()).find_map(|n| n.parse::<u32>().ok()).filter(|n| *n >= 25).map(|n| n + 1)
}

/// What a Mac makes images on, by SuperCI's names (`superci_core::job_image::BASES`), with its folder: the macOS its jobs
/// run on (`newest`), and those before it, each made when an image first asks for it.
pub fn macs(newest: &Path) -> Vec<(String, PathBuf)> {
    let Some(v) = mac_version(newest) else { return vec![] };
    let all = newest.parent().and_then(Path::parent).unwrap_or(newest);
    let older = OLDER.iter().filter(|o| o.0 < v).map(|(n, build, _)| (format!("macos-{n}"), all.join(format!("macos-{n}")).join(format!("{build}-{}", crate::MACOS_SETUP))));
    std::iter::once((format!("macos-{v}"), newest.to_path_buf())).chain(older).collect()
}

/// GitHub's small image, by its name; what making it takes on the disk (its layers beside the disk made of them), in GB;
/// and how it is made: made otherwise, it is made again.
pub use superci_core::job_image::SLIM;
const SLIM_GB: u64 = 10;
const SLIM_SETUP: u32 = 1;
/// The disk in its folder that VMs start from.
const SLIM_DISK: &str = "disk.img";

/// Where it is here, for jobs of `arch`: a folder, made when a job first asks for it, and taken away as an older macOS is
/// once none has for a month. (No dots in its name: what is beside it is named by it.)
pub fn slim(folder: &Path, arch: &str) -> PathBuf { folder.join(SLIM).join(format!("{}-{SLIM_SETUP}-{arch}", superci_core::ours::SLIM_BUILD.replace('.', "-"))) }

/// The room there must be for a job on it, in GB, besides the job's own disk.
pub fn before_slim(folder: &Path, x64: bool) -> u64 {
    let archs = [crate::arch(), "x64"].into_iter().take(1 + usize::from(x64));
    archs.filter(|a| !there(&slim(folder, a))).count() as u64 * SLIM_GB
}

/// The disk a Linux VM starts from, of what an image is made on.
fn disk_of(base: &Path) -> PathBuf { if base.join("ready").is_file() { base.join(SLIM_DISK) } else { base.to_path_buf() } }

/// Makes it, of GitHub's files: with GitHub's newest runner and its kernel, as the disk of the full image has them.
fn make_slim(order: &Order) -> Result<String, String> {
    let (at, arch) = (order.to.as_path(), if order.x64 { "x64" } else { crate::arch() });
    let beside = at.parent().unwrap_or(at);
    let free = crate::free_gb(beside).unwrap_or(u64::MAX);
    if free < SLIM_GB { return Err(format!("{SLIM} needs about {SLIM_GB} GB while it is made, and {free} GB is free here")) }
    // (Beside it, not in the folder it is made in: what was fetched stays for the next try.)
    let (blobs, disks) = (beside.join(format!("layers-{arch}")), beside.join(format!("disks-{arch}")));
    let made = slim_disk(order, &superci_core::ours::slim_on(arch), &blobs, &disks)?;
    // (Not `.part`: what is known of it is written by way of that.)
    let part = at.with_extension("copy");
    let _ = std::fs::remove_dir_all(&part);
    let said = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(&part).step().map_err(said)?;
    let disk = part.join(SLIM_DISK);
    std::fs::rename(&made, &disk).step().map_err(said)?;
    std::fs::rename(crate::kernel::beside(&made), crate::kernel::beside(&disk)).step().map_err(said)?;
    std::fs::write(part.join("ready"), "").step().map_err(said)?;
    write(&at.with_extension("json"), &Kept { name: SLIM.into(), repo: String::new(), commit: superci_core::ours::SLIM_BUILD.into(), made_ms: crate::now_ms(), seconds: 0, base: at.into(), xcodes: vec![], has: Has::default(), lines: vec![] });
    let _ = std::fs::remove_dir_all(at);
    std::fs::rename(&part, at).step().map_err(said)?;
    for d in [&blobs, &disks] { let _ = std::fs::remove_dir_all(d); }
    Ok(format!("{SLIM} is made"))
}

/// Its disk, its kernel beside it. (A test's, in a debug build where VMs are stood in for: any file is one.)
fn slim_disk(order: &Order, image: &str, blobs: &Path, disks: &Path) -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    if let Some(given) = std::env::var_os("SUPERCI_HOST_SLIM") {
        let disk = disks.join("given");
        let kernel = crate::kernel::beside(&disk);
        eprintln!("Pulling {image}.");
        return std::fs::create_dir_all(&kernel).and_then(|()| std::fs::copy(given, &disk)).map(|_| disk).map_err(|e| e.to_string())
    }
    if order.x64 { crate::image::amd64() }
    let kit = crate::vm::Kit::find(order.kit.as_deref()).step()?;
    let mut images = vec![];
    for (image, only) in [(image, ""), (crate::RUNNER_IMAGE, "home/runner/")] {
        eprintln!("Pulling {image}.");
        images.push(crate::image::pull(image, only, blobs).step()?);
    }
    let kernel = crate::kernel::pin(Some(24));
    images.push(crate::kernel::layers(&kernel, blobs).step()?);
    eprintln!("Unpacking {} layers in a VM.", images.iter().map(|i| i.layers.len()).sum::<usize>());
    // (Made to be a container, it has no modprobe, which its kernel loads what Docker needs by.)
    crate::image::disk(&kit, &images, blobs, disks, &["kmod"], &kernel)
}

/// The room there must be to make an image on one of them, in GB, besides what the image may grow to.
pub fn before(base: &Path) -> u64 { if base.join("ready").is_file() { 0 } else { OLDER_GB } }

/// What making an image is given (`order.json` in its folder): nothing of the job's own.
#[derive(Serialize, Deserialize)]
pub struct Order {
    /// None: it is one of the older macOS itself that is made, at `to`.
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
    /// How many macOS jobs run here at once, each with a saved machine of its own.
    #[serde(default)] places: u32,
    /// This computer's own folder: where a Mac's copies of its Xcodes are.
    #[serde(default)] folder: PathBuf,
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
    #[serde(default, skip_serializing_if = "Has::is_empty")] pub has: Has,
}

/// What a kept image is, for its people. `base`: the file it was made on, without which it is of no use; `xcodes`: those
/// in it, by version; `lines`: the names its own lines' disks have.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Kept { pub name: String, #[serde(default)] pub repo: String, pub commit: String, pub made_ms: u64, pub seconds: u64, #[serde(default)] pub base: PathBuf, #[serde(default)] pub xcodes: Vec<String>, #[serde(default)] pub has: Has, #[serde(default)] pub lines: Vec<String> }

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
    /// The disk its VM starts from, where that is not the one of this computer's jobs, held likewise.
    pub on: Option<PathBuf>,
    _on: Option<std::fs::File>,
    /// How GitHub's worker ended, once it has.
    code: std::sync::Arc<std::sync::Mutex<Option<i32>>>,
    /// The end of its machine's log, where the job did not begin there.
    why: std::sync::Arc<std::sync::Mutex<String>>,
}

/// Takes the job this process is for and has its image made, unless it is there. `Err` within: there is no more to do
/// (the job was cancelled, refused, or its image cannot be made, and GitHub was told so); why, for this computer's log.
///
/// `job["own"]` (see `Vms::start`): `word`, the image as the label names it; `jit`, the runner's registration; `check`,
/// the control plane's link that says whether the job may run; `runner`, the version of the image's runner; `bases`,
/// the disks (a Mac's images) images are made on here, by SuperCI's names for their systems; `xcodes`, which one a name
/// without a number means, by its major version, as the control plane says it; `store`, where the CI's own images are kept;
/// `folder`, this computer's own.
pub fn ready(job: &Value, dir: &Path) -> Result<Result<Ready, String>, String> {
    use superci_job::take;
    let text = |k: &str| job["own"][k].as_str().unwrap_or_default();
    let macos = job["os"] == "macos";
    let arch = arch(job);
    let word = text("word");
    let me = take::me(Some(text("runner")).filter(|v| !v.is_empty()).unwrap_or(superci_core::route::RUNNER_VERSION), if macos { "macos" } else { "linux" }, arch);
    let (began, most) = (Instant::now(), Duration::from_secs(job["max_minutes"].as_u64().unwrap_or(360) * 60));
    // (`log`: the file its making writes to.)
    let log = std::cell::RefCell::new(None::<PathBuf>);
    let say = |title: &str, state: &str, p: &Progress| write(&dir.join("image.json"), &json!({ "title": title, "state": state, "image": word, "progress": p, "log": *log.borrow() }));
    let begun = take::begin(text("jit"), &me, Some(text("check")), word, &|| began.elapsed() > most, &mut |facts| {
        println!("Job {} of {} is taken{}.", facts.name, facts.repo, if word.is_empty() { String::new() } else { format!("; its image is {word}") });
        say(&facts.name, "reading", &Progress::default());
    })?;
    let stopped = |title: &str, p: &Progress, why: &str, xcode: Option<&str>| write(&dir.join("image.json"), &json!({ "title": title, "state": "stopped", "image": word, "progress": p, "log": *log.borrow(), "why": why, "xcode": xcode }));
    let take::Begun { taken, keep, recipe } = match begun { Ok(b) => b, Err(why) => { if !word.is_empty() { stopped("", &Progress::default(), &why, None) } return Ok(Err(why)) } };
    let facts = taken.facts();
    let say = |state: &str, p: &Progress| say(&facts.name, state, p);
    let store = PathBuf::from(text("store"));
    // (A pull request from a fork has a room of its own: what it makes is for its own jobs, and goes with it.)
    let fork = facts.fork.map(|n| store.join("forks").join(superci_core::crypto::sha256_hex(format!("{} {n}", facts.repo).as_bytes())));
    let here = Here {
        macos, arch, folder: PathBuf::from(text("folder")), stores: fork.into_iter().chain([store]).collect(), bases: job["own"]["bases"].as_object().cloned().unwrap_or_default(), xcodes: job["own"]["xcodes"].clone(), repo: facts.repo.clone(),
        cpu: job["cpu"].as_u64().unwrap_or(2) as u32, memory_mb: job["memory_mb"].as_u64().unwrap_or(4096), kit: job["kit"].as_str().map(str::to_string),
        most_gb: job["own"]["most_gb"].as_u64().unwrap_or(MOST_GB), places: job["own"]["places"].as_u64().unwrap_or(1) as u32, job: dir.file_name().unwrap_or_default().to_string_lossy().into_owned(),
    };
    let last = std::cell::RefCell::new(Progress::default());
    // What its making says goes to the job's log as it comes: each line of the file with its output.
    let output = std::cell::RefCell::new(None::<(PathBuf, Tail)>);
    let follow = || if let Some((_, t)) = output.borrow_mut().as_mut() { let more = t.lines(); if !more.is_empty() { keep.say(&more) } };
    // (A GitLab job whose tag names no image, or a system alone: the computer's own disk for that.)
    let plain = recipe.as_ref().map(|r| r.base.system()).filter(|_| !macos);
    let small = plain.as_deref() == Some(SLIM);
    let found = match recipe.filter(|_| small || plain.as_ref().is_none_or(|p| p != word)) {
        None => here.base(plain.as_deref()).map(Some),
        Some(recipe) => here.recipe(recipe, word).and_then(|recipe| here.made(&recipe, &mut |p, made| {
            *log.borrow_mut() = Some(made.join("log.txt"));
            say("making", p);
            if p.of > 0 && output.borrow().as_ref().is_none_or(|(of, _)| of != made) {
                follow();
                *output.borrow_mut() = Some((made.into(), Tail::of(&made.join("log.txt"))));
            }
            // (An older macOS has no lines: that it is made first is said once.)
            if p.of == 0 && p.image != last.borrow().image { keep.say(&format!("{} is being made first\n", p.image)) }
            *last.borrow_mut() = p.clone();
        }, &|| { follow(); keep.cancelled_within(Duration::from_millis(500)).is_some() })),
    };
    follow();
    let (image, held) = match found {
        Ok(Some(there)) => there,
        // (It goes on being made, for the next.)
        Ok(None) => return Ok(Err(take::cancelled(&taken, &keep, word))),
        Err(s) => {
            stopped(&facts.name, &last.borrow(), &s.why, s.xcode.as_deref());
            return Ok(Err(take::over(&taken, &keep, s)))
        }
    };
    // (On GitHub's small image: its disk in place of this computer's own. Taken away at this very moment, its VM says that
    // its disk is not there.)
    let on = small.then(|| slim(&here.folder, arch));
    let its = on.as_deref().and_then(hold).map(|(_, held)| held);
    say("running", &last.borrow());
    if !word.is_empty() { println!("{word} is there."); keep.say(&format!("{word} is there.\n")) }
    Ok(Ok(Ready { taken, keep, image, _held: held, on: on.as_deref().map(disk_of), _on: its, code: Default::default(), why: Default::default() }))
}

/// Which processor a job is for: this computer's own, or x64 (by Rosetta, on a Mac).
fn arch(job: &Value) -> &'static str { if job["x64"] == true { "x64" } else { crate::arch() } }

/// Why it cannot be made here: this Mac has not that Xcode. (The Mac's own lack, not the job's: GitLab's `retry:` can
/// tell it from a line that failed, and another Mac may have it.)
fn lacks(recipe: &superci_core::listener::Recipe, version: &str, has: &[String]) -> superci_core::listener::Stop {
    superci_core::listener::Stop { xcode: Some(version.to_string()), machine: true, ..recipe.stop(&crate::xcodes::missing(version, has)) }
}

/// Where an image is made and found on this computer, and for whom.
pub struct Here<'a> {
    pub macos: bool, pub arch: &'a str,
    /// This computer's own folder.
    pub folder: PathBuf,
    /// Where these people's images are kept, the one a new one goes to first.
    pub stores: Vec<PathBuf>,
    /// What images are made on here, by SuperCI's names for their systems: a disk, or a Mac's image.
    pub bases: serde_json::Map<String, Value>,
    /// Which Xcode a name without a number means, by its major version, as the control plane says it.
    pub xcodes: Value,
    pub repo: String, pub cpu: u32, pub memory_mb: u64, pub kit: Option<String>, pub most_gb: u64, pub places: u32,
    /// The job it is for, by its key here; else a word that is none's.
    pub job: String,
}

impl Here<'_> {
    /// The disk of one of the systems here as it is, or of the newest, and a hold on it.
    fn base(&self, system: Option<&str>) -> Result<(PathBuf, std::fs::File), superci_core::listener::Stop> {
        let name = system.map(str::to_string).or_else(|| self.bases.keys().filter(|n| *n != SLIM).max().cloned()).unwrap_or_default();
        let at = self.bases.get(&name).and_then(Value::as_str).map(PathBuf::from).filter(|p| p.exists()).ok_or_else(|| superci_core::listener::Stop::machine("The job's machine", format!("this computer has no {}", if name.is_empty() { "system for it" } else { &name })))?;
        let held = std::fs::File::open(if at.is_dir() { at.join("ready") } else { at.clone() }).step().map_err(|e| failed(e.to_string()))?;
        Ok((at, held))
    }

    /// What the image is made of here: SuperCI's own part put in, with the Xcode this Mac has for it. Why it cannot be
    /// made on this computer, if so.
    pub fn recipe(&self, recipe: superci_core::listener::Recipe, word: &str) -> Result<superci_core::listener::Recipe, superci_core::listener::Stop> {
        use superci_core::{job_image::Xcode, listener::Stop};
        let macos = self.macos;
        // (What this computer's jobs are made on: another one is another machine, which only the label can ask for.)
        let on = self.bases.keys().map(String::as_str).collect::<Vec<_>>().join(" or ");
        if !self.bases.contains_key(&recipe.base.system()) {
            // (A Mac's system is the image's to say, not the label's: this one's own macOS is too old for it.)
            if macos && recipe.base.os == "macos" { return Err(recipe.stop(&format!("This is made on {}, and the job's machine is {on}. This Mac is to be updated for it: a Mac runs no macOS newer than its own", recipe.base.name))) }
            return Err(recipe.elsewhere(&on, word))
        }
        if let Some(day) = &recipe.day { return Err(recipe.stop(&format!("This computer has the newest {} only, not the one of {day}. Leave :{day} out{}", recipe.base.name, if macos { "" } else { ", or run the job on AWS" }))) }
        // (An image of SuperCI's that is made here too: a Mac's, with the Xcode it has for it.)
        let has = if macos { crate::xcodes::versions(&self.folder) } else { vec![] };
        let recipe = match &recipe.base.xcode {
            Xcode::None => recipe.whole(None),
            wants => {
                // (A name with a number means that one.)
                let said = self.xcodes[recipe.base.version].as_str().filter(|_| matches!(wants, Xcode::Newest(_))).filter(|x| has.iter().any(|h| h == x)).map(str::to_string);
                match said.or_else(|| superci_core::ours::xcode(&recipe.base, &has)) {
                    Some(x) => recipe.whole(Some(&x)),
                    None => return Err(lacks(&recipe, match wants { Xcode::Exact(v) => v, _ => recipe.base.version }, &has)),
                }
            }
        };
        if let Some(x) = recipe.xcodes().into_iter().find(|x| macos && !has.contains(x)) { return Err(lacks(&recipe, &x, &has)) }
        if recipe.parts.is_empty() && recipe.base.name != SLIM { return Err(Stop::new(format!("{word} is no image of one's own"))) }
        Ok(recipe)
    }

    /// What there must be for it, the lowest first: an older macOS or GitHub's small image, SuperCI's own images on it, and then the image itself.
    fn needs(&self, recipe: &superci_core::listener::Recipe) -> (PathBuf, Vec<Need>) {
        let base = PathBuf::from(self.bases.get(&recipe.base.system()).and_then(Value::as_str).unwrap_or_default());
        let prints = recipe.fingerprints(&base.file_name().unwrap_or_default().to_string_lossy(), self.arch);
        let shared = self.folder.join("images").join(SHARED);
        let mut needs = vec![];
        if self.macos || recipe.base.name == SLIM { needs.push(Need { image: recipe.base.system(), made: base.with_extension("make"), at: vec![base.clone()], recipe: None }) }
        needs.extend(prints.iter().enumerate().filter_map(|(n, print)| {
            // (SuperCI's own is of nothing but SuperCI's file: every CI here has the same one.)
            let its = matches!(recipe.parts[n].given, Some(superci_core::listener::Given::Text(_)));
            if n + 1 < prints.len() && !its { return None }
            let stores: Vec<&PathBuf> = if its { vec![&shared] } else { self.stores.iter().collect() };
            Some(Need {
                image: recipe.parts[n].name.clone(), made: stores[0].join(format!("{print}.make")), at: stores.iter().map(|s| s.join(format!("{print}.img"))).collect(),
                recipe: Some(superci_core::listener::Recipe { base: recipe.base.clone(), day: None, parts: recipe.parts[..=n].to_vec() }),
            })
        }));
        (base, needs)
    }

    /// Has the image made, unless it is there, and waits for it: where it is, and a hold on it. `say`: how far it is, and
    /// the folder it is made in; `stopped`: asked again and again, whether nobody waits any more (it goes on being made;
    /// none then).
    pub fn made(&self, recipe: &superci_core::listener::Recipe, say: &mut dyn FnMut(&Progress, &Path), stopped: &dyn Fn() -> bool) -> Result<Option<(PathBuf, std::fs::File)>, superci_core::listener::Stop> {
        use superci_core::listener::Stop;
        let (base, needs) = self.needs(recipe);
        let last = needs.len() - 1;
        let mut said = Progress::default();
        let (mut on, mut tries) = (usize::MAX, 0);
        loop {
            // (A Mac's image has the macOS it was made on in it; one on GitHub's small image needs that there too.)
            let under = self.macos || needs[..last].iter().all(Need::there);
            if let Some(found) = needs[last].at.iter().filter(|_| under).find_map(|p| hold(p)) { return Ok(Some(found)) }
            let (n, need) = needs.iter().enumerate().find(|(_, s)| !s.there()).unwrap_or((last, &needs[last]));
            if n != on { (on, tries) = (n, 0) }
            // (One is made at a time: whoever has its lock makes it, and all wait.)
            if !crate::held(&need.made) {
                if let Some((p, (folder, b))) = read::<Progress>(&need.made.join("progress.json")).filter(|_| tries > 0).and_then(|p| p.broken.clone().map(|b| (p, b))) {
                    // (The line it broke at, though it did so sooner than was looked.)
                    Some(&p).filter(|p| **p != said).into_iter().for_each(|p| say(p, &need.made));
                    return Err(recipe.parts.get(folder).map_or(Stop::new(b.why.clone()), |p| p.stop(b.at, &b.why)))
                }
                if tries == 3 { return Err(Stop::new(format!("This computer could not make {}: {}", need.image, last_words(&need.made)))) }
                tries += 1;
                begins(need, || match &need.recipe { None => Ok(Order { kit: self.kit.clone(), x64: self.arch != crate::arch(), ..order_base(&base, &self.job, self.macos) }), Some(r) => order(&need.made, &need.at[0], r, &base, self) }).step()?;
            }
            // (Another's: how it ends counts for this one as well, so ten jobs do not try the same broken line in turn.)
            tries = tries.max(1);
            let now = if need.recipe.is_none() { Some(Progress { image: need.image.clone(), said: step(&need.made), ..Progress::default() }) } else { read::<Progress>(&need.made.join("progress.json")) };
            if let Some(p) = now.filter(|p| *p != said) { say(&p, &need.made); said = p }
            if stopped() { return Ok(None) }
        }
    }
}

/// The folder of SuperCI's own images among the CIs' (`images/superci/`): one for all of them.
pub const SHARED: &str = "superci";
/// Who an image is made for, where that is no job.
pub const BY_HAND: &str = "by-hand";
/// And of those made by hand on a computer that is in no CI.
pub const HERE: &str = "here";

/// Takes a kept image away; not one a job runs on.
pub fn delete(image: &Path) -> bool {
    let about = image.with_extension("json");
    if std::fs::File::open(&about).is_ok_and(|f| f.try_lock().is_err()) { return false }
    let lines = read::<Kept>(&about).map(|k| k.lines).unwrap_or_default();
    let gone = remove(image).is_ok();
    // (With what was kept after its own lines: made again, it would begin there, and be what it was.)
    lines.iter().for_each(|l| { let _ = remove(&image.with_file_name("lines").join(format!("{l}.img"))); });
    for e in ["json", "log"] { let _ = std::fs::remove_file(image.with_extension(e)); }
    gone
}

/// One thing an image needs made: where it is made, and where it is once it is (in one of these). `recipe`: none for
/// one of the older macOS.
struct Need { image: String, made: PathBuf, at: Vec<PathBuf>, recipe: Option<superci_core::listener::Recipe> }
impl Need { fn there(&self) -> bool { self.at.iter().any(|p| there(p)) } }

/// Whether an image, or one of a Mac's macOS, is there whole.
fn there(p: &Path) -> bool { p.join("ready").is_file() || (p.exists() && p.with_extension("json").exists()) }

impl Ready {
    /// What the job's VM asks for, served: the job, for GitHub's worker there. Where it is served on this computer, and
    /// its word.
    pub fn serve(&self, job: &Value) -> Result<(std::net::SocketAddr, String), String> {
        // (GitLab's runner has the job from the moment it is asked for: its log is its own then.)
        let (taken, keep) = (self.taken.clone(), self.keep.clone());
        let task = move || taken.task(keep.hand(), superci_job::keep::now());
        let macos = job["os"] == "macos";
        let (os, arch) = (if macos { "macos" } else { "linux" }, arch(job));
        let tools = PathBuf::from(job["own"]["folder"].as_str().unwrap_or_default()).join("tools");
        let runner = move |what: &str| if what == superci_job::serve::RUNNER { gitlab_runner(&tools, os, arch) } else { Err("only where an image is made".into()) };
        let served = superci_job::serve::serve(Work::Do(Box::new(task)), self.keep.clone(), Box::new(runner), program(macos)).step().map_err(|e| e.to_string())?;
        let (code, why) = (self.code.clone(), self.why.clone());
        std::thread::spawn(move || served.hears.iter().for_each(|(said, answer)| {
            match said {
                Said::Ended(c) => *code.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(c),
                Said::Output(text) => *why.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = text,
                _ => {}
            }
            let _ = answer.send(Ok(()));
        }));
        Ok((served.at, served.word))
    }

    /// The job's VM has ended: where its worker did not end the job itself, its site is told that it failed, and why.
    pub fn done(&self, ended: Result<String, String>) -> Result<String, String> {
        // (What the VM said last is heard before this: it goes off only once it was answered.)
        let code = *self.code.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let why = self.why.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if code.is_none() && !why.is_empty() { println!("What the job's machine said last:\n{}", why.trim_end()) }
        let last = why.lines().map(str::trim).rfind(|l| !l.is_empty()).map(|l| format!(": {}", l.chars().take(300).collect::<String>())).unwrap_or_default();
        superci_job::take::ended(&self.taken, &self.keep, code, &match &ended { Ok(how) => format!("The job's machine went off before the job was done ({how}){last}"), Err(e) => format!("The job's machine did not start: {e}") });
        ended
    }
}

/// GitLab's runner for a job's VM: fetched once for each version and system, and kept here.
fn gitlab_runner(tools: &Path, os: &str, arch: &str) -> Result<Box<dyn std::io::Read + Send>, String> {
    let (name, said) = (format!("gitlab-runner-{os}-{arch}-"), |e: std::io::Error| e.to_string());
    let at = tools.join(format!("{name}{}", superci_core::gitlab_job::RUNNER));
    if let Ok(f) = std::fs::File::open(&at) { return Ok(Box::new(f)) }
    let what = superci_job::gitlab::fetched(os, arch).step()?;
    std::fs::create_dir_all(tools).step().map_err(said)?;
    let part = tools.join(format!("{name}{}.part", std::process::id()));
    std::fs::write(&part, &what).and_then(|()| std::fs::rename(&part, &at)).step().map_err(said)?;
    // (The version before it goes.)
    std::fs::read_dir(tools).into_iter().flatten().flatten().filter(|e| e.path() != at && e.file_name().to_string_lossy().starts_with(&name) && !e.file_name().to_string_lossy().ends_with(".part")).for_each(|e| { let _ = std::fs::remove_file(e.path()); });
    Ok(Box::new(std::io::Cursor::new(what)))
}

/// What becomes of a job's image here, for the computer's own app: its name, whether it is read, made or there
/// (`reading`, `making`, `running`), and the line it is at. None: a job without one.
pub fn state(dir: &Path) -> Option<Value> { read(&dir.join("image.json")) }

/// The most of what a making wrote that the control plane is told: its end (as on a cloud's machine: `superci-job`).
const TOLD: u64 = 6_000;

/// The same as the control plane keeps it for the job's own page (`name`: the job's runner), once there is something to
/// say: an image being made, one just made, or why there is none.
pub fn told_of(dir: &Path, name: &str) -> Option<Value> {
    use std::io::{Read, Seek};
    let s = state(dir)?;
    let (p, stopped) = (&s["progress"], s["state"] == "stopped");
    if !stopped && p["image"].as_str().unwrap_or_default().is_empty() { return None }
    let mut log = vec![];
    if let Some(mut f) = s["log"].as_str().and_then(|p| std::fs::File::open(p).ok()) {
        let long = f.metadata().map(|m| m.len()).unwrap_or(0);
        let _ = f.seek(std::io::SeekFrom::Start(long.saturating_sub(TOLD))).and_then(|_| f.read_to_end(&mut log));
    }
    let mut log = String::from_utf8_lossy(&log).into_owned();
    if let Some(why) = s["why"].as_str() { log.push_str(why); log.push('\n') }
    Some(json!({ "name": name, "image": p["image"].as_str().filter(|i| !i.is_empty()).or(s["image"].as_str()), "line": p["line"], "of": p["of"], "said": p["said"], "log": log, "over": stopped || s["state"] == "running", "xcode": s["xcode"] }))
}

/// A job's script told where its VM asks: first thing, in the variable the control plane's script goes by.
pub fn told(script: &str, word: &str) -> String {
    let line = format!("export SUPERCI_JOB=http://169.254.169.254:{PORT}/{word}\n");
    match script.split_once('\n') { Some((first, rest)) if first.starts_with("#!") => format!("{first}\n{line}{rest}"), _ => format!("{line}{script}") }
}

/// A kept image, and a hold on it: it stays until that is let go of. (Held first, then looked for: `tidy` takes the
/// same lock before it takes one away.)
fn hold(image: &Path) -> Option<(PathBuf, std::fs::File)> {
    let about = image.with_extension("json");
    let f = std::fs::File::open(&about).ok()?;
    f.lock_shared().ok().filter(|()| image.exists())?;
    used(image);
    Some((image.to_path_buf(), f))
}

/// Says that a kept image, or a line's disk, was used now: what `tidy` goes by. (A Mac's is a folder, which is opened to
/// be read only.)
pub(crate) fn used(image: &Path) {
    let _ = std::fs::File::options().append(true).open(image).or_else(|_| std::fs::File::open(image)).and_then(|f| f.set_modified(std::time::SystemTime::now()));
}

/// A copy of an image's disk, taken at once where the computer's own disk can share what both hold; a Mac's image is a
/// folder: its disk, its auxiliary storage, and which hardware it is for. Never half there.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    if !from.is_dir() { return crate::os::copy(from, to) }
    let part = to.with_extension("copy");
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).step()?;
    let copied = ["disk.img", "aux.img", "hardware"].iter().try_for_each(|f| crate::os::copy(&from.join(f), &part.join(f)));
    if let Err(e) = copied { let _ = std::fs::remove_dir_all(&part); return Err(e) }
    let _ = std::fs::remove_dir_all(to);
    std::fs::rename(&part, to)
}

/// Takes away a kept image, or what is left of one.
fn remove(p: &Path) -> std::io::Result<()> { if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) } }

/// The end of a file that grows: what came since it was last asked.
pub struct Tail { file: PathBuf, at: u64 }

impl Tail {
    pub fn of(file: &Path) -> Tail { Tail { file: file.into(), at: 0 } }
    pub fn more(&mut self) -> Vec<u8> {
        use std::io::{Read, Seek};
        // (Made, its folder is gone, and its log is beside the image, by the same name.)
        let kept = || self.file.parent().map(|made| made.with_extension("log"));
        let Some(mut f) = std::fs::File::open(&self.file).ok().or_else(|| kept().and_then(|k| std::fs::File::open(k).ok())) else { return vec![] };
        // (Shorter than it was: written anew, as one that is tried again is.)
        if f.metadata().is_ok_and(|m| m.len() < self.at) { self.at = 0 }
        let mut more = vec![];
        let _ = f.seek(std::io::SeekFrom::Start(self.at)).and_then(|_| f.read_to_end(&mut more));
        self.at += more.len() as u64;
        more
    }
    /// The same, up to the end of its last whole line; what is begun of the next comes with it later.
    fn lines(&mut self) -> String {
        let more = self.more();
        let whole = more.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
        self.at -= (more.len() - whole) as u64;
        String::from_utf8_lossy(&more[..whole]).into_owned()
    }
    /// The same, of the making of an older macOS: its steps.
    pub fn steps(&mut self) -> String { self.lines().lines().filter(|l| is_step(l)).map(|l| format!("{l}\n")).collect() }
}

/// Whether a line of the making of an older macOS is one of its steps. (What is on its screens, set in, is for whoever
/// looks why one is not left.)
fn is_step(l: &str) -> bool { !l.trim().is_empty() && !l.starts_with(' ') }

/// The last a build said before it stopped without a word of its own.
fn last_words(made: &Path) -> String {
    let log = std::fs::read_to_string(made.join("make.log")).unwrap_or_default();
    log.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it stopped").trim().to_string()
}

/// Which step the making of an older macOS is at.
fn step(made: &Path) -> String {
    let log = std::fs::read_to_string(made.join("make.log")).unwrap_or_default();
    log.lines().rev().find(|l| is_step(l)).unwrap_or_default().trim().to_string()
}

/// What the making of an image is told: its files are fetched here, with the job's own sign-in, which that is not given.
fn order(made: &Path, to: &Path, recipe: &superci_core::listener::Recipe, base: &Path, here: &Here) -> Result<Order, superci_core::listener::Stop> {
    let files = made.join("files");
    let version = base.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let folders = superci_job::take::folders(recipe, &version, here.arch, &files, 0).step()?;
    let below: Vec<&str> = std::iter::once(version.as_str()).chain(folders.iter().map(|f| f.fingerprint.as_str())).collect();
    let keys = folders.iter().zip(&recipe.parts).zip(below).map(|((f, p), below)| superci_job::lines::keys(f, &p.file, below)).collect();
    // (Whose it is: SuperCI's own is nobody's.)
    let repo = if recipe.parts.last().is_some_and(|p| p.own) { here.repo.clone() } else { String::new() };
    Ok(Order {
        folders, keys, base: base.to_path_buf(), to: to.to_path_buf(), repo, cpu: here.cpu, memory_mb: here.memory_mb, kit: here.kit.clone(), x64: here.arch != crate::arch(), macos: here.macos,
        most_gb: here.most_gb, places: here.places, folder: here.folder.clone(), job: here.job.clone(),
    })
}

fn failed(e: String) -> superci_core::listener::Stop { superci_core::listener::Stop::new(format!("This computer could not begin to make it: {e}")) }

/// Begins making what an image needs, in a process of its own (`order`: what it is told, asked once its folder is there and
/// empty), unless another did meanwhile: the lock beside the folder is held, as two jobs that find none being made at the
/// same moment do not both begin.
fn begins(need: &Need, order: impl FnOnce() -> Result<Order, superci_core::listener::Stop>) -> Result<(), superci_core::listener::Stop> {
    let made = need.made.as_path();
    std::fs::create_dir_all(made.parent().unwrap_or(made)).step().map_err(|e| failed(e.to_string()))?;
    let lock = std::fs::File::create(made.with_extension("lock")).step().map_err(|e| failed(e.to_string()))?;
    lock.lock().step().map_err(|e| failed(e.to_string()))?;
    if crate::held(made) || need.there() { return Ok(()) }
    let _ = std::fs::remove_dir_all(made);
    crate::os::private_dir(made).step().map_err(|e| failed(e.to_string()))?;
    write(&made.join("order.json"), &order()?);
    spawn(made).map_err(failed)
}

/// The same, of what images are on that is made when one asks for it: one of the older macOS (`macs`), or GitHub's small
/// image (`slim`).
fn order_base(base: &Path, job: &str, macos: bool) -> Order {
    // (What the VM that makes it has: see `image::disk`.)
    let (cpu, memory_mb) = if macos { (4, 8192) } else { (2, 1024) };
    Order {
        folders: vec![], keys: vec![], base: base.to_path_buf(), to: base.to_path_buf(), repo: String::new(), cpu, memory_mb, kit: None, x64: false, macos, most_gb: 0, places: 0, folder: PathBuf::new(),
        job: job.into(),
    }
}

/// Makes one of the older macOS, as the newest is made: Apple's own download, installed and set up.
fn base(at: &Path) -> Result<String, String> {
    let (_, build, url) = OLDER.iter().find(|o| at.file_name().is_some_and(|n| n.to_string_lossy().starts_with(o.1))).ok_or("it is no macOS SuperCI knows")?;
    #[cfg(target_os = "macos")]
    { crate::macos::base(url, at)?; Ok(format!("macOS {build} is made")) }
    #[cfg(not(target_os = "macos"))]
    Err(format!("macOS {build} ({url}) is made on a Mac"))
}

/// This very program, though an update put another in its place since: on Linux its own file is found still.
#[cfg(target_os = "linux")]
fn me() -> std::io::Result<PathBuf> { Ok("/proc/self/exe".into()) }
#[cfg(not(target_os = "linux"))]
fn me() -> std::io::Result<PathBuf> { std::env::current_exe() }

/// Starts the process that makes the image in `made`, apart from this one; its lock is held as long as it or its VM
/// runs (as a job's is: see `Vms::job_process`).
fn spawn(made: &Path) -> Result<(), String> {
    let said = |e: std::io::Error| e.to_string();
    let log = std::fs::File::create(made.join("make.log")).step().map_err(said)?;
    let mut c = std::process::Command::new(me().step().map_err(said)?);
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
    // (A fork's pull request finds what the others kept too, and never the other way round; all find SuperCI's own.)
    let shared = order.folder.join("images").join(SHARED);
    let stores: Vec<&Path> = std::iter::once(own).chain(own.parent().filter(|p| p.file_name().is_some_and(|n| n == "forks")).and_then(Path::parent)).chain([shared.as_path()]).collect();
    let find = |name: String| stores.iter().map(|s| s.join(&name)).find(|p| p.exists());
    let lines = |n: usize| order.keys.get(n).map_or(&[][..], Vec::as_slice).iter().enumerate().rev().find_map(|(l, key)| find(format!("lines/{key}.img")).map(|p| (p, (n, l + 1))));
    let found = order.folders.iter().enumerate().rev().find_map(|(n, f)| find(format!("{}.img", f.fingerprint)).map(|p| (p, (n + 1, 0))).or_else(|| lines(n)));
    found.map_or((None, (0, 0)), |(p, done)| (Some(p), done))
}

/// Makes the image whose order is in `dir` (`superci-host image`), to its end: made and kept, or why not, in its
/// `progress.json`.
pub fn make(dir: &Path) -> Result<String, String> {
    let order: Order = read(&dir.join("order.json")).ok_or("no order.json")?;
    let Some(last) = order.folders.last() else { return if order.macos { base(&order.to) } else { make_slim(&order) } };
    let (began, name) = (Instant::now(), last.name.clone());
    let (start, done) = from(&order);
    let own = dir.join(if order.macos { "own" } else { "own.raw" });
    match &start {
        Some(p) => { used(p); copy(p, &own).step().map_err(|e| format!("its disk: {e}"))? }
        None if order.macos => copy(&order.base, &own).step().map_err(|e| format!("its disk: {e}"))?,
        None => { crate::os::sparse(&own, order.most_gb.clamp(1, MOST_GB) << 30).step().map_err(|e| format!("its disk: {e}"))?; }
    }
    let lines = order.to.parent().unwrap_or(dir).join("lines");
    let _ = std::fs::create_dir_all(&lines);
    let served = superci_job::serve::serve(Work::Make { folders: order.folders.clone(), done, files: dir.join("files") }, Keep::default(), crate::xcodes::gives(order.macos, &order.folder), program(order.macos)).step().map_err(|e| e.to_string())?;
    let address = format!("http://169.254.169.254:{PORT}/{}", served.word);
    let heard = std::sync::Arc::new(std::sync::Mutex::new((Progress { image: name.clone(), ..Progress::default() }, Instant::now())));
    let (h, own2, dir2, keys) = (heard.clone(), own.clone(), dir.to_path_buf(), order.keys.clone());
    let folders: Vec<String> = order.folders.iter().map(|f| f.name.clone()).collect();
    std::thread::spawn(move || {
        let mut log = std::fs::File::create(dir2.join("log.txt")).ok();
        let mut logs = |text: &str| log.iter_mut().for_each(|f| { let _ = std::io::Write::write_all(f, text.as_bytes()); });
        let mut room = 20 << 20usize;
        served.hears.iter().for_each(|(said, answer)| {
            let mut h = h.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let (p, kept) = &mut *h;
            match said {
                Said::Began => *kept = Instant::now(),
                Said::Line { folder, line, of, said } => {
                    let line_said = format!("{} {line}/{of}  {said}\n", folders.get(folder).map_or("", String::as_str));
                    logs(&line_said);
                    (p.image, p.line, p.of, p.said) = (folders.get(folder).cloned().unwrap_or_default(), line, of, said);
                    write(&dir2.join("progress.json"), &*p);
                }
                Said::Output(text) => if text.len() <= room { room -= text.len(); logs(&text) },
                Said::Done { folder, line } => if let Some(key) = keys.get(folder).and_then(|k| k.get(line - 1)).filter(|_| kept.elapsed() >= worth()) {
                    // (Not kept, for want of room or whatever else: the next try does the line again.)
                    if let Err(e) = copy(&own2, &lines.join(format!("{key}.img"))) { println!("line {line} is not kept: {e}") }
                    *kept = Instant::now();
                },
                Said::Broken { folder, broken } => { p.broken = Some((folder, broken)); write(&dir2.join("progress.json"), &*p) }
                Said::Has(has) => p.has = has,
                // (`Made`: no job ends in it.)
                _ => p.made = true,
            }
            drop(h);
            let _ = answer.send(Ok(()));
        });
    });
    let ended = vm(&order, &own, start.is_some(), &address, served.at, dir);
    let (mut p, _) = heard.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
    #[cfg(target_os = "macos")]
    if p.made { if let Err(why) = up(&order, &own) {
        p.broken = Some((order.folders.len() - 1, Broken { at: line_at(dir, last, usize::MAX), why }));
        p.made = false;
        write(&dir.join("progress.json"), &p);
    } }
    if !p.made {
        // (One tried by hand is looked into as the line left it: `shell`.)
        if order.job != BY_HAND || p.broken.is_none() { let _ = remove(&own); }
        let ended = ended.step().map_err(|e| format!("its VM: {e}"))?;
        if p.broken.is_none() && p.line > 0 {
            // (No word of its own: the line itself ended the machine, or its time is over.)
            let folder = order.folders.iter().position(|f| f.name == p.image).unwrap_or(0);
            let why = if ended.over { "it was not done after two hours".to_string() } else { format!("the machine went off at this line ({}). A line cannot restart it", p.said) };
            let at = line_at(dir, &order.folders[folder], p.line);
            p.broken = Some((folder, Broken { at, why }));
            write(&dir.join("progress.json"), &p);
        }
        return match &p.broken { Some((_, b)) => Err(format!("line {}: {}", b.at, b.why)), None => Err(format!("its VM {}: {}", ended.status, ended.console.lines().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" · "))) }
    }
    write(&order.to.with_extension("json"), &Kept { name: last.name.clone(), repo: order.repo.clone(), commit: last.commit.clone(), made_ms: crate::now_ms(), seconds: began.elapsed().as_secs(), base: order.base.clone(), xcodes: xcodes(dir, &order), has: p.has.clone(), lines: order.keys.last().cloned().unwrap_or_default() });
    let _ = remove(&order.to);
    std::fs::rename(&own, &order.to).step().map_err(|e| e.to_string())?;
    write(&dir.join("progress.json"), &p);
    let _ = std::fs::copy(dir.join("log.txt"), order.to.with_extension("log"));
    Ok(format!("{name} is made, in {} s", began.elapsed().as_secs()))
}

/// A folder's file, as its build has it.
fn file(dir: &Path, folder: &Folder) -> Option<superci_core::dockerfile::File> {
    let text = folder.entries.iter().find(|e| e.path == "Dockerfile").and_then(|e| std::fs::read_to_string(dir.join("files").join(&e.id)).ok()).unwrap_or_default();
    superci_core::dockerfile::read(&text).ok()
}

/// Which line of its file a folder's `n`th one is.
fn line_at(dir: &Path, folder: &Folder, n: usize) -> usize { file(dir, folder).and_then(|f| f.lines.get(n.min(f.lines.len()).saturating_sub(1)).map(|l| l.at)).unwrap_or(1) }

/// The Xcodes an image has, by its files.
fn xcodes(dir: &Path, order: &Order) -> Vec<String> {
    let mut all: Vec<String> = order.folders.iter().filter_map(|f| file(dir, f)).flat_map(|f| f.xcodes()).collect();
    all.sort();
    all.dedup();
    all
}

/// A Mac's image started once, as it is: whether it comes up at all, or why not. The machines are saved then for the
/// jobs of this size, which resume from them (not saved: they boot).
#[cfg(target_os = "macos")]
fn up(order: &Order, own: &Path) -> Result<(), String> {
    if order.macos {
        match crate::macos::save(own, order.cpu, order.memory_mb, order.places.max(1), true) {
            Err(e @ crate::macos::Unsaved::Silent) => return Err(e.to_string()),
            Err(e) => println!("It was not saved ({e}): jobs boot it."),
            Ok(()) => {}
        }
    }
    Ok(())
}

/// What a macOS VM an image is made in runs, as root: as on Linux, and then it is shut down, its disk whole. `secret`:
/// on the base itself, `runner` is signed in at each start from then on, as on GitHub's Macs, and its screen
/// goes never off (its password is this Mac's own making, kept beside the base; root cannot change it). `seen`: in
/// that user's own session, as a job runs.
fn mac_script(address: &str, secret: Option<&str>, seen: bool) -> String {
    let sign_in = secret.map(|s| format!("defaults write /Library/Preferences/com.apple.loginwindow autoLoginUser runner\nprintf '{}' > /etc/kcpassword && chown root:wheel /etc/kcpassword && chmod 600 /etc/kcpassword\nsudo -u runner -H defaults -currentHost write com.apple.screensaver idleTime -int 0\n", kept_password(s))).unwrap_or_default();
    let session = if seen { "launchctl asuser $(id -u runner) " } else { "" };
    format!("exec 2>&1\n{sign_in}mkdir -p /opt/superci\ncurl -fsS --retry 3 -m 60 -o /opt/superci/superci-job http://169.254.169.254:{PORT}/program && chmod 755 /opt/superci/superci-job && {session}/opt/superci/superci-job vm {address}\nrm -rf /opt/superci /var/root/superci-job.sh\nsync\nshutdown -h now\n")
}

/// The password of a Mac's own making, as its file has it; none where that is no such one.
fn secret(kept: &str) -> Option<&str> { Some(kept.trim()).filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric())) }

/// What macOS reads at its start to sign its user in, as `printf` writes it: the password, turned as macOS turns it (no
/// secret, just not plain), to a whole number of twelves. (`sysadminctl -autologin` writes none on macOS 27.)
fn kept_password(secret: &str) -> String {
    const TURN: [u8; 11] = [0x7d, 0x89, 0x52, 0x23, 0xd2, 0xbc, 0xdd, 0xea, 0xa3, 0xb9, 0x1f];
    let mut all = secret.as_bytes().to_vec();
    all.resize((all.len() / 12 + 1) * 12, 0);
    all.iter().zip(TURN.iter().cycle()).map(|(b, t)| format!("\\{:03o}", b ^ t)).collect()
}

/// What a VM an image is made in runs, as root: this program's other half, fetched from this computer.
fn script(address: &str) -> String {
    format!("exec 2>&1\nmkdir -p /run/superci\ncurl -fsS --retry 3 -m 60 -o /run/superci/superci-job http://169.254.169.254:{PORT}/program && chmod 755 /run/superci/superci-job && /run/superci/superci-job vm {address}\n")
}

/// What a build by hand left where it broke, and at which line of which file: its disk as that line left it.
pub fn broken(made: &Path) -> Option<(PathBuf, usize)> {
    let (_, broken) = read::<Progress>(&made.join("progress.json")).and_then(|p| p.broken)?;
    ["own", "own.raw"].iter().map(|n| made.join(n)).find(|p| p.exists()).map(|p| (p, broken.at))
}

impl Here<'_> {
    /// The build that broke, of this one or of one of SuperCI's own that it is made on: which, its disk as that line left
    /// it, and the line.
    pub fn broken(&self, recipe: &superci_core::listener::Recipe) -> Option<(String, PathBuf, usize)> {
        let need = self.needs(recipe).1.into_iter().filter(|n| n.recipe.is_some()).find(|n| !n.there())?;
        let (disk, at) = Some(&need.made).filter(|m| !crate::held(m)).and_then(|m| broken(m))?;
        Some((need.image, disk, at))
    }

    /// A VM started from an image's disk, only read (what is done there is gone after), for a shell on `terminal`: what
    /// becomes of the shell's connection is `then`'s. `dir`: a folder for this alone.
    pub fn shell(&self, system: &str, disk: &Path, term: &str, size: (u16, u16), dir: &Path, then: impl FnOnce(std::net::TcpStream) + Send + 'static) -> Result<crate::vm::Ended, String> {
        let base = disk_of(Path::new(self.bases.get(system).and_then(Value::as_str).unwrap_or_default()));
        let served = superci_job::serve::serve(Work::Shell { term: term.into(), size }, Keep::default(), crate::xcodes::gives(self.macos, &self.folder), program(self.macos)).step().map_err(|e| e.to_string())?;
        let address = format!("http://169.254.169.254:{PORT}/{}", served.word);
        let hears = served.hears;
        std::thread::spawn(move || hears.iter().for_each(|(_, answer)| { let _ = answer.send(Ok(())); }));
        std::thread::spawn(move || served.shell.recv().map(then));
        crate::os::private_dir(dir).step().map_err(|e| e.to_string())?;
        if self.macos {
            let script = mac_script(&address, None, true).into_bytes();
            if let Some(ended) = crate::vm::stood_in(dir, &script, &[disk], &[(PORT, served.at)], longest() * 6, false) { return ended }
            #[cfg(target_os = "macos")]
            return crate::macos::run(crate::macos::Boot { image: disk.to_path_buf(), dir: dir.to_path_buf(), cpus: self.cpu, memory_mb: self.memory_mb, script, forward: vec![(PORT, served.at)], most: longest() * 6 });
            #[cfg(not(target_os = "macos"))]
            return Err(format!("macOS images are looked into on a Mac ({} bytes for it)", script.len()))
        }
        let own = dir.join("own.raw");
        crate::os::sparse(&own, self.most_gb.clamp(1, MOST_GB) << 30).step().map_err(|e| format!("its disk: {e}"))?;
        let mut config = json!({
            "root": { "base": crate::vm::disk_device(0), "own": crate::vm::disk_device(1), "layer": crate::vm::disk_device(2) },
            "run": ["/bin/bash", "-c", script(&address)],
            "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
        });
        if crate::image::boots_systemd(&base.to_string_lossy()) { config["boot"] = "systemd".into() }
        crate::vm::run(&crate::vm::Kit::find(self.kit.as_deref()).step()?, crate::vm::Boot {
            cpus: self.cpu, memory_mb: self.memory_mb, kernel: crate::kernel::beside(&base), disks: vec![(base, true), (own, false), (disk.to_path_buf(), true)],
            config: config.to_string().into_bytes(), forward: vec![(PORT, served.at)], dir: dir.to_path_buf(), most: longest() * 6, rosetta: self.arch != crate::arch(),
        })
    }
}

fn vm(order: &Order, own: &Path, more: bool, address: &str, at: std::net::SocketAddr, dir: &Path) -> Result<crate::vm::Ended, String> {
    if order.macos {
        // (Where it goes on from another image or a line, that was done there.)
        let kept = std::fs::read_to_string(order.base.join("password")).unwrap_or_default();
        let script = mac_script(address, secret(&kept).filter(|_| !more), false).into_bytes();
        if let Some(ended) = crate::vm::stood_in(dir, &script, &[own], &[(PORT, at)], longest(), false) { return ended }
        #[cfg(target_os = "macos")]
        return crate::macos::make(crate::macos::Boot { image: own.to_path_buf(), dir: dir.to_path_buf(), cpus: order.cpu, memory_mb: order.memory_mb, script, forward: vec![(PORT, at)], most: longest() });
        #[cfg(not(target_os = "macos"))]
        return Err(format!("macOS images are made on a Mac ({} bytes for it)", script.len()))
    }
    let mut config = json!({
        "root": { "base": crate::vm::disk_device(0), "own": crate::vm::disk_device(1), "image": if more { "more" } else { "new" } },
        "run": ["/bin/bash", "-c", script(address)],
        "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
    });
    let base = disk_of(&order.base);
    if crate::image::boots_systemd(&base.to_string_lossy()) { config["boot"] = "systemd".into() }
    crate::vm::run(&crate::vm::Kit::find(order.kit.as_deref()).step()?, crate::vm::Boot {
        cpus: order.cpu, memory_mb: order.memory_mb, kernel: crate::kernel::beside(&base), disks: vec![(base, true), (own.to_path_buf(), false)],
        config: config.to_string().into_bytes(), forward: vec![(PORT, at)], dir: dir.to_path_buf(), most: longest(), rosetta: order.x64,
    })
}

/// The images being made whose job has ended (`jobs`: those that run here, by their keys): each its CPUs, its memory
/// and whether it is macOS. The computer has less room by that. (While its job waits for it, it has the job's.)
pub fn at_work(images: &Path, jobs: &dyn Fn(&str) -> bool) -> Vec<(u32, u64, bool)> {
    makes(images).into_iter().filter(|d| crate::held(d)).filter_map(|d| read::<Order>(&d.join("order.json"))).filter(|o| !jobs(&o.job)).map(|o| (o.cpu, o.memory_mb, o.macos)).collect()
}

/// The folders images are made in, of every CI and their forks, and those of a Mac's older macOS.
fn makes(images: &Path) -> Vec<PathBuf> { stores(images).into_iter().chain(older(images)).flat_map(|s| list(&s)).filter(|p| p.extension().is_some_and(|e| e == "make")).collect() }

/// The folders of the older macOS images are on (`macs`), and of GitHub's small image (`slim`), beside the images' own.
fn older(images: &Path) -> Vec<PathBuf> { list(images.parent().unwrap_or(images)).into_iter().filter(|p| p.is_dir() && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("macos-") || n == SLIM)).collect() }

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
                all.push((m.modified().unwrap_or(std::time::UNIX_EPOCH), json!({ "name": k.name, "repo": k.repo, "commit": k.commit, "id": id, "xcodes": k.xcodes, "has": k.has, "made_ms": k.made_ms, "used_ms": m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64), "seconds": k.seconds, "bytes": size(&p, &k.base) })));
            }
            // (Not one that is there: what made it ends a moment later.)
            Some("make") if crate::held(&p) && !there(&p.with_extension("img")) => {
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

/// What files take on a disk together: on a Mac a copy shares with the other what both hold, which is counted once;
/// elsewhere each file is counted for its own.
#[derive(Default)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Together { parts: Vec<(u64, u64)>, all: u64 }

impl Together {
    /// What a file (or all in a folder) adds to what was counted before it.
    fn add(&mut self, p: &Path) -> u64 {
        let Ok(m) = p.symlink_metadata() else { return 0 };
        if m.is_dir() { return list(p).iter().map(|f| self.add(f)).sum() }
        self.file(p, &m)
    }
    #[cfg(target_os = "macos")]
    fn file(&mut self, p: &Path, m: &std::fs::Metadata) -> u64 { match crate::os::parts(p) { Some(parts) => self.join(parts), None => crate::os::on_disk(p, m) } }
    #[cfg(not(target_os = "macos"))]
    fn file(&mut self, p: &Path, m: &std::fs::Metadata) -> u64 { crate::os::on_disk(p, m) }
    #[cfg(any(target_os = "macos", test))]
    fn join(&mut self, more: Vec<(u64, u64)>) -> u64 {
        let before = self.all;
        self.parts.extend(more);
        self.parts.sort_unstable();
        let mut to = 0;
        for n in 0..self.parts.len() {
            let (at, long) = self.parts[n];
            match self.parts[..to].last_mut() {
                Some(l) if at <= l.0 + l.1 => l.1 = l.1.max(at + long - l.0),
                _ => { self.parts[to] = (at, long); to += 1 }
            }
        }
        self.parts.truncate(to);
        self.all = self.parts.iter().map(|p| p.1).sum();
        self.all - before
    }
}

/// What an image takes besides what it is made on. (Looked up once: a kept image stays as it is.)
fn size(p: &Path, base: &Path) -> u64 {
    static KNOWN: std::sync::Mutex<std::collections::BTreeMap<PathBuf, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    if let Some(n) = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(p) { return *n }
    let mut t = Together::default();
    if base.is_dir() { t.add(base); }
    let n = t.add(p);
    KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(p.to_path_buf(), n);
    n
}

/// All that is kept here, each with when it was last used, the last used first: the CIs' images, what is kept after
/// their lines, and a Mac's older macOS (used when the last image on it was, and so before that one).
fn all(images: &Path) -> Vec<(std::time::SystemTime, PathBuf)> {
    let time = |p: &Path| p.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
    let kept: Vec<(std::time::SystemTime, PathBuf)> = stores(images).iter().flat_map(|s| list(s).into_iter().chain(list(&s.join("lines")))).filter(|p| p.extension().is_some_and(|e| e == "img")).map(|p| (time(&p), p)).collect();
    let on = |base: &Path| kept.iter().filter(|(_, p)| read::<Kept>(&p.with_extension("json")).is_some_and(|k| k.base == base)).map(|k| k.0).max();
    let mut all: Vec<_> = older(images).iter().flat_map(|d| list(d)).filter(|p| p.join("ready").is_file()).map(|p| (time(&p).max(on(&p).unwrap_or(std::time::UNIX_EPOCH)), p)).collect();
    all.extend(kept.iter().cloned());
    all.sort_by_key(|a| std::cmp::Reverse(a.0));
    all
}

/// What a Mac's jobs run on without an image, which is there whatever images are: what images share with it is not
/// theirs. And what it takes.
fn under(images: &Path) -> (Together, u64) {
    let mut t = Together::default();
    let n = t.add(&images.parent().unwrap_or(images).join("macos"));
    (t, n)
}

/// What images take here, in bytes: macOS itself, which a Mac's jobs run on whatever images there are, and what the
/// images of a CI (`None`: of all) and SuperCI's own take beside it. (Counted anew when there is another, or one less.)
pub fn kept(images: &Path, ci: Option<&str>) -> (u64, u64) {
    type Known = std::collections::BTreeMap<PathBuf, (Vec<PathBuf>, (u64, u64))>;
    static KNOWN: std::sync::Mutex<Known> = std::sync::Mutex::new(Known::new());
    let here = |p: &Path| ci.is_none_or(|c| !p.starts_with(images) || [c, SHARED].iter().any(|s| p.starts_with(images.join(s))));
    let mut own: Vec<PathBuf> = all(images).into_iter().map(|a| a.1).filter(|p| here(p)).collect();
    own.sort();
    let now: Vec<PathBuf> = own.iter().cloned().chain(list(&images.parent().unwrap_or(images).join("macos"))).collect();
    let of = (images.join(ci.unwrap_or_default()), now);
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, n)) = known.get(&of.0).filter(|(k, _)| *k == of.1) { return *n }
    let (mut t, macos) = under(images);
    let n = (macos, own.iter().map(|p| t.add(p)).sum());
    known.insert(of.0, (of.1, n));
    n
}

/// Takes away what is not used: what was left half made, what is unused for a month (a line's disk for a week), what was
/// made on a base this computer has no more, and then what is unused for longest until all of it is within `most` bytes
/// (the last used stays though it be larger alone: it would be made again for each job) and within `given`, what its
/// owner gave jobs and images less what the jobs running may use. What a job runs on stays.
pub fn tidy(images: &Path, most: u64, given: Option<u64>) {
    let now = std::time::SystemTime::now();
    for p in stores(images).into_iter().chain(older(images)).flat_map(|s| list(&s).into_iter().chain(list(&s.join("lines"))).collect::<Vec<_>>()) {
        let age = p.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).unwrap_or_default();
        match p.extension().and_then(|e| e.to_str()) {
            // (Left by a build that ended, its error read by the jobs that waited; or by a copy cut short.)
            Some("make") if age > Duration::from_secs(600) && !crate::held(&p) => { let _ = std::fs::remove_dir_all(&p); let _ = std::fs::remove_file(p.with_extension("lock")); }
            Some("copy" | "part") if age > LONGEST => { let _ = remove(&p); }
            _ => {}
        }
    }
    // (What was fetched of GitHub's small image for a try that failed, and none came after.)
    let small = images.parent().unwrap_or(images).join(SLIM);
    if list(&small).iter().all(|p| !crate::held(p)) {
        for p in list(&small).into_iter().filter(|p| p.file_name().is_some_and(|n| ["layers-", "disks-"].iter().any(|b| n.to_string_lossy().starts_with(b)))) {
            if p.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|a| a > LONGEST) { let _ = remove(&p); }
        }
    }
    let (mut together, mut sum, mut stay, mut last) = (under(images).0, 0, vec![], true);
    for (at, p) in all(images) {
        // (What goes gives back what no other before it shares: so it is counted in this order.)
        let size = together.add(&p);
        sum += size;
        let about = p.with_extension("json");
        let line = p.parent().is_some_and(|d| d.file_name().is_some_and(|n| n == "lines"));
        let kept = read::<Kept>(&about);
        let of_use = line || kept.as_ref().is_none_or(|k| k.base.exists());
        let within = of_use && (last || sum <= most) && given.is_none_or(|g| sum <= g) && now.duration_since(at).unwrap_or_default() < if line { OLD / 4 } else { OLD };
        // (The last used, with the macOS it is on.)
        last &= p.join("ready").is_file();
        // (One a job began on is held: it stays, and counts.)
        if !within {
            let held = std::fs::File::open(&about).ok();
            if !held.as_ref().is_some_and(|f| f.try_lock().is_err()) {
                sum -= remove(&p).map_or(0, |()| size);
                for e in ["json", "log"] { let _ = std::fs::remove_file(p.with_extension(e)); }
                continue
            }
        }
        stay.extend(kept.into_iter().flat_map(|k| k.xcodes));
    }
    // (This Mac's own copies of the Xcodes in them stay with them; one being made has its own by its name.)
    if makes(images).iter().all(|d| !crate::held(d)) { crate::xcodes::tidy(images.parent().unwrap_or(images), &stay) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is being made is looked for where images are made: not in another folder beside them, nor in a file.
    #[test]
    fn what_is_being_made_is_looked_for_in_the_images_folders_alone() {
        let top = std::env::temp_dir().join(format!("superci-makes-{}", std::process::id()));
        for d in ["images", "macos-26/ours.make", "macos-26/ours", "cache/not-ours.make"] { std::fs::create_dir_all(top.join(d)).unwrap() }
        std::fs::write(top.join("macos-notes"), "").unwrap();
        assert_eq!((older(&top.join("images")), makes(&top.join("images"))), (vec![top.join("macos-26")], vec![top.join("macos-26/ours.make")]));
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// What an older macOS is at as it is made: its step, and nothing of what its screens show.
    #[test]
    fn an_older_macos_says_its_step_and_not_what_is_on_its_screens() {
        let made = std::env::temp_dir().join(format!("superci-step-{}", std::process::id()));
        std::fs::create_dir_all(&made).unwrap();
        assert_eq!((step(&made).as_str(), last_words(&made).as_str()), ("", "it stopped"));
        std::fs::write(made.join("make.log"), "Installing macOS: 90%.\nSetting macOS up (Setup Assistant, then the runner).\n  screen: Select Your Country or Region | Lithuania\n  pressed: Continue\n\n").unwrap();
        assert_eq!((step(&made).as_str(), last_words(&made).as_str()), ("Setting macOS up (Setup Assistant, then the runner).", "pressed: Continue"));
        assert_eq!(Tail::of(&made.join("make.log")).steps(), "Installing macOS: 90%.\nSetting macOS up (Setup Assistant, then the runner).\n");
        std::fs::remove_dir_all(&made).unwrap();
    }

    /// What a computer tells a CI it keeps: macOS itself, and that CI's images with SuperCI's own; nothing of another's.
    #[test]
    fn a_ci_is_told_what_its_own_images_take() {
        let top = std::env::temp_dir().join(format!("superci-images-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let images = top.join("images");
        let file = |p: PathBuf, mb: usize| { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, vec![7u8; mb << 20]).unwrap() };
        assert_eq!(kept(&images, None), (0, 0));
        for (name, mb) in [("h1/ios.img", 1), ("h1/forks/7/ios.img", 1), ("h2/web.img", 4), (&format!("{SHARED}/xcode.img"), 2)] { file(images.join(name), mb) }
        let mb = |(macos, own): (u64, u64)| (macos >> 20, own >> 20);
        assert_eq!([Some("h1"), Some("h2"), Some("h3"), None].map(|ci| mb(kept(&images, ci))), [(0, 4), (0, 6), (0, 2), (0, 8)]);
        std::fs::remove_file(images.join("h1/ios.img")).unwrap();
        assert_eq!(mb(kept(&images, Some("h1"))), (0, 3), "counted anew");
        // What an older macOS takes that images are on is every CI's: it is one for all.
        file(top.join("macos-26/25G83-2/disk.img"), 3);
        file(top.join("macos-26/25G83-2/ready"), 0);
        assert_eq!([Some("h1"), None].map(|ci| mb(kept(&images, ci))), [(0, 6), (0, 10)]);
        let _ = std::fs::remove_dir_all(&top);
    }

    /// What is written of a making is passed on in whole lines, from where it was to where it is, in the build and beside
    /// the image after.
    #[test]
    fn what_a_making_says_is_followed_in_whole_lines_to_its_end() {
        let dir = std::env::temp_dir().join(format!("superci-tail-{}", std::process::id()));
        let made = dir.join("aa.make");
        std::fs::create_dir_all(&made).unwrap();
        let file = made.join("log.txt");
        let mut t = Tail::of(&file);
        assert_eq!(t.lines(), "");
        std::fs::write(&file, "api 1/2  RUN one\none\nhal").unwrap();
        assert_eq!((t.lines().as_str(), t.lines().as_str()), ("api 1/2  RUN one\none\n", ""));
        std::fs::write(&file, "api 1/2  RUN one\none\nhalf\n").unwrap();
        assert_eq!(t.lines(), "half\n");
        // Tried again, it is written anew; made, it is beside the image.
        std::fs::write(&file, "again\n").unwrap();
        assert_eq!(t.lines(), "again\n");
        std::fs::remove_dir_all(&made).unwrap();
        std::fs::write(dir.join("aa.log"), "again\nand done\n").unwrap();
        assert_eq!((t.lines().as_str(), t.lines().as_str()), ("and done\n", ""));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An image is said once: as being made, then as kept, though what made it holds its folder a moment longer.
    #[test]
    fn an_image_that_is_there_is_no_longer_said_to_be_made() {
        let store = std::env::temp_dir().join(format!("superci-images-once-{}", std::process::id()));
        let (made, image) = (store.join("aa.make"), store.join("aa.img"));
        std::fs::create_dir_all(&made).unwrap();
        write(&made.join("order.json"), &order_base(&store.join("base.raw"), "7", true));
        let its = std::fs::File::create(made.join("lock")).unwrap();
        its.lock().unwrap();
        let making = || said(&store).iter().map(|i| i["making"].is_object()).collect::<Vec<_>>();
        assert_eq!(making(), [true]);
        std::fs::write(&image, "x").unwrap();
        write(&image.with_extension("json"), &Kept { name: "ios".into(), repo: "acme/app".into(), commit: "0f1e".into(), made_ms: 1, seconds: 2, base: store.join("base.raw"), xcodes: vec![], has: Has::default(), lines: vec![] });
        assert_eq!(making(), [false]);
        std::fs::remove_dir_all(&store).unwrap();
    }

    /// A script is told where its VM asks, after the line that says what runs it, where it has one.
    #[test]
    fn a_jobs_script_is_told_where_to_ask() {
        assert_eq!(told("#!/bin/bash\nmake\n", "w"), "#!/bin/bash\nexport SUPERCI_JOB=http://169.254.169.254:84/w\nmake\n");
        for plain in ["make\n", "make", "make\ntest\n"] { assert_eq!(told(plain, "w"), format!("export SUPERCI_JOB=http://169.254.169.254:84/w\n{plain}")) }
        assert_eq!(["", " \n", "a b", "aB3\n"].map(secret), [None, None, None, Some("aB3")]);
    }

    /// What two files share on the disk is counted once, whichever way their parts lie.
    #[test]
    fn what_copies_share_is_counted_once() {
        let mut t = Together::default();
        assert_eq!(t.join(vec![]), 0);
        assert_eq!(t.join(vec![(100, 50), (0, 10)]), 60);
        assert_eq!(t.join(vec![(0, 10), (100, 50)]), 0, "the same again");
        assert_eq!(t.join(vec![(140, 20), (10, 5), (300, 1)]), 10 + 5 + 1);
        assert_eq!((t.all, t.parts.clone()), (76, vec![(0, 15), (100, 60), (300, 1)]));
        assert_eq!(t.join(vec![(5, 200)]), 5 + 200 - 15 - 60);
    }

    /// A Mac makes images on the macOS its jobs run on and those before it, by the build in its folder's name.
    #[test]
    fn a_mac_makes_images_on_its_macos_and_those_before_it() {
        let of = |p: &str| macs(Path::new(p)).into_iter().map(|(n, p)| (n, p.display().to_string())).collect::<Vec<_>>();
        let older = format!("/h/macos-26/{}-{}", OLDER[0].1, crate::MACOS_SETUP);
        assert_eq!(of("/h/macos/26C62-2"), [("macos-27".to_string(), "/h/macos/26C62-2".to_string()), ("macos-26".into(), older)]);
        assert_eq!(of("/h/macos/25G83-2"), [("macos-26".to_string(), "/h/macos/25G83-2".to_string())]);
        assert_eq!((of("/h/macos/24G90-2"), of("/h/macos/odd")), (vec![], vec![]));
        assert_eq!(before(Path::new("/nowhere")), OLDER_GB);
    }

    /// The script of a VM a Mac's image is made in ends by shutting it down, whatever became of its lines.
    #[test]
    fn a_macs_script_signs_runner_in_on_the_base_alone() {
        let (first, more) = (mac_script("http://x/w", Some("aB3"), false), mac_script("http://x/w", None, false));
        assert!(first.contains(r"printf '\034\313\141\043\322\274\335\352\243\271\037\175' > /etc/kcpassword") && !more.contains("kcpassword"), "{first}");
        for s in [first, more] {
            assert!(s.contains("/opt/superci/superci-job vm http://x/w\n") && s.ends_with("sync\nshutdown -h now\n"), "{s}");
            assert!(std::process::Command::new("bash").args(["-n", "-c", &s]).status().is_ok_and(|s| s.success()), "{s}");
        }
    }

    /// What a build or a copy that was cut short left goes, once nobody can want it; what is being made stays, and so
    /// does whatever is not SuperCI's to know.
    #[test]
    fn what_was_left_half_made_goes_and_what_is_being_made_stays() {
        let top = std::env::temp_dir().join(format!("superci-images-left-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let (images, mac) = (top.join("images"), top.join("macos-26"));
        let store = images.join("h1");
        let aged = |p: &Path, minutes: u64| std::fs::File::open(p).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(minutes * 60)).unwrap();
        let folder = |p: PathBuf, minutes: u64| { std::fs::create_dir_all(&p).unwrap(); std::fs::write(p.join("lock"), "").unwrap(); aged(&p, minutes); p };
        let file = |p: PathBuf, minutes: u64| { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(&p, "x").unwrap(); aged(&p, minutes); p };
        // (One of each in a CI's own folder, a fork's, a line's, and an older macOS's.)
        let goes = [folder(store.join("a.make"), 11), file(store.join("a.lock"), 11), folder(store.join("forks/7/b.make"), 11), file(store.join("lines/c.copy"), 121), folder(store.join("d.copy"), 121), file(mac.join("e.part"), 121), folder(mac.join("f.make"), 11)];
        // (What was fetched of GitHub's small image: there while one is made of it, and for a while after.)
        let small = top.join(SLIM);
        let (fetched, late) = (folder(small.join("layers-x64"), 121), folder(small.join("disks-x64"), 100));
        let stays = [folder(store.join("g.make"), 9), folder(store.join("h.make"), 600), file(store.join("h.lock"), 600), file(store.join("lines/i.part"), 119), folder(mac.join("j.make"), 600), folder(small.join("k.make"), 600), file(store.join("notes.txt"), 90_000), file(store.join("plain"), 90_000)];
        let held: Vec<_> = ["h1/h.make", "../macos-26/j.make", "../ubuntu-slim/k.make"].iter().map(|p| { let f = std::fs::File::open(images.join(p).join("lock")).unwrap(); f.lock().unwrap(); f }).collect();
        // (An Xcode's copy no image has: there while anything is made, which may be made with it.)
        let copy = folder(top.join("xcodes/Xcode_26.1.app"), 25 * 60);
        tidy(&images, u64::MAX, None);
        assert!(copy.exists() && fetched.exists() && late.exists());
        assert_eq!((goes.iter().filter(|p| p.exists()).collect::<Vec<_>>(), stays.iter().filter(|p| !p.exists()).collect::<Vec<_>>()), (vec![], vec![]));
        // One being made that has not said yet what it is, is told to nobody; what lies beside images is none.
        assert_eq!(said(&store), Vec::<Value>::new());
        drop(held);
        // (A program another test starts at that moment has these files open too, and so their locks, until it runs.)
        assert!((0..200).any(|_| { tidy(&images, u64::MAX, None); let gone = !copy.exists(); if !gone { std::thread::sleep(Duration::from_millis(10)) } gone }));
        assert!((0..200).any(|_| { tidy(&images, u64::MAX, None); let gone = !fetched.exists(); if !gone { std::thread::sleep(Duration::from_millis(10)) } gone }) && late.exists());
        // A CI this computer leaves: what is made for it ends, its forks' too, and all of it goes.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let mut all: Vec<_> = [store.join("k.make"), store.join("forks/8/l.make")].into_iter().map(|p| {
                let (p, c) = (folder(p, 0), std::process::Command::new("sleep").arg("60").process_group(0).spawn().unwrap());
                std::fs::write(p.join("pid"), c.id().to_string()).unwrap();
                let f = std::fs::File::open(p.join("lock")).unwrap();
                f.lock().unwrap();
                (c, f)
            }).collect();
            // (One that has said no process yet has none to end.)
            let early = std::fs::File::open(folder(store.join("m.make"), 0).join("lock")).unwrap();
            early.lock().unwrap();
            // (Nor is one that ended long ago, whose number may be another's by now.)
            let mut other = std::process::Command::new("sleep").arg("60").process_group(0).spawn().unwrap();
            std::fs::write(folder(store.join("n.make"), 0).join("pid"), other.id().to_string()).unwrap();
            forget(&store);
            for (c, _) in &mut all { assert!(!c.wait().unwrap().success()) }
            assert!(!store.exists() && mac.exists() && other.try_wait().unwrap().is_none());
            other.kill().unwrap();
            other.wait().unwrap();
        }
        std::fs::remove_dir_all(&top).unwrap();
    }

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
            write(&p.with_extension("json"), &Kept { name: "ios".into(), repo: "acme/app".into(), commit: "0f1e".into(), made_ms: 1, seconds: 2, base: base.to_path_buf(), xcodes: vec![], has: Has::default(), lines: vec![] });
        };
        let left = || { let mut l: Vec<String> = list(&store).into_iter().chain(list(&store.join("lines"))).filter(|p| p.extension().is_some_and(|e| e == "img")).map(|p| p.file_stem().unwrap().to_string_lossy().into_owned()).collect(); l.sort(); l };
        let all = || { let _ = std::fs::remove_dir_all(&top); std::fs::create_dir_all(&top).unwrap(); std::fs::write(&base, "x").unwrap(); for (n, d) in [("new", 0), ("used", 2), ("old", 5), ("ancient", 40)] { make(n, &base, d) } make("gone", &top.join("no.raw"), 1); make("lines/fresh", &base, 3); make("lines/stale", &base, 9); };
        all();
        tidy(&top, u64::MAX, None);
        assert_eq!(left(), ["fresh", "new", "old", "used"]);
        // (One whose word is gone is told to nobody.)
        std::fs::write(store.join("odd.img"), "").unwrap();
        assert_eq!(said(&store).iter().map(|i| i["id"].as_str().unwrap()).collect::<Vec<_>>(), ["new", "used", "old"], "the last used first");
        assert!(said(&store).iter().all(|i| i["bytes"].as_u64().is_some_and(|b| b >= 1 << 20)), "{:?}", said(&store));
        assert!(hold(&store.join("odd.img")).is_none());
        std::fs::remove_file(store.join("odd.img")).unwrap();
        // (Nor is one had that is gone, though its word is there still.)
        std::fs::copy(store.join("old.json"), store.join("lost.json")).unwrap();
        assert!(hold(&store.join("lost.img")).is_none());
        std::fs::remove_file(store.join("lost.json")).unwrap();
        // Room for two of them.
        tidy(&top, 5 << 19, None);
        assert_eq!(left(), ["new", "used"]);
        // One too large for the room there is goes alone: an older one that fits beside the others stays.
        all();
        std::fs::write(store.join("used.img"), vec![7u8; 8 << 20]).unwrap();
        std::fs::File::options().append(true).open(store.join("used.img")).unwrap().set_modified(ago(2)).unwrap();
        tidy(&top, 7 << 19, None);
        assert_eq!(left(), ["fresh", "new", "old"]);
        // The last used stays though alone it is larger, but not beyond what the owner gave; one a job runs on stays.
        all();
        tidy(&top, 1, None);
        assert_eq!(left(), ["new"]);
        all();
        let held = hold(&store.join("used.img")).unwrap();
        tidy(&top, u64::MAX, Some(0));
        assert_eq!(left(), ["used"]);
        drop(held);
        // An older macOS was used when the last image on it was; one nothing is on goes first.
        all();
        let older = |build: &str, days: u64| { let p = top.join("macos-26").join(build); std::fs::create_dir_all(&p).unwrap(); std::fs::write(p.join("ready"), vec![7u8; 1 << 20]).unwrap(); std::fs::File::open(&p).unwrap().set_modified(ago(days)).unwrap(); p };
        let (on, bare) = (older("25G83-2", 50), older("25F80-2", 3));
        make("on", &on, 1);
        // (Beside the CIs' folder, as on a Mac.)
        let images = top.join("images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::rename(&store, images.join("h1")).unwrap();
        tidy(&images, 7 << 19, None);
        let there = |n: &str| images.join("h1").join(format!("{n}.img")).exists();
        assert_eq!((on.exists(), bare.exists(), there("new"), there("on"), there("used")), (true, false, true, true, false));
        std::fs::rename(images.join("h1"), &store).unwrap();
        forget(&store);
        assert!(!store.exists());
        let _ = std::fs::remove_dir_all(&top);
    }
}
