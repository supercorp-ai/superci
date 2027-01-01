//! `superci-host`: this computer as a runner of a SuperCI CI. Small and on its own (no dashboard, no control planes
//! inside), so it fits small machines. It joins by a code a signed-in person approves, keeps the host key it is given
//! (and nothing else: no cloud or GitHub sign-in), and from then on only asks the control plane, over outgoing
//! connections. Computers are managed from `superci hosts …`.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use faults::Step;

mod faults;
mod image;
mod images;
mod by_hand;
mod cache;
mod job;
mod kernel;
mod mirror;
mod os;
mod update;
#[cfg(target_os = "macos")]
mod app_update;
#[cfg(windows)]
mod app_update_windows;
mod service;
mod steps;
mod terminal;
mod vm;
mod xcodes;
#[cfg(target_os = "macos")]
mod macos;

const HELP: &str = "superci-host — runs a SuperCI CI's jobs on this computer, each in a fresh VM of its own.

  superci-host serve [--plane=URL] [--name=NAME] [--folder=DIR] [--jobs=N] [--total-cpus=N] [--total-memory-gb=N] [--total-disk-gb=N]
                     [--cpus=N] [--memory-gb=N] [--disk-gb=N] [--disk-grow-gb=N] [--cache-gb=N] [--image=REF] [--kit=DIR]
                     [--macos-jobs=N] [--x64-jobs=true]
  superci-host join --plane=URL [--name=NAME] [--folder=DIR]
  superci-host service create [serve's flags] [--by-app]
  superci-host service retrieve [--folder=DIR]
  superci-host service delete [--end-jobs] [--folder=DIR]
  superci-host images build NAME [--plane=URL] [--folder=DIR]
  superci-host images shell NAME [--plane=URL] [--folder=DIR]
  superci-host images list|delete ID [--plane=URL] [--folder=DIR]
  superci-host images delete --of=macos|x64 [--folder=DIR]
  superci-host xcodes list [--folder=DIR]
  superci-host xcodes add FILE [--folder=DIR]
  superci-host xcodes retry|skip|unskip VERSION [--folder=DIR]
  superci-host delete [--plane=URL|--all] --confirm [--folder=DIR]

serve   Shows a code, waits for its approval (on the dashboard: Providers → Your own computer, or
        `superci hosts approve CODE`), then runs jobs, each in a fresh VM of its own. It keeps only its
        own key, in --folder (else ~/.superci/host): no cloud or GitHub sign-in. With another --plane,
        it joins that CI too: it then runs the jobs of each, keeping each one's caches and jobs apart.
        --jobs limits jobs at once (2). --cpus, --memory-gb and --disk-gb limit each job (4, 16, 60).
        --disk-grow-gb: a job is counted at --disk-gb of disk, and may use up to this much while there is room. When
        this computer has less than 10 GB left, the job furthest past its --disk-gb is stopped, and says so.
        --total-cpus and --total-memory-gb limit all jobs together. Each defaults to half this computer's
        capacity. Using all of it can slow down this computer and its jobs.
        --total-disk-gb limits the combined virtual size of running job disks. Shared images and caches
        use separate space. Without this flag only free disk space and the per-job limits apply.
        --cache-gb limits what jobs' caches and artifact copies keep, all CIs together; without it, up
        to half the free disk, always leaving 30 GB free.
        --github-sizing=true uses GitHub's standard Linux sizes for public and private jobs.
        --image: the jobs' image: full (GitHub's tools: about 32 GB for arm64, 55 for x64), slim (fewer tools,
        about 3 GB) or an image's name. A repository's own Linux images are made on full alone.
        --kit: the VM's programs (SUPERCI_HOST_KIT; else fetched).
        --macos-jobs: on a Mac, macOS jobs at once, as far as there is room (2, the most Apple allows; 0 for none): their image is made first,
        from Apple's (about 60 GB).
        --x64-jobs=true: on a Mac with Apple silicon, x64 Linux jobs too, run by Rosetta: the image's x64
        build is made into a disk of its own first (about 55 GB more, or 3 with --image=slim).
join    Only joins, as serve does first (its app's way: then service create). A serve running from
        the folder runs that CI's jobs too.
service Once joined: serve started with this computer and kept running (a systemd user unit on
        Linux, a LaunchAgent on a Mac), with serve's flags; delete stops it. Jobs running go on,
        unless --end-jobs. --by-app makes it the app's: the app stops it when it quits (after its
        jobs). One made without it is left running. retrieve says whether there is one, and whose.
images  Images jobs run in, by hand, here (`superci images build` runs it): build makes the one of the folder
        .github/images/NAME (.gitlab/images/NAME) as it is on the disk, before any push; shell opens a
        terminal in it. What is made is kept as a job's is, so the next job that names it starts from it.
        delete --of=macos (or x64), on a Mac that takes no more macOS (or x64) jobs: the image those started from,
        about 60 GB (or 55), and your own images made from it. It is kept until then, as it takes long to make;
        turned on again, it is made again.
xcodes  On a Mac, the Xcodes jobs' images can have: those in Applications. list shows them, and the ones jobs ask
        for that this Mac lacks, with where to get each. add takes the file Apple gives (Xcode_26.3.xip, or an
        Xcode.app), checks that Apple signed it and puts it in Applications as Xcode_26.3.app. retry runs the jobs
        again that this Mac stopped for want of one. skip says that this Mac is to do without one: it is no
        longer asked for here.
delete  Takes this computer out of its CI and leaves nothing of superci-host but this program: the
        service stopped, its jobs' VMs ended, its folder (key, images, caches) removed. Joined to
        several: out of the one --plane names, its jobs ended and its caches removed; --all: out of
        each, and nothing is left.

  --version  This program's version.

Status: 0 done · 1 failed · 2 not a command";

/// How it ended: not a whole command (2), or failed (1).
#[derive(Debug, PartialEq)]
enum Fail { Usage(String), Failed(String) }

type Result<T> = std::result::Result<T, Fail>;

/// The words and `--flag=value`s it was given.
struct Args { words: Vec<String>, flags: HashMap<String, String> }

impl Args {
    fn of(given: impl IntoIterator<Item = String>) -> Args {
        let (mut words, mut flags) = (vec![], HashMap::new());
        for a in given {
            match a.strip_prefix("--") {
                Some(f) => { let (k, v) = f.split_once('=').unwrap_or((f, "")); flags.insert(k.to_string(), v.to_string()); }
                None => words.push(a),
            }
        }
        Args { words, flags }
    }
    fn get(&self, flag: &str) -> Option<&str> { self.flags.get(flag).map(String::as_str).filter(|v| !v.is_empty()) }
}

/// How often a joined computer asks the control plane, in seconds (as the control plane's `hosts::ASK_S`).
const ASK_S: u64 = 3;

/// A CI this computer joined: its control plane, the computer's id and runner there, and its key. A computer may join
/// several (each kept in `host.json` in its folder, which only its owner may read), and keeps them apart as if each
/// were hostile to the others: each its own caches, Docker Hub mirror and jobs, and told only of its own.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Kept { plane: String, host: String, runner: String, key: String }

#[derive(Serialize, Deserialize, Default)]
struct Joins { joins: Vec<Kept> }

/// SuperCI's folder: SUPERCI_HOME, else `.superci` in the home folder.
fn superci_home() -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("SUPERCI_HOME").or_else(|| os::home().map(|h| h.join(".superci")))
}

/// The folder this computer's runner keeps its things in: `--folder`; else the one it last served from (`host-at` in
/// SuperCI's folder: a folder given once, found again by its app and by commands with none given), where it joined;
/// else `host` in SuperCI's folder.
fn folder(args: &Args) -> Option<PathBuf> {
    if let Some(f) = args.get("folder") { return Some(PathBuf::from(f)) }
    let home = superci_home()?;
    let at = std::fs::read_to_string(home.join("host-at")).ok().map(|t| PathBuf::from(t.trim_end())).filter(|f| f.join("host.json").is_file());
    Some(at.unwrap_or_else(|| home.join("host")))
}

/// Where this computer serves from, kept for its app and later commands (see `folder`).
fn served_at(folder: &Path) {
    let _ = superci_home().map(|home| std::fs::create_dir_all(&home).and_then(|()| std::fs::write(home.join("host-at"), std::path::absolute(folder).unwrap_or(folder.into()).display().to_string())));
}

/// Where it stands, for this computer's app (`status.json` in its folder, written whole each time): joining (its
/// code), on, paused or off (its control plane not reached), what runs, its room, its images being made.
fn write_status(folder: &Path, mut v: Value) {
    v["at_ms"] = now_ms().into();
    v["version"] = env!("CARGO_PKG_VERSION").into();
    let part = folder.join("status.json.part");
    let _ = std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&part, v.to_string())).and_then(|()| std::fs::rename(&part, folder.join("status.json")));
}

/// The CIs this computer joined (none: not joined).
fn joins(folder: &Path) -> Vec<Kept> { std::fs::read_to_string(folder.join("host.json")).ok().and_then(|t| serde_json::from_str::<Joins>(&t).ok()).map(|j| j.joins).unwrap_or_default() }

/// The CIs this computer joined, changed by `change` under a lock (a join made beside a serve), and kept; as they are
/// now. None left: `host.json` goes. (Written beside it and renamed over it: a serve reading it, without the lock,
/// never sees it half written, which it would take as no CI joined.)
fn change_joins(folder: &Path, change: impl FnOnce(&mut Vec<Kept>)) -> Result<Vec<Kept>> {
    let failed = |e: std::io::Error| Fail::Failed(format!("{}: {e}", folder.display()));
    std::fs::create_dir_all(folder).step().map_err(failed)?;
    let lock = std::fs::File::create(folder.join("host.lock")).step().map_err(failed)?;
    lock.lock().step().map_err(failed)?;
    let mut joined = joins(folder);
    change(&mut joined);
    if joined.is_empty() { let _ = std::fs::remove_file(folder.join("host.json")); return Ok(joined) }
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)] std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let text = serde_json::to_string(&Joins { joins: joined.clone() }).unwrap_or_default();
    let part = folder.join("host.json.part");
    o.open(&part).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes())).step().map_err(failed)?;
    std::fs::rename(&part, folder.join("host.json")).step().map_err(failed)?;
    Ok(joined)
}

/// What a CI's jobs keep on this computer, its own: their cache (`cache/<host>`) and Docker Hub's layers they pulled
/// (`registry/<host>`).
fn own(folder: &Path, what: &str, host: &str) -> PathBuf { folder.join(what).join(host) }

/// What CIs this computer no longer serves left: their caches and layers, and their jobs' VMs.
fn tidy(folder: &Path, joined: &[Kept], vms: &mut Vms) {
    for what in ["cache", "registry"] {
        for e in std::fs::read_dir(folder.join(what)).into_iter().flatten().flatten() {
            if !joined.iter().any(|k| e.file_name() == k.host.as_str()) { let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) }; }
        }
    }
    let kept: Vec<&str> = [images::SHARED, images::HERE].into_iter().chain(joined.iter().map(|k| k.host.as_str())).collect();
    for e in std::fs::read_dir(folder.join("images")).into_iter().flatten().flatten() {
        if !kept.iter().any(|k| e.file_name() == *k) { images::forget(&e.path()) }
    }
    let gone: Vec<String> = vms.running.iter().filter(|(_, v)| !joined.iter().any(|k| k.host == v.host)).map(|(key, _)| key.clone()).collect();
    for key in gone { vms.stop(&key); }
}

/// How often a newer jobs' image is looked for (`SUPERCI_HOST_IMAGE_CHECK_MS` in a debug build).
fn image_check() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("SUPERCI_HOST_IMAGE_CHECK_MS").ok().and_then(|v| v.parse().ok()) { return Duration::from_millis(ms) }
    Duration::from_secs(6 * 3600)
}

/// How long to wait between two asks (`SUPERCI_HOST_EVERY_MS` in tests), else `default_s`.
fn every(default_s: u64) -> Duration { Duration::from_millis(std::env::var("SUPERCI_HOST_EVERY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(default_s * 1000)) }

/// This computer's system and architecture, as the control plane says them.
#[cfg(target_os = "macos")] const OS: &str = "macos";
#[cfg(windows)] const OS: &str = "windows";
#[cfg(not(any(target_os = "macos", windows)))] const OS: &str = "linux";

/// This computer's system: `OS`, or in a debug build `SUPERCI_HOST_OS=macos`, a test's Linux computer taken for a Mac
/// (its macOS jobs' image refused, as `superci-host macos` is elsewhere), so that what a Mac does runs where it is
/// measured.
#[cfg(debug_assertions)]
fn os() -> &'static str { if std::env::var("SUPERCI_HOST_OS").as_deref() == Ok("macos") { "macos" } else { OS } }
#[cfg(not(debug_assertions))]
fn os() -> &'static str { OS }

/// What the setup puts in a macOS jobs' image: a newer one makes images again (those made before it go once it is
/// made).
pub(crate) const MACOS_SETUP: u32 = 2;

/// The newest macOS jobs' image made in the folder (of this setup), if any: what jobs use while a newer one is made,
/// or when it cannot be.
fn macos_ready(folder: &Path) -> Option<PathBuf> {
    std::fs::read_dir(folder.join("macos")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().ends_with(&format!("-{MACOS_SETUP}"))) && p.join("ready").is_file())
        .max_by_key(|p| p.join("ready").metadata().and_then(|m| m.modified()).ok())
}
#[cfg(target_arch = "aarch64")] const ARCH: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))] const ARCH: &str = "x64";

/// This computer's architecture: `ARCH`, or in a debug build `SUPERCI_HOST_ARCH` (arm64 or x64), a test's computer taken
/// for one of the other (with `SUPERCI_HOST_OS=macos`, for a Mac with Apple silicon's x64 jobs, or an Intel Mac).
#[cfg(debug_assertions)]
fn arch() -> &'static str { match std::env::var("SUPERCI_HOST_ARCH").as_deref() { Ok("arm64") => "arm64", Ok("x64") => "x64", _ => ARCH } }
#[cfg(not(debug_assertions))]
fn arch() -> &'static str { ARCH }

/// What this computer keeps free on its disk besides its jobs' disks.
pub(crate) const DISK_KEPT_GB: u64 = 10;
/// The least an image of one's own may grow to where one is made: with less room, none is.
const IMAGE_LEAST_GB: u64 = 20;
/// A macOS VM gets a clone of the whole macOS disk.
const MACOS_DISK_GB: u64 = 100;

/// Limits on concurrent jobs, each VM and all VMs together.
#[derive(Clone, Debug, PartialEq)]
struct Give { github_sizing: bool, jobs: u32, job_cpus: u32, job_memory_mb: u64, job_disk_gb: u32, disk_grow_gb: Option<u64>, total_disk_gb: Option<u64>, cpus: u32, memory_mb: u64, macos_jobs: u32,
    /// x64 Linux jobs too, by Rosetta (`--x64-jobs=true`, a Mac with Apple silicon).
    x64_jobs: bool,
    /// The most its caches may keep, in GB (`--cache-gb`, SuperCI for Mac's setting); else as `cache_gb` says.
    cache_gb: Option<u64> }

/// Of what images of one's own are made on here (`on`: each with the room there must be for one in GB, or none while it is
/// itself being made): those none can be made on now, with how many GB are missing, or 0 while it is being made.
fn images_wait(on: &[(String, Option<u64>)], room_for: impl Fn(&str) -> u64) -> serde_json::Map<String, Value> {
    on.iter().filter_map(|(n, least)| match least { None => Some((n.clone(), 0.into())), Some(l) => l.checked_sub(room_for(n)).filter(|gb| *gb > 0).map(|gb| (n.clone(), gb.into())) }).collect()
}

impl Give {
    fn of(args: &Args, cpus: u32, memory_mb: u64) -> Result<Give> {
        let number = |flag: &str, default: u64, most: u64| match args.get(flag) {
            None => Ok(default),
            Some(v) => v.parse::<u64>().ok().filter(|n| (1..=most).contains(n)).ok_or_else(|| Fail::Usage(format!("--{flag} is a number from 1 to {most}."))),
        };
        let cpus = number("total-cpus", u64::from((cpus / 2).max(1)), 1024).step()?.min(cpus as u64) as u32;
        // Keep the old half in MB when no limit was given, even on a machine with an odd number of GB.
        let memory_mb = match number("total-memory-gb", 0, 16_384).step()? {
            0 => memory_mb / 2,
            gb => (gb * 1024).min(memory_mb),
        };
        let total_disk_gb = args.get("total-disk-gb").map(|_| number("total-disk-gb", 0, 1_024_000)).transpose().step()?;
        Ok(Give { github_sizing: args.get("github-sizing") == Some("true"), total_disk_gb, jobs: number("shared-jobs", number("jobs", 2, 64).step()?, 64).step()? as u32, job_cpus: number("cpus", 4, 1024).step()?.min(cpus as u64) as u32, job_memory_mb: number("memory-gb", 16, 16_384).step()?.saturating_mul(1024).min(memory_mb),
            job_disk_gb: number("disk-gb", 60, 16_000).step()? as u32, disk_grow_gb: args.get("disk-grow-gb").map(|_| number("disk-grow-gb", 0, 16_000)).transpose().step()?, cpus, memory_mb, macos_jobs: macos_jobs(args).step()?, x64_jobs: x64_jobs(args).step()?,
            cache_gb: args.get("cache-gb").map(|_| number("cache-gb", 0, 1_024_000)).transpose().step()? })
    }
    // Sparse disks can fill up later. Charge all a job is promised until the VM ends (what it uses past that is no
    // longer free: see `room`).
    fn disk_left(&self, vms: &Vms) -> Option<u64> {
        self.total_disk_gb.map(|total| vms.running.values().fold(total, |left, vm| left.saturating_sub(vm.disk_gb)))
    }
    /// What is free with these jobs running.
    fn room(&self, vms: &Vms) -> Value {
        // (Jobs while either image is ready: a Mac whose Linux image's disk cannot be made takes macOS jobs still. The macOS
        // one is looked at once, for all that is said of it here: it may be made, or fail, at any moment.)
        let mac = vms.macos.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
        let image = mac.as_ref().map(|i| i.is_ok());
        let macos = self.macos_jobs > 0 && image == Some(true);
        let jobs = if vms.ready() || macos { self.jobs } else { 0 };
        let making = vms.making();
        let (cpus, memory_mb) = vms.running.values().map(|v| (v.cpu, v.kept_mb())).chain(making.iter().map(|m| (m.0, m.1))).fold((0, 0), |(c, m), v| (c + v.0, m + v.1));
        // (A further job only while its whole disk would fit in what is free, 10 GB kept free besides.)
        let free = vms.free_gb();
        let left = self.disk_left(vms);
        // (Where disks grow, what the jobs here were promised and have not used yet is theirs still.)
        let owed = if self.disk_grow_gb.is_some() { vms.running.values().map(Vm::disk_owed).sum::<u64>().div_ceil(1 << 30) } else { 0 };
        let space = free.map_or(u64::MAX, |gb| gb.saturating_sub(DISK_KEPT_GB + owed)).min(left.unwrap_or(u64::MAX));
        let fit = (space / u64::from(self.job_disk_gb)).min(u64::from(jobs)) as u32;
        let mut room = json!({ "jobs": jobs.saturating_sub((vms.running.len() + making.len()) as u32).min(fit), "cpus": self.cpus.saturating_sub(cpus), "memory_mb": self.memory_mb.saturating_sub(memory_mb),
            "job_cpus": self.job_cpus, "job_memory_mb": self.job_memory_mb, "job_disk_gb": self.job_disk_gb });
        if self.github_sizing { room["github_sizing"] = true.into() }
        // (A Mac's Linux VMs give back the memory their jobs do not use: a job is counted at what its runs used, else at
        // half what it asks for; what its VM keeps then is said here at the next ask.)
        #[cfg(target_os = "macos")]
        { room["grows"] = true.into() }
        if let Some(free) = free { room["free_disk_gb"] = free.into() }
        if let Some(most) = self.disk_grow_gb.filter(|gb| *gb > u64::from(self.job_disk_gb)) { room["disk_most_gb"] = most.into() }
        if left.is_some() || (self.disk_grow_gb.is_some() && free.is_some()) {
            room["disk_budget"] = json!({ "left_gb": space, "macos_gb": MACOS_DISK_GB });
        }
        let mut notes = vms.notes(self.macos_jobs, self.x64_jobs, mac.as_ref());
        // (Too little disk for a further job: said where its people look, not in its log alone.)
        if let Some(free) = free.filter(|f| *f < u64::from(self.job_disk_gb) + DISK_KEPT_GB) {
            notes.push(format!("No further jobs: a job's disk is {} GB, with {DISK_KEPT_GB} GB kept free; {free} GB is free here. Free some room, or lower --disk-gb.", self.job_disk_gb));
        }
        // (A macOS job's needs more: a Mac with room for the others alone says why it takes none of those.)
        else if let Some(free) = free.filter(|f| macos && *f < MACOS_DISK_GB + DISK_KEPT_GB) {
            notes.push(format!("No macOS jobs: the disk of one can grow to {MACOS_DISK_GB} GB, with {DISK_KEPT_GB} GB kept free; {free} GB is free here."));
        }
        #[cfg(target_os = "macos")]
        if short_of_memory() {
            room["jobs"] = 0.into();
            notes.push("No further jobs while this Mac is short of memory.".into());
        }
        if !notes.is_empty() { room["notes"] = notes.into() }
        if !vms.ready() { room["linux_jobs"] = 0.into() }
        // (Images of one's own: on its jobs' image, and on a Mac's macOS with the Xcodes it has. Each with the room there must
        // be for one, or none said while what it is made on is itself being made.)
        let mut on: Vec<(String, Option<u64>)> = vms.on.filter(|_| images::able(false)).map(|o| (o.to_string(), vms.ready().then_some(IMAGE_LEAST_GB))).into_iter().collect();
        // (GitHub's small image: made when a job first asks for it, and as it is there from then on.)
        on.extend([images::SLIM].into_iter().filter(|_| images::able(false)).filter(|_| vms.ready()).map(|s| (s.to_string(), Some(images::before_slim(vms.folder(), self.x64_jobs)))));
        if self.macos_jobs > 0 && image != Some(false) && images::able(true) {
            // (An older macOS: with the room to make that too.)
            on.extend(match mac.and_then(std::result::Result::ok) {
                Some(newest) => images::macs(&newest).into_iter().map(|(n, at)| (n, Some(IMAGE_LEAST_GB + images::before(&at)))).collect::<Vec<_>>(),
                None => superci_core::job_image::BASES.iter().filter(|b| b.starts_with("macos")).map(|b| (b.to_string(), None)).collect(),
            });
            room["xcodes"] = xcodes::versions(vms.folder()).into();
        }
        let room_for = |n: &str| vms.image_gb(if n.starts_with("macos") { MACOS_DISK_GB } else { u64::from(self.job_disk_gb) }, left);
        let wait = images_wait(&on, room_for);
        if !wait.is_empty() { room["images_wait"] = wait.into() }
        if !on.is_empty() { room["own_images"] = on.into_iter().map(|o| o.0).collect::<Vec<_>>().into() }
        if [false, true].into_iter().take(1 + macos as usize).all(images::able) { room["on_machine"] = true.into() }
        // (x64 Linux jobs once their disk is made, by Rosetta; until it is, that it will be: those jobs wait for it.)
        if self.x64_jobs { if vms.x64_ready() { room["x64"] = true.into() } else if vms.x64_soon() { room["x64_soon"] = true.into() } }
        // (Its own architecture's Linux jobs can start VMs: a job that asks for nested-virt=true can come here.)
        if vm::nested_virt() { room["nested_virt"] = true.into() }
        // (macOS jobs: none while their image is made, so they wait for it; then Apple's two at once at most, within
        // the jobs it takes. An image that could not be made: no macOS jobs.)
        if self.macos_jobs > 0 && image != Some(false) {
            let running = (vms.running.values().filter(|v| v.macos).count() + making.iter().filter(|m| m.2).count()) as u32;
            // (Its own image's VM, a newer one's being made beside it, is one of the two.)
            let own = u32::from(own_vm(&vms.macos_said.lock().unwrap_or_else(std::sync::PoisonError::into_inner)));
            let places = self.macos_jobs.min(MACOS_AT_ONCE - own).saturating_sub(running).min(room["jobs"].as_u64().unwrap_or(0) as u32);
            room["macos_jobs"] = if macos { u64::from(places).min(space / MACOS_DISK_GB) } else { 0 }.into();
        }
        room
    }
    /// Why it has no room for a further job when that is its disk: what it says once, when that starts.
    fn short_of_disk(&self, room: &Value) -> Option<String> {
        let free = room["free_disk_gb"].as_u64()?;
        (free < self.job_disk_gb as u64 + DISK_KEPT_GB).then(|| format!("No room for a job: {free} GB free here, and a job's disk is {} GB with {DISK_KEPT_GB} GB kept free (--disk-gb).", self.job_disk_gb))
    }
}

/// A job's VM running here: its process, its size, its folder (none for a stand-in's), when it ends at the latest,
/// and whether it is macOS.
struct Vm { proc: Proc, disk_gb: u64, cpu: u32, memory_mb: u64, dir: PathBuf, until: std::time::Instant, macos: bool, about: About, host: String, name: String }

impl Vm {
    /// The memory it keeps now (MB): what its VM says it keeps (a Mac's Linux VM, by its balloon), else all it was given.
    fn kept_mb(&self) -> u64 { kept_of(&self.dir, self.memory_mb) }

    /// What a Linux job's own disk is, and what it takes here now, in bytes (none yet, or a macOS job's: 0 of each).
    fn disk(&self) -> (u64, u64) {
        let at = self.dir.join("own.raw");
        std::fs::metadata(&at).ok().filter(|_| !self.macos).map_or((0, 0), |m| (m.len(), os::on_disk(&at, &m)))
    }
    /// What it was promised of disk and has not used yet, in bytes.
    fn disk_owed(&self) -> u64 { if self.macos { 0 } else { (self.disk_gb << 30).saturating_sub(self.disk().1) } }
    /// How far past what it was promised its disk has grown, in bytes: only where its disk may grow at all.
    fn disk_over(&self) -> u64 {
        let (most, used) = self.disk();
        if most > self.disk_gb << 30 { used.saturating_sub(self.disk_gb << 30) } else { 0 }
    }
}

/// The most memory a VM's job used, as its folder's file says (`vm::PEAK_FILE`), when it says.
fn peak_of(dir: &Path) -> Option<u64> { std::fs::read_to_string(dir.join(crate::vm::PEAK_FILE)).ok()?.trim().parse().ok() }

/// What a VM in `dir` keeps of the `given_mb` it was given: what its folder's file says (`vm::KEPT_FILE`), at most all;
/// all, when it says nothing.
fn kept_of(dir: &Path, given_mb: u64) -> u64 {
    let said = std::fs::read_to_string(dir.join(crate::vm::KEPT_FILE)).ok().and_then(|s| s.trim().parse::<u64>().ok());
    said.map_or(given_mb, |k| k.min(given_mb))
}

/// Whether this Mac is short of memory now (its memory pressure above normal): it takes no further job until it is not.
#[cfg(target_os = "macos")]
fn short_of_memory() -> bool {
    #[cfg(debug_assertions)]
    if let Some(said) = std::env::var_os("SUPERCI_HOST_FREE") { return std::fs::read_to_string(said).is_ok_and(|s| s.contains("short")) }
    let (mut level, mut size) = (0i32, std::mem::size_of::<i32>());
    // SAFETY: a known name, and an int's room for its value.
    let read = unsafe { libc::sysctlbyname(c"kern.memorystatus_vm_pressure_level".as_ptr(), (&raw mut level).cast(), &raw mut size, std::ptr::null_mut(), 0) };
    read == 0 && level > 1
}

/// GitHub can assign a different job with the same label. Only use the runner's first complete announcement
/// for display. Keep the runner name for stopping and adopting this VM.
fn assigned_title(dir: &Path) -> Option<String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(dir.join("console.log")).ok()?.take(65536).read_to_end(&mut bytes).ok()?;
    let log = String::from_utf8_lossy(&bytes);
    let (complete, _) = log.rsplit_once('\n')?;
    complete.lines().find_map(|line| line.split_once("Z: Running job: ").map(|(_, title)| title.trim_end_matches('\r').to_owned()))
}

/// A job's key here, and its folder's name in `jobs`: the computer's id in its CI, then its runner's name (a CI names
/// its jobs as it likes: another's of the same name is never this one).
fn job_key(host: &str, name: &str) -> String { format!("{host}-{name}") }

/// What a job is, for this computer's app: its repository, job and when it started.
#[derive(Clone, Default, Serialize, Deserialize)]
struct About { #[serde(default)] repo: String, #[serde(default)] title: String, #[serde(default)] started_ms: u64 }

/// macOS VMs a Mac runs at once: Apple's limit.
const MACOS_AT_ONCE: u32 = 2;

/// Whether what makes the macOS jobs' image has a VM of macOS now, or is about to, by the step it says (none: it does
/// not run): Apple's download is all it does without one.
fn own_vm(step: &str) -> bool { !step.is_empty() && !step.starts_with("Downloading ") }

/// How many macOS jobs at once (`--macos-jobs`, 0 to 2: Apple's limit), on a Mac only: two unless said (none for a
/// stand-in's), each started where there is room for it. Any makes their image first.
fn macos_jobs(args: &Args) -> Result<u32> {
    match args.get("macos-jobs") {
        None => Ok(if os() == "macos" && stand_in().is_none() { MACOS_AT_ONCE } else { 0 }),
        Some(_) if os() != "macos" => Err(Fail::Usage("--macos-jobs is for Macs.".into())),
        Some(v) => v.parse::<u32>().ok().filter(|n| *n <= MACOS_AT_ONCE).ok_or_else(|| Fail::Usage("--macos-jobs is 0, 1 or 2 (Apple's limit).".into())),
    }
}

/// Whether it takes x64 Linux jobs too (`--x64-jobs=true`), run by Rosetta: a Mac with Apple silicon only.
fn x64_jobs(args: &Args) -> Result<bool> {
    match args.get("x64-jobs") {
        None | Some("false") => Ok(false),
        Some("true") if os() == "macos" && arch() == "arm64" => Ok(true),
        Some("true") => Err(Fail::Usage(if os() == "macos" { "--x64-jobs is for Macs with Apple silicon: this one runs x64 jobs as they are." } else { "--x64-jobs is for Macs with Apple silicon." }.into())),
        Some(_) => Err(Fail::Usage("--x64-jobs is true or false.".into())),
    }
}

/// A job's process: started by this service, or by one before it (adopted: see `Vms::adopt`).
enum Proc { Started(std::process::Child), Adopted(i32, PathBuf) }

/// Whether a job's process runs still, by its folder: it holds its folder's `lock` while it runs (given it as its
/// input: see `Vms::job_process`), so an id the system has since given another process is never taken for it.
fn held(dir: &Path) -> bool {
    std::fs::File::open(dir.join("lock")).is_ok_and(|f| matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

impl Proc {
    /// Whether it runs still. (An ended one this program started is left unwaited for till `stop` has ended its
    /// group: its id is not given to another process meanwhile, whose group `stop` would end.)
    fn running(&self) -> bool {
        match self {
            Proc::Started(c) => !os::exited(c),
            Proc::Adopted(_, dir) => held(dir),
        }
    }
}

/// What jobs' VMs boot from: the job image's disk, being made (`None`), made, or why there is none.
type Disk = std::sync::Arc<std::sync::Mutex<Option<std::result::Result<PathBuf, String>>>>;
/// What making an image last said (its step, for this computer's app).
type Said = std::sync::Arc<std::sync::Mutex<String>>;

/// The jobs' VMs running here, by their runner's name; the folder their folders are in; the disk they boot from, and
/// the macOS jobs' image's folder.
/// (`said`: what became of an ended job's image, likewise, till it has been told.)
/// (`peaks`: the most memory each ended job used (by its CI, its runner's name: MB), as its VM's init said it, till its
/// CI is told.)
struct Vms { running: std::collections::BTreeMap<String, Vm>, jobs: PathBuf, disk: Disk, kit: Option<String>, macos: Disk, disk_said: Said, macos_said: Said, said: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Value>>, peaks: std::collections::BTreeMap<String, serde_json::Map<String, Value>>,
    /// The x64 jobs' disk, on a Mac that takes them (none made: it takes none).
    x64: Disk, x64_said: Said,
    /// What its Linux jobs' image is, by SuperCI's name for it: what images of one's own are made on here. None: an image
    /// of another kind, which none is made on.
    on: Option<&'static str>,
    /// How many macOS jobs run here at once at most.
    places: u32 }

/// What starts a job's VM in a debug build, in place of one: `SUPERCI_HOST_VM`, a program given the runner's name
/// and its work on its input.
#[cfg(debug_assertions)]
fn stand_in() -> Option<String> { std::env::var("SUPERCI_HOST_VM").ok().filter(|v| !v.is_empty()) }
#[cfg(not(debug_assertions))]
fn stand_in() -> Option<String> { None }

/// What a job's process keeps for the service that adopts it: its runner's name, process, size and end.
#[derive(Serialize, Deserialize)]
struct State { name: String, pid: i32, cpu: u32, memory_mb: u64, until_ms: u64, version: String, #[serde(default)] macos: bool, #[serde(default)] about: About, #[serde(default)] host: String }

fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

impl Vms {
    fn new(jobs: PathBuf, disk: Disk, kit: Option<&str>) -> Vms { Vms { running: Default::default(), jobs, disk, kit: kit.map(str::to_string), macos: Default::default(), disk_said: Default::default(), macos_said: Default::default(), said: Default::default(), peaks: Default::default(), x64: Default::default(), x64_said: Default::default(), on: None, places: 0 } }

    /// Every CI's images of its own (`images/<computer's id there>/`).
    fn images(&self) -> PathBuf { self.jobs.with_file_name("images") }

    /// This computer's own folder.
    fn folder(&self) -> &Path { self.jobs.parent().unwrap_or(&self.jobs) }

    /// The macOS its jobs run on, once it is made.
    fn mac_image(&self) -> Option<PathBuf> { self.macos.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().and_then(std::result::Result::ok) }

    /// The images of one's own being made that no job here waits for any more: their CPUs, memory and system.
    fn making(&self) -> Vec<(u32, u64, bool)> { images::at_work(&self.images(), &|job| self.running.contains_key(job)) }

    /// How large an image may grow here now, in GB, beside its job's own disk: what is free and what stays free, and what
    /// the images here could make room for; within what jobs and images may use together (`left`, by the jobs running).
    fn image_gb(&self, job_disk_gb: u64, left: Option<u64>) -> u64 {
        (free_gb(self.folder()).unwrap_or(0) + (images::kept(&self.images(), None).1 >> 30)).saturating_sub(DISK_KEPT_GB).min(left.unwrap_or(u64::MAX)).saturating_sub(job_disk_gb)
    }

    /// The room free where jobs' disks are, in GB, when jobs run in VMs here (its image's disk made).
    fn free_gb(&self) -> Option<u64> {
        if !matches!(*self.disk.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Ok(_))) { return None }
        free_gb(self.jobs.parent().unwrap_or(&self.jobs))
    }

    /// Whether jobs can start here now (none while the image's disk is being made, or when it could not be).
    fn ready(&self) -> bool { stand_in().is_some() || matches!(*self.disk.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Ok(_))) }
    /// Whether x64 jobs can start here now (their disk made).
    fn x64_ready(&self) -> bool { stand_in().is_some() || matches!(*self.x64.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Ok(_))) }

    /// Whether they are to: neither their disk nor the one made before it could not be made.
    fn x64_soon(&self) -> bool { [&self.disk, &self.x64].iter().all(|d| !matches!(*d.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Err(_)))) }

    /// Why it takes no jobs, or no macOS jobs, till its image is made (again by itself, see `retry_due`): what its page says.
    /// The macOS jobs' image: `mac`, as `room` found it.
    fn notes(&self, macos_jobs: u32, x64_jobs: bool, mac: Option<&std::result::Result<PathBuf, String>>) -> Vec<String> {
        let why = |d: Option<&std::result::Result<PathBuf, String>>| d.and_then(|d| d.as_ref().err()).map(|e| e.trim_end_matches('.').to_string());
        let now = |d: &Disk| why(d.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref());
        let mut notes = vec![];
        // (A Mac that takes macOS jobs takes those still.)
        let jobs = if macos_jobs > 0 { "Linux jobs" } else { "jobs" };
        if stand_in().is_none() { if let Some(e) = now(&self.disk) { notes.push(format!("No {jobs}: {e}.")) } }
        if macos_jobs > 0 { if let Some(e) = why(mac) { notes.push(format!("No macOS jobs: {e}.")) } }
        if x64_jobs && stand_in().is_none() { if let Some(e) = now(&self.x64) { notes.push(format!("No x64 jobs: {e}.")) } }
        notes
    }

    /// Starts a job's VM of the CI `k`, with its work; why not, when it could not. Its process is in a process group of
    /// its own, so it outlives this service (updated, or started again), and ends with its VM.
    fn start(&mut self, job: &Value, k: &Kept, disk_left: Option<u64>, grow_gb: Option<u64>, cache_most: Option<u64>) -> std::result::Result<String, String> {
        let name = job["name"].as_str().unwrap_or_default().to_string();
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) || name.starts_with('.') { return Err("its name is not one this computer takes".into()) }
        let (cpu, memory_mb) = (job["cpu"].as_u64().unwrap_or(1) as u32, job["ram_gb"].as_u64().unwrap_or(1) * 1024);
        let minutes = job["work"]["max_minutes"].as_u64().unwrap_or(360);
        let macos = job["work"]["os"] == "macos";
        // (An x64 job on an arm64 computer (a Mac's, by Rosetta): on the x64 jobs' disk.)
        let x64 = !macos && job["work"]["arch"] == "x64" && arch() == "arm64";
        let disk_gb = if macos { MACOS_DISK_GB } else { job["disk_gb"].as_u64().unwrap_or(60) };
        // Recheck each offer, including batches from older control planes and other joined CIs.
        if disk_left.is_some_and(|left| disk_gb > left) { return Err("the disk limit for all jobs would be exceeded".into()) }
        let about = About { repo: job["work"]["repo"].as_str().unwrap_or_default().into(), title: job["work"]["title"].as_str().unwrap_or_default().into(), started_ms: now_ms() };
        let until = std::time::Instant::now() + Duration::from_secs(minutes * 60);
        let (child, dir) = match stand_in() {
            Some(program) => {
                // (A folder of its own, as a VM's: what it says there is read as a VM's is.)
                let dir = self.jobs.join(job_key(&k.host, &name));
                os::private_dir(&dir).map_err(|e| e.to_string())?;
                let mut child = os::spawn_apart(std::process::Command::new(program).arg(&name).arg(&dir).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())).step()
                    .map_err(|e| { let _ = std::fs::remove_dir_all(&dir); e.to_string() })?;
                let _ = std::io::Write::write_all(&mut child.stdin.take().expect("piped"), job["work"].to_string().as_bytes());
                (child, dir)
            }
            None => {
                // (A job of either OS, on its image: made, or why not.)
                let made = if macos { &self.macos } else if x64 { &self.x64 } else { &self.disk };
                let image = made.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().unwrap_or(Err(format!("its {}image is still being made", if macos { "macOS " } else if x64 { "x64 " } else { "" })))?;
                let dir = self.jobs.join(job_key(&k.host, &name));
                // (Its CI's own cache and mirror: no other CI's.)
                let folder = self.jobs.parent().unwrap_or(&self.jobs);
                let (cache, registry) = (own(folder, "cache", &k.host), own(folder, "registry", &k.host));
                // (What its cache may keep: its share of what every CI's caches here may, theirs counted.)
                let (all, mine) = (cache::kept_gb(&folder.join("cache")), cache::kept_gb(&cache));
                let cache_gb = cache_gb(self.free_gb(), all, cache_most).saturating_sub(all.saturating_sub(mine));
                // (A job with an image of its own: its process takes the job, and makes the image unless it is there.)
                let own_image = job["work"]["image"].as_str().map(|word| json!({ "word": word, "jit": job["work"]["jit"], "check": job["work"]["check"], "xcodes": job["work"]["xcodes"], "store": own(folder, "images", &k.host), "folder": folder, "places": self.places, "most_gb": self.image_gb(disk_gb, disk_left),
                    "bases": if macos { images::macs(Path::new(&image)).into_iter().map(|(n, p)| (n, p.display().to_string().into())).collect() } else { by_hand::linux_bases(folder, &image, self.on, if x64 { "x64" } else { arch() }) } }));
                let mut spec = if macos { json!({ "os": "macos", "name": name, "cpu": cpu, "memory_mb": memory_mb, "max_minutes": minutes, "image": image, "script": job["work"]["script"], "plane": k.plane, "cache": cache, "cache_gb": cache_gb }) }
                    else { json!({ "name": name, "cpu": cpu, "memory_mb": memory_mb, "disk_gb": disk_gb.max(grow_gb.unwrap_or(0)), "disk_promised_gb": disk_gb, "max_minutes": minutes, "disk": image, "script": job["work"]["script"], "plane": k.plane, "cache": cache, "cache_gb": cache_gb, "registry": registry, "x64": x64 }) };
                if let Some(o) = own_image { (spec["own"], spec["kit"]) = (o, self.kit.clone().into()) }
                job::write(&dir, &spec).step().map_err(|e| e.to_string())?;
                (self.job_process(&dir, &name, &k.host, cpu, memory_mb, minutes, macos, &about).step()?, dir)
            }
        };
        self.running.insert(job_key(&k.host, &name), Vm { proc: Proc::Started(child), disk_gb, cpu, memory_mb, dir, until, macos, about, host: k.host.clone(), name: name.clone() });
        Ok(name)
    }

    /// A job's process (`job --dir`), in a process group of its own, what it is kept for its adoption.
    #[allow(clippy::too_many_arguments)]
    fn job_process(&self, dir: &Path, name: &str, host: &str, cpu: u32, memory_mb: u64, minutes: u64, macos: bool, about: &About) -> std::result::Result<std::process::Child, String> {
        let log = std::fs::File::create(dir.join("job.log")).step().map_err(|e| e.to_string())?;
        let me = std::env::current_exe().step().map_err(|e| e.to_string())?;
        let mut command = std::process::Command::new(me);
        command.arg("job").arg(format!("--dir={}", dir.display()));
        if let Some(k) = self.kit.as_ref().filter(|_| !macos) { command.arg(format!("--kit={k}")); }
        // (Its lock, held as long as it or a process it started runs: taken here and given it as its input. On Windows a
        // lock is its process's alone, so the job's process takes it itself: see `job`.)
        let lock = std::fs::File::create(dir.join("lock")).step().map_err(|e| e.to_string())?;
        #[cfg(unix)]
        lock.lock().step().map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let lock = { drop(lock); std::process::Stdio::null() };
        let child = os::spawn_apart(command.stdin(lock).stdout(log.try_clone().step().map_err(|e| e.to_string())?).stderr(log)).step().map_err(|e| e.to_string())?;
        let state = State { name: name.to_string(), pid: child.id() as i32, cpu, memory_mb, until_ms: now_ms() + minutes * 60_000, version: env!("CARGO_PKG_VERSION").into(), macos, about: about.clone(), host: host.to_string() };
        let _ = std::fs::write(dir.join("state.json"), serde_json::to_string(&state).unwrap_or_default());
        Ok(child)
    }

    /// The jobs a service before this one started that still run (by their folders): taken on, the others' folders
    /// removed. Their names.
    fn adopt(&mut self) -> Vec<String> {
        let mut taken = vec![];
        for dir in std::fs::read_dir(&self.jobs).into_iter().flatten().flatten().map(|e| e.path()) {
            let state: Option<State> = std::fs::read_to_string(dir.join("state.json")).ok().and_then(|t| serde_json::from_str(&t).ok());
            match state {
                // (Before any job is started here: none of them is running yet.)
                Some(s) if s.pid > 0 && held(&dir) => {
                    let until = std::time::Instant::now() + Duration::from_millis(s.until_ms.saturating_sub(now_ms()));
                    taken.push(s.name.clone());
                    // job.json survives service restarts, including upgrades from before the shared limit.
                    // An unreadable size leaves no budget for more jobs while this one runs.
                    let disk_gb = if s.macos { MACOS_DISK_GB } else {
                        std::fs::read(dir.join("job.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                            .and_then(|j| j["disk_promised_gb"].as_u64().or(j["disk_gb"].as_u64())).unwrap_or(u64::MAX)
                    };
                    self.running.insert(job_key(&s.host, &s.name), Vm { disk_gb, proc: Proc::Adopted(s.pid, dir.clone()), cpu: s.cpu, memory_mb: s.memory_mb, dir, until, macos: s.macos, about: s.about, host: s.host, name: s.name });
                }
                _ => { let _ = std::fs::remove_dir_all(&dir); }
            }
        }
        taken
    }

    /// Whether nothing is under way that a restart would cut: the job image's disk is made (or will not be).
    fn quiet(&self) -> bool { [&self.disk, &self.macos].iter().all(|d| d.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_some()) }

    /// Ends a job's VM (its whole process group), by its key, and forgets it.
    fn stop(&mut self, key: &str) -> bool {
        let Some(mut vm) = self.running.remove(key) else { return false };
        match &mut vm.proc {
            // (Not waited for till now: its id is its still.)
            Proc::Started(c) => { os::end(c.id() as i32); let _ = c.wait(); }
            // (Its id its still while it holds its lock. Not this service's child: the system's init waits for it; or
            // one this process started before it was updated in place: waited for here, when it has ended.)
            Proc::Adopted(p, dir) => {
                if held(dir) { os::end(*p) }
                os::reap(*p);
            }
        }
        keep_console(&self.jobs.with_file_name("logs"), key, &vm.dir, (vm.cpu, vm.memory_mb, vm.disk_gb));
        if let Some(s) = images::told_of(&vm.dir, &vm.name) { self.said.entry(vm.host.clone()).or_default().insert(vm.name.clone(), s); }
        if let Some(mb) = peak_of(&vm.dir) { self.peaks.entry(vm.host.clone()).or_default().insert(vm.name.clone(), mb.into()); }
        let _ = std::fs::remove_dir_all(&vm.dir);
        true
    }

    /// With less than `DISK_KEPT_GB` free here: stops the job whose disk has grown furthest past what it was promised (one
    /// each round: what it took is free by the next), and says why, here, in its log and on its page. Its name and why.
    fn make_room(&mut self, free: Option<u64>) -> Option<(String, String)> {
        let free = free.filter(|gb| *gb < DISK_KEPT_GB)?;
        let (key, vm) = self.running.iter().filter(|(_, vm)| vm.disk_over() > 0).max_by_key(|(_, vm)| vm.disk_over())?;
        let (key, name, host) = (key.clone(), vm.name.clone(), vm.host.clone());
        let why = format!("SuperCI stopped this job: this computer had {free} GB of disk left, and the job had used {} GB, past the {} GB it is promised. A job gets more only while there is room. Ask for what it needs in its label (as in superci/disk=40), or free some room on the computer.",
            vm.disk().1.div_ceil(1 << 30), vm.disk_gb);
        let log = std::fs::OpenOptions::new().create(true).append(true).open(vm.dir.join("job.log"));
        // (Its log not written to: said where it still can be.)
        let _ = log.and_then(|mut f| std::io::Write::write_all(&mut f, format!("{why}\n").as_bytes()));
        self.stop(&key);
        self.said.entry(host).or_default().insert(name.clone(), json!({ "name": name, "log": format!("{why}\n"), "over": true }));
        Some((name, why))
    }

    /// The VMs that ended by themselves, or are past their job's longest time (ended now): forgotten; their runners'
    /// names.
    fn ended(&mut self) -> Vec<String> {
        let now = std::time::Instant::now();
        let over: Vec<(String, String)> = self.running.iter().filter(|(_, vm)| now >= vm.until || !vm.proc.running()).map(|(key, vm)| (key.clone(), vm.name.clone())).collect();
        for (key, _) in &over { self.stop(key); }
        over.into_iter().map(|(_, name)| name).collect()
    }
}

/// How many ended jobs' consoles a computer keeps (`<folder>/logs/<job>.log`), the newest.
const LOGS_KEPT: usize = 20;

/// An ended job's console, kept in `logs` (for why a job did not run, once its VM and folder are gone).
fn keep_console(logs: &Path, name: &str, dir: &Path, (cpu, memory_mb, disk_gb): (u32, u64, u64)) {
    // The VM's console (a Linux job's), then what its process said (a macOS job's has no other).
    let said: Vec<u8> = ["console.log", "job.log"].iter().filter_map(|f| std::fs::read(dir.join(f)).ok()).collect::<Vec<_>>().concat();
    if said.is_empty() { return }
    // (Not kept where it cannot be: nothing else depends on it.)
    let _ = std::fs::create_dir_all(logs);
    let header = format!("SuperCI allocation {cpu} {memory_mb} {disk_gb}\n");
    let _ = std::fs::write(logs.join(format!("{name}.log")), [header.as_bytes(), &said].concat());
    // (Its steps' lines beside it, in a folder of their own that goes with it.)
    steps::keep(&dir.join("steps"), logs, name, steps::KEPT);
    let mut kept: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(logs).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "log")).filter_map(|e| e.metadata().and_then(|m| m.modified()).ok().map(|t| (t, e.path()))).collect();
    kept.sort_by_key(|k| std::cmp::Reverse(k.0));
    for (_, p) in kept.into_iter().skip(LOGS_KEPT) { let _ = std::fs::remove_file(&p); let _ = std::fs::remove_dir_all(p.with_extension("steps")); }
}

/// What the files under a folder take on the disk, in bytes (none: 0).
fn size_of(dir: &Path) -> u64 {
    // (What it takes on the disk: the images' disks are sparse.)
    std::fs::read_dir(dir).into_iter().flatten().flatten()
        .map(|e| e.metadata().map_or(0, |m| if m.is_dir() { size_of(&e.path()) } else { os::on_disk(&e.path(), &m) })).sum()
}

/// Removes the kits of other versions that no job running uses (one an older version started keeps its own).
fn old_kits(folder: &Path) {
    let used: Vec<String> = std::fs::read_dir(folder.join("jobs")).into_iter().flatten().flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("state.json")).ok().and_then(|t| serde_json::from_str::<State>(&t).ok())).map(|s| s.version).collect();
    for e in std::fs::read_dir(folder.join("kit")).into_iter().flatten().flatten() {
        let v = e.file_name().to_string_lossy().to_string();
        if v != env!("CARGO_PKG_VERSION") && !used.contains(&v) { let _ = std::fs::remove_dir_all(e.path()); }
    }
}

/// The job image's disk, made in the background (with a VM kit), by `superci-host disk` in a process of its own (on a
/// Mac its builder VM needs a program's main thread): `--image`, else GitHub's full image (as AWS machines run), the
/// runner's folder from GitHub's runner image over it.
fn make_disk(args: &Args, folder: &Path, job_disk_gb: u32, said: &Said, x64: bool) -> (Disk, Option<String>) {
    let disk: Disk = Default::default();
    let set = |d: &Disk, v| *d.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(v);
    let given = args.get("kit").map(str::to_string).or_else(|| std::env::var("SUPERCI_HOST_KIT").ok()).filter(|k| !k.is_empty());
    // (A kit given is used as it is; else this version's own is made in the folder, as the disk's first step.)
    let kit = match &given {
        Some(k) => match vm::Kit::find(Some(k)) {
            Err(e) if stand_in().is_none() && args.get("kit").is_some() => { set(&disk, Err(e)); return (disk, None) }
            Err(_) => { set(&disk, Err(NO_VM.into())); return (disk, None) }
            Ok(_) => k.clone(),
        },
        None if stand_in().is_some() => { set(&disk, Err(NO_VM.into())); return (disk, None) }
        None => vm::Kit::dir(folder).display().to_string(),
    };
    let image = image_of(args).to_string();
    let what = if x64 { "x64 jobs' image" } else { "job image" };
    println!("Making the {what}'s disk ({image}).");
    let mut command = std::process::Command::new(std::env::current_exe().unwrap_or_default());
    command.args(["disk".to_string(), format!("--folder={}", folder.display()), format!("--image={image}"), format!("--kit={kit}"), format!("--job-disk-gb={job_disk_gb}")]);
    if x64 { command.arg("--arch=x64"); }
    let made = disk.clone();
    let fetch = given.is_none().then(|| PathBuf::from(&kit));
    let said = said.clone();
    std::thread::spawn(move || {
        let ready = match fetch {
            None => Ok(()),
            Some(dir) => { println!("  Getting the VM's programs."); *said.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = "Getting the VM's programs.".into(); vm::Kit::make(&dir).map(|_| ()) }
        }.and_then(|()| kvm());
        // (What it says as it goes, said here; its last line, why it failed.)
        let got = ready.and_then(|()| made_by(command, &said));
        match &got { Ok(_) => println!("The {what}'s disk is made."), Err(e) => println!("The {what}'s disk was not made: {}.", e.trim_end_matches('.')) }
        set(&made, got);
    });
    (disk, Some(kit))
}

/// What an image not made for want of room says (its own words end with what to do).
const SHORT: &str = "Free some room";

/// An image not made for want of room is made again once more is free than when it could not be: whether now. (How
/// much was free then is what its words say, "N GB is free": room freed before this computer looked again counts.)
fn room_again(image: &Disk, free: Option<u64>) -> bool {
    matches!(&*image.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Err(e)) if e.contains(SHORT) && free.unwrap_or(0) > free_said(e))
}

/// Whether a newer image is looked for now: none is being made, the last look is long enough ago, and there is one in use
/// that it would take the place of.
fn looks_again(making: bool, looked: Duration, in_use: Option<&std::result::Result<std::path::PathBuf, String>>) -> bool { !making && looked >= image_check() && matches!(in_use, Some(Ok(_))) }

/// Whether an image not made is made again now: for want of room once there is more (`room_again`), else after a
/// wait (`retry_due`).
fn made_again(image: &Disk, free: Option<u64>, failed: &mut Option<(std::time::Instant, u32)>) -> bool { room_again(image, free) || retry_due(image, failed) }

/// An image not made for another reason (the network, its registry, its VM) is made again by itself, after a wait that
/// doubles each time it fails again (`retry_wait`): a name not looked up for a moment no longer stops a computer's jobs
/// till it is started again, and one that cannot be made is not fetched over and over. `failed`: when this failure was
/// first seen here, and how many came before it. Whether now.
fn retry_due(image: &Disk, failed: &mut Option<(std::time::Instant, u32)>) -> bool {
    let other = matches!(&*image.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Err(e)) if !e.contains(SHORT));
    // (Made, being made, or short of room (`room_again`'s): its count begins again.)
    if !other {
        if matches!(&*image.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Ok(_))) { *failed = None }
        return false
    }
    let (at, tries) = *failed.get_or_insert((std::time::Instant::now(), 0));
    if at.elapsed() < retry_wait(tries) { return false }
    *failed = Some((std::time::Instant::now(), tries + 1));
    true
}

/// How long an image not made waits before it is made again, its `tries` before: five minutes, doubled each time, an
/// hour at most (`SUPERCI_HOST_IMAGE_RETRY_MS` the first in a debug build).
fn retry_wait(tries: u32) -> Duration {
    #[cfg(debug_assertions)]
    let first = std::env::var("SUPERCI_HOST_IMAGE_RETRY_MS").ok().and_then(|v| v.parse().ok()).map_or(Duration::from_secs(300), Duration::from_millis);
    #[cfg(not(debug_assertions))]
    let first = Duration::from_secs(300);
    first.saturating_mul(1 << tries.min(4)).min(Duration::from_secs(3600))
}

/// How much was free as an image's words say it ("N GB is free"); more than any where they say none.
fn free_said(e: &str) -> u64 {
    let before = e.split(" GB is free").next().unwrap_or_default();
    let digits: String = before.chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse().unwrap_or(u64::MAX)
}

/// What a program making an image's disk or the macOS jobs' image (in a process of its own) made: the path it says,
/// once it ends well; what it says as it goes said here (and kept in `said`), its last line why it failed.
/// (Its steps are its lines at the left; lines set in, their details, are not kept.)
fn made_by(mut command: std::process::Command, said: &Said) -> std::result::Result<PathBuf, String> {
    use std::process::Stdio;
    let mut c = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().step().map_err(|e| e.to_string())?;
    let mut last = String::new();
    std::io::BufRead::lines(std::io::BufReader::new(c.stderr.take().expect("piped"))).map_while(std::result::Result::ok)
        .for_each(|line| { println!("  {line}"); if !line.starts_with(' ') { said.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone_from(&line) } last = line });
    let mut out = String::new();
    let _ = std::io::Read::read_to_string(&mut c.stdout.take().expect("piped"), &mut out);
    match c.wait() { Ok(s) if s.success() => Ok(PathBuf::from(out.trim())), _ => Err(last) }
}

/// Why jobs' VMs cannot run here: Linux's KVM missing (`/dev/kvm`; in a debug build, `SUPERCI_HOST_KVM` in its place);
/// on Windows, the Windows Hypervisor Platform off (an optional feature: its library is there only when it is on), or
/// its hypervisor not running (virtualization off in the PC's firmware).
fn kvm() -> std::result::Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        const OFF: &str = "the Windows Hypervisor Platform is off on this PC: turn it on in Windows Features, then restart";
        // SAFETY: a system library by its name; WHvGetCapability as WinHvPlatform.h declares it, given a buffer larger
        // than any WHV_CAPABILITY.
        unsafe {
            let lib = LoadLibraryW(os::wide(Path::new("WinHvPlatform.dll")).as_ptr());
            if lib.is_null() { return Err(OFF.into()) }
            let Some(f) = GetProcAddress(lib, c"WHvGetCapability".as_ptr().cast()) else { return Err(OFF.into()) };
            type Get = unsafe extern "system" fn(u32, *mut std::ffi::c_void, u32, *mut u32) -> i32;
            let get: Get = std::mem::transmute(f);
            let (mut cap, mut written) = ([0u8; 64], 0u32);
            // (WHvCapabilityCodeHypervisorPresent: a BOOL.)
            if get(0, cap.as_mut_ptr().cast(), cap.len() as u32, &mut written) < 0 || cap[..4] == [0; 4] {
                return Err("this PC's hypervisor is not running: turn on virtualization in its firmware settings and the Windows Hypervisor Platform".into())
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        let at = std::path::PathBuf::from("/dev/kvm");
        #[cfg(debug_assertions)]
        let at = std::env::var_os("SUPERCI_HOST_KVM").map_or(at, PathBuf::from);
        std::fs::metadata(&at).map(|_| ()).map_err(|_| format!("this computer has no KVM ({})", at.display()))
    }
    #[cfg(not(target_os = "linux"))]
    Ok(())
}

/// The macOS jobs' image, made in the background by `superci-host macos` in a process of its own (the framework's
/// VMs need a program's main thread), when this Mac takes macOS jobs; else none, for good.
fn make_macos(jobs: u32, folder: &Path, size: (u32, u64), said: &Said) -> Disk {
    let image: Disk = Default::default();
    if jobs == 0 { *image.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Err("this computer takes no macOS jobs".into())); return image }
    // (One made already serves jobs at once, while a newer one is made beside it; it stays if that cannot be.)
    let ready = macos_ready(folder);
    if let Some(r) = &ready { *image.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Ok(r.clone())) }
    println!("Making the macOS jobs' image (from Apple's restore image: about 25 GB, once).");
    let mut command = std::process::Command::new(std::env::current_exe().unwrap_or_default());
    command.args(["macos".to_string(), format!("--folder={}", folder.display()), format!("--save={}x{}", size.0, size.1), format!("--places={jobs}")]);
    let made = image.clone();
    let said = said.clone();
    std::thread::spawn(move || {
        let got = made_by(command, &said);
        match (&got, &ready) {
            (Ok(_), _) => println!("The macOS jobs' image is made."),
            (Err(e), Some(r)) => println!("A newer macOS jobs' image was not made ({}); jobs go on with {}.", e.trim_end_matches('.'), r.display()),
            (Err(e), None) => println!("The macOS jobs' image was not made: {}.", e.trim_end_matches('.')),
        }
        said.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
        if got.is_ok() || ready.is_none() { *made.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(got) }
    });
    image
}

/// `disk --folder=DIR --image=REF [--job-disk-gb=N]`: the image's disk, made (or found made) in the folder; its path.
/// The first one is made only with room for it and a job's disk besides (never a smaller image in its place).
fn disk(args: &Args) -> Result<()> {
    // (A test's, whose VMs are stood in for: any file is one, `SUPERCI_HOST_DISK`.)
    #[cfg(debug_assertions)]
    if let Ok(d) = std::env::var("SUPERCI_HOST_DISK") { println!("{d}"); return Ok(()) }
    let (top, image) = (PathBuf::from(args.get("folder").ok_or_else(|| Fail::Usage("Say the folder: --folder=….".into())).step()?), image_of(args));
    // (`--arch=x64`: a Mac's x64 jobs' disk, of the image's amd64 build, run by Rosetta; in a folder of its own (`x64`),
    // its disks and layers apart from those of its own architecture, which each one's tidying leaves.)
    let x64 = match args.get("arch") { None => false, Some("x64") if arch() == "arm64" => true, Some(_) => return Err(Fail::Usage("--arch is x64, on an arm64 computer.".into())) };
    if x64 { image::amd64() }
    let folder = if x64 { top.join("x64") } else { top.clone() };
    // (A disk not made yet, first or for a newer image, is made only with room for it and a job's disk besides: never a
    // smaller image in its place.)
    let sized = image::size(image).map_err(Fail::Failed).step()?;
    let (size, said_kernel) = (sized.bytes, sized.kernel.clone());
    let runner = if image == RUNNER_IMAGE { None } else { Some(image::size(RUNNER_IMAGE).map_err(Fail::Failed).step()?) };
    // The Slim 26.04 base lacks the system ICU library GitHub's .NET runner needs.
    let packages: &[&str] = if image == SLIM_IMAGE { &["libicu78"] } else { &[] };
    // (GitHub's kernel, its packages the disk's last layers: the one the image says its runner booted (SuperCI's copy of
    // GitHub's image says so), else the one for its Ubuntu release.)
    // (An x64 disk boots this computer's own kernel: the one the image says is x64.)
    let kernel = said_kernel.as_deref().filter(|_| !x64).and_then(kernel::Pin::said).unwrap_or_else(|| kernel::pin(release_of(image)));
    let kernel_digest = format!("sha256:{}", kernel.modules);
    // (Every part its name is made of, as the disk made names it: an x64 disk's twins and GitHub's CodeQL too. Named
    // without them, a disk made already was taken for none, its room counted as wanted and the disk taken away, and
    // made again at each start.)
    let (parts, bundle) = image::parts(image, &sized, x64, runner.as_ref().map(|r| r.digest.as_str()), &kernel_digest).map_err(Fail::Failed).step()?;
    let boot = sized.boots;
    let parts: Vec<(&str, &str)> = parts.iter().map(|(d, only)| (d.as_str(), only.as_str())).collect();
    let _alone = alone(&folder.join("disk.lock"));
    // (Disks of an earlier version, which no job of this one can boot, give back their room first; and before a new
    // disk is made, the disks of the images before it, which no new job boots.)
    image::unbootable(&folder.join("disks"), &top.join("jobs"));
    let wanted = folder.join("disks").join(image::disk_name(&parts, packages, boot));
    if !wanted.exists() {
        image::unwanted(&folder.join("disks"), &top.join("jobs"));
        let job = args.get("job-disk-gb").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
        let _ = std::fs::create_dir_all(&folder);
        let need = |layers: u64| (layers * 4 + runner.as_ref().map_or(0, |r| r.bytes)).div_ceil(1 << 30);
        let (gb, free) = (need(size), free_gb(&top).unwrap_or(u64::MAX));
        if free < gb + job + DISK_KEPT_GB {
            let name = if image == FULL_IMAGE { "GitHub's full image".to_string() } else { image.to_string() };
            let slim = if image == SLIM_IMAGE { String::new() } else { image::size(SLIM_IMAGE).map(|s| format!(", or use --image=slim (fewer tools, about {} GB)", need(s.bytes))).unwrap_or_default() };
            return Err(Fail::Failed(format!("{name} needs about {gb} GB and a job {job} GB, with {DISK_KEPT_GB} GB kept free; {free} GB is free here. Free some room, lower --disk-gb{slim}")))
        }
    }
    let kit = match args.get("kit").map(str::to_string).or_else(|| std::env::var("SUPERCI_HOST_KIT").ok()).filter(|k| !k.is_empty()) {
        Some(k) => vm::Kit::find(Some(&k)),
        None => { eprintln!("Getting the VM's programs."); vm::Kit::make(&vm::Kit::dir(&top)) }
    }.map_err(Fail::Failed).step()?;
    let (blobs, jobs) = (folder.join("blobs"), top.join("jobs"));
    // (Made already: nothing of what it was made of is fetched again, but its kernel's packages where this version boots
    // more of them than the one that kept them did.)
    if wanted.exists() {
        let its = kernel::beside(&wanted);
        if !kernel::whole(&its) { kernel::layers(&kernel, &blobs).and_then(|_| kernel::unpack(&kernel, &blobs, &its)).map_err(Fail::Failed).step()? }
        image::tidy(&wanted, &blobs, &jobs);
        println!("{}", wanted.display());
        return Ok(())
    }
    let pull = |r: &str, only: &str| { eprintln!("Pulling {r}."); image::pull(r, only, &blobs).map_err(Fail::Failed) };
    let mut images = vec![pull(image, "")?];
    // (An x64 disk: the image's twins too, made by its CI with it and named by its digest, unpacked after its own layers:
    // arm64 builds of its short-lived tools and compilers, run natively in their place. None made: Rosetta alone.)
    if x64 {
        let twins = image::twins_of(image, &images[0].digest);
        match image::pull(&twins, "", &blobs) {
            Ok(t) => { eprintln!("Pulled its twins."); images.push(t) }
            Err(e) => eprintln!("No twins for this image ({e}): its x64 jobs run on Rosetta alone."),
        }
    }
    // (GitHub's CodeQL, where its image says GitHub's has it: fetched from GitHub by this computer itself.)
    if let Some(b) = &bundle { images.push(image::codeql(b, &blobs).map_err(Fail::Failed).step()?) }
    if image != RUNNER_IMAGE { images.push(pull(RUNNER_IMAGE, "home/runner/").step()?) }
    images.push(kernel::layers(&kernel, &blobs).map_err(Fail::Failed).step()?);
    eprintln!("Unpacking {} layers in a VM.", images.iter().map(|i| i.layers.len()).sum::<usize>());
    let made = image::disk(&kit, &images, &blobs, &folder.join("disks"), packages, &kernel).map_err(Fail::Failed).step()?;
    image::tidy(&made, &blobs, &jobs);
    println!("{}", made.display());
    Ok(())
}

/// Elsewhere than on a Mac there is no macOS jobs' image to make. (Matched on every system: an arm only some builds
/// compile is one a coverage run cannot count.)
#[cfg(not(target_os = "macos"))]
fn macos_image(_: &Args) -> Result<()> {
    #[cfg(debug_assertions)]
    if let Some(said) = macos_stand_in() { return said }
    Err(Fail::Usage("The macOS jobs' image is made on a Mac only.".into()))
}

/// A hold on what one program at a time makes in a folder, until dropped: another making it there (one whose
/// superci-host was killed goes on for a while) is waited for, and what it made is then found made. A folder without
/// locks: none held.
fn alone(at: &Path) -> Option<std::fs::File> {
    let _ = std::fs::create_dir_all(at.parent().unwrap_or(at));
    let lock = std::fs::File::create(at).ok()?;
    if let Err(std::fs::TryLockError::WouldBlock) = lock.try_lock() {
        eprintln!("Waiting for another that makes it here.");
        return lock.lock().is_ok().then_some(lock)
    }
    Some(lock)
}

/// The macOS jobs' image a test's stand-in says it made (`SUPERCI_HOST_MACOS_IMAGE`), on a Mac or on a Linux computer
/// taken for one.
#[cfg(debug_assertions)]
fn macos_stand_in() -> Option<Result<()>> {
    let made = std::env::var_os("SUPERCI_HOST_MACOS_IMAGE")?;
    // (As a Mac without room for Apple's download says.)
    if let Some(free) = free_gb(Path::new(&made)).filter(|f| *f < 60) { return Some(Err(Fail::Failed(format!("their image needs about 60 GB here while it is made, and {free} GB is free. {SHORT}, or --macos-jobs=0")))) }
    // (Being made for as long as a file beside it says so.)
    // (The file says the step it is at.)
    let later = Path::new(&made).with_extension("later");
    let mut at = String::new();
    while let Ok(step) = std::fs::read_to_string(&later) {
        if step != at { eprintln!("{step}"); at = step }
        std::thread::sleep(std::time::Duration::from_millis(20))
    }
    // (A detail, set in as the real one's are: not kept as what it is doing.)
    eprintln!("  (made by a stand-in)");
    println!("{}", Path::new(&made).display());
    Some(Ok(()))
}

/// `macos --folder=DIR [--save=CPUSxMB --places=N]`: the macOS jobs' image, made (or found made) in the folder, and
/// saved states for jobs of that size, one for each of N jobs at once; its folder.
#[cfg(target_os = "macos")]
fn macos_image(args: &Args) -> Result<()> {
    #[cfg(debug_assertions)]
    if let Some(said) = macos_stand_in() { return said }
    let folder = PathBuf::from(args.get("folder").ok_or_else(|| Fail::Usage("Say the folder: --folder=….".into())).step()?);
    let _alone = alone(&folder.join("macos.lock"));
    let image = macos::image(&folder).map_err(Fail::Failed).step()?;
    // A saved state for jobs of the standard size (`--save=CPUSxMB`), so they resume rather than boot.
    if let Some((cpus, memory_mb)) = args.get("save").and_then(|s| s.split_once('x')).and_then(|(c, m)| Some((c.parse().ok()?, m.parse().ok()?))) {
        eprintln!("Saving a booted macOS for jobs of {cpus} CPUs and {} GB.", memory_mb >> 10);
        let places = args.get("places").and_then(|p| p.parse().ok()).unwrap_or(1);
        if let Err(e) = macos::save(&image, cpus, memory_mb, places, false) { eprintln!("It was not saved ({e}): such jobs boot."); }
    }
    println!("{}", image.display());
    Ok(())
}

/// The most the jobs' cache keeps on this computer, in GB (the least recently used goes first).
const CACHE_GB: u64 = 20;
/// Disk never taken for caches: what is free stays at least this.
const CACHE_KEEPS_FREE_GB: u64 = 30;

/// What this computer's caches may keep, in GB, with `kept_gb` kept now: up to half the disk free with them counted,
/// never leaving under `CACHE_KEEPS_FREE_GB` free, at most `most` when set (its owner's choice, which may be none).
/// Free space not known: `most`, else `CACHE_GB`.
fn cache_gb(free_gb: Option<u64>, kept_gb: u64, most: Option<u64>) -> u64 {
    let Some(free) = free_gb else { return most.unwrap_or(CACHE_GB) };
    let room = free + kept_gb;
    (room / 2).min(room.saturating_sub(CACHE_KEEPS_FREE_GB)).min(most.unwrap_or(u64::MAX))
}
const NO_VM: &str = "this computer has no VM to run it in yet";
/// GitHub's full image: SuperCI's copy of GitHub's own runner image, made each day GitHub has a new one from its own
/// runners (Ubuntu 26.04, as GitHub's `ubuntu-latest` is), booting as GitHub's runner boots.
const FULL_IMAGE: &str = "ghcr.io/supercorp-ai/superci-image:ubuntu26";
/// A slim one: Ubuntu 26.04 with Node, Python, git and Docker's client, not GitHub's other tools.
const SLIM_IMAGE: &str = "ghcr.io/catthehacker/ubuntu:act-26.04";

/// The jobs' image `--image` names: full (the default), slim, either on Ubuntu 24.04 (full24, slim24), or an image's
/// own name.
fn image_of(args: &Args) -> &str {
    match args.get("image") {
        None | Some("full") => FULL_IMAGE,
        Some("slim") => SLIM_IMAGE,
        Some("full24") => "ghcr.io/supercorp-ai/superci-image:ubuntu24",
        Some("slim24") => "ghcr.io/catthehacker/ubuntu:act-24.04",
        Some(r) => r,
    }
}

/// The Ubuntu a job's `image=` names that an image is (one of the community's by its tag), for the control plane;
/// an image of one's own, either.
/// The Ubuntu release of an image, as its tag says it (`…24.04`, `…26.04`): its kernel's. None said: none known.
/// (SuperCI's copy of GitHub's image says it first: `ubuntu26`, `ubuntu26-<GitHub's version>-amd64`.)
fn release_of(image: &str) -> Option<u32> {
    let tag = image.rsplit(':').next().unwrap_or_default();
    [24, 26].into_iter().find(|r| tag.ends_with(&format!("{r}.04")) || tag.starts_with(&format!("ubuntu{r}")))
}

/// What GitHub calls the image that is its own full one, by SuperCI's copy of it; none for any other.
fn github_name(image: &str) -> Option<&'static str> {
    image.starts_with("ghcr.io/supercorp-ai/superci-image:").then(|| release_of(image)).flatten().map(|r| if r == 24 { "ubuntu-24.04" } else { "ubuntu-26.04" })
}

fn ubuntu_of(image: &str) -> Vec<&'static str> {
    match release_of(image) { Some(26) => vec!["ubuntu26"], Some(_) => vec!["ubuntu24"], None => vec!["ubuntu24", "ubuntu26"] }
}

/// The room free on the disk a path is on, in GB (in a debug build, `SUPERCI_HOST_FREE`: a file saying it, as a test
/// changes it; and after it "short", for a Mac short of memory).
pub(crate) fn free_gb(at: &Path) -> Option<u64> {
    #[cfg(debug_assertions)]
    if let Some(said) = std::env::var_os("SUPERCI_HOST_FREE") { return std::fs::read_to_string(said).ok().and_then(|s| s.split_whitespace().next().unwrap_or_default().parse().ok()) }
    os::free_gb(at)
}
/// GitHub's runner image: Ubuntu with the runner in /home/runner, Docker and sudo.
const RUNNER_IMAGE: &str = "ghcr.io/actions/actions-runner:latest";

/// What this computer is: its name (`--name`, else its host name), system, CPUs and memory, and this program's version.
fn machine(name: Option<&str>) -> Value {
    let host = name.map_or_else(hostname, str::to_string);
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    json!({ "name": host.chars().take(64).collect::<String>(), "os": os(), "arch": arch(), "cpus": cpus, "memory_mb": memory_mb(), "version": env!("CARGO_PKG_VERSION") })
}

/// The computer's host name (none when it cannot be read: the control plane then refuses to take it, saying so).
fn hostname() -> String { std::process::Command::new("hostname").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default() }

/// The computer's memory in MB.
#[cfg(target_os = "macos")]
fn memory_mb() -> u64 {
    std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()).unwrap_or(1 << 30) >> 20
}
#[cfg(windows)]
fn memory_mb() -> u64 { os::memory_mb().unwrap_or(1 << 10) }
#[cfg(not(any(target_os = "macos", windows)))]
fn memory_mb() -> u64 {
    // (Its first line: `MemTotal:  16384 kB`.)
    std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| m.split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok())).unwrap_or(1 << 20) >> 10
}

/// A request to the control plane: its status and JSON (none when it is not).
fn ask(plane: &str, path: &str, key: Option<&str>, body: &Value) -> std::result::Result<(u16, Value), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(10))).build().into();
    let mut r = agent.post(&format!("{plane}{path}")).header("content-type", "application/json");
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    let mut r = r.send(body.to_string()).step().map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    Ok((status, serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default()))
}

/// An address as a person pasted it, as one to ask at: without what a browser has after it (`?p=…`, `#…`), and with the
/// `https://` it hides before it. Nothing for what is no address.
fn address(given: &str) -> Option<String> {
    let given = given.trim();
    let here = |at: &str| ["127.0.0.1", "localhost"].contains(&at.split([':', '/']).next().unwrap_or_default());
    let whole = if given.contains("://") { given.to_string() } else { format!("http{}://{given}", if here(given) { "" } else { "s" }) };
    let at = whole.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    let (scheme, rest) = at.split_once("://")?;
    // (Something comes after `://`: with the slashes at its end gone, an address of nothing has no `://` left.)
    ((scheme == "https" || scheme == "http" && here(rest)) && !rest.contains(char::is_whitespace)).then(|| at.to_string())
}

#[cfg(test)]
#[test]
fn an_address_is_read_however_it_was_copied() {
    for (given, at) in [("https://ci.acme.dev", Some("https://ci.acme.dev")), (" https://ci.acme.dev/a/b/?p=planes#x ", Some("https://ci.acme.dev/a/b")), ("ci.acme.dev/a/", Some("https://ci.acme.dev/a")), ("ci.acme.dev:8443", Some("https://ci.acme.dev:8443")),
        ("localhost:8976/?p=planes", Some("http://localhost:8976")), ("127.0.0.1:80", Some("http://127.0.0.1:80")), ("http://localhost", Some("http://localhost")), ("http://ci.acme.dev", None), ("localhost.acme.dev", Some("https://localhost.acme.dev")),
        ("http://localhost.acme.dev", None), ("ftp://ci.acme.dev", None), ("https://", None), ("https://?x", None), ("", None), ("my control plane", None)] { assert_eq!(address(given).as_deref(), at, "{given:?}") }
}

/// Where a computer asks to join, and what was answered there. `at` may be the address of a page: who answers there may
/// say which the control plane's is (`plane`), and it is asked there, once.
fn asks_to_join(at: &str, name: Option<&str>) -> Result<(String, u16, Value)> {
    let asks = |at: &str| ask(at, "/hosts/join", None, &machine(name)).step().map_err(|e| Fail::Failed(format!("The control plane at {at} did not answer: {e}")));
    let (status, got) = asks(at)?;
    match got["plane"].as_str().filter(|_| status != 200).and_then(address) {
        Some(right) => { let (status, got) = asks(&right)?; Ok((right, status, got)) }
        None => Ok((at.to_string(), status, got)),
    }
}

/// Joins at the address `given` (as `address` has it: `plane`): asks for a code, says it (and in `joining.json`, for its
/// app, with what was given, which the app knows it by), and waits (ten minutes at most) for a person to approve it; kept
/// with the CIs it joined before, by its control plane's own address. One it is in already, which a page's address led to,
/// is given as it is kept.
fn join(given: &str, plane: &str, name: Option<&str>, folder: &Path, again: &str) -> Result<Kept> {
    let joining = folder.join("joining.json");
    let said = |v: Value| { let _ = std::fs::create_dir_all(folder).and_then(|()| std::fs::write(&joining, v.to_string())); };
    let ended = (|| {
        let (at, status, got) = asks_to_join(plane, name)?;
        if status != 200 { return Err(Fail::Failed(got["error"].as_str().map_or_else(|| format!("No SuperCI control plane is at {at}. Its address is in the dashboard, under Providers, Your computers, Add a computer."), str::to_string))) }
        // (A page's address of one it is in: the code just given is over by itself.)
        if let Some(k) = joins(folder).into_iter().find(|k| k.plane == at) { return Ok(k) }
        let (code, device) = (got["code"].as_str().unwrap_or_default().to_string(), got["device"].as_str().unwrap_or_default().to_string());
        println!("Approve this computer with the code {code}: on the dashboard (Providers → Your own computer), or `superci hosts approve {code}`.");
        said(json!({ "state": "joining", "plane": given.trim(), "code": code, "at_ms": now_ms() }));
        loop {
            std::thread::sleep(every(got["poll_s"].as_u64().unwrap_or(5)));
            match ask(&at, "/hosts/join/poll", None, &json!({ "code": code, "device": device })) {
                Ok((200, k)) => break Ok(Kept { plane: at.clone(), host: k["host"].as_str().unwrap_or_default().into(), runner: k["runner"].as_str().unwrap_or_default().into(), key: k["key"].as_str().unwrap_or_default().into() }),
                Ok((202, _)) | Err(_) => {}
                Ok((_, e)) => break Err(Fail::Failed(format!("{}.{again}", e["error"].as_str().unwrap_or("The code is not waiting any more").trim_end_matches('.')))),
            }
        }
    })();
    // (Its id names its own folders here: letters and digits, and no other CI's.)
    let ended = ended.and_then(|k| {
        if k.host.is_empty() || !k.host.bytes().all(|b| b.is_ascii_alphanumeric()) { return Err(Fail::Failed(format!("The control plane at {plane} named this computer {:?}, not an id.", k.host))) }
        let mut taken = false;
        change_joins(folder, |j| { j.retain(|o| o.plane != k.plane); taken = j.iter().any(|o| o.host == k.host); if !taken { j.push(k.clone()) } })?;
        if taken { return Err(Fail::Failed(format!("The control plane at {plane} named this computer {}, as another CI it joined named it: not joined.", k.host))) }
        Ok(k)
    });
    match &ended { Ok(_) => { let _ = std::fs::remove_file(&joining); } Err(Fail::Failed(e) | Fail::Usage(e)) => said(json!({ "state": "failed", "plane": given.trim(), "said": e, "at_ms": now_ms() })) }
    ended
}

/// The control plane's address given (`--plane`), as one to ask at (see `address`).
fn plane_of(args: &Args) -> Result<Option<String>> {
    args.get("plane").map(|p| address(p).ok_or_else(|| Fail::Usage("--plane is the control plane's address: https://….".into()))).transpose()
}

/// `join --plane=URL [--name=NAME]`: joins a CI (its code shown and in `joining.json`, for its app), keeps its key with
/// those of the CIs it joined before, and ends: a serve running takes it on, else `service create` serves.
fn join_only(args: &Args) -> Result<()> {
    let Some(folder) = folder(args) else { return Err(Fail::Failed("No folder to keep this computer's key in: set --folder or SUPERCI_HOME.".into())) };
    let Some(plane) = plane_of(args)? else { return Err(Fail::Usage("--plane is the control plane's address: https://….".into())) };
    // (Joined to it already, as from its command line before its app: that one is this computer, its images kept.)
    if let Some(k) = joins(&folder).into_iter().find(|k| k.plane == plane) { println!("This computer is {} in {} already.", k.host, k.runner); return Ok(()) }
    // (What starts this is an app, whose own button asks for another code.)
    let before = joins(&folder);
    let k = join(args.get("plane").unwrap_or_default(), &plane, args.get("name"), &folder, "")?;
    println!("This computer is {} in {}{}.", k.host, k.runner, if before.iter().any(|b| b.host == k.host) { " already" } else { "" });
    Ok(())
}

/// The newest of versions (by their numbers, a release after its candidates, `0.22.0-rc.2` after `-rc.1`; then as
/// text).
fn newest<'a>(versions: impl Iterator<Item = &'a String>) -> Option<&'a String> {
    let numbers = |v: &str| v.split('.').map(|p| p.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    let key = |v: &str| { let (release, candidate) = v.split_once('-').unwrap_or((v, "")); (numbers(release), candidate.is_empty(), numbers(candidate)) };
    versions.max_by(|a, b| key(a).cmp(&key(b)).then(a.cmp(b)))
}

/// Whether a CI said that something is left until its jobs come here, but for another place that is asked first (which
/// may well be what its people want).
fn lacks_something(said: Option<&Value>) -> bool { said.and_then(|s| s["lacks"].as_array()).is_some_and(|l| l.iter().any(|l| l["what"] != "order")) }

/// What a CI says now is left until its jobs come here, and did not say before (`was`): a line of each, with where it is
/// done.
fn news_of(was: Option<&Value>, now: &Value) -> Vec<String> {
    let of = |v: &Value| -> Vec<Value> { v["lacks"].as_array().cloned().unwrap_or_default() };
    let known: Vec<Value> = was.map(of).unwrap_or_default().iter().map(|l| l["title"].clone()).collect();
    of(now).iter().filter(|l| !known.contains(&l["title"])).filter_map(|l| {
        let of = |part: &str| l[part].as_str();
        let how = match (of("button"), of("page")) { (Some(b), Some(p)) => format!(" {b}: {p}"), (Some(b), None) if of("what") == Some("size") => format!(" {b}: superci-host serve's --cpus and --memory-gb, or in SuperCI under Resources."),
            (Some(b), None) => format!(" {b}: superci-host serve --x64-jobs=true, or in SuperCI for Mac under Images & cache."), (None, _) => String::new() };
        Some(format!("{}. {}{how}", of("title")?, of("detail")?))
    }).collect()
}

/// Swapping the host executable must wait for both the VM images and the menu application.
fn ready_to_update(version: &str, images_ready: bool, menu_ready: bool) -> bool {
    version != env!("CARGO_PKG_VERSION") && images_ready && menu_ready
}

/// `serve`: joins the CI given, if not yet, then stays: asks each CI joined for its jobs, until removed from all.
fn serve(args: &Args) -> Result<()> {
    let Some(folder) = folder(args) else { return Err(Fail::Failed("No folder to keep this computer's key in: set --folder or SUPERCI_HOME.".into())) };
    // (On Windows its service's says that it runs, waiting for its turn or not: the service ends it. See `service::runs`.)
    #[cfg(windows)]
    let its = args.get("log").and_then(|_| service::runs(&folder));
    let given = plane_of(args)?;
    let give = Give::of(args, std::thread::available_parallelism().map_or(1, |n| n.get()) as u32, memory_mb()).step()?;
    let failed = |e: std::io::Error| Fail::Failed(format!("{}: {e}", folder.display()));
    let lock = || std::fs::File::create(folder.join("serve.lock")).step().map_err(failed);
    if let Some(plane) = given.filter(|p| !joins(&folder).iter().any(|k| k.plane == *p)) {
        let k = join(args.get("plane").unwrap_or_default(), &plane, args.get("name"), &folder, " Run `superci-host serve` again for a new code.")?;
        // (Another serve from this folder, as its service: that one asks it for jobs too, from its next round.)
        if let Err(std::fs::TryLockError::WouldBlock) = lock()?.try_lock() { println!("This computer is {} in {}: the superci-host serving from {} serves it too.", k.host, k.runner, folder.display()); return Ok(()) }
    }
    if joins(&folder).is_empty() { return Err(Fail::Usage("Say which control plane: `superci-host serve --plane=https://…` (the command on its dashboard page, Providers → Your own computer).".into())) }
    // (One serve to a folder: another, as the service started from its app while one runs from a terminal, waits for
    // it to end.)
    let lock = lock()?;
    if let Err(std::fs::TryLockError::WouldBlock) = lock.try_lock() {
        println!("Another superci-host serves from {}: this one waits for it to end.", folder.display());
        lock.lock().step().map_err(failed)?;
    }
    served_at(&folder);
    println!("{}", joins(&folder).iter().map(|k| format!("This computer is {} in {}, at {}.", k.host, k.runner, k.plane)).collect::<Vec<_>>().join("\n"));
    let (disk_said, macos_said) = (Said::default(), Said::default());
    let (disk, kit) = make_disk(args, &folder, give.job_disk_gb, &disk_said, false);
    let mut vms = Vms::new(folder.join("jobs"), disk, kit.as_deref());
    vms.macos = make_macos(give.macos_jobs, &folder, (give.job_cpus.min(4), give.job_memory_mb.min(16 << 10) >> 10 << 10), &macos_said);
    (vms.disk_said, vms.macos_said) = (disk_said, macos_said);
    vms.on = github_name(image_of(args));
    vms.places = give.macos_jobs;
    // (A Mac's x64 jobs' disk, made once the one for its own architecture is: it takes those jobs first, and the two
    // never fetch the VM's programs at once.)
    let x64_disk = |vms: &Vms| make_disk(args, &folder, give.job_disk_gb, &vms.x64_said, true).0;
    let mut x64_begun = false;
    for name in vms.adopt() { println!("Job {name} runs still: taken on.") }
    old_kits(&folder);
    // (By each CI's id here: not reached, its last answer said.)
    let mut down: std::collections::BTreeMap<String, bool> = Default::default();
    // What each CI was told last of its jobs' images; what it said of the Xcodes this Mac lacks, and when it was asked.
    let mut told: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Value>> = Default::default();
    let (mut wanted, mut wanted_at): (std::collections::BTreeMap<String, Value>, std::collections::BTreeMap<String, std::time::Instant>) = Default::default();
    // What each CI is called, and what is left until its jobs come here, as it says; and when it was asked.
    let (mut lacks, mut lacks_in): (std::collections::BTreeMap<String, Value>, std::collections::BTreeMap<String, u64>) = Default::default();
    // Images a CI wants deleted (made anew by its next job): each once no job runs on it.
    let mut dropped: Vec<PathBuf> = Vec::new();
    let exe = std::env::current_exe().ok();
    // (Versions that could not be moved to, and when.)
    let mut tried: std::collections::BTreeMap<String, std::time::Instant> = Default::default();
    // (One just moved to whose program says it is another version, as a release built wrong would: asked for again in
    // an hour, not at each round.)
    if let Some(v) = std::env::var(os::STARTED_AS).ok().filter(|v| v != env!("CARGO_PKG_VERSION")) {
        println!("The program of {v} says it is {}: it is asked for again later.", env!("CARGO_PKG_VERSION"));
        tried.insert(v, std::time::Instant::now());
    }
    #[cfg(any(target_os = "macos", windows))]
    let mut menu_check = None::<std::time::Instant>;
    #[cfg(any(target_os = "macos", windows))]
    let mut menu_task = None::<std::thread::JoinHandle<()>>;
    let (mut stored, mut takes, mut measured) = (std::collections::BTreeMap::<String, Value>::new(), json!({}), None::<std::time::Instant>);
    let mut said_short = None::<String>;
    // (A newer image looked for now and then: made beside the one in use, see below.)
    let (mut next_disk, mut looked, next_said) = (None::<Disk>, std::time::Instant::now(), Said::default());
    let mut round = 0usize;
    // (Images not made for a reason other than room: when, and how often, for `retry_due`.)
    let (mut disk_failed, mut x64_failed, mut macos_failed) = (None, None, None);
    let ended = loop {
        // (Joined beside it, or left, by another command: as it is now. What a CI left goes with it.)
        // (None left: what they left goes, and it ends, below.)
        let joined = joins(&folder);
        tidy(&folder, &joined, &mut vms);
        // (An image not made: made again by itself, for want of room once there is more, else after a wait; jobs of
        // the other kind meanwhile.)
        let free = free_gb(&folder);
        if made_again(&vms.disk, free, &mut disk_failed) { vms.disk = make_disk(args, &folder, give.job_disk_gb, &vms.disk_said, false).0 }
        // A newer image (GitHub's, each week): made beside the one in use, taken once it is made; jobs running keep
        // the disk they began on. One that cannot be made leaves the one in use.
        if looks_again(next_disk.is_some(), looked.elapsed(), vms.disk.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref()) {
            next_disk = Some(make_disk(args, &folder, give.job_disk_gb, &next_said, false).0);
            looked = std::time::Instant::now();
        }
        let made = next_disk.as_ref().and_then(|n| n.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone());
        if let Some(made) = made {
            // (The x64 jobs' disk made again with it: a newer image's x64 build, and its twins.)
            if made.is_ok() { vms.disk = next_disk.clone().unwrap_or_default(); if x64_begun { vms.x64 = x64_disk(&vms) } }
            next_disk = None;
        }
        if give.x64_jobs && !x64_begun && matches!(*vms.disk.lock().unwrap_or_else(std::sync::PoisonError::into_inner), Some(Ok(_))) { vms.x64 = x64_disk(&vms); x64_begun = true }
        if give.x64_jobs && made_again(&vms.x64, free, &mut x64_failed) { vms.x64 = x64_disk(&vms) }
        if made_again(&vms.macos, free, &mut macos_failed) { vms.macos = make_macos(give.macos_jobs, &folder, (give.job_cpus.min(4), give.job_memory_mb.min(16 << 10) >> 10 << 10), &vms.macos_said) }
        // What it keeps for each CI (its images, those of its own among them, and its caches and layers), measured once a minute (and
        // after its caches are cleared).
        // (And at once where the image of jobs it takes no more was deleted: see `by_hand::delete_of`.)
        if measured.is_none_or(|m| m.elapsed() > Duration::from_secs(60)) || ["x64", "macos"].iter().any(|d| takes[d].as_u64().is_some_and(|n| n > 0) && !folder.join(d).exists()) {
            // (What an image is made of is there while it is being made.)
            let [linux, x64, downloads] = ["disks", "x64", "blobs"].map(|d| size_of(&folder.join(d)));
            let images = linux + x64 + downloads;
            images::tidy(&vms.images(), cache_gb(free, images::kept(&vms.images(), None).1 >> 30, None) << 30, give.disk_left(&vms).map(|gb| gb << 30));
            stored = joined.iter().map(|k| (k.host.clone(), { let (macos, theirs) = images::kept(&vms.images(), Some(&k.host)); json!({ "images": images + macos, "own_images": theirs, "caches": size_of(&own(&folder, "cache", &k.host)), "layers": size_of(&own(&folder, "registry", &k.host)) }) })).collect();
            // (And all it takes here, for its app: each image by itself, and its jobs' disks as they are now.)
            let (macos, own) = images::kept(&vms.images(), None);
            let [caches, layers, running] = ["cache", "registry", "jobs"].map(|d| size_of(&folder.join(d)));
            takes = json!({ "linux": linux, "x64": x64, "macos": macos, "own_images": own, "downloads": downloads, "caches": caches + layers, "jobs": running, "all": images + macos + own + caches + layers + running });
            measured = Some(std::time::Instant::now());
        }
        if let Some((name, why)) = vms.make_room(free) { println!("Job {name} stopped: {why}") }
        let over = vms.ended();
        for name in &over { println!("Job {name} ended.") }
        if !over.is_empty() { old_kits(&folder) }
        // (Paused from its app, a file in its folder: no further jobs; those running go on.)
        let paused = folder.join("paused").exists();
        let room_now = |vms: &Vms| {
            let mut room = give.room(vms);
            room["images"] = ubuntu_of(image_of(args)).into();
            if paused {
                room["jobs"] = 0.into();
                if room.get("macos_jobs").is_some() { room["macos_jobs"] = 0.into() }
                let mut notes = room["notes"].as_array().cloned().unwrap_or_default();
                notes.insert(0, "Paused on this computer: no further jobs.".into());
                room["notes"] = notes.into();
            }
            // (Four at most are taken.)
            if let Some(n) = room.get_mut("notes").and_then(Value::as_array_mut) { n.truncate(4) }
            room
        };
        // (How images of one's own are made here: what `images build` goes by.)
        let makes = |vms: &Vms| {
            let there = |d: &Disk| d.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone().and_then(std::result::Result::ok);
            let mut all = serde_json::Map::new();
            if let Some(d) = there(&vms.disk).filter(|_| images::able(false)) { all.insert("linux".into(), by_hand::makes(false, &folder, Path::new(&d), vms.on, give.job_cpus, give.job_memory_mb, vms.kit.as_deref())); }
            if let Some(m) = vms.mac_image().filter(|_| images::able(true)) { let mut v = by_hand::makes(true, &folder, &m, None, give.job_cpus, give.job_memory_mb, None); v["places"] = give.macos_jobs.into(); all.insert("macos".into(), v); }
            Value::Object(all)
        };
        let short = give.short_of_disk(&room_now(&vms));
        if let Some(s) = short.as_ref().filter(|_| short != said_short) { println!("{s}") }
        said_short = short;
        let making = |d: &Disk, said: &Said| match &*d.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            None => json!({ "state": "making", "said": *said.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }),
            Some(Ok(_)) => json!({ "state": "made" }),
            Some(Err(e)) => json!({ "state": "failed", "said": e }),
        };
        // (Where an image is being made, its step, for its CIs' people too.)
        let steps: serde_json::Map<String, Value> = [("image", making(&vms.disk, &vms.disk_said)), ("macos_image", if give.macos_jobs > 0 { making(&vms.macos, &vms.macos_said) } else { Value::Null }), ("x64_image", if give.x64_jobs { making(&vms.x64, &vms.x64_said) } else { Value::Null })]
            .into_iter().filter(|(_, m)| m["state"] == "making").map(|(k, m)| (k.to_string(), m["said"].clone())).collect();
        // Each CI in turn (another first each round, so none takes the room first always), told only of its own: its
        // jobs, its caches; its stops and clears reach only its own.
        let mut versions = Vec::new();
        let asked_again = folder.join(xcodes::CHANGED).exists();
        round = round.wrapping_add(1);
        for k in joined.iter().cycle().skip(round % joined.len().max(1)).take(joined.len()) {
            let running: Vec<&String> = vms.running.values().filter(|v| v.host == k.host).map(|v| &v.name).collect();
            // (Its ended jobs' memory peaks, till it has been told.)
            let peaks = vms.peaks.get(&k.host).cloned().unwrap_or_default();
            let mut hello = json!({ "version": env!("CARGO_PKG_VERSION"), "room": room_now(&vms), "running": running, "stored": stored.get(&k.host).cloned().unwrap_or_else(|| json!({})), "making": steps, "peaks": peaks });
            // (Its images of its own, once it has any.)
            let images: Vec<Value> = images::said(&own(&folder, "images", &k.host)).into_iter().chain(images::said(&folder.join("images").join(images::SHARED))).collect();
            if !images.is_empty() { hello["images"] = images.into() }
            // (How far its jobs' images are, when that is another than it was told.)
            let words: std::collections::BTreeMap<String, Value> = vms.running.values().filter(|v| v.host == k.host).filter_map(|v| Some((v.name.clone(), images::told_of(&v.dir, &v.name)?)))
                .chain(vms.said.get(&k.host).cloned().unwrap_or_default()).collect();
            let news: Vec<&Value> = words.iter().filter(|(n, w)| told.get(&k.host).and_then(|t| t.get(*n)) != Some(w)).map(|(_, w)| w).collect();
            if !news.is_empty() { hello["said"] = json!(news) }
            // (The Xcodes this Mac lacks that jobs wait for: once a minute, and as soon as one was stopped for one.)
            let asks_xcodes = os() == "macos" && (wanted_at.get(&k.host).is_none_or(|t: &std::time::Instant| t.elapsed() > Duration::from_secs(60)) || news.iter().any(|w| w["xcode"].is_string()) || folder.join(xcodes::CHANGED).exists());
            if asks_xcodes { hello["xcodes"] = true.into() }
            // (What is left until jobs come to it: once a minute; sooner while somebody may just be doing it. Counted in the
            // hellos it answers.)
            let lacks_left = lacks_in.get(&k.host).copied().unwrap_or(0);
            let asks_lacks = lacks_left == 0;
            if asks_lacks { hello["lacks"] = true.into() }
            let was_down = down.get(&k.host).copied().unwrap_or(false);
            match ask(&k.plane, "/hosts/hello", Some(&k.key), &hello) {
                Ok((200, said)) => {
                    down.insert(k.host.clone(), false);
                    vms.peaks.remove(&k.host);
                    vms.said.remove(&k.host);
                    told.insert(k.host.clone(), words);
                    if asks_xcodes { wanted_at.insert(k.host.clone(), std::time::Instant::now()); wanted.insert(k.host.clone(), json!({ "wanted": said["xcodes"], "behind": said["xcodes_behind"] })); }
                    let next = if asks_lacks {
                        let now = json!({ "name": said["name"], "lacks": said["lacks"] });
                        for l in news_of(lacks.insert(k.host.clone(), now.clone()).as_ref(), &now) { println!("{l}") }
                        (if lacks_something(Some(&now)) { 15 } else { 60 }) / ASK_S
                    } else { lacks_left };
                    lacks_in.insert(k.host.clone(), next - 1);
                    if said["clear"] == true {
                        for d in ["cache", "registry"] { let _ = std::fs::remove_dir_all(own(&folder, d, &k.host)); }
                        println!("The caches of {} are cleared, as asked.", k.runner);
                        measured = None;
                    }
                    for id in said["drop_images"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_alphanumeric())) { dropped.push(own(&folder, "images", &k.host).join(format!("{id}.img"))) }
                    for name in said["stop"].as_array().into_iter().flatten().filter_map(Value::as_str) { if vms.stop(&job_key(&k.host, name)) { println!("Job {name} stopped.") } }
                    for job in said["work"].as_array().into_iter().flatten() {
                        match vms.start(job, k, give.disk_left(&vms), give.disk_grow_gb, give.cache_gb) { Ok(name) => println!("Job {name} started."), Err(e) => println!("Job {} not started: {e}.", job["name"].as_str().unwrap_or_default()) }
                    }
                    if let Some(v) = said["version"].as_str() { versions.push(v.to_string()) }
                }
                // (Removed in so many words: its key forgotten, its jobs ended and what it kept here removed. Another
                // 401, as from a control plane put back to a version with no computers, is asked again, the key kept.)
                Ok((401, said)) if said["removed"] == true => {
                    let _ = change_joins(&folder, |j| j.retain(|o| o.plane != k.plane));
                    println!("This computer was removed from the CI at {}: its key is forgotten here.", k.plane);
                }
                // (Said once, and asked again.)
                Ok((status, said)) => { if !was_down { println!("The control plane at {} answered {status}{}; asking again.", k.plane, said["error"].as_str().map(|e| format!(": {e}")).unwrap_or_default()) } down.insert(k.host.clone(), true); }
                Err(e) => { if !was_down { println!("The control plane at {} did not answer ({e}); asking again.", k.plane) } down.insert(k.host.clone(), true); }
            }
        }
        if asked_again { let _ = std::fs::remove_file(folder.join(xcodes::CHANGED)); }
        dropped.retain(|i| i.exists() && !images::delete(i));
        if joined.is_empty() {
            write_status(&folder, json!({ "state": "removed" }));
            break Fail::Failed("This computer was removed from its CIs: no key is kept here. `superci-host serve --plane=…` joins one again.".into())
        }
        // The newest version its CIs' control plane run, at a quiet moment (no disk being made): none older for one CI
        // when another runs a newer. A failed update backs off for an hour. It must not cause a downgrade to another CI.
        tried.retain(|_, at| at.elapsed() <= retry());
        if let (Some(version), Some(exe)) = (newest(versions.iter()).filter(|v| !tried.contains_key(*v)).cloned(), exe.as_ref()) {
            // (The app's Update Now, `app-update-once`, goes past the hour's backoff.)
            #[cfg(target_os = "macos")]
            if let Some(home) = os::home().filter(|home| {
                version == env!("CARGO_PKG_VERSION") && vms.quiet() && vms.running.is_empty() && menu_task.as_ref().is_none_or(|t| t.is_finished())
                    && (menu_check.is_none_or(|t| t.elapsed() >= retry()) || app_update::asked_once(&home.join(".superci")))
            }) {
                menu_check = Some(std::time::Instant::now());
                menu_task = app_update::attempt(exe, &folder, &home, std::path::Path::new("/Applications"), env!("CARGO_PKG_VERSION"));
            }
            // (SuperCI for Windows, as SuperCI for Mac: once this host runs the control plane's version.)
            #[cfg(windows)]
            if let (Some(home), Some(local)) = (os::home(), std::env::var_os("LOCALAPPDATA").map(PathBuf::from)) {
                let data = home.join(".superci");
                if version == env!("CARGO_PKG_VERSION") && vms.quiet() && menu_task.as_ref().is_none_or(|t| t.is_finished())
                    && (menu_check.is_none_or(|t| t.elapsed() >= retry()) || data.join("app-update-once").exists()) {
                    menu_check = Some(std::time::Instant::now());
                    menu_task = app_update_windows::attempt(&data, &local, env!("CARGO_PKG_VERSION"));
                }
            }
            #[cfg(any(target_os = "macos", windows))]
            let menu_ready = menu_task.as_ref().is_none_or(|t| t.is_finished());
            #[cfg(not(any(target_os = "macos", windows)))]
            let menu_ready = true;
            if ready_to_update(&version, vms.quiet(), menu_ready) {
                println!("Updating to {version}, as {}.", if joined.len() > 1 { "the newest of its control planes" } else { "the control plane" });
                match update::fetch(&version, exe) {
                    Ok(()) => {
                        #[cfg(target_os = "macos")]
                        if newest([&version, &env!("CARGO_PKG_VERSION").to_owned()].into_iter()) != Some(&version) {
                            if let Some(app) = app_update::Installation::find(exe, &folder) {
                                if let Err(e) = app.rollback(env!("CARGO_PKG_VERSION"), &version) { println!("SuperCI for Mac could not roll back: {e}") }
                            }
                        }
                        let e = os::again(exe, &version);
                        // It returns only on failure. Restore the running binary for the next service start.
                        let restored = restore_host(exe);
                        println!("Not started again on {version}: {e}. {restored}");
                    }
                    Err(e) => println!("Not updated to {version}: {e}."),
                }
                tried.insert(version, std::time::Instant::now());
            }
        }
        let joined = joins(&folder);
        // (A job with an image of its own is known by its name before its VM starts, and says how its image comes along.)
        let jobs: Vec<Value> = vms.running.values().map(|v| (v, images::state(&v.dir))).map(|(v, own)| json!({ "name": v.name, "runner": joined.iter().find(|k| k.host == v.host).map(|k| k.runner.as_str()), "os": if v.macos { "macos" } else { "linux" }, "cpu": v.cpu, "memory_mb": v.memory_mb, "repo": v.about.repo, "title": assigned_title(&v.dir).as_deref().or_else(|| own.as_ref()?["title"].as_str()).unwrap_or(&v.about.title), "started_ms": v.about.started_ms, "steps": v.dir.join("steps"), "own_image": own })).collect();
        let cis: Vec<Value> = joined.iter().map(|k| {
            let mut ci = json!({ "plane": k.plane, "host": k.host, "runner": k.runner, "state": if down.get(&k.host).copied().unwrap_or(false) { "off" } else { "on" } });
            // (Its name and what is left there, where it says them: one from before does not.)
            for (part, v) in lacks.get(&k.host).and_then(Value::as_object).into_iter().flatten().filter(|(_, v)| !v.is_null()) { ci[part] = v.clone() }
            ci
        }).collect();
        let all_down = !joined.is_empty() && joined.iter().all(|k| down.get(&k.host).copied().unwrap_or(false));
        write_status(&folder, json!({ "state": if joined.is_empty() { "removed" } else if all_down { "off" } else if paused { "paused" } else { "on" }, "joins": cis, "room": room_now(&vms), "running": jobs, "takes": takes,
            "xcodes": if os() == "macos" { xcodes::status(&folder, &joined.iter().map(|k| (k.runner.clone(), k.plane.clone(), wanted.get(&k.host).cloned().unwrap_or_default())).collect::<Vec<_>>()) } else { Value::Null },
            "makes": makes(&vms), "image": making(&vms.disk, &vms.disk_said), "macos_image": if give.macos_jobs > 0 { making(&vms.macos, &vms.macos_said) } else { Value::Null }, "x64_image": if give.x64_jobs { making(&vms.x64, &vms.x64_said) } else { Value::Null } }));
        // (On Windows an update starts the new version apart from its service's task, which has ended then. The task starts
        // one of its own within a minute, and that waits for its turn: this one gives way to it at a quiet moment, so the one
        // that serves is started again whenever it ends.)
        #[cfg(windows)]
        if its.is_some() && vms.quiet() && menu_task.as_ref().is_none_or(|t| t.is_finished()) && service::another_waits(&folder) {
            println!("Its service's task goes on from here.");
            return Ok(());
        }
        std::thread::sleep(every(ASK_S));
    };
    // (Its jobs' VMs ended with the last CI it served.)
    Err(ended)
}

fn restore_host(exe: &Path) -> String {
    std::fs::rename(exe.with_extension("previous"), exe)
        .map(|()| "Restored the previous version.".to_string())
        .unwrap_or_else(|why| format!("Could not restore the previous version: {why}"))
}

/// How long a version that could not be moved to is left before it is tried again: an hour (in a debug build,
/// `SUPERCI_HOST_RETRY_MS` in its place).
fn retry() -> Duration {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("SUPERCI_HOST_RETRY_MS").ok().and_then(|v| v.parse().ok()) { return Duration::from_millis(ms) }
    Duration::from_secs(3600)
}

/// The file that says the service is the app's (made by `service create --by-app`): the app stops it when it quits. One
/// made from the command line has none, and the app leaves it running.
const BY_APP: &str = "service-by-app";

/// Ends the jobs running here (each process group, killed), of one CI (its host id) or all; says each.
fn end_jobs(folder: &Path, host: Option<&str>) {
    for e in std::fs::read_dir(folder.join("jobs")).into_iter().flatten().flatten() {
        if let Some(s) = std::fs::read_to_string(e.path().join("state.json")).ok().and_then(|t| serde_json::from_str::<State>(&t).ok()).filter(|s| s.pid > 0 && host.is_none_or(|h| h == s.host) && held(&e.path())) {
            // (Its own process group: its pid, held by its lock.)
            os::end(s.pid);
            println!("Job {} ended.", s.name);
        }
    }
}

/// `service create|retrieve|delete`: serve started with this computer, or no longer; whether it is, and whose.
fn service(args: &Args) -> Result<()> {
    let Some(folder) = folder(args) else { return Err(Fail::Failed("No folder to keep this computer's key in: set --folder or SUPERCI_HOME.".into())) };
    let folder = std::path::absolute(&folder).unwrap_or(folder);
    let home = os::home().ok_or_else(|| Fail::Failed("No home folder (HOME) for the service's file.".into())).step()?;
    match args.words.get(1).map(String::as_str) {
        Some("create") => {
            if joins(&folder).is_empty() { return Err(Fail::Usage("Join this computer first: `superci-host serve --plane=…`.".into())) }
            let mut serve: Vec<String> = args.flags.iter().filter(|(k, _)| !matches!(k.as_str(), "folder" | "by-app")).map(|(k, v)| format!("--{k}={v}")).collect();
            serve.sort();
            serve.insert(0, format!("--folder={}", folder.display()));
            let exe = std::env::current_exe().step().map_err(|e| Fail::Failed(e.to_string()))?;
            // (A program outside the home folder, as a package's in /usr/bin or Homebrew's, is not this user's to
            // update: the service runs a copy of it in SuperCI's folder, which moves to its control plane's version.
            // That copy itself, where SuperCI's folder is outside the home folder, on another disk: as it is.)
            let copy = superci_home().unwrap_or(home.join(".superci")).join(format!("bin/superci-host{}", std::env::consts::EXE_SUFFIX));
            let is_copy = exe.canonicalize().ok().zip(copy.canonicalize().ok()).is_some_and(|(a, b)| a == b);
            let exe = if exe.starts_with(&home) || is_copy { exe } else {
                let part = copy.with_extension("part");
                std::fs::create_dir_all(copy.parent().unwrap_or(&home)).and_then(|()| std::fs::copy(&exe, &part)).and_then(|_| os::put_program(&part, &copy)).step()
                    .map_err(|e| Fail::Failed(format!("{}: {e}", copy.display())))?;
                copy
            };
            let at = service::create(&home, &exe, &serve, &folder).map_err(Fail::Failed).step()?;
            // (What ran before ended with that: its file, if it had to make room, goes.)
            #[cfg(windows)]
            os::replaced_programs_gone(&exe);
            // (Whose it is: the app's, which stops it as it quits, or the command line's, which the app leaves on. Made
            // again, it is the last one's to make it.)
            let mark = folder.join(BY_APP);
            if args.flags.contains_key("by-app") { std::fs::write(&mark, b"") } else { std::fs::remove_file(&mark).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) }
                .step().map_err(|e| Fail::Failed(format!("{}: {e}", mark.display())))?;
            println!("Serving with this computer ({}); its log: {}.", at.display(), service::log(&folder).display());
            #[cfg(target_os = "linux")]
            println!("It starts when you sign in; `loginctl enable-linger` keeps it on without.");
            Ok(())
        }
        Some("retrieve") => {
            println!("{}", json!({ "service": service::serves(&home, &folder), "by_app": folder.join(BY_APP).exists() }));
            Ok(())
        }
        Some("delete") => {
            let had = service::delete(&home, &folder).map_err(Fail::Failed).step()?;
            let _ = std::fs::remove_file(folder.join(BY_APP));
            // (Its jobs too, when asked: the app's "Stop jobs and quit".)
            let end = args.flags.contains_key("end-jobs");
            if end { end_jobs(&folder, None) }
            println!("{}", match (had, end) {
                (true, true) => "Stopped: no longer started with this computer, and its jobs ended.",
                (true, false) => "Stopped: no longer started with this computer. Jobs running go on to their end.",
                (false, _) => "No service here.",
            });
            Ok(())
        }
        _ => Err(Fail::Usage(format!("superci-host service create|retrieve|delete.\n\n{HELP}"))),
    }
}

/// `delete [--plane=URL|--all] --confirm`: this computer out of a CI it joined (by its own key), that CI's jobs ended and
/// what it kept here removed. Out of its last (or only) one, or of all: its service stopped and its folder removed too.
fn delete(args: &Args) -> Result<()> {
    let Some(folder) = folder(args) else { return Err(Fail::Failed("No folder: set --folder or SUPERCI_HOME.".into())) };
    let joined = joins(&folder);
    let plane = plane_of(args)?;
    let leave = |k: &Kept| match ask(&k.plane, "/hosts/leave", Some(&k.key), &json!({})) {
        Ok((200 | 401, _)) => println!("This computer is out of the CI at {}.", k.plane),
        Ok((status, said)) => println!("The control plane answered {status}{}: take it out there too (`superci hosts delete {} --confirm`).", said["error"].as_str().map(|e| format!(": {e}")).unwrap_or_default(), k.host),
        Err(e) => println!("The control plane did not answer ({e}): take it out there too (`superci hosts delete {} --confirm`).", k.host),
    };
    // (Jobs running here, of a CI (its id) or all: ended.)
    let list = || joined.iter().map(|k| format!("  {} ({} there)", k.plane, k.host)).collect::<Vec<_>>().join("\n");
    if let Some(plane) = plane.as_ref().filter(|_| joined.len() > 1) {
        let Some(k) = joined.iter().find(|k| k.plane == *plane) else { return Err(Fail::Failed(format!("This computer did not join the CI at {plane}. It joined:\n{}", list()))) };
        if !args.flags.contains_key("confirm") { return Err(Fail::Usage(format!("This takes this computer out of the CI at {plane}, ends its jobs here and removes what it kept here. Add --confirm."))) }
        change_joins(&folder, |j| j.retain(|o| o.plane != k.plane))?;
        end_jobs(&folder, Some(&k.host));
        for d in ["cache", "registry"] { let _ = std::fs::remove_dir_all(own(&folder, d, &k.host)); }
        leave(k);
        return Ok(())
    }
    // (Several, none named: which one is the person's to say, or that it is each of them.)
    if joined.len() > 1 && !args.flags.contains_key("all") { return Err(Fail::Usage(format!("This computer joined several CIs: say which to leave with --plane=URL, or --all.\n{}", list()))) }
    if let Some(plane) = plane.filter(|p| joined.first().is_some_and(|k| k.plane != *p)) { return Err(Fail::Failed(format!("This computer did not join the CI at {plane}. It joined:\n{}", list()))) }
    if !args.flags.contains_key("confirm") { return Err(Fail::Usage(format!("This takes this computer out of its CI and removes {} (its key, images and caches), its service and its jobs' VMs. Add --confirm.", folder.display()))) }
    // (Only the service of this folder: one serving another folder of this user goes on.)
    if let Some(home) = os::home().filter(|h| service::serves(h, &std::path::absolute(&folder).unwrap_or(folder.clone()))) {
        // (Its service's file was just read: there is one to take out.)
        service::delete(&home, &folder).map_err(Fail::Failed).step()?;
        println!("Its service is stopped and removed.")
    }
    end_jobs(&folder, None);
    for k in &joined { leave(k) }
    // What is in its folder, then the folder (kept, empty, where it is in a folder this user may not change).
    if folder.exists() {
        for e in std::fs::read_dir(&folder).step().map_err(|e| Fail::Failed(format!("{}: {e}", folder.display())))?.flatten() {
            let p = e.path();
            if p.is_dir() && !p.is_symlink() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }.step().map_err(|e| Fail::Failed(format!("{}: {e}", p.display())))?;
        }
        if let Err(e) = std::fs::remove_dir(&folder).step() {
            if e.kind() != std::io::ErrorKind::PermissionDenied { return Err(Fail::Failed(format!("{}: {e}", folder.display()))) }
            println!("Its folder {} is empty (the folder it is in is not this user's to change).", folder.display());
        }
    }
    let exe = std::env::current_exe().unwrap_or_default().display().to_string();
    println!("Nothing of superci-host is left here but the program ({exe}).");
    Ok(())
}

/// `job --dir=DIR`: one job's VM, run to its end (started by `serve`, in a process of its own).
fn job(args: &Args) -> Result<()> {
    let dir = PathBuf::from(args.get("dir").ok_or_else(|| Fail::Usage("Say the job's folder: --dir=….".into())).step()?);
    // (On Windows its lock is taken here, its own while it runs: a lock is its process's alone there.)
    #[cfg(windows)]
    let _lock = std::fs::OpenOptions::new().write(true).open(dir.join("lock")).and_then(|f| f.lock().map(|()| f)).map_err(|e| Fail::Failed(format!("its lock: {e}"))).step()?;
    let ended = job::run(&dir, args.get("kit")).map_err(Fail::Failed).step()?;
    println!("The job's VM {ended}.");
    Ok(())
}

fn run(args: &Args) -> Result<()> {
    if args.flags.contains_key("version") { println!("superci-host {}", env!("CARGO_PKG_VERSION")); return Ok(()) }
    match args.words.first().map(String::as_str) {
        Some("serve") => serve(args),
        Some("join") => join_only(args),
        Some("job") => job(args),
        Some("disk") => disk(args),
        Some("macos") => macos_image(args),
        Some("image") => {
            let dir = PathBuf::from(args.get("dir").ok_or_else(|| Fail::Usage("image --dir=DIR".into()))?);
            // (On Windows it holds its lock itself: see `images::spawn`.)
            #[cfg(windows)]
            let _held = std::fs::File::create(dir.join("lock")).and_then(|f| f.lock().map(|()| f)).step().map_err(|e| Fail::Failed(e.to_string()))?;
            println!("{}.", images::make(&dir).map_err(Fail::Failed)?);
            Ok(())
        }
        Some("images") => by_hand::run(args),
        Some("xcodes") => xcodes::run(args),
        Some("service") => service(args),
        Some("delete") => delete(args),
        // (A job's cache node alone, for its tests: its address, then serving till ended.)
        #[cfg(debug_assertions)]
        Some("cache-node") => {
            let at = cache::serve(args.get("plane").unwrap_or_default(), Path::new(args.get("dir").unwrap_or("cache")), args.get("most-gb").and_then(|g| g.parse().ok()).unwrap_or(CACHE_GB), args.flags.contains_key("macos"), Path::new(args.get("steps").unwrap_or("steps"))).step().map_err(|e| Fail::Failed(e.to_string()))?;
            println!("{at}");
            if let Some(r) = args.get("registry") { println!("{}", mirror::serve(Path::new(r), CACHE_GB).step().map_err(|e| Fail::Failed(e.to_string()))?) }
            loop { std::thread::sleep(Duration::from_secs(3600)) }
        }
        Some("help") | None => { println!("{HELP}"); Ok(()) }
        Some(other) => Err(Fail::Usage(format!("No command {other}.\n\n{HELP}"))),
    }
}

/// Windows gives a program's first thread 1 MB of stack, where macOS and Linux give 8: what runs there needs more, so
/// it runs on a thread given as much as elsewhere.
#[cfg(windows)]
fn main() { if std::thread::Builder::new().stack_size(8 << 20).spawn(start).expect("a thread").join().is_err() { std::process::exit(101) } }
#[cfg(not(windows))]
fn main() { start() }

fn start() {
    let args = Args::of(std::env::args().skip(1));
    // (On Windows its service writes to its log itself: Task Scheduler keeps no program's output.)
    #[cfg(windows)]
    if let Some(log) = args.get("log") { os::log_to(Path::new(log)) }
    match run(&args) {
        Ok(()) => {}
        Err(Fail::Usage(e)) => { eprintln!("{e}"); std::process::exit(2) }
        Err(Fail::Failed(e)) => { eprintln!("{e}"); std::process::exit(1) }
    }
}

#[cfg(test)]
mod tests {
    /// A newer image is looked for beside one that is in use alone, each so often, and one at a time.
    #[test]
    fn a_newer_image_is_looked_for_beside_the_one_in_use() {
        use super::*;
        let (long, used) = (image_check(), Ok::<_, String>(std::path::PathBuf::from("disk")));
        assert!(looks_again(false, long, Some(&used)));
        assert!(!looks_again(true, long, Some(&used)) && !looks_again(false, Duration::ZERO, Some(&used)));
        assert!(!looks_again(false, long, None) && !looks_again(false, long, Some(&Err("no room".to_string()))));
    }

    /// Where disks grow, what a running job was promised and has not used is not given to another; where they do not,
    /// the room said is as it was.
    #[test]
    fn what_a_job_was_promised_and_has_not_used_is_kept_for_it_where_disks_grow() {
        use super::*;
        let folder = std::env::temp_dir().join(format!("superci-host-owed-{}", std::process::id()));
        let dir = folder.join("jobs/h-a");
        std::fs::create_dir_all(&dir).unwrap();
        let mut vms = Vms::new(folder.join("jobs"), std::sync::Arc::new(std::sync::Mutex::new(Some(Ok(folder.join("disk"))))), None);
        let give = |flags: &[(&str, &str)]| Give::of(&Args { words: vec![], flags: flags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }, 8, 32_768).ok().unwrap();
        let grows = give(&[("disk-gb", "1"), ("disk-grow-gb", "2")]);
        // (One that has used none of its 30 GB: as much less for others, give or take what this computer writes meanwhile.)
        let left = |g: &Give, vms: &Vms| g.room(vms)["disk_budget"]["left_gb"].as_i64();
        let before = left(&grows, &vms).unwrap();
        vms.running.insert("h-a".into(), Vm { proc: Proc::Adopted(0, dir.clone()), disk_gb: 30, cpu: 1, memory_mb: 1024, dir: dir.clone(), until: std::time::Instant::now(), macos: false, about: About::default(), host: "h".into(), name: "a".into() });
        if before >= 40 { assert!((before - left(&grows, &vms).unwrap() - 30).abs() <= 3) }
        assert_eq!(vms.running["h-a"].disk_owed(), 30 << 30);
        std::fs::write(dir.join("own.raw"), vec![1; 4 << 20]).unwrap();
        std::fs::File::open(dir.join("own.raw")).unwrap().sync_all().unwrap();
        assert!(vms.running["h-a"].disk_owed() < 30 << 30);
        // (A macOS job's disk is another's to count.)
        vms.running.get_mut("h-a").unwrap().macos = true;
        assert_eq!((vms.running["h-a"].disk_owed(), vms.running["h-a"].disk_over()), (0, 0));
        assert_eq!((left(&give(&[("disk-gb", "1")]), &vms), grows.room(&vms)["disk_most_gb"].as_u64(), give(&[("disk-gb", "2"), ("disk-grow-gb", "2")]).room(&vms)["disk_most_gb"].as_u64()), (None, Some(2), None));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A computer that was just started, or has too little disk, makes no images for a while: it says so of each of its
    /// systems, by what one there needs.
    #[test]
    fn one_at_a_time_makes_an_image_in_a_folder_and_the_next_waits_for_it() {
        let dir = std::env::temp_dir().join(format!("superci-host-alone-{}", std::process::id()));
        let at = dir.join("macos.lock");
        let first = alone(&at).expect("a hold");
        let (tell, told) = std::sync::mpsc::channel();
        let next = { let at = at.clone(); std::thread::spawn(move || { let held = alone(&at); tell.send(()).unwrap(); held.is_some() }) };
        assert!(told.recv_timeout(std::time::Duration::from_millis(300)).is_err());
        drop(first);
        told.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
        assert!(next.join().unwrap());
        // (Where no file can be made: none held, and it goes on.)
        assert!(alone(&at.join("under-a-file")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_macs_own_vm_is_known_by_the_step_its_image_is_at() {
        for (step, has) in [("", false), ("Downloading macOS from Apple: 3% of 25 GB.", false), ("Installing macOS: 0%.", true), ("Setting macOS up (Setup Assistant, then the runner).", true), ("Saving a booted macOS for jobs of 4 CPUs and 9 GB.", true)] { assert_eq!(own_vm(step), has, "{step}") }
    }

    /// x64 jobs are to come here until their disk, or the one made before it, could not be made.
    #[test]
    fn x64_jobs_are_to_come_until_a_disk_of_theirs_cannot_be_made() {
        let of = |disk: Option<std::result::Result<PathBuf, String>>, x64: Option<std::result::Result<PathBuf, String>>| {
            let mut vms = super::Vms::new("/nowhere".into(), std::sync::Arc::new(std::sync::Mutex::new(disk)), None);
            vms.x64 = std::sync::Arc::new(std::sync::Mutex::new(x64));
            vms.x64_soon()
        };
        let (made, not) = (|| Some(Ok(PathBuf::from("disk"))), || Some(Err("ghcr.io is down".to_string())));
        assert!(of(None, None) && of(made(), None) && !of(not(), None) && !of(made(), not()));
    }

    #[test]
    fn an_image_waits_for_what_it_is_made_on_and_for_room() {
        let on = |all: &[(&str, Option<u64>)]| all.iter().map(|(n, gb)| (n.to_string(), *gb)).collect::<Vec<_>>();
        let room = |n: &str| if n.starts_with("macos") { 25 } else { 65 };
        let wait = |all: &[(&str, Option<u64>)]| serde_json::Value::from(super::images_wait(&on(all), room));
        assert_eq!(wait(&[("ubuntu-26.04", Some(20)), ("macos-27", Some(20))]), serde_json::json!({}));
        assert_eq!(wait(&[("ubuntu-26.04", None), ("macos-27", Some(25)), ("macos-26", Some(85))]), serde_json::json!({ "ubuntu-26.04": 0, "macos-26": 60 }));
    }

    #[test]
    fn caches_keep_up_to_half_the_free_disk_never_leaving_under_30_gb_free_and_at_most_the_owners_limit() {
        // 200 GB free, 10 kept: half of 210.
        assert_eq!(cache_gb(Some(200), 10, None), 105);
        // 40 GB free, none kept: 10 (30 stays free), not 20.
        assert_eq!(cache_gb(Some(40), 0, None), 10);
        // Under 30 free: nothing more, what is kept goes down to it.
        assert_eq!(cache_gb(Some(20), 5, None), 0);
        // The owner's limit.
        assert_eq!(cache_gb(Some(500), 0, Some(50)), 50);
        assert_eq!(cache_gb(Some(500), 0, Some(0)), 0);
        // Free space not known: the limit, else 20 GB.
        assert_eq!((cache_gb(None, 3, Some(7)), cache_gb(None, 3, None)), (7, CACHE_GB));
    }

    #[test]
    fn a_partial_announcement_waits_for_the_rest_and_a_missing_backup_is_reported() {
        let dir = std::env::temp_dir().join(format!("superci-status-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("console.log");
        assert_eq!(assigned_title(&dir), None);
        // A directory can be opened as a file on Unix but reading its bytes fails.
        std::fs::create_dir(&log).unwrap();
        assert_eq!(assigned_title(&dir), None);
        std::fs::remove_dir(&log).unwrap();
        std::fs::write(&log, "2026-12-11 21:43:13Z: Running job: swe").unwrap();
        assert_eq!(assigned_title(&dir), None);
        std::fs::write(log, "connected\n2026-12-11 21:43:13Z: Running job: sweeps (4)\r\n").unwrap();
        assert_eq!(assigned_title(&dir).as_deref(), Some("sweeps (4)"));
        assert!(restore_host(&dir.join("host")).contains("Could not restore"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// What the control plane is told of the image's Ubuntu: the community's by its tag, one's own either.
    #[test]
    fn an_images_ubuntu_is_said_by_its_tag() {
        assert_eq!(super::ubuntu_of(super::FULL_IMAGE), ["ubuntu26"]);
        assert_eq!(["ghcr.io/supercorp-ai/superci-image:ubuntu24", "ghcr.io/supercorp-ai/superci-image:ubuntu26-20261213.1-amd64", "ghcr.io/supercorp-ai/superci-image:odd", "ubuntu:24.04"].map(super::github_name), [Some("ubuntu-24.04"), Some("ubuntu-26.04"), None, None]);
        assert_eq!(super::ubuntu_of("ghcr.io/supercorp-ai/superci-image:ubuntu24"), ["ubuntu24"]);
        assert_eq!(super::release_of("ghcr.io/supercorp-ai/superci-image:ubuntu26-20261129.15.1-amd64"), Some(26));
        assert_eq!(super::ubuntu_of("ghcr.io/catthehacker/ubuntu:act-24.04"), ["ubuntu24"]);
        assert_eq!(super::ubuntu_of("ghcr.io/acmeci/image:1"), ["ubuntu24", "ubuntu26"]);
    }

    #[test]
    fn a_vm_counts_as_what_its_folder_says_it_keeps_at_most_all_it_was_given() {
        let dir = std::env::temp_dir().join(format!("superci-host-kept-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(super::kept_of(&dir, 16384), 16384, "nothing said: all");
        let file = dir.join(crate::vm::KEPT_FILE);
        for (said, kept) in [("3548\n", 3548), ("99999", 16384), ("half", 16384)] {
            std::fs::write(&file, said).unwrap();
            assert_eq!(super::kept_of(&dir, 16384), kept, "{said}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    #[test]
    fn host_waits_for_the_menu_swap_and_images_before_switching_versions() {
        assert!(!ready_to_update(env!("CARGO_PKG_VERSION"), true, true));
        for target in ["0.23.5", "9.9.9"] {
            assert!(!ready_to_update(target, false, true));
            assert!(!ready_to_update(target, true, false));
            assert!(ready_to_update(target, true, true));
        }
    }

    #[test]
    fn history_keeps_the_allocation_and_both_logs_in_order() {
        let dir = std::env::temp_dir().join(format!("superci-console-{}", std::process::id()));
        let logs = dir.join("logs");
        std::fs::create_dir_all(&dir).unwrap();
        keep_console(&logs, "empty", &dir, (4, 16384, 20));
        assert!(!logs.exists());
        std::fs::write(dir.join("console.log"), "assigned\n").unwrap();
        std::fs::write(dir.join("job.log"), "finished\n").unwrap();
        keep_console(&logs, "runner", &dir, (4, 16384, 20));
        assert_eq!(std::fs::read_to_string(logs.join("runner.log")).unwrap(), "SuperCI allocation 4 16384 20\nassigned\nfinished\n");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn jobs_share_half_the_machine_by_default_and_can_use_all_of_it_when_requested() {
        let args = Args::of(["--memory-gb=4".into()]);
        let restored = Give::of(&Args::of(["--jobs=1".into(), "--shared-jobs=16".into()]), 15, 24576).unwrap();
        assert_eq!(restored.jobs, 16);
        let small = Give::of(&args, 3, 5930).unwrap();
        assert_eq!((small.memory_mb, small.job_memory_mb), (2965, 2965));
        let large = Give::of(&args, 8, 16384).unwrap();
        assert_eq!((large.memory_mb, large.job_memory_mb), (8192, 4096));
        let defaults = Give::of(&Args::of([]), 15, 24576).unwrap();
        assert_eq!((defaults.cpus, defaults.memory_mb, defaults.job_cpus), (7, 12288, 4));
        let all = Give::of(&Args::of(["--total-cpus=15".into(), "--total-memory-gb=24".into()]), 15, 24576).unwrap();
        assert_eq!((all.cpus, all.memory_mb, all.job_cpus, all.job_memory_mb), (15, 24576, 4, 16384));
        let moved = Give::of(&Args::of(["--total-cpus=15".into(), "--total-memory-gb=24".into(), "--cpus=15".into()]), 8, 8192).unwrap();
        assert_eq!((moved.cpus, moved.memory_mb, moved.job_cpus, moved.job_memory_mb), (8, 8192, 8, 8192));
    }

    /// A serve reads `host.json` without the lock while a join or a delete beside it rewrites it: it never reads it
    /// half written (empty, it would take the computer as removed from every CI and stop).
    #[test]
    fn host_json_rewritten_beside_a_reader_is_never_seen_half_written() {
        let folder = std::env::temp_dir().join(format!("superci-host-joins-{}", std::process::id()));
        let kept = |plane: &str| Kept { plane: plane.into(), host: "h".into(), runner: "r".into(), key: "k".repeat(4000) };
        change_joins(&folder, |j| *j = vec![kept("a"), kept("b")]).unwrap();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = { let (folder, done) = (folder.clone(), done.clone()); std::thread::spawn(move || {
            let mut reads = 0;
            while !done.load(std::sync::atomic::Ordering::SeqCst) { assert!(!joins(&folder).is_empty(), "read empty after {reads} reads"); reads += 1 }
            reads
        }) };
        for _ in 0..2000 { change_joins(&folder, |j| if j.len() == 2 { j.pop(); } else { j.push(kept("b")) }).unwrap(); }
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(reader.join().unwrap() > 0);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
