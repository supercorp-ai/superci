//! Your own computers as runners: a computer joins a runner by a code a signed-in person approves, and is given a
//! host key, kept here only as its SHA-256. With it the computer asks for work; nothing else.
//!
//! The join is a device-code flow (RFC 8628): the computer asks for a code (`POST /hosts/join`), shows it, and asks
//! every few seconds whether it was approved (`POST /hosts/join/poll`); a person approves it on a computer that looks
//! after the CI (`POST /hosts/approve`, the dashboard's or `superci hosts approve CODE`). The first ask after that
//! gets the key, once.
//!
//! Work: a joined computer asks every few seconds (`POST /hosts/hello`), saying the room it has and the jobs it runs.
//! A job placed on a runner of computers is offered to one of its computers that is on and has room for it
//! (`hwork:<host>:<runner name>`); that computer's next ask takes it, once, with its runner's single-use config. One
//! not taken within `OFFER_MS` goes to the next runner in the order; a computer not heard from for `LOST_MS` is lost,
//! as a spot machine taken back is (its jobs run again), and told to stop them if it comes back.
//!
//! Kept in the store: `hjoin:<CODE>` (a join waiting, ten minutes at most), `host:<id>` (a computer joined),
//! `hkey:<hash>` (which computer a key is), `hwork:<id>:<name>` (a job offered to it, then its), `change:<ms>-<random>`
//! (the record of changes: who, what, before, after).
use crate::crypto::{random_bytes, random_id, safe_eq, sha256_hex};
use crate::io::{Response, Result, Store};
use crate::job_image::SLIM;
use crate::kept_images::Has;
use crate::spec::{Capacity, Size, Spec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// How long a code may wait for its approval.
pub const JOIN_MS: u64 = 10 * 60_000;
/// How often a computer waiting for its approval asks.
pub const POLL_S: u64 = 5;
/// The most joins that may wait at once from one network, and in all (anyone may ask for a code; nothing is given before a
/// person approves): a stranger who asks for all they may leaves room for everybody else.
pub const MAX_WAITING: usize = 20;
pub const MAX_WAITING_IN_ALL: usize = 100;
/// What a host key begins with.
pub const KEY_PREFIX: &str = "superci_host_";
/// The letters a code is made of: no vowels (no words), none that look alike.
const CODE_LETTERS: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";
/// The provider of runners made of people's own computers.
pub const PROVIDER: &str = "machine";
/// How often a joined computer asks.
pub const ASK_S: u64 = 3;
/// How long a job offered to a computer waits to be taken before it goes to the next runner.
pub const OFFER_MS: u64 = 15_000;
/// A computer heard from this recently is on: jobs are offered to it.
pub const ON_MS: u64 = 60_000;
/// How much more memory than its record says a Mac has before its record is written for that alone (MB): what a VM gives
/// back in a second.
const GAIN_MB: u64 = 1024;

/// Where a job's VM reaches its computer's cache node (the stack's metadata address; see superci-host's `cache`): it
/// keeps the job's cache entries on the computer and asks the control plane, with the job's own token, what the job
/// may read and write, as every machine's `superci-cache` asks.
/// What a computer keeps free on its disk besides its jobs' disks.
/// The most macOS VMs a Mac runs at once (Apple's limit).
pub const MACOS_AT_ONCE: u32 = 2;
pub const DISK_KEPT_GB: u64 = 10;

/// Why a computer (as `/hosts` lists it) has no room for a job, when that is its disk: its free GB and a job's.
pub fn short_of_disk(h: &Value) -> Option<(u64, u64)> {
    // (A room always says its job's disk: see `Room::of`.)
    let (free, disk) = (h["room"]["free_disk_gb"].as_u64()?, h["room"]["job_disk_gb"].as_u64().unwrap_or_default());
    (h["room"]["jobs"] == 0 && free < disk + DISK_KEPT_GB).then_some((free, disk))
}

pub const CACHE_NODE: &str = "http://169.254.169.254:82";
/// What the control plane gives a computer's job in place of a link to a cache object: this, then the object's name.
pub const CACHE_OBJECT: &str = "superci-host:";
/// The cache "region" of a computer's jobs: its own.
pub fn cache_region(host: &str) -> String { format!("host-{host}") }
pub fn is_cache_region(region: &str) -> bool { region.starts_with("host-") }
/// A computer not heard from for this long is lost: its jobs run again elsewhere.
pub const LOST_MS: u64 = 3 * 60_000;
/// How long a job's record on a computer is kept at most (the longest job, and a day).
const WORK_KEPT_MS: u64 = crate::plane::MAX_JOB_MINUTES as u64 * 60_000 + 86_400_000;

/// A new code to show: eight letters, `BCDF-GHJK`.
pub fn new_code() -> String {
    let letters: String = random_bytes(8).iter().map(|b| CODE_LETTERS[*b as usize % CODE_LETTERS.len()] as char).collect();
    format!("{}-{}", &letters[..4], &letters[4..])
}

/// A code as a person typed it (any case, with or without its dash or spaces), as it is kept; none when it cannot be one.
pub fn code_of(typed: &str) -> Option<String> {
    let letters: String = typed.chars().filter(|c| *c != '-' && !c.is_whitespace()).map(|c| c.to_ascii_uppercase()).collect();
    (letters.len() == 8 && letters.bytes().all(|b| CODE_LETTERS.contains(&b))).then(|| format!("{}-{}", &letters[..4], &letters[4..]))
}

/// What a computer says of itself when it joins.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Machine {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub cpus: u32,
    pub memory_mb: u64,
    pub version: String,
}

impl Machine {
    /// What it said, if it can be: a name of 1 to 64 printable characters, macOS, Linux or Windows, arm64 or x64, its CPUs and
    /// memory within what a computer has, and its SuperCI's version.
    pub fn of(v: &Value) -> Option<Machine> {
        let m: Machine = serde_json::from_value(v.clone()).ok()?;
        let name = m.name.trim();
        let ok = (1..=64).contains(&name.chars().count()) && !name.chars().any(char::is_control)
            && matches!(m.os.as_str(), "macos" | "linux" | "windows") && matches!(m.arch.as_str(), "arm64" | "x64")
            && (1..=1024).contains(&m.cpus) && (256..=16 << 20).contains(&m.memory_mb)
            && version_ok(&m.version);
        ok.then(|| Machine { name: name.to_string(), ..m })
    }
}

/// A join waiting for its approval, then approved (by whom, into which runner).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Join {
    pub code: String,
    pub device_hash: String,
    pub machine: Machine,
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub approved: Option<Approval>,
    /// Which network it asks from (see `mark_of`; empty: not known).
    #[serde(default, skip_serializing_if = "String::is_empty")] pub from: String,
}

/// A network (`io::Request::network`) as it is kept with a join: told apart from others, and not kept as the address it is.
pub fn mark_of(network: &str) -> String { if network.is_empty() { String::new() } else { sha256_hex(network.as_bytes())[..16].to_string() } }

/// Whether no more may wait, by which network each that waits asked from.
pub fn full<'a>(waiting: impl IntoIterator<Item = &'a str>, from: &str) -> bool {
    let (mut all, mut same) = (0, 0);
    for f in waiting { all += 1; same += usize::from(f == from); }
    same >= MAX_WAITING || all >= MAX_WAITING_IN_ALL
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Approval { pub runner: String, pub by: String, pub at_ms: u64 }

/// Space still available for new VM disks. macOS clones a fixed-size disk.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct DiskBudget { pub left_gb: u64, pub macos_gb: u64 }

impl DiskBudget {
    fn after(self, size: Size, macos: bool) -> Option<Self> {
        let gb = if macos { self.macos_gb } else { u64::from(size.disk_gb) };
        self.left_gb.checked_sub(gb).map(|left_gb| Self { left_gb, ..self })
    }
}

/// The room a computer has for jobs, as it says it: free now (jobs, CPUs, memory), and the most one job is given.
/// (A job's disk is given whole: a computer keeps `DISK_KEPT_GB` free besides.)
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct Room { pub jobs: u32, pub cpus: u32, pub memory_mb: u64, pub job_cpus: u32, pub job_memory_mb: u64, pub job_disk_gb: u32,
    /// Set by the Mac app on saving the shared limits. Older hosts retain their configured defaults.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub github_sizing: bool,
    /// Its free disk where its jobs' disks go (GB), when it says it: why it has no room, when that is too little.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub free_disk_gb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub disk_budget: Option<DiskBudget>,
    /// The most disk a Linux job may ask for, where that is more than the `job_disk_gb` one is promised and counted at
    /// when it asks for none (its disk then grows past that while there is room). Unsaid: `job_disk_gb` is the most.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub disk_most_gb: Option<u32>,
    /// On a Mac with its macOS jobs' image made: how many further macOS jobs it takes now (Apple's limit is two
    /// macOS VMs at once on a Mac); none said, it takes no macOS jobs.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub macos_jobs: Option<u32>,
    /// How many further Linux jobs it takes now, when not as many as `jobs` (none while its Linux image's disk is made,
    /// or when it cannot be: a Mac may still take macOS jobs).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub linux_jobs: Option<u32>,
    /// Why it takes no jobs, or no macOS jobs, in its own words (its image could not be made: too little room).
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub notes: Vec<String>,
    /// The Ubuntu its Linux jobs' image is (`ubuntu26`, `ubuntu24`, or both for an image of one's own); none said (a
    /// superci-host from before it said so): 24.04, its image then.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub images: Option<Vec<String>>,
    /// Its Linux VMs give back the memory their jobs do not use (a Mac's balloon): a job is counted at what its runs
    /// used, with room to grow (`grown_mb`), else at half what it asks for; the computer's next report says what its
    /// VMs keep now, and a Mac short of memory takes no further job. (The job still sees all it asked for.)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub grows: bool,
    /// A Mac with Apple silicon that takes x64 Linux jobs too, run by Rosetta (their disk made).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub x64: bool,
    /// One that is to, and is getting ready for them: their disk is made after the one for its own jobs. (An earlier
    /// version says so only while that is made: see `Host::making`.)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub x64_soon: bool,
    /// Its Linux jobs of its own architecture can start VMs of their own (`/dev/kvm` in the job): a Linux computer
    /// whose KVM allows nesting, a Mac with nested virtualisation (M3 and later). Unsaid (an earlier version): no.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub nested_virt: bool,
    /// A GitLab job can run on its VM itself, not in Docker there (one whose tag names an image, or that runs on
    /// macOS). Unsaid (an earlier version, which runs GitLab's jobs in Docker only): no.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub on_machine: bool,
    /// What it makes images of one's own on, by SuperCI's names ("ubuntu-26.04", "macos-27"): jobs that name an image
    /// of a repository's folder come here. Unsaid (an earlier version): none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub own_images: Vec<String>,
    /// Those of them it can make none on just now, so that such a job waits for it or goes to another place: how many GB
    /// more room one needs, or 0 while what it is made on is itself being made.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")] pub images_wait: std::collections::BTreeMap<String, u64>,
    /// On a Mac that makes images: the Xcodes installed on it, by version ("27.3", "27.4_beta_2"), the newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub xcodes: Vec<String> }

/// An image of one's own a computer keeps, or makes now, as it says it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Image {
    /// As a label or a file names it (`ios`, `acme/images/ios@v2`).
    pub name: String,
    /// Whose folder it is, where the name does not say.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub repo: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub commit: String,
    /// What it is of: the same for the same files on the same base.
    pub id: String,
    /// When it was made, how long that took, and what it takes on the computer's disk.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub made_ms: Option<u64>,
    /// When a job last ran in it.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub used_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub bytes: Option<u64>,
    /// The Xcodes in it, by version.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub xcodes: Vec<String>,
    /// What its lines installed.
    #[serde(default, skip_serializing_if = "Has::is_empty")] pub has: Has,
    /// Being made: the line it is at, of how many, and what the line says.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub making: Option<Making>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Making { pub line: u32, pub of: u32, pub said: String }

/// How many of its images a computer's record holds, the last used first.
const IMAGES_KEPT: usize = 40;
/// Of how many of them, what they have.
const HAS_KEPT: usize = 15;

/// Versions of Xcode as a computer says them: those that can be one, twenty at most.
fn xcodes(all: Vec<String>) -> Vec<String> { all.into_iter().filter(|v| (1..=20).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._".contains(&b)) && v.as_bytes()[0].is_ascii_digit()).take(20).collect() }

/// How long a Mac that is off counts still, as to which Xcode all have.
const AWAY_MS: u64 = 7 * 86_400_000;

/// What a name without a number means on every Mac, by its major version ("27": "27.3"): the newest Xcode of it that all
/// the Macs have (those on in the last week, that make images on that macOS and have one of it), so a job never passes
/// on one and fails on another. None for a version: no Mac has one, or no one is had by all.
pub fn common_xcodes(hosts: &[Host], now: u64) -> std::collections::BTreeMap<String, String> {
    majors().filter_map(|major| {
        let each = with_xcodes(hosts, now, major);
        let newest = each.first()?.1.iter().filter(|x| each.iter().all(|(_, e)| e.contains(x))).max_by(|a, b| crate::ours::newer(a, b))?;
        Some((major.to_string(), newest.to_string()))
    }).collect()
}

fn majors() -> impl Iterator<Item = &'static str> { crate::job_image::BASES.iter().filter_map(|b| b.strip_prefix("macos-")) }

/// The Macs that count as to what a name without a number means, with those of its Xcodes each has.
fn with_xcodes<'a>(hosts: &'a [Host], now: u64, major: &str) -> Vec<(&'a Host, Vec<&'a str>)> {
    hosts.iter().filter(|h| now < h.last_ms + AWAY_MS && h.room.own_images.iter().any(|o| o.strip_prefix("macos-") == Some(major)))
        .map(|h| (h, h.room.xcodes.iter().map(String::as_str).filter(|x| !x.contains('_') && x.split('.').next() == Some(major)).collect::<Vec<_>>())).filter(|(_, x)| !x.is_empty()).collect()
}

/// The Macs that hold a newer Xcode back, each with what it lacks: another Mac has it, and jobs that name no number stay
/// on the one before (`stays`) until all have it. Nothing is wrong, so it is a quiet word on that Mac.
pub fn behind(hosts: &[Host], now: u64) -> Vec<serde_json::Value> {
    let common = common_xcodes(hosts, now);
    majors().flat_map(|major| {
        let each = with_xcodes(hosts, now, major);
        let newest = each.iter().flat_map(|(_, x)| x).max_by(|a, b| crate::ours::newer(a, b)).map(|x| x.to_string());
        let on: Vec<&str> = each.iter().filter(|(_, x)| newest.as_deref().is_some_and(|n| x.contains(&n))).map(|(h, _)| h.machine.name.as_str()).collect();
        each.iter().filter_map(|(h, x)| { let n = newest.as_deref().filter(|n| !x.contains(n))?; Some(serde_json::json!({ "id": h.id, "name": h.machine.name, "version": n, "on": on, "stays": common.get(major) })) }).collect::<Vec<_>>()
    }).collect()
}

/// The Xcodes a Mac must have for an image of a repository's folder: which one that names is known only where the job
/// runs, so it is all that images here are made with, or were to be (`asked`), and any of these Macs has. None where no
/// Mac has them all.
fn needs(hosts: &[Host], spec: &Spec, now: u64, asked: &[String]) -> Vec<String> {
    use crate::xcodes::there;
    if !by_file(spec) { return vec![] }
    let on: Vec<&Host> = hosts.iter().filter(|h| h.on(now)).collect();
    let mut used: Vec<String> = hosts.iter().flat_map(|h| &h.images).flat_map(|i| i.xcodes.clone()).chain(asked.iter().cloned()).filter(|x| on.iter().any(|h| there(x, &h.room.xcodes))).collect();
    used.sort();
    used.dedup();
    if on.iter().any(|h| used.iter().all(|x| there(x, &h.room.xcodes))) { used } else { vec![] }
}

/// Whether only its image's own file says which Xcode a job needs.
fn by_file(spec: &Spec) -> bool { spec.folder && spec.os() == "macos" }

/// The Xcodes files of images here ask for that a Mac was found not to have (see `xcodes`), for such a job.
pub async fn asked(store: &dyn Store, spec: &Spec) -> Result<Vec<String>> { if by_file(spec) { Ok(crate::xcodes::needed(&crate::xcodes::all(store).await?)) } else { Ok(vec![]) } }

impl Image {
    /// What a computer says of its images, as far as it can be.
    fn all(v: &Value) -> Vec<Image> {
        let short = |s: &str, most: usize| s.chars().filter(|c| !c.is_control()).take(most).collect::<String>();
        v.as_array().into_iter().flatten().filter_map(|i| serde_json::from_value::<Image>(i.clone()).ok()).take(IMAGES_KEPT).enumerate()
            .map(|(n, i)| Image { has: if n < HAS_KEPT { Has::new(&i.has.files, &i.has.installed) } else { Has::default() }, ..i })
            .map(|i| Image { name: short(&i.name, 200), repo: short(&i.repo, 200), commit: short(&i.commit, 64), id: short(&i.id, 64), xcodes: xcodes(i.xcodes), making: i.making.map(|m| Making { said: short(&m.said, 200), ..m }), ..i }).collect()
    }
}

/// What a VM whose job used at most `peak_mb` keeps, as a computer whose VMs give memory back keeps it: that, half again
/// and 2 GB (as superci-host's balloon does).
pub fn grown_mb(peak_mb: u64) -> u64 { peak_mb.saturating_add(peak_mb / 2).saturating_add(2048) }

impl Room {
    /// What it said, if it can be (within what a computer has).
    pub fn of(v: &Value) -> Option<Room> {
        let mut r: Room = serde_json::from_value(v.clone()).ok()?;
        // (A newer superci-host's may be on what this control plane knows nothing of: those are left out, and the rest
        // stands. Refused whole, it would not be told either which version to move to.)
        if let Some(i) = &mut r.images { i.retain(|i| i == "ubuntu24" || i == "ubuntu26") }
        r.own_images.retain(|i| crate::job_image::BASES.contains(&i.as_str()));
        r.images_wait.retain(|i, _| r.own_images.contains(i));
        r.xcodes = xcodes(r.xcodes);
        let r = r;
        (r.jobs <= 64 && r.cpus <= 1024 && r.memory_mb <= 16 << 20 && (1..=1024).contains(&r.job_cpus) && (1024..=16 << 20).contains(&r.job_memory_mb) && (1..=16_000).contains(&r.job_disk_gb) && r.disk_most_gb.is_none_or(|gb| (1..=16_000).contains(&gb)) && r.macos_jobs.is_none_or(|m| m <= MACOS_AT_ONCE) && r.linux_jobs.is_none_or(|l| l <= r.jobs)
            && r.notes.len() <= 4 && r.notes.iter().all(|n| (1..=400).contains(&n.chars().count()) && !n.chars().any(char::is_control))
            && r.images.as_ref().is_none_or(|i| i.len() <= 2)).then_some(r)
    }
    /// The memory a machine of `size` is counted at here (MB): all it asks for; on a computer whose Linux VMs give
    /// memory back, what its job's last runs used with room to grow when they said, else half (a VM starts small and
    /// grows as its job uses memory: what it keeps then is in the computer's next report), at most all.
    pub fn counted_mb(&self, size: Size, macos: bool, peak_mb: Option<u64>) -> u64 {
        let asked = size.ram_gb as u64 * 1024;
        if !self.grows || macos { return asked }
        peak_mb.map_or(asked / 2, grown_mb).min(asked)
    }
    /// Whether a machine of `size` starts in it now (a macOS one: a macOS VM's room too).
    #[cfg(test)]
    fn takes(&self, size: Size, macos: bool) -> bool { self.takes_mb(size, macos, size.ram_gb as u64 * 1024) }
    /// The same, counted at `mb` of memory.
    fn takes_mb(&self, size: Size, macos: bool, mb: u64) -> bool {
        self.jobs >= 1 && self.cpus >= size.cpu && self.memory_mb >= mb
            && self.disk_budget.is_none_or(|d| d.after(size, macos).is_some())
            && if macos { self.macos_jobs.unwrap_or(0) >= 1 } else { self.linux_jobs.is_none_or(|l| l >= 1) }
    }
    /// What is left once a machine of `size` is in it.
    #[cfg(test)]
    fn less(&self, size: Size, macos: bool) -> Room { self.less_mb(size, macos, size.ram_gb as u64 * 1024) }
    /// The same, counted at `mb` of memory.
    fn less_mb(&self, size: Size, macos: bool, mb: u64) -> Room { Room { jobs: self.jobs - 1, cpus: self.cpus - size.cpu, memory_mb: self.memory_mb - mb, macos_jobs: self.macos_jobs.map(|m| m - macos as u32),
        disk_budget: self.disk_budget.and_then(|d| d.after(size, macos)),
        linux_jobs: self.linux_jobs.map(|l| l - !macos as u32), ..self.clone() } }
    /// Whether this room, as kept, may stand for the one its computer says `now` till the next regular write. On a Mac
    /// the memory its VMs keep moves at nearly every ask while a job runs, and each write costs its control plane: it is
    /// written at once when there is less than kept (a job is never offered memory that was said to be gone) or a good
    /// deal more, and its free disk (only shown) waits. Memory counts as far as its free job slots could use it, each
    /// job at most `job_memory_mb`: more than that decides nothing. Anything else that changed is written at once.
    fn stands(&self, now: &Room) -> bool {
        if !now.grows { return self == now }
        let usable = |r: &Room| r.memory_mb.min(u64::from(r.jobs) * r.job_memory_mb);
        usable(now).checked_sub(usable(self)).is_some_and(|more| more < GAIN_MB)
            && self.images_wait.keys().eq(now.images_wait.keys())
            && Room { memory_mb: now.memory_mb, free_disk_gb: now.free_disk_gb, images_wait: now.images_wait.clone(), ..self.clone() } == *now
    }
}

/// A computer joined: the runner it is in, who approved it and when, when it was last heard from, its room.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Host {
    pub id: String,
    pub runner: String,
    pub machine: Machine,
    pub key_hash: String,
    pub by: String,
    pub joined_ms: u64,
    pub last_ms: u64,
    #[serde(default)] pub room: Room,
    /// The jobs it said it runs, by their runners' names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub running: Vec<String>,
    /// The jobs given to it that it has not said it runs yet, by the same names: their room is taken already.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub given: Vec<String>,
    /// What it keeps, in bytes, as it last said: its jobs' images, their caches, Docker Hub's layers.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")] pub stored: std::collections::BTreeMap<String, u64>,
    /// The step of each image it is making, as it last said (`image`, `macos_image`, `x64_image`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")] pub making: std::collections::BTreeMap<String, String>,
    /// The images of one's own it keeps or makes, as it last said.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub images: Vec<Image>,
    /// Its caches to be cleared, as a person asked: said on its next ask.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub clear: bool,
    /// Images of its own to be deleted there, by their ids: on its next ask.
    #[serde(default, skip_serializing_if = "Vec::is_empty")] pub drop_images: Vec<String>,
}

impl Host {
    /// As it is shown: never its key's hash.
    pub fn shown(&self) -> Value {
        let mut v = json!({ "id": self.id, "runner": self.runner, "name": self.machine.name, "os": self.machine.os, "arch": self.machine.arch, "cpus": self.machine.cpus,
            "memory_mb": self.machine.memory_mb, "version": self.machine.version, "by": self.by, "joined_ms": self.joined_ms, "last_ms": self.last_ms, "room": self.room, "running": self.running, "stored": self.stored, "making": self.making, "clearing": self.clear });
        if !self.images.is_empty() { v["images"] = json!(self.images) }
        v
    }
    /// Whether it is on now (heard from lately).
    pub fn on(&self, now: u64) -> bool { now < self.last_ms + ON_MS }
    pub(crate) fn fit_job(&self, spec: &Spec, public: Option<bool>) -> std::result::Result<Size, String> {
        let mut c = self.capacity();
        if self.room.github_sizing && spec.os() == "linux" {
            if let Some(public) = public {
                c.std_cpu = if public { 4 } else { 2 };
                c.std_ram_gb = 4 * c.std_cpu;
            }
        }
        // (A Mac's x64 jobs run by Rosetta in an arm64 VM: no x86 VMs of their own.)
        if spec.nested_virt && spec.arch() != self.machine.arch { return Err(format!("no nested virtualization for {} jobs", spec.arch())) }
        if spec.on_machine() && !self.room.on_machine { return Err(OLDER.into()) }
        // (In Docker a GitLab job runs on the image its jobs run on here.)
        if spec.small() && spec.gitlab && !spec.on_machine() { return Err(format!("no {SLIM} under a job in Docker (image={SLIM} runs it on the machine)")) }
        c.fit(spec)
    }
    /// Where `spec` names an image that is made here and none can be just now: how many GB more room that needs, or 0 while
    /// what it is made on is itself being made (see `Room::images_wait`).
    fn waits(&self, spec: &Spec) -> Option<u64> {
        let on = |f: Vec<String>| self.capacity_on(f).fit(spec).is_ok();
        let (wait, now): (Vec<String>, Vec<String>) = self.room.own_images.iter().cloned().partition(|f| self.room.images_wait.contains_key(f));
        if wait.is_empty() || on(now) { return None }
        wait.into_iter().filter_map(|f| { let gb = self.room.images_wait[&f]; on(vec![f]).then_some(gb) }).min()
    }
    /// Whether a machine of `size` for `spec` starts on it now, counted at `mb` of memory.
    fn takes(&self, spec: &Spec, size: Size, mb: u64) -> bool { self.room.takes_mb(size, spec.os() == "macos", mb) && self.waits(spec).is_none() }
    /// Why a job of `size`, its memory counted at `mb`, does not start on it now, said right after its name.
    fn short(&self, spec: &Spec, size: Size, mb: u64) -> String {
        let (room, mac) = (&self.room, spec.os() == "macos");
        let slots = if mac { room.macos_jobs.unwrap_or(0) } else { room.linux_jobs.unwrap_or(room.jobs) }.min(room.jobs);
        // (With none for a reason of its own, as too little memory or a pause, it said which.)
        if let Some(why) = room.notes.iter().find(|n| slots == 0 && ["No further jobs", "Paused", "No jobs", if mac { "No macOS jobs" } else { "No Linux jobs" }].iter().any(|b| n.starts_with(b))) {
            return format!(": {}", why.trim_end_matches('.'))
        }
        // (What its jobs start from is being made, as when it has just been started; or there is no room for an image.)
        match self.waits(spec) {
            Some(gb) if gb > 0 => return format!(" needs {gb} GB more for an image, on its disk or in what jobs may use of it"),
            w if w.is_some() || (slots == 0 && self.making.contains_key(if mac { "macos_image" } else { "image" })) => return " is making the image its jobs start from".into(),
            _ => {}
        }
        // (Full of this CI's own jobs is no fault of the computer's, as "short of" reads: said with how many, and the first
        // thing there is too little of for one more.)
        let busy = self.running.len() + self.given.iter().filter(|n| !self.running.contains(n)).count();
        if busy > 0 {
            let disk = room.disk_budget.filter(|d| d.after(size, mac).is_none());
            let left = if room.cpus < size.cpu { Some(format!("{} CPUs left for jobs, {} needed", room.cpus, size.cpu)) }
                else if room.memory_mb < mb { Some(format!("{} GB of memory left for jobs, {} GB needed", room.memory_mb / 1024, mb.div_ceil(1024))) }
                else { disk.map(|d| format!("{} GB of disk left for jobs, {} GB needed", d.left_gb, if mac { d.macos_gb } else { size.disk_gb.into() })) };
            if let Some(left) = left { return format!(" is busy with {busy} job{} ({left})", if busy == 1 { "" } else { "s" }) }
        }
        // (Whole GB, what is left down and what is needed up: they never read the same.)
        let mut short = Vec::new();
        if room.cpus < size.cpu { short.push(format!("CPUs ({} left for jobs, {} needed)", room.cpus, size.cpu)) }
        if room.memory_mb < mb { short.push(format!("memory ({} GB left for jobs, {} GB needed)", room.memory_mb / 1024, mb.div_ceil(1024))) }
        if let Some(d) = room.disk_budget.filter(|d| d.after(size, mac).is_none()) {
            short.push(format!("disk ({} GB left for jobs, {} GB needed)", d.left_gb, if mac { d.macos_gb } else { size.disk_gb.into() }))
        }
        if short.is_empty() {
            return match (mac, room.jobs) { (true, _) => " runs as many macOS jobs as it may at once", (_, 0) => " runs as many jobs as it may at once", _ => " takes no Linux jobs just now" }.into()
        }
        format!(" is short of {}", short.join(" and "))
    }
    /// What one job may be on it: a Linux VM of its architecture, at most its room for one job; as standard, 4 CPUs
    /// and 16 GB (GitHub's ubuntu-latest), or less where it gives less; macOS VMs too where it takes them.
    pub fn capacity(&self) -> Capacity { self.capacity_on(self.room.own_images.clone()) }
    /// The same, were `folders` what images are made on here. (GitHub's small image is made there too, when a job first
    /// asks for it: to run in as it is, or to make another on.)
    fn capacity_on(&self, folders: Vec<String>) -> Capacity {
        let ram = (self.room.job_memory_mb / 1024) as u32;
        // (Its own architecture; x64 too on a Mac that runs x64 jobs by Rosetta.)
        let arch = if self.room.x64 && self.machine.arch != "x64" { vec![self.machine.arch.clone(), "x64".into()] } else { vec![self.machine.arch.clone()] };
        Capacity { max_cpu: self.room.job_cpus, max_ram_gb: ram, max_disk_gb: self.room.disk_most_gb.unwrap_or(0).max(self.room.job_disk_gb), arch, os: if self.machine.os == "macos" && self.room.macos_jobs.is_some() { vec!["linux".into(), "macos".into()] } else { vec!["linux".into()] }, on_demand: true,
            images: self.room.images.clone().unwrap_or_else(|| vec!["ubuntu24".into()]).into_iter().chain(folders.iter().filter(|f| *f == SLIM).cloned()).collect(), own_images: false, folders, xcodes: self.room.xcodes.clone(), std_cpu: self.room.job_cpus.min(4), std_ram_gb: ram.min(16), std_disk_gb: self.room.job_disk_gb.min(60),
            ram_per_cpu: 4, max_unasked_ram_gb: 0, min_ram_per_cpu: 0, disk_per_cpu: 0, usual: None, gpus: vec![], scratch: false, nested_virt: self.room.nested_virt }
    }
}

/// A job offered to a computer (`hwork:<host>:<name>`), then taken by it: its runner's name, its job's key, what it
/// runs (its runner's single-use config), its machine's size; whether it was told to stop.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Offer {
    pub name: String,
    pub job: String,
    pub work: Value,
    pub cpu: u32, pub ram_gb: u32, pub disk_gb: u32,
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub taken_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub stop: bool,
    /// The memory it is counted at on its computer (MB; see `Room::counted_mb`).
    pub counted_mb: u64,
}

fn work_key(host: &str, name: &str) -> String { format!("hwork:{host}:{name}") }

fn error(status: u16, text: &str) -> Response { Response::json(&json!({ "error": text })).with_status(status) }

async fn get<T: serde::de::DeserializeOwned>(store: &dyn Store, key: &str) -> Result<Option<T>> {
    Ok(store.get(key).await?.and_then(|v| serde_json::from_str(&v).ok()))
}

/// The joins waiting now (those whose ten minutes are up are not).
async fn waiting(store: &dyn Store, now: u64) -> Result<Vec<Join>> {
    Ok(store.list("hjoin:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Join>(&v).ok()).filter(|j| now < j.at_ms + JOIN_MS).collect())
}

/// The computers waiting for an approval, for the pages that lead to it: which they are, never the code (it is
/// compared where they are approved).
pub(crate) async fn asking(store: &dyn Store, now: u64) -> Result<Vec<Value>> {
    Ok(waiting(store, now).await?.into_iter().filter(|j| j.approved.is_none()).map(|Join { machine: m, .. }| json!({ "name": m.name, "os": m.os, "arch": m.arch, "cpus": m.cpus, "memory_mb": m.memory_mb })).collect())
}

/// A computer asks to join: it is given a code to show and a secret of its own to ask with. `network`: where it asks from.
pub async fn join(store: &dyn Store, now: u64, body: &[u8], network: &str) -> Result<Response> {
    let Some(machine) = serde_json::from_slice::<Value>(body).ok().and_then(|v| Machine::of(&v)) else { return Ok(error(400, "Say the computer's name, os (macos, linux or windows), arch (arm64 or x64), cpus, memory_mb and version")) };
    let from = mark_of(network);
    if full(waiting(store, now).await?.iter().map(|j| j.from.as_str()), &from) { return Ok(error(429, "Too many computers are waiting to be approved: try again in a few minutes")) }
    let device = hex(&random_bytes(32));
    let join = Join { code: new_code(), device_hash: sha256_hex(device.as_bytes()), machine, at_ms: now, approved: None, from };
    // (A code already waiting, by chance: another.)
    if !store.swap_until(&format!("hjoin:{}", join.code), None, serde_json::to_string(&join).unwrap_or_default(), Some(now + JOIN_MS)).await? { return Ok(error(503, "Try again")) }
    Ok(Response::json(&json!({ "code": join.code, "device": device, "poll_s": POLL_S, "until_ms": now + JOIN_MS })))
}

/// A computer waiting asks again: not yet (202), gone (404: its ten minutes are up, or another took its key), or its
/// host key, once.
pub async fn poll(store: &dyn Store, now: u64, body: &[u8]) -> Result<Response> {
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    let (Some(code), Some(device)) = (v["code"].as_str().and_then(code_of), v["device"].as_str()) else { return Ok(error(400, "Say the code and the device secret it came with")) };
    let at = format!("hjoin:{code}");
    let Some(kept) = store.get(&at).await? else { return Ok(error(404, "This code is not waiting: ask for another")) };
    let Ok(join) = serde_json::from_str::<Join>(&kept) else { return Ok(error(404, "This code is not waiting: ask for another")) };
    if !safe_eq(sha256_hex(device.as_bytes()).as_bytes(), join.device_hash.as_bytes()) { return Ok(error(404, "This code is not waiting: ask for another")) }
    // (Its record goes by itself: it was kept with its end.)
    if now >= join.at_ms + JOIN_MS { return Ok(error(404, "This code's ten minutes are up: ask for another")) }
    let Some(approval) = join.approved.clone() else { return Ok(Response::json(&json!({ "waiting": true, "poll_s": POLL_S })).with_status(202)) };
    // (Taken once: a second ask, at the same moment, finds it gone.)
    if !store.swap(&at, Some(&kept), "{}".into()).await? { return Ok(error(404, "This code was used: ask for another")) }
    store.delete(&at).await?;
    let key = format!("{KEY_PREFIX}{}", hex(&random_bytes(32)));
    let host = Host { id: format!("h{}", random_id(11)), runner: approval.runner, machine: join.machine, key_hash: sha256_hex(key.as_bytes()), by: approval.by.clone(), joined_ms: now, last_ms: now, room: Room::default(), running: vec![], given: vec![], stored: Default::default(), making: Default::default(), images: vec![], clear: false, drop_images: vec![] };
    store.put(&format!("host:{}", host.id), serde_json::to_string(&host).unwrap_or_default()).await?;
    store.put(&format!("hkey:{}", host.key_hash), host.id.clone()).await?;
    change(store, now, &approval.by, &format!("host {} joined {}", host.id, host.runner), Value::Null, host.shown()).await?;
    Ok(Response::json(&json!({ "host": host.id, "runner": host.runner, "key": key })))
}

/// A person approves a code waiting, into one of the CI's runners of computers.
pub async fn approve(store: &dyn Store, now: u64, body: &[u8], by: &str, runners: &[String]) -> Result<Response> {
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    let Some(code) = v["code"].as_str().and_then(code_of) else { return Ok(error(400, "A code is eight letters, as the computer shows it (BCDF-GHJK)")) };
    let runner = v["runner"].as_str().unwrap_or_default();
    if !runners.iter().any(|r| r == runner) {
        let said = if runners.is_empty() { "This CI has no runner of your own computers yet".to_string() } else { format!("Say which runner: {}", runners.join(", ")) };
        return Ok(error(400, &said))
    }
    let at = format!("hjoin:{code}");
    let Some(kept) = store.get(&at).await? else { return Ok(error(404, "No computer is waiting with this code")) };
    let Some(mut join) = serde_json::from_str::<Join>(&kept).ok().filter(|j| now < j.at_ms + JOIN_MS) else { return Ok(error(404, "No computer is waiting with this code")) };
    if join.approved.is_some() { return Ok(error(409, "This code is approved already")) }
    join.approved = Some(Approval { runner: runner.to_string(), by: by.to_string(), at_ms: now });
    if !store.swap(&at, Some(&kept), serde_json::to_string(&join).unwrap_or_default()).await? { return Ok(error(409, "This code is approved already")) }
    Ok(Response::json(&json!({ "ok": true, "code": code, "runner": runner, "name": join.machine.name })))
}

/// The computers joined, and those waiting for an approval.
/// (`off_waits`: how many jobs wait for each runner's computers, all of them off, as `waiting_for_off` counts. `skips`: the
/// queues whose plain label goes past them for their architecture, see `plane::skips`.)
pub async fn list(store: &dyn Store, now: u64, off_waits: std::collections::BTreeMap<String, usize>, skips: Vec<Value>) -> Result<Response> {
    let mut hosts: Vec<Host> = store.list("host:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    hosts.sort_by(|a, b| (&a.runner, &a.machine.name, &a.id).cmp(&(&b.runner, &b.machine.name, &b.id)));
    let waiting: Vec<Value> = waiting(store, now).await?.into_iter().filter(|j| j.approved.is_none())
        .map(|j| json!({ "code": j.code, "name": j.machine.name, "os": j.machine.os, "arch": j.machine.arch, "cpus": j.machine.cpus, "memory_mb": j.machine.memory_mb, "until_ms": j.at_ms + JOIN_MS })).collect();
    // (An off computer of a runner whose jobs wait for one: said with how many wait.)
    let hosts: Vec<Value> = hosts.iter().map(|h| {
        let mut v = h.shown();
        v["on"] = h.on(now).into();
        if let Some(n) = off_waits.get(&h.runner).filter(|_| !h.on(now)) { v["jobs_waiting"] = (*n).into() }
        v
    }).collect();
    Ok(Response::json(&json!({ "hosts": hosts, "waiting": waiting, "now_ms": now, "skips": skips })))
}

/// A computer taken out: its key ends at once.
pub async fn delete(store: &dyn Store, now: u64, id: &str, by: &str) -> Result<Response> {
    let Some(host) = get::<Host>(store, &format!("host:{id}")).await? else { return Ok(error(404, "No such computer")) };
    store.delete(&format!("hkey:{}", host.key_hash)).await?;
    store.delete(&format!("host:{id}")).await?;
    change(store, now, by, &format!("host {id} removed from {}", host.runner), host.shown(), Value::Null).await?;
    Ok(Response::json(&json!({ "ok": true, "host": id })))
}

/// A computer's caches (its jobs' caches and Docker Hub's layers) to be cleared: on its next ask.
pub async fn clear(store: &dyn Store, now: u64, id: &str, by: &str) -> Result<Response> {
    let Some(mut host) = get::<Host>(store, &format!("host:{id}")).await? else { return Ok(error(404, "No such computer")) };
    host.clear = true;
    store.put(&format!("host:{id}"), crate::io::json(&host)).await?;
    change(store, now, by, &format!("host {id}'s caches cleared"), Value::Null, Value::Null).await?;
    Ok(Response::json(&json!({ "ok": true, "host": id })))
}

/// A version as a computer says its SuperCI's (`0.22.0`, `0.22.0-rc.1`).
fn version_ok(v: &str) -> bool { (1..=32).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-') }

/// A computer takes itself out (`superci-host delete`), by its own key: as `delete`, in the record by its name.
pub async fn leave(store: &dyn Store, now: u64, key: &str) -> Result<Response> {
    let Some(host) = of_key(store, key).await? else { return Ok(error(401, "This key is not one of this CI's computers")) };
    delete(store, now, &host.id, &format!("the computer {}", host.machine.name)).await
}

/// The computer a host key is, if it is one this CI has.
pub async fn of_key(store: &dyn Store, given: &str) -> Result<Option<Host>> {
    if !given.starts_with(KEY_PREFIX) { return Ok(None) }
    let hash = sha256_hex(given.as_bytes());
    let Some(id) = store.get(&format!("hkey:{hash}")).await? else { return Ok(None) };
    Ok(get::<Host>(store, &format!("host:{id}")).await?.filter(|h| safe_eq(h.key_hash.as_bytes(), hash.as_bytes())))
}

/// A computer asks: it says the room it has and the jobs it runs, and is given the jobs offered to it (each once,
/// with its runner's config) and the ones to stop (told to, or none of its own any more). When it was last heard
/// from is kept half a minute apart at most, and at once when its room (see `Room::stands`) or what it runs changed.
pub async fn hello(store: &dyn Store, now: u64, given: &str, body: &[u8]) -> Result<Response> {
    // (Said as removed in so many words: a computer forgets its key only on this, never on another 401, as an older
    // control plane put back, which has no computers, or a proxy answers.)
    let Some(mut host) = of_key(store, given).await? else {
        return Ok(Response::json(&json!({ "error": "This computer's key is not one this CI takes: it was removed. Join it again with `superci-host serve`", "removed": true })).with_status(401))
    };
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    let Some(mut room) = Room::of(&v["room"]) else { return Ok(error(400, "Say the computer's room (jobs, cpus, memory_mb, job_cpus, job_memory_mb, job_disk_gb) and the jobs it runs")) };
    let running: Vec<&str> = v["running"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let (mut work, mut stop) = (vec![], vec![]);
    let mine: Vec<(String, String, Offer)> = store.list(&format!("hwork:{}:", host.id)).await?.into_iter().filter_map(|(k, v)| serde_json::from_str(&v).ok().map(|o| (k, v, o))).collect();
    // The most memory each of its ended jobs used, as its VM said: kept with the job (see `history`).
    for (name, mb) in v["peaks"].as_object().into_iter().flatten() {
        let (Some(mb), Some((_, _, o))) = (mb.as_u64(), mine.iter().find(|(_, _, o)| o.name == *name)) else { continue };
        // (A peak not kept loses only that line of the job's record: the computer's ask goes on.)
        let _ = crate::history::peak(store, o.job.trim_start_matches("job:"), mb, now).await;
    }
    // How far its jobs' images are, for each job's own page; and what a Mac stopped for want of an Xcode.
    for said in v["said"].as_array().into_iter().flatten().take(20) {
        let Some((_, _, o)) = mine.iter().find(|(_, _, o)| said["name"] == o.name.as_str()) else { continue };
        crate::plane::image_said(store, &o.job, said, now).await?;
        if let Some(x) = said["xcode"].as_str() { crate::xcodes::stopped(store, x, &o.job, &host.id, now).await? }
    }
    for (key, kept, offer) in &mine {
        let mut offer = offer.clone();
        let runs = running.contains(&offer.name.as_str());
        if offer.stop || offer.taken_ms.is_some_and(|t| !runs && now >= t + OFFER_MS) {
            // Told to stop: until it stops; then (or ended by itself, a while after it was taken) forgotten.
            if runs { stop.push(offer.name.clone()) } else { store.delete(key).await? }
            continue
        }
        // Offered, still in time, and with room for it: taken now, once.
        let size = Size { cpu: offer.cpu, ram_gb: offer.ram_gb, disk_gb: offer.disk_gb, gpu: None };
        let macos = offer.work["os"] == "macos";
        let mb = offer.counted_mb;
        // (Nor one with an image of its own, once none can be made here any more.)
        // (GitHub's small image is made on by its name alone.)
        let on = |o: &str| if offer.work["image"] == SLIM || offer.work["base"] == SLIM { o == SLIM } else { o != SLIM && o.starts_with(if macos { "macos" } else { "ubuntu" }) };
        let waits = offer.work["image"].is_string() && room.own_images.iter().filter(|o| on(o)).all(|o| room.images_wait.contains_key(o));
        if offer.taken_ms.is_some() || now >= offer.at_ms + OFFER_MS || waits || !room.takes_mb(size, macos, mb) { continue }
        offer.taken_ms = Some(now);
        if !store.swap_until(key, Some(kept), crate::io::json(&offer), Some(now + WORK_KEPT_MS)).await? { continue }
        room = room.less_mb(size, macos, mb);
        work.push(json!({ "name": offer.name, "work": offer.work, "cpu": offer.cpu, "ram_gb": offer.ram_gb, "disk_gb": offer.disk_gb }));
    }
    // What it runs that is none of its own (run again elsewhere while it was not heard from, or taken out): stopped.
    for name in running { if !mine.iter().any(|(_, _, o)| o.name == name) { stop.push(name.to_string()) } }
    let said: Vec<String> = v["running"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default();
    let stored: std::collections::BTreeMap<String, u64> = v["stored"].as_object().map(|o| o.iter().filter(|(k, _)| ["images", "own_images", "caches", "layers"].contains(&k.as_str())).filter_map(|(k, v)| Some((k.clone(), v.as_u64()?))).collect()).unwrap_or_else(|| host.stored.clone());
    let making: std::collections::BTreeMap<String, String> = v["making"].as_object().map(|o| o.iter().filter(|(k, _)| ["image", "macos_image", "x64_image"].contains(&k.as_str()))
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.chars().take(200).collect()))).collect()).unwrap_or_default();
    let images = Image::all(&v["images"]);
    let clear = std::mem::take(&mut host.clear);
    let drop = std::mem::take(&mut host.drop_images);
    // (Its version as it runs now, once superci-host has updated itself; one from before it said so keeps its join's.)
    let version = v["version"].as_str().filter(|v| version_ok(v)).map_or_else(|| host.machine.version.clone(), str::to_string);
    // (Within half of `ON_MS`: it stays on while it asks.)
    if now >= host.last_ms + ON_MS / 2 || !host.room.stands(&room) || said != host.running || stored != host.stored || making != host.making || images != host.images || clear || !drop.is_empty() || version != host.machine.version {
        // (Given and not said to run yet, as the one just handed over: still its, until it is stopped or its time is up.)
        host.given = mine.iter().filter(|(_, _, o)| !o.stop && !said.contains(&o.name) && now < o.taken_ms.unwrap_or(o.at_ms) + OFFER_MS).map(|(_, _, o)| o.name.clone()).collect();
        (host.last_ms, host.room, host.running, host.stored, host.making, host.images, host.machine.version) = (now, room, said, stored, making, images, version);
        store.put(&format!("host:{}", host.id), crate::io::json(&host)).await?;
    }
    Ok(Response::json(&json!({ "host": host.id, "runner": host.runner, "work": work, "stop": stop, "ask_s": ASK_S, "version": env!("CARGO_PKG_VERSION"), "clear": clear, "drop_images": drop })))
}

/// Why a job waits for a runner's computers, all of them off: after the runner's name.
pub const NONE_ON: &str = "has none of its computers on";

/// How many jobs wait for each runner's computers, all of them off, from jobs' reasons (`waiting: <runner> has none
/// of its computers on`, perhaps among others').
pub fn waiting_for_off(reasons: impl Iterator<Item = String>) -> std::collections::BTreeMap<String, usize> {
    let mut n = std::collections::BTreeMap::new();
    for why in reasons {
        let Some(why) = why.strip_prefix("waiting: ") else { continue };
        for part in why.split("; ") { if let Some(runner) = part.strip_suffix(&format!(" {NONE_ON}")) { *n.entry(runner.to_string()).or_insert(0) += 1 } }
    }
    n
}

/// The computers of a runner.
pub async fn of_runner(store: &dyn Store, runner: &str) -> Result<Vec<Host>> {
    Ok(store.list("host:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Host>(&v).ok()).filter(|h| h.runner == runner).collect())
}

/// Every computer of this control plane's, whatever runner it is in.
pub async fn all(store: &dyn Store) -> Result<Vec<Host>> { Ok(store.list("host:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Host>(&v).ok()).collect()) }

/// What machine a runner of computers can give `spec`: its size on the first of its computers that are on and could
/// run it (whether one has room now is for `offer`), or why not, and whether that is for now only (none of its
/// computers is on, or only ones that are off could run it) or for good (too large for each, or of another
/// architecture).
pub fn fit(hosts: &[Host], spec: &Spec, now: u64, public: Option<bool>) -> std::result::Result<Size, (bool, String)> {
    // (Each with whether it is of the job's architecture and system: why one of those cannot run it is said first, not
    // that another computer is of another architecture.)
    // (And of those, for a job with an image of its repository's folder, one that makes images.)
    let near = |c: &Capacity| if !c.arch.iter().any(|a| a == spec.arch()) || !c.os.iter().any(|o| o == spec.os()) { 2 } else { u8::from(spec.folder && c.folders.is_empty()) };
    let tried: Vec<(u8, std::result::Result<Size, String>)> = hosts.iter().filter(|h| h.on(now)).map(|h| (near(&h.capacity()), h.fit_job(spec, public))).collect();
    if tried.is_empty() { return Err((true, if hosts.is_empty() { "has no computers yet".into() } else { NONE_ON.into() })) }
    if tried.iter().all(|t| t.1.is_err()) && hosts.iter().any(|h| !h.on(now) && h.fit_job(spec, public).is_ok()) { return Err((true, "has no computer on that could run it".into())) }
    if let Some(size) = tried.iter().find_map(|t| t.1.as_ref().ok().copied()) { return Ok(size) }
    // (What a job waits for: an Xcode somebody may put there, or an update that comes by itself. Of any of them, one
    // that is off too: a Mac that sleeps or starts anew meanwhile ends no job that waits for its Xcode.)
    let waits = |why: &String| why.starts_with(crate::spec::NO_XCODE) || why == OLDER;
    let on = tried.into_iter().filter_map(|(near, t)| t.err().map(|why| (near, why))).collect::<Vec<_>>();
    if let Some(why) = on.iter().map(|t| t.1.clone()).chain(hosts.iter().filter(|h| !h.on(now)).filter_map(|h| h.fit_job(spec, public).err())).find(waits) { return Err((true, format!("runs {why}"))) }
    Err((false, format!("runs {}", on.into_iter().min_by_key(|t| t.0).map(|t| t.1).unwrap_or_default())))
}

/// Why a computer cannot take a GitLab job that runs on the machine itself, for now: it updates by itself.
const OLDER: &str = "a superci-host from before GitLab jobs that name an image; it updates by itself once its jobs end";

/// Whether one of the computers that are on has room for `spec` now (as each last said its room): if so, that room is
/// taken out of it, as promised to a job a route job sends there ahead of its start.
pub fn promise(hosts: &mut [Host], spec: &Spec, now: u64, public: Option<bool>, asked: &[String]) -> bool {
    let macos = spec.os() == "macos";
    let needs = needs(hosts, spec, now, asked);
    for h in hosts.iter_mut().filter(|h| h.on(now)).filter(|h| needs.iter().all(|x| crate::xcodes::there(x, &h.room.xcodes))) {
        if let Ok(size) = h.fit_job(spec, public) {
            // (Counted as an offer counts a job whose runs never said: see `Room::counted_mb`.)
            let mb = h.room.counted_mb(size, macos, None);
            if h.takes(spec, size, mb) { h.room = h.room.less_mb(size, macos, mb); return true }
        }
    }
    false
}

/// Whether any of these computers would be offered `spec` now (see `offer`), as their records were read.
pub async fn room_for(store: &dyn Store, hosts: &[Host], spec: &Spec, now: u64, public: Option<bool>, peak_mb: Option<u64>) -> Result<bool> {
    let needs = needs(hosts, spec, now, &asked(store, spec).await?);
    Ok(hosts.iter().any(|h| offered(h, spec, now, public, &needs, peak_mb).is_some()))
}

/// What a machine for `spec` is on a computer that is on, has the Xcodes it needs and has room for it now.
fn offered(h: &Host, spec: &Spec, now: u64, public: Option<bool>, needs: &[String], peak_mb: Option<u64>) -> Option<Size> {
    if !h.on(now) || !needs.iter().all(|x| crate::xcodes::there(x, &h.room.xcodes)) { return None }
    h.fit_job(spec, public).ok().filter(|s| h.takes(spec, *s, h.room.counted_mb(*s, spec.os() == "macos", peak_mb)))
}

/// An early wake-up must not restart the entire heartbeat.
pub fn wait_left_ms(now: u64, queued: u64) -> u64 {
    (ASK_S * 1000).saturating_sub(now.saturating_sub(queued))
}

/// Why none of these computers has room for a job now, in a few words of each that could run it: what it is short of
/// (what is left for jobs, and what this one needs, its memory as it is counted there: see `Room::counted_mb`), or what
/// it said of itself. None when one of them has room after all (it can change between placement and reservation: no
/// bottleneck is made up then), and for more than three, whose reasons would be a wall of words.
pub fn short_of(hosts: &[Host], spec: &Spec, now: u64, public: Option<bool>, peak_mb: Option<u64>) -> Option<String> {
    let mac = spec.os() == "macos";
    let mut said = Vec::new();
    for h in hosts.iter().filter(|h| h.on(now)) {
        let Ok(size) = h.fit_job(spec, public) else { continue };
        let needed = h.room.counted_mb(size, mac, peak_mb);
        if h.takes(spec, size, needed) { return None }
        said.push(format!("{}{}", h.machine.name, h.short(spec, size, needed)));
    }
    (1..=3).contains(&said.len()).then(|| said.join("; "))
}

/// Why a job waits for room on them: the same, or only that they have none.
pub fn waits_for(runner: &str, hosts: &[Host], spec: &Spec, now: u64, public: Option<bool>, peak_mb: Option<u64>) -> String {
    short_of(hosts, spec, now, public, peak_mb).unwrap_or_else(|| format!("{runner} has no computer with room for it now"))
}

/// The same as a job's note, when it goes on to the next in the order.
pub fn no_room(runner: &str, hosts: &[Host], spec: &Spec, now: u64, public: Option<bool>, peak_mb: Option<u64>) -> String {
    let generic = format!("No computer in {runner} had room for this job");
    match short_of(hosts, spec, now, public, peak_mb) { Some(why) => format!("{generic}: {why}"), None => generic }
}

/// No delay for a free computer, an image still being made, or a busy VM that has not been told to stop.
pub async fn finishing(store: &dyn Store, hosts: &[Host], spec: &Spec, now: u64, public: Option<bool>) -> Result<bool> {
    let mut pending = Vec::new();
    for h in hosts.iter().filter(|h| h.on(now)) {
        let Ok(size) = h.fit_job(spec, public) else { continue };
        let macos = spec.os() == "macos";
        if h.takes(spec, size, h.room.counted_mb(size, macos, None)) { return Ok(false) }
        // (Asking still: heard from two asks ago at most. A Mac's record may be half of `ON_MS` older while it asks: its
        // memory alone no longer has it written at each.)
        let heard = 2 * ASK_S * 1000 + if h.room.grows { ON_MS / 2 } else { 0 };
        if spec.os() == "linux" && h.making.is_empty() && now.saturating_sub(h.last_ms) <= heard {
            pending.extend(h.running.iter().map(|name| work_key(&h.id, name)));
        }
    }
    if pending.is_empty() { return Ok(false) }
    Ok(store.get_many(&pending).await?.iter().flatten().any(|s| serde_json::from_str::<Offer>(s).is_ok_and(|o| o.stop)))
}

/// Median wall time for the same successful job and label, by host id. Require at least two observations.
/// Includes setup and cache effects. Never use another repository's timings.
pub fn durations(job: &crate::plane::Job, recent: &[crate::plane::Job]) -> std::collections::BTreeMap<String, u64> {
    let mut samples = std::collections::BTreeMap::<String, Vec<u64>>::new();
    for j in recent {
        if j.repo != job.repo || j.workflow != job.workflow || j.name != job.name || j.label != job.label
            || j.conclusion.as_deref() != Some("success") || j.computer.is_none() || j.ran.is_some_and(|id| id != j.job_id) { continue }
        let (Some((host, _)), Some(start), Some(end)) = (j.machine_id.as_deref().and_then(|id| id.split_once('/')), j.launched_ms, j.ended_ms) else { continue };
        if end > start { samples.entry(host.into()).or_default().push(end - start) }
    }
    samples.into_iter().filter(|(_, s)| s.len() >= 2).map(|(h, mut s)| {
        s.sort_unstable();
        let mid = s.len() / 2;
        (h, s[mid].midpoint(s[(s.len() - 1) / 2]))
    }).collect()
}

/// Offers a job's machine to the computer of `runner` with the most room for it: that computer's id and name, or none when
/// none is on with room now (all busy, or the room taken by another job a moment before). Its room is taken at once, so that the next job goes elsewhere until it asks again.
/// (`peak_mb`: the most memory the job's last runs used, where their VMs said: see `Room::counted_mb`.)
pub async fn offer(store: &dyn Store, now: u64, runner: &str, spec: &Spec, name: &str, job: &str, work: Value, public: Option<bool>, times: &std::collections::BTreeMap<String, u64>, peak_mb: Option<u64>) -> Result<Option<(String, String, Size)>> {
    let macos = spec.os() == "macos";
    // (Room taken by another job at the same moment, as a run's jobs all come at once: its computers read again and
    // tried again, a few times, before the job goes on to the next row.)
    let asked = asked(store, spec).await?;
    for _ in 0..OFFER_TRIES {
        let all = of_runner(store, runner).await?;
        let needs = needs(&all, spec, now, &asked);
        let mut hosts: Vec<(Host, Size)> = all.into_iter().filter_map(|h| offered(&h, spec, now, public, &needs, peak_mb).map(|s| (h, s))).collect();
        hosts.sort_by_key(|(h, _)| std::cmp::Reverse((h.room.jobs, h.room.cpus, h.room.memory_mb)));
        // Compare only like-for-like observations. With cold hosts use free capacity as before.
        if hosts.iter().all(|(h, _)| times.contains_key(&h.id)) {
            hosts.sort_by_key(|(h, _)| times[&h.id]);
        }
        // (One that has the job's image, or makes it already, before one that would have to make it.)
        if let Some(name) = work["image"].as_str() {
            // (One of SuperCI's own is the same by whichever of its names it was made: its Xcode says which.)
            let ready = crate::job_image::ready(name).map(|r| match r.xcode { crate::job_image::Xcode::Exact(v) => v, _ => work["xcodes"][r.version].as_str().unwrap_or_default().to_string() });
            let has = |h: &Host| h.images.iter().any(|i| match &ready { Some(x) => i.name.starts_with("superci/") && i.xcodes.contains(x), None => i.name == name && (i.repo.is_empty() || work["repo"] == i.repo.as_str()) });
            hosts.sort_by_key(|(h, _)| !has(h));
        }
        // (None with room: none; one whose room another took meanwhile: all read again.)
        let mut lost = false;
        for (h, size) in hosts {
            let at = format!("host:{}", h.id);
            let was = crate::io::json(&h);
            let mb = h.room.counted_mb(size, macos, peak_mb);
            let given = h.given.iter().cloned().chain([name.to_string()]).collect();
            if !store.swap(&at, Some(&was), crate::io::json(&Host { room: h.room.less_mb(size, macos, mb), given, ..h.clone() })).await? { lost = true; continue }
            let mut work = work;
            if work["jit"].is_string() {
                let script = work["script"].as_str().unwrap_or_default().to_string();
                work["script"] = with_setup_info(&script, &h.machine.name, size, macos).into();
            }
            let offer = Offer { name: name.to_string(), job: job.to_string(), work, cpu: size.cpu, ram_gb: size.ram_gb, disk_gb: size.disk_gb, at_ms: now, taken_ms: None, stop: false, counted_mb: mb };
            store.put_until(&work_key(&h.id, name), crate::io::json(&offer), now + WORK_KEPT_MS).await?;
            return Ok(Some((h.id, h.machine.name, size)))
        }
        if !lost { return Ok(None) }
    }
    Ok(None)
}

/// Only after taking its room is the size known. The computer is said by its name (as it joined: anyone who can read
/// the job's log sees it), kept to letters, digits and plain marks for the shell and the log; "your computer" when
/// none is left.
fn with_setup_info(script: &str, name: &str, size: Size, macos: bool) -> String {
    let root = if macos { "/Users/runner/actions-runner" } else { "/home/runner" };
    let name: String = name.chars().filter(|c| c.is_alphanumeric() || " ._()+@-".contains(*c)).take(64).collect();
    let name = match name.trim() { "" => "your computer", n => n };
    let setup = format!("(root={root}; machine='{name}, {} CPU, {} GB'\n{})\n", size.cpu, size.ram_gb, crate::github::SETUP_INFO);
    script.replacen("#!/bin/bash\n", &format!("#!/bin/bash\n{setup}"), 1)
}

/// How many times a job's machine is offered again when other jobs took the room it was offered first.
const OFFER_TRIES: usize = 8;

/// How a job's machine on a computer (`<host>/<name>`, its machine's id) stands: fine, not run (not taken in time, or
/// ended by its computer), or lost (its computer stopped answering, or was taken out).
#[derive(Debug, PartialEq)]
pub enum Standing { Fine, NotRun, Lost }

pub async fn standing(store: &dyn Store, now: u64, machine: &str) -> Result<Standing> {
    let (host, name) = machine.split_once('/').unwrap_or((machine, ""));
    let Some(h) = get::<Host>(store, &format!("host:{host}")).await? else { return Ok(Standing::Lost) };
    if now >= h.last_ms + LOST_MS { return Ok(Standing::Lost) }
    // (Gone: its computer ended it, or could not start it.)
    match get::<Offer>(store, &work_key(host, name)).await? {
        Some(o) if o.taken_ms.is_some() || now < o.at_ms + OFFER_MS => Ok(Standing::Fine),
        _ => Ok(Standing::NotRun),
    }
}

/// Tells a computer to stop a job's machine (`<host>/<name>`); one not taken yet is withdrawn.
pub async fn stop(store: &dyn Store, now: u64, machine: &str) -> Result<()> {
    let (host, name) = machine.split_once('/').unwrap_or((machine, ""));
    let key = work_key(host, name);
    let Some(mut o) = get::<Offer>(store, &key).await? else { return Ok(()) };
    if o.taken_ms.is_none() { return store.delete(&key).await }
    o.stop = true;
    store.put_until(&key, crate::io::json(&o), now + WORK_KEPT_MS).await
}

/// An entry in the record of changes: who (the device that did it), what, when, before and after.
pub async fn change(store: &dyn Store, now: u64, who: &str, what: &str, before: Value, after: Value) -> Result<()> {
    store.put(&format!("change:{now:015}-{}", random_id(6)), json!({ "at_ms": now, "who": who, "what": what, "before": before, "after": after }).to_string()).await
}

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }

#[cfg(test)]
mod tests {
    use crate::io::{Result, Store};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    /// The store, in memory: its first `1` swaps lost, as to another job's at the same moment (which took a job's room).
    #[derive(Default)]
    struct Mem(RefCell<BTreeMap<String, String>>, Cell<u32>);
    #[async_trait::async_trait(?Send)]
    impl Store for Mem {
        async fn get(&self, k: &str) -> Result<Option<String>> { Ok(self.0.borrow().get(k).cloned()) }
        async fn put(&self, k: &str, v: String) -> Result<()> { self.0.borrow_mut().insert(k.into(), v); Ok(()) }
        async fn put_if_absent(&self, k: &str, v: String) -> Result<bool> { if self.0.borrow().contains_key(k) { return Ok(false) } self.0.borrow_mut().insert(k.into(), v); Ok(true) }
        async fn swap(&self, k: &str, was: Option<&str>, v: String) -> Result<bool> {
            if self.1.get() > 0 {
                self.1.set(self.1.get() - 1);
                // (The other job's: one job's room less, written first.)
                let mut h: super::Host = serde_json::from_str(&self.0.borrow()[k]).unwrap();
                h.room.jobs -= 1;
                self.0.borrow_mut().insert(k.into(), serde_json::to_string(&h).unwrap());
                return Ok(false)
            }
            crate::io::swap_in_two_steps(self, k, was, v).await
        }
        async fn delete(&self, k: &str) -> Result<()> { self.0.borrow_mut().remove(k); Ok(()) }
        async fn list(&self, p: &str) -> Result<Vec<(String, String)>> { Ok(self.0.borrow().iter().filter(|(k, _)| k.starts_with(p)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
    }

    #[test]
    fn shared_disk_is_reserved_across_simultaneous_linux_and_mac_offers() {
        let mut room = super::Room::of(&serde_json::json!({
            "jobs": 4, "cpus": 16, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 8192,
            "job_disk_gb": 60, "macos_jobs": 2, "disk_budget": {"left_gb": 120, "macos_gb": 100}
        })).unwrap();
        let size = crate::spec::Size { cpu: 2, ram_gb: 4, disk_gb: 20, gpu: None };
        assert!(room.takes(size, true));
        room = room.less(size, true);
        assert!(!room.takes(size, true));
        assert!(room.takes(size, false));
        room = room.less(size, false);
        assert!(!room.takes(size, false));
        room.disk_budget = None;
        assert!(room.takes(size, false));
        // (A macOS job on a Mac whose Linux VMs give memory back: its own VM keeps all it asks for.)
        room.grows = true;
        assert_eq!((room.counted_mb(size, true, Some(1000)), room.counted_mb(size, false, Some(1000))), (4096, 3548));
        // (Its runs never said: half; they used more than it asks for: all.)
        assert_eq!((room.counted_mb(size, false, None), room.counted_mb(size, false, Some(9000))), (2048, 4096));
    }

    /// A Mac that makes images on these macOS, with these Xcodes, last heard from then.
    fn mac(id: &str, on: &[&str], xcodes: &[&str], last_ms: u64) -> super::Host {
        serde_json::from_value(serde_json::json!({
            "id": id, "runner": "computers", "machine": { "name": id, "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 65536, "version": "0.29.0" }, "key_hash": "", "by": "", "joined_ms": 1, "last_ms": last_ms,
            "room": { "jobs": 2, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "macos_jobs": 2, "own_images": on, "xcodes": xcodes }
        })).unwrap()
    }

    #[test]
    fn the_xcode_a_name_without_a_number_means_is_one_all_the_macs_have() {
        let day = 86_400_000;
        let now = 100 * day;
        let of = |hosts: &[super::Host]| super::common_xcodes(hosts, now).into_iter().collect::<Vec<_>>();
        // Which Mac holds a newer one back, and what jobs stay on for it.
        // (One off for days counts still, a week at most.)
        for (days, all) in [(6, "27.2"), (8, "27.3")] { assert_eq!(of(&[mac("a", &["macos-27"], &["27.2", "27.3"], now), mac("b", &["macos-27"], &["27.2"], now - days * 86_400_000)]), [("27".to_string(), all.to_string())], "{days}") }
        let late = super::behind(&[mac("a", &["macos-27"], &["27.3", "27.4"], now), mac("b", &["macos-27"], &["27.3"], now), mac("c", &["macos-27", "macos-26"], &["26.3"], now)], now);
        assert_eq!(late, vec![serde_json::json!({ "id": "b", "name": "b", "version": "27.4", "on": ["a"], "stays": "27.3" })]);
        assert_eq!(super::behind(&[mac("a", &["macos-27"], &["27.3"], now), mac("b", &["macos-27"], &["27.2"], now)], now)[0]["stays"], serde_json::Value::Null, "none that both have");
        let two = ["macos-26", "macos-27"];
        let mut all = vec![mac("a", &two, &["27.4_beta", "27.3", "27.2", "26.6"], now), mac("b", &two, &["27.2", "26.6", "26.3"], now - day)];
        assert_eq!(of(&all), [("26".to_string(), "26.6".to_string()), ("27".into(), "27.2".into())]);
        // Two that all of them have: the newer.
        assert_eq!(of(&[mac("a", &two, &["27.3", "27.4"], now), mac("b", &two, &["27.4", "27.3"], now)]), [("27".to_string(), "27.4".to_string())]);
        // One with no Xcode 27 holds nobody back, nor one that was off for a week, nor one that makes no images.
        all.extend([mac("none", &two, &["26.6"], now), mac("off", &two, &["27.1"], now - 8 * day), mac("plain", &["macos-26"], &["27.1", "26.6"], now)]);
        assert_eq!(of(&all), [("26".to_string(), "26.6".to_string()), ("27".into(), "27.2".into())]);
        // None is had by all: each takes its own newest.
        assert_eq!(of(&[mac("a", &two, &["27.3"], now), mac("b", &two, &["27.2"], now)]), []);
    }

    #[test]
    fn what_a_computer_says_is_kept_only_as_far_as_it_can_be() {
        use serde_json::json as v;
        assert_eq!(super::xcodes(["26.3", "", "latest", "26.3 ", "27.4_beta_2", &"2".repeat(21)].map(String::from).to_vec()), ["26.3", "27.4_beta_2"]);
        assert_eq!(super::xcodes(vec!["26.3".into(); 30]).len(), 20);
        let one = |n: usize| v!({ "name": format!("ios{n}"), "repo": "acme/app\n", "commit": "c", "id": "i", "bytes": 1, "used_ms": 1, "xcodes": ["26.3", "no"], "has": { "files": "f", "installed": { "npm eslint": "1" } }, "making": { "line": 1, "of": 2, "said": "x".repeat(300) } });
        let mut said: Vec<_> = (0..50).map(one).collect();
        said.insert(1, v!("not one"));
        let all = super::Image::all(&v!(said));
        assert_eq!((all.len(), all[0].repo.as_str(), all[0].xcodes.len(), all[0].making.as_ref().unwrap().said.len()), (super::IMAGES_KEPT, "acme/app", 1, 200));
        assert_eq!((all[super::HAS_KEPT - 1].has.is_empty(), all[super::HAS_KEPT].has.is_empty()), (false, true));
        assert_eq!(super::Image::all(&v!(null)), []);
        let long = super::Image::all(&v!([{ "name": "n".repeat(300), "commit": "c".repeat(90), "id": format!("i\n{}", "i".repeat(90)) }]));
        assert_eq!((long[0].name.len(), long[0].commit.len(), long[0].id.as_str()), (200, 64, "i".repeat(64).as_str()));
        // A room that is none, or on what this control plane knows nothing of.
        assert!(super::Room::of(&v!({ "jobs": "many" })).is_none());
        let grows = |gb: u32| super::Room::of(&v!({ "jobs": 1, "cpus": 2, "memory_mb": 4096, "job_cpus": 2, "job_memory_mb": 4096, "job_disk_gb": 14, "disk_most_gb": gb })).is_some();
        assert_eq!([0, 1, 60, 16_000, 16_001].map(grows), [false, true, true, true, false]);
        let r = super::Room::of(&v!({ "jobs": 1, "cpus": 2, "memory_mb": 4096, "job_cpus": 2, "job_memory_mb": 4096, "job_disk_gb": 20, "images": ["ubuntu28", "ubuntu26"], "own_images": ["macos-27", "plan9-4"], "images_wait": { "macos-27": 3, "plan9-4": 3 } })).unwrap();
        assert_eq!((r.own_images, r.images_wait.len(), r.images), (vec!["macos-27".to_string()], 1, Some(vec!["ubuntu26".to_string()])));
        // None of its Ubuntus known: it is told so by getting no Linux job, not by being turned away.
        let mut none = mac("a", &["macos-27"], &[], 1);
        none.room.images = super::Room::of(&v!({ "jobs": 1, "cpus": 2, "memory_mb": 4096, "job_cpus": 2, "job_memory_mb": 4096, "job_disk_gb": 20, "images": ["ubuntu28"] })).unwrap().images;
        assert_eq!(none.room.images, Some(vec![]));
        assert!(none.capacity().fit(&crate::spec::Spec::parse("superci", "superci").unwrap().unwrap()).is_err());
        let mut h = mac("a", &["macos-27"], &[], 1);
        assert_eq!(h.shown()["images"], v!(null));
        h.images = all;
        assert_eq!(h.shown()["images"].as_array().unwrap().len(), super::IMAGES_KEPT);
    }

    /// What a Mac kept in `store` says, and what it is told: what it takes, what it stops.
    fn asks(store: &Mem, now: u64, more: serde_json::Value) -> (Vec<String>, Vec<String>) {
        let mut body = serde_json::json!({ "room": serde_json::from_str::<super::Host>(&store.0.borrow()["host:a"]).unwrap().room });
        for (k, v) in more.as_object().unwrap() { if k == "room" { for (k, v) in v.as_object().unwrap() { body["room"][k] = v.clone() } } else { body[k] = v.clone() } }
        let r = futures::executor::block_on(super::hello(store, now, &format!("{}1", super::KEY_PREFIX), body.to_string().as_bytes())).unwrap();
        assert_eq!(r.status, 200, "{}", r.body_text());
        let v: serde_json::Value = serde_json::from_str(&r.body_text()).unwrap();
        let names = |v: &serde_json::Value| v.as_array().unwrap().iter().map(|w| w["name"].as_str().or(w.as_str()).unwrap().to_string()).collect();
        (names(&v["work"]), names(&v["stop"]))
    }
    /// A store with one Mac that signs in.
    fn with_mac(own_images: &[&str]) -> Mem {
        let store = Mem::default();
        let hash = crate::crypto::sha256_hex(format!("{}1", super::KEY_PREFIX).as_bytes());
        let host = super::Host { key_hash: hash.clone(), ..mac("a", own_images, &["27.3"], 1_000_000) };
        store.0.borrow_mut().extend([("host:a".to_string(), serde_json::to_string(&host).unwrap()), (format!("hkey:{hash}"), "a".into())]);
        store
    }
    fn offered(store: &Mem, name: &str, work: serde_json::Value, at_ms: u64) {
        let o = super::Offer { name: name.into(), job: format!("job:{name}"), work, cpu: 2, ram_gb: 4, disk_gb: 20, at_ms, taken_ms: None, stop: false, counted_mb: 4096 };
        store.0.borrow_mut().insert(super::work_key("a", name), serde_json::to_string(&o).unwrap());
    }

    #[test]
    fn a_job_with_an_image_is_not_taken_while_none_can_be_made() {
        let now = 1_000_000;
        let (wait, free) = (serde_json::json!({ "room": { "images_wait": { "macos-27": 20 } } }), serde_json::json!({ "room": { "images_wait": {}, "jobs": 2, "macos_jobs": 2, "cpus": 8, "memory_mb": 32768 } }));
        let store = with_mac(&["macos-27", "ubuntu-26.04"]);
        offered(&store, "ios", serde_json::json!({ "os": "macos", "image": "ios" }), now);
        offered(&store, "plain", serde_json::json!({ "os": "macos" }), now);
        offered(&store, "api", serde_json::json!({ "os": "linux", "image": "api" }), now);
        // (On macOS alone: a job with no image, and one with a Linux one, go on.)
        let mut took = asks(&store, now, wait).0;
        took.sort();
        assert_eq!(took, ["api", "plain"]);
        // It can be made again: taken. One offered too long ago is not: it is another computer's by now.
        assert_eq!(asks(&store, now + 1, free.clone()).0, ["ios"]);
        offered(&store, "late", serde_json::json!({ "os": "macos" }), now);
        assert_eq!(asks(&store, now + super::OFFER_MS, free).0, [""; 0]);
    }

    #[test]
    fn a_computer_is_written_down_at_once_when_anything_of_it_changed() {
        let store = with_mac(&["macos-27"]);
        let now = 1_000_000;
        let kept = || store.0.borrow()["host:a"].clone();
        let was = kept();
        asks(&store, now + 1, serde_json::json!({}));
        assert_eq!(kept(), was, "nothing new, and heard from just now");
        let image = serde_json::json!({ "name": "ios", "repo": "acme/app", "commit": "c", "id": "i", "bytes": 1, "used_ms": 1, "xcodes": ["27.3"] });
        // (Each after the one before, which stays.)
        let mut all = serde_json::json!({});
        for (n, (k, v)) in [("stored", serde_json::json!({ "images": 5, "caches": "odd", "other": 1 })), ("making", serde_json::json!({ "macos_image": "Installing macOS", "other": "x", "image": 5 })), ("images", serde_json::json!([image])), ("running", serde_json::json!(["r-1"])), ("version", serde_json::json!("0.30.0"))].into_iter().enumerate() {
            all[k] = v;
            asks(&store, now + 10 + n as u64, all.clone());
            assert_eq!(serde_json::from_str::<super::Host>(&kept()).unwrap().last_ms, now + 10 + n as u64, "{k}");
        }
        let h: super::Host = serde_json::from_str(&kept()).unwrap();
        assert_eq!((h.stored.len(), h.making.len(), h.images.len(), h.running.len(), h.machine.version.as_str()), (1, 1, 1, 1, "0.30.0"));
        // What a person asked of it is told once, and is gone from the record.
        for change in [super::Host { clear: true, ..h.clone() }, super::Host { drop_images: vec!["i".into()], ..h.clone() }] {
            store.0.borrow_mut().insert("host:a".into(), serde_json::to_string(&super::Host { last_ms: now + 14, ..change }).unwrap());
            asks(&store, now + 15, all.clone());
            let now_is: super::Host = serde_json::from_str(&kept()).unwrap();
            assert_eq!((now_is.clear, now_is.drop_images.len(), now_is.last_ms), (false, 0, now + 15));
        }
        // It says what it runs; none of it is ours: stopped.
        assert_eq!(asks(&store, now + 16, all).1, ["r-1"]);
    }

    #[test]
    fn a_job_with_an_image_goes_first_where_that_is() {
        let now = 1_000_000;
        let spec = |l: &str| crate::spec::Spec::parse(l, "superci").unwrap().unwrap();
        let goes = |mark: &dyn Fn(&mut super::Host), spec: &crate::spec::Spec, work: serde_json::Value| {
            let store = Mem::default();
            for id in ["a", "b"] {
                let mut h = super::Host { runner: "computers".into(), ..mac(id, &["macos-27"], &["27.3"], now) };
                if id == "b" { mark(&mut h) }
                store.0.borrow_mut().insert(format!("host:{id}"), serde_json::to_string(&h).unwrap());
            }
            futures::executor::block_on(super::offer(&store, now, "computers", spec, "r", "job:1", work, None, &BTreeMap::new(), None)).unwrap().unwrap().0
        };
        let image = |name: &str, repo: &str, xcode: &str| serde_json::from_value::<super::Image>(serde_json::json!({ "name": name, "repo": repo, "commit": "c", "id": "i", "bytes": 1, "used_ms": 1, "xcodes": [xcode] })).unwrap();
        let ready = |label: &str| (spec(&format!("superci/image={label}")), serde_json::json!({ "image": label, "repo": "acme/app", "xcodes": { "27": "27.3" } }));
        // One of SuperCI's, by whichever of its names; by its Xcode's number; not one with another Xcode, nor one's own.
        for (label, i, to) in [("xcode-27", image("superci/xcode-27.3", "", "27.3"), "b"), ("xcode-27.3", image("superci/xcode-27", "", "27.3"), "b"), ("xcode-27", image("superci/xcode-27", "", "27.2"), "a"), ("xcode-27", image("ios", "acme/app", "27.3"), "a")] {
            let (s, w) = ready(label);
            assert_eq!(goes(&|h| h.images = vec![i.clone()], &s, w), to, "{label} {}", i.name);
        }
        let own = crate::spec::Spec { folder: true, ..spec("superci/os=macos/image=ios") };
        for (i, to) in [(image("ios", "acme/app", "27.3"), "b"), (image("ios", "", "27.3"), "b"), (image("ios", "acme/other", "27.3"), "a"), (image("web", "acme/app", "27.3"), "a")] {
            assert_eq!(goes(&|h| h.images = vec![i.clone()], &own, serde_json::json!({ "image": "ios", "repo": "acme/app" })), to, "{} {}", i.name, i.repo);
        }
    }

    #[test]
    fn why_a_computer_has_no_room_says_its_image_or_its_own_word_for_it() {
        let now = 1_000_000;
        let spec = |l: &str| crate::spec::Spec::parse(l, "superci").unwrap().unwrap();
        let why = |label: &str, change: &dyn Fn(&mut super::Host)| { let mut h = mac("a", &["macos-27"], &["27.3"], now); h.room.jobs = 0; h.room.macos_jobs = Some(0); change(&mut h); super::no_room("computers", &[h], &spec(label), now, None, None) };
        assert!(why("superci/image=xcode-27", &|h| h.room.notes = vec!["No macOS jobs: too little memory.".into()]).ends_with("a: No macOS jobs: too little memory"));
        assert!(why("superci/arch=arm64", &|h| h.room.notes = vec!["No macOS jobs: too little memory.".into()]).ends_with("a runs as many jobs as it may at once"), "a Linux job's reason is not macOS's");
        assert!(why("superci/arch=arm64", &|h| h.room.notes = vec!["Paused by a person".into()]).ends_with("a: Paused by a person"));
        assert!(why("superci/image=xcode-27", &|h| h.room.notes = vec!["No x64 jobs: its image is being made.".into()]).ends_with("a runs as many macOS jobs as it may at once"), "another kind of jobs' reason");
        assert!(why("superci/arch=arm64", &|h| { h.room.jobs = 1; h.room.cpus = 1; h.room.notes = vec!["Paused by a person".into()] }).contains(": a is short of CPUs (1 left for jobs, "), "with room for some, no note stands for this one");
        assert!(why("superci/image=xcode-27", &|h| { h.making.insert("macos_image".into(), "Installing".into()); }).ends_with("a is making the image its jobs start from"));
        let waits = |gb: u64| why("superci/image=xcode-27", &|h| { (h.room.jobs, h.room.macos_jobs) = (1, Some(1)); h.room.images_wait.insert("macos-27".into(), gb); });
        assert!(waits(20).ends_with("a needs 20 GB more for an image, on its disk or in what jobs may use of it"), "{}", waits(20));
        assert!(waits(0).ends_with("a is making the image its jobs start from"));
        // Why none can ever run it: of two, the one that makes images says more than the one that makes none.
        let own = crate::spec::Spec { folder: true, ..spec("superci/arch=arm64/os=ubuntu-24.04/image=api") };
        let said = super::fit(&[mac("none", &[], &[], now), mac("some", &["ubuntu-26.04"], &[], now)], &own, now, None).unwrap_err().1;
        assert!(said.contains("only on ubuntu-26.04"), "{said}");
    }

    #[test]
    fn a_gitlab_job_in_docker_is_not_on_githubs_small_image() {
        let spec = |l: &str| crate::spec::Spec { gitlab: true, ..crate::spec::Spec::parse(l, "superci").unwrap().unwrap() };
        let mut host = mac("a", &["ubuntu-26.04", "ubuntu-slim"], &[], 5);
        host.room.on_machine = true;
        let fit = |l: &str| super::fit(std::slice::from_ref(&host), &spec(l), 5, None).map(|_| ()).map_err(|e| e.1);
        assert_eq!((fit("superci/arch=arm64/image=ubuntu-slim"), fit("superci/arch=arm64/image=ubuntu24")), (Ok(()), Ok(())));
        // (By its name on the machine itself, where the computer has none: said so.)
        let mut without = mac("a", &["ubuntu-26.04"], &[], 5);
        without.room.on_machine = true;
        assert!(super::fit(&[without], &spec("superci/arch=arm64/image=ubuntu-slim"), 5, None).unwrap_err().1.contains("no ubuntu-slim image"));
        assert_eq!(fit("superci/arch=arm64/os=ubuntu-slim"), Err("runs no ubuntu-slim under a job in Docker (image=ubuntu-slim runs it on the machine)".into()));
    }

    #[test]
    fn a_job_that_needs_an_xcode_goes_where_it_is_and_waits_where_it_is_not() {
        let spec = |l: &str, folder| crate::spec::Spec { folder, ..crate::spec::Spec::parse(l, "superci").unwrap().unwrap() };
        let hosts = [mac("a", &["macos-27", "macos-26"], &["27.3"], 5), mac("b", &["macos-27", "macos-26"], &["27.3", "26.3"], 5)];
        let fit = |hosts: &[super::Host], l: &str| super::fit(hosts, &spec(l, false), 5, None).map(|_| ());
        assert_eq!((fit(&hosts, "superci/image=xcode-26.3"), fit(&hosts, "superci/image=xcode-27"), fit(&hosts, "superci/image=macos-26-base")), (Ok(()), Ok(()), Ok(())));
        // Somebody can install it at any time: the job waits for that, and is told where to get it.
        assert_eq!(fit(&hosts, "superci/image=xcode-26.4"), Err((true, "runs no image with Xcode 26.4, only 27.3 (https://superci.dev/xcode/26.4)".into())));
        assert_eq!(fit(&[mac("c", &["macos-27", "macos-26"], &[], 5)], "superci/image=macos-26"), Err((true, "runs no image with Xcode 26 (https://superci.dev/xcode/26)".into())));
        // A Mac whose macOS is too old for the image: for good.
        assert_eq!(fit(&[mac("d", &["macos-26"], &["26.3"], 5)], "superci/image=xcode-27"), Err((false, "runs no images made on macOS 27 (image=xcode-27)".into())));
        // One that lacks it and is off, or another beside it that will never run the job: it waits all the same.
        let (now, never) = (10 * super::ON_MS, |last| mac("e", &[], &[], last));
        let lacks = |last| mac("f", &["macos-26"], &["27.3"], last);
        let waits = Err((true, "runs no image with Xcode 26.3, only 27.3 (https://superci.dev/xcode/26.3)".to_string()));
        let at = |hosts: &[super::Host]| super::fit(hosts, &spec("superci/image=xcode-26.3", false), now, None).map(|_| ());
        assert_eq!((at(&[never(now), lacks(now)]), at(&[never(now), lacks(5)]), at(&[lacks(5)])), (waits.clone(), waits, Err((true, super::NONE_ON.into()))));
        assert!(!at(&[never(now), never(5)]).unwrap_err().0);
        // A GitLab job on the machine itself: not to a computer that knows only GitLab's jobs in Docker, till it is newer.
        let mut hosts = hosts.to_vec();
        let gitlab = crate::spec::Spec { gitlab: true, ..spec("superci/image=xcode-27", false) };
        assert_eq!(super::fit(&hosts, &gitlab, 5, None), Err((true, format!("runs {}", super::OLDER))));
        hosts[1].room.on_machine = true;
        assert!(super::fit(&hosts, &gitlab, 5, None).is_ok() && super::promise(&mut hosts, &gitlab, 5, None, &[]) && (hosts[0].room.jobs, hosts[1].room.jobs) == (2, 1));
        hosts[1].room.jobs = 2;
        // (What files here asked for is looked up for such an image alone: a label that names its Xcode says it all.)
        let store = Mem::default();
        let wanted = crate::xcodes::Wanted { version: "26.3".into(), stopped: vec![Default::default()], ..Default::default() };
        store.0.borrow_mut().insert("xcode:26.3".into(), serde_json::to_string(&wanted).unwrap());
        let asked = |s: &crate::spec::Spec| futures::executor::block_on(super::asked(&store, s)).unwrap();
        assert_eq!((asked(&spec("superci/os=macos/image=ios", true)), asked(&spec("superci/image=xcode-26.3", false))), (vec!["26.3".to_string()], vec![]));
        // What a computer would be offered now: nothing while it is off, or without the Xcode.
        let at = |now: u64, needs: &[&str]| super::offered(&hosts[0], &spec("superci/os=macos/image=ios", true), now, None, &needs.iter().map(|x| x.to_string()).collect::<Vec<_>>(), None).is_some();
        assert_eq!((at(5, &[]), at(5 + super::ON_MS, &[]), at(5, &["11.1"])), (true, false, false));
        // A folder's image: which Xcode it needs is not known here. One that images here have, and only one Mac still: that Mac.
        let ios = spec("superci/os=macos/image=ios", true);
        assert_eq!(super::needs(&hosts, &ios, 5, &[]), Vec::<String>::new());
        // (Or one that a file here asked another Mac for.)
        assert_eq!(super::needs(&hosts, &ios, 5, &["26.3".into(), "26.9".into()]), ["26.3"]);
        // (That file may name no number, as xcode-26 does: a Mac with any 26 of its own then, and no beta.)
        assert_eq!(super::needs(&hosts, &ios, 5, &["26".into(), "28".into()]), ["26"]);
        let mut named = hosts.clone();
        assert!(super::promise(&mut named, &ios, 5, None, &["26".into()]));
        assert_eq!((named[0].room.jobs, named[1].room.jobs), (2, 1), "the one that has a 26");
        hosts[1].images = super::Image::all(&serde_json::json!([{ "name": "ios", "id": "aa", "xcodes": ["26.3", "no; such"] }]));
        assert_eq!((hosts[1].images[0].xcodes.clone(), super::needs(&hosts, &ios, 5, &[])), (vec!["26.3".to_string()], vec!["26.3".to_string()]));
        assert!(super::promise(&mut hosts, &ios, 5, None, &[]));
        assert_eq!((hosts[0].room.jobs, hosts[1].room.jobs), (2, 1), "the one that can make it");
        // No Mac has all of them: none is left out for that.
        hosts[0].images = super::Image::all(&serde_json::json!([{ "name": "tv", "id": "bb", "xcodes": ["27.1"] }]));
        hosts[0].room.xcodes = vec!["27.1".into()];
        assert_eq!(super::needs(&hosts, &ios, 5, &[]), Vec::<String>::new());
    }

    #[test]
    fn github_sizes_never_shrink_to_fit_a_computer() {
        let mut h: super::Host = serde_json::from_value(serde_json::json!({
            "id": "h1", "runner": "computers", "machine": { "name": "Mac", "os": "macos", "arch": "arm64", "cpus": 15, "memory_mb": 24576, "version": "0.23.6" },
            "key_hash": "", "by": "", "joined_ms": 1, "last_ms": 1, "room": { "jobs": 3, "cpus": 7, "memory_mb": 12288, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 20 }
        })).unwrap();
        let spec = crate::spec::Spec::parse("superci/arch=arm64", "superci").unwrap().unwrap();
        let size = |h: &super::Host, public| h.fit_job(&spec, public).map(|s| (s.cpu, s.ram_gb));
        assert_eq!(size(&h, Some(true)), Ok((4, 8)));
        h.room.github_sizing = true;
        assert_eq!(size(&h, None), Ok((4, 8)));
        assert_eq!(size(&h, Some(false)), Ok((2, 8)));
        assert!(size(&h, Some(true)).is_err());
        let custom = crate::spec::Spec { cpu: Some(1), ram_gb: Some(3), ..spec.clone() };
        let explicit = h.fit_job(&custom, Some(true)).unwrap();
        assert_eq!((explicit.cpu, explicit.ram_gb), (1, 3));
        h.room.job_memory_mb = 16384;
        assert_eq!(size(&h, Some(true)), Ok((4, 16)));
        assert!(!h.room.takes(h.fit_job(&spec, Some(true)).unwrap(), false));
        let note = |hosts: &[super::Host], spec| super::no_room("computers", hosts, spec, 1, Some(true), None);
        let generic = "No computer in computers had room for this job";
        assert_eq!(note(&[], &spec), generic);
        assert!(note(&[h.clone()], &spec).ends_with(": Mac is short of memory (12 GB left for jobs, 16 GB needed)"));
        // (A computer whose VMs give memory back: what such a job is counted at.)
        let mut growing = h.clone();
        (growing.room.grows, growing.room.memory_mb) = (true, 6000);
        assert!(note(&[growing.clone()], &spec).ends_with(": Mac is short of memory (5 GB left for jobs, 8 GB needed)"));
        // (Whose last runs used more than half: what they did, half again and 2 GB. It would fit at half.)
        growing.room.memory_mb = 9000;
        assert_eq!(super::short_of(&[growing.clone()], &spec, 1, Some(true), None), None);
        assert_eq!(super::short_of(&[growing.clone()], &spec, 1, Some(true), Some(6000)).as_deref(), Some("Mac is short of memory (8 GB left for jobs, 11 GB needed)"));
        // (Of a few computers, each; of many, none.)
        let mut busy = h.clone();
        (busy.machine.name, busy.room.cpus) = ("mini".into(), 1);
        assert_eq!(super::waits_for("computers", &[h.clone(), busy.clone()], &spec, 1, Some(true), None), "Mac is short of memory (12 GB left for jobs, 16 GB needed); mini is short of CPUs (1 left for jobs, 4 needed) and memory (12 GB left for jobs, 16 GB needed)");
        assert_eq!(super::waits_for("computers", &[h.clone(), busy.clone(), busy.clone(), busy], &spec, 1, Some(true), None), "computers has no computer with room for it now");
        // (Full of this CI's own jobs: busy with so many, those it was only just given among them, each once; and the
        // first thing there is too little of. Jobs of its that leave room for this one are no reason.)
        let with = |running: &[&str], given: &[&str], cpus: u32, memory_mb: u64, disk_gb: Option<u64>| {
            let mut h = h.clone();
            (h.running, h.given) = (running.iter().map(|n| n.to_string()).collect(), given.iter().map(|n| n.to_string()).collect());
            (h.room.cpus, h.room.memory_mb, h.room.disk_budget) = (cpus, memory_mb, disk_gb.map(|left_gb| super::DiskBudget { left_gb, macos_gb: 100 }));
            super::short_of(&[h], &spec, 1, Some(true), None)
        };
        for (running, given, cpus, memory_mb, disk_gb, said) in [
            (&["a", "b"][..], &[][..], 0, 4096, Some(2), Some("Mac is busy with 2 jobs (0 CPUs left for jobs, 4 needed)")),
            (&["a"][..], &["a"][..], 3, 65536, None, Some("Mac is busy with 1 job (3 CPUs left for jobs, 4 needed)")),
            (&["a"][..], &["b"][..], 4, 4096, None, Some("Mac is busy with 2 jobs (4 GB of memory left for jobs, 16 GB needed)")),
            (&[][..], &["a"][..], 4, 65536, Some(2), Some("Mac is busy with 1 job (2 GB of disk left for jobs, 20 GB needed)")),
            (&["a"][..], &[][..], 4, 65536, Some(60), None), (&[][..], &[][..], 0, 65536, None, Some("Mac is short of CPUs (0 left for jobs, 4 needed)")),
        ] { assert_eq!(with(running, given, cpus, memory_mb, disk_gb).as_deref(), said, "{running:?} {given:?}") }
        let mut available = h.clone();
        available.room.memory_mb = 16384;
        assert_eq!(note(&[available.clone()], &spec), generic);
        assert_eq!(note(&[h.clone(), available.clone()], &spec), generic);
        available.room.disk_budget = Some(super::DiskBudget { left_gb: 10, macos_gb: 100 });
        assert!(note(&[available.clone()], &spec).ends_with(": Mac is short of disk (10 GB left for jobs, 20 GB needed)"));
        available.room.macos_jobs = Some(1);
        let mac_job = crate::spec::Spec { os: Some("macos".into()), ..spec.clone() };
        assert!(note(&[available.clone()], &mac_job).ends_with(": Mac is short of disk (10 GB left for jobs, 100 GB needed)"));
        // (Busy, a macOS job is told of the room its own disk needs.)
        let mut at_work = available.clone();
        at_work.given = vec!["a".into()];
        assert!(note(&[at_work], &mac_job).ends_with(": Mac is busy with 1 job (10 GB of disk left for jobs, 100 GB needed)"));
        // (With no slot at all for a reason of its own, that one; of macOS jobs alone, to those.)
        let said = |notes: &[&str], jobs: u32, spec: &crate::spec::Spec| {
            let mut h = available.clone();
            (h.room.notes, h.room.jobs, h.room.macos_jobs) = (notes.iter().map(|n| n.to_string()).collect(), jobs, Some(0));
            super::no_room("computers", &[h], spec, 1, Some(true), None)
        };
        // (Nothing to start from yet, as when it was just started; and an image that has to wait, with why.)
        let mut starting = available.clone();
        (starting.room.linux_jobs, starting.making) = (Some(0), [("image".to_string(), "Pulling".to_string())].into());
        assert_eq!(note(&[starting], &spec), format!("{generic}: Mac is making the image its jobs start from"));
        let mut makes = h.clone();
        (makes.room.memory_mb, makes.room.own_images) = (65536, vec!["ubuntu-26.04".into(), "macos-26".into(), "macos-27".into()]);
        (makes.room.macos_jobs, makes.room.xcodes) = (Some(1), vec!["26.3".into(), "27.3".into()]);
        let of = |label: &str| crate::spec::Spec { folder: label.ends_with("image=ios"), ..crate::spec::Spec::parse(label, "superci").unwrap().unwrap() };
        for (wait, label, waits) in [
            (&[][..], "superci/arch=arm64/image=ios", None), (&[("ubuntu-26.04", 7)][..], "superci/arch=arm64/image=ios", Some(7)), (&[("ubuntu-26.04", 7)][..], "superci/arch=arm64", None), (&[("macos-26", 60)][..], "superci/arch=arm64/image=ios", None),
            // Any macOS will do until its file says which; one of SuperCI's own is on its own.
            (&[("macos-26", 60)][..], "superci/os=macos/image=ios", None), (&[("macos-26", 60), ("macos-27", 9)][..], "superci/os=macos/image=ios", Some(9)),
            (&[("macos-26", 60)][..], "superci/image=xcode-26.3", Some(60)), (&[("macos-26", 60)][..], "superci/image=xcode-27.3", None), (&[("macos-26", 60)][..], "superci/os=macos", None),
        ] {
            let mut h = makes.clone();
            h.room.images_wait = wait.iter().map(|(n, gb)| (n.to_string(), *gb)).collect();
            assert_eq!(h.waits(&of(label)), waits, "{label} {wait:?}");
            assert!(h.fit_job(&of(label), Some(true)).is_ok(), "{label}: {:?}", h.fit_job(&of(label), Some(true)));
            assert_eq!(super::promise(&mut [h.clone()], &of(label), 1, Some(true), &[]), waits.is_none(), "{label} {wait:?}");
            if waits.is_some() { assert!(super::no_room("computers", &[h], &of(label), 1, Some(true), None).contains(" GB more for an image, on its disk"), "{label}") }
        }
        // (How much is missing moves as a disk does: what is kept stands till another image has to wait.)
        let mut kept = makes.room.clone();
        (kept.grows, kept.images_wait) = (true, [("macos-26".to_string(), 60)].into());
        assert!(kept.stands(&super::Room { images_wait: [("macos-26".to_string(), 41)].into(), ..kept.clone() }) && !kept.stands(&super::Room { images_wait: Default::default(), ..kept.clone() }));
        let short = "No further jobs while this Mac is short of memory.";
        assert_eq!(said(&["The image is old.", short], 0, &spec), format!("{generic}: Mac: No further jobs while this Mac is short of memory"));
        assert!(said(&["No macOS jobs: the disk of one is large."], 1, &mac_job).ends_with(": No macOS jobs: the disk of one is large"));
        assert!(said(&["No macOS jobs: the disk of one is large."], 0, &spec).ends_with(": Mac is short of disk (10 GB left for jobs, 20 GB needed)"));
        assert!(said(&["No Linux jobs: ghcr.io is down."], 0, &spec).ends_with(": Mac: No Linux jobs: ghcr.io is down"));
        let portable = crate::spec::Spec::parse("superci/arch=arm64/image=ubuntu26/disk=20", "superci").unwrap().unwrap();
        let mut vm = h.clone();
        vm.room.images = Some(vec!["ubuntu26".into()]);
        assert_eq!(vm.fit_job(&portable, Some(true)).unwrap().disk_gb, 20);
        // (Counted at 14 GB and growing to 60: a job that asks for none is promised 14, one may ask for up to 60, and
        // what it asks for is counted whole.)
        let mut growing = vm.clone();
        (growing.room.job_disk_gb, growing.room.disk_most_gb, growing.room.disk_budget) = (14, Some(60), Some(super::DiskBudget { left_gb: 50, macos_gb: 100 }));
        let of = |label: &str| growing.fit_job(&crate::spec::Spec::parse(label, "superci").unwrap().unwrap(), Some(true)).map(|s| (s.disk_gb, growing.room.disk_budget.unwrap().after(s, false).is_some()));
        assert_eq!((of("superci/arch=arm64"), of("superci/arch=arm64/disk=40"), of("superci/arch=arm64/disk=60")), (Ok((14, true)), Ok((40, true)), Ok((60, false))));
        assert_eq!(of("superci/arch=arm64/disk=61"), Err("at most 60 GB disk".into()));
        vm.room.job_disk_gb = 19;
        assert!(vm.fit_job(&portable, Some(true)).is_err());
        h.room.job_cpus = 3;
        assert!(size(&h, Some(true)).is_err());
        h.room.job_cpus = 1;
        assert!(size(&h, Some(false)).is_err());

        // The reason for falling back should come from the matching computer.
        let mac = crate::spec::Spec::parse("superci/os=macos/cpu=4", "superci").unwrap().unwrap();
        let mut linux = h.clone();
        linux.room.job_cpus = 4;
        h.room.macos_jobs = Some(1);
        let mut intel = h.clone();
        intel.machine.arch = "x64".into();
        intel.room.job_cpus = 4;
        assert_eq!(super::fit(&[linux.clone(), intel, h.clone()], &mac, 2, Some(true)).unwrap_err(),
            (false, "runs at most 1 CPU".into()));
        // A Mac that could run it is off, and another computer is on: it waits for the Mac. On again, it is given it; one
        // off that could not run it either, never.
        let small = h.clone();
        h.room.job_cpus = 4;
        let on_at = |h: &super::Host, ms: u64| super::Host { last_ms: ms, ..h.clone() };
        let now = 10 * super::ON_MS;
        assert_eq!(super::fit(&[on_at(&linux, now), on_at(&h, 0)], &mac, now, Some(true)).unwrap_err(), (true, "has no computer on that could run it".into()));
        assert!(super::fit(&[on_at(&linux, now), on_at(&h, now)], &mac, now, Some(true)).is_ok());
        assert!(!super::fit(&[on_at(&linux, now), on_at(&small, 0)], &mac, now, Some(true)).unwrap_err().0);
    }

    /// Each time limit ends where it says: a computer on for a minute after it was heard from, a join's code ten
    /// minutes, an offer not taken 15 s; a machine's name read without the spaces around it; a job taken from its own
    /// kind's slots only.
    /// A job asking for nested virtualisation goes to a computer that says its jobs have it, for its own
    /// architecture only (a Mac's x64 jobs are Rosetta in an arm64 VM); one that does not say it (an earlier
    /// version) takes none.
    #[test]
    fn nested_virtualization_goes_to_computers_that_say_they_have_it() {
        let host = |nested: bool| -> super::Host { serde_json::from_value(serde_json::json!({
            "id": "h1", "runner": "computers", "machine": { "name": "Mac", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 32768, "version": "0.25.2" },
            "key_hash": "", "by": "", "joined_ms": 1, "last_ms": 1_000,
            "room": { "jobs": 2, "cpus": 12, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 20, "x64": true, "nested_virt": nested }
        })).unwrap() };
        let spec = |label: &str| crate::spec::Spec::parse(label, "superci").unwrap().unwrap();
        assert!(host(true).fit_job(&spec("superci/arch=arm64/nested-virt=true"), None).is_ok());
        assert_eq!(host(true).fit_job(&spec("superci/arch=x64/nested-virt=true"), None).unwrap_err(), "no nested virtualization for x64 jobs");
        assert_eq!(host(false).fit_job(&spec("superci/arch=arm64/nested-virt=true"), None).unwrap_err(), "no nested virtualization (nested-virt=true)");
        assert!(host(false).fit_job(&spec("superci/arch=x64"), None).is_ok());
        assert!(!serde_json::to_value(host(false).room).unwrap().as_object().unwrap().contains_key("nested_virt"));
    }

    #[test]
    fn each_limit_ends_at_its_time_and_a_job_takes_its_own_kinds_slot() {
        use futures::executor::block_on;
        let machine = serde_json::json!({ "name": " Mac ", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 16384, "version": "0.25.0" });
        assert_eq!(super::Machine::of(&machine).unwrap().name, "Mac");
        // (Each system superci-host runs on, and no other.)
        let of = |os: &str| super::Machine::of(&serde_json::json!({ "name": "PC", "os": os, "arch": "x64", "cpus": 16, "memory_mb": 32768, "version": "0.33.1" })).map(|m| m.os);
        assert_eq!(["macos", "linux", "windows", "freebsd"].map(of), [Some("macos".into()), Some("linux".into()), Some("windows".into()), None]);
        // (A Windows computer runs Linux jobs, and no others.)
        let pc: super::Host = serde_json::from_value(serde_json::json!({
            "id": "h2", "runner": "computers", "machine": { "name": "PC", "os": "windows", "arch": "x64", "cpus": 16, "memory_mb": 32768, "version": "0.33.1" }, "key_hash": "", "by": "", "joined_ms": 1, "last_ms": 1_000,
            "room": { "jobs": 3, "cpus": 16, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 20 }
        })).unwrap();
        assert_eq!((pc.capacity().os, pc.capacity().arch), (vec!["linux".to_string()], vec!["x64".to_string()]));
        // (Codes drawn from every letter: 2,000 of them leave one out by a chance under 1 in 10^40.)
        let drawn: std::collections::BTreeSet<char> = (0..250).flat_map(|_| super::new_code().chars().collect::<Vec<_>>()).filter(|c| c.is_ascii_alphabetic()).collect();
        assert_eq!(drawn.len(), super::CODE_LETTERS.len());
        let h: super::Host = serde_json::from_value(serde_json::json!({
            "id": "h1", "runner": "computers", "machine": machine, "key_hash": "", "by": "", "joined_ms": 1, "last_ms": 1_000,
            "room": { "jobs": 3, "cpus": 12, "memory_mb": 16384, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 20, "macos_jobs": 2, "linux_jobs": 2 }
        })).unwrap();
        assert_eq!((h.on(1_000 + 60_000 - 1), h.on(1_000 + 60_000)), (true, false));
        let size = super::Size { cpu: 4, ram_gb: 8, disk_gb: 20, gpu: None };
        let (mac, linux) = (h.room.less_mb(size, true, 8192), h.room.less_mb(size, false, 8192));
        assert_eq!(((mac.macos_jobs, mac.linux_jobs), (linux.macos_jobs, linux.linux_jobs)), ((Some(1), Some(2)), (Some(2), Some(1))));
        let store = Mem::default();
        let code = super::new_code();
        let join = super::Join { code: code.clone(), device_hash: String::new(), machine: super::Machine::of(&machine).unwrap(), at_ms: 1_000, approved: None, from: String::new() };
        store.0.borrow_mut().insert(format!("hjoin:{code}"), serde_json::to_string(&join).unwrap());
        let until = 1_000 + 10 * 60_000;
        assert_eq!((block_on(super::waiting(&store, until - 1)).unwrap().len(), block_on(super::waiting(&store, until)).unwrap().len()), (1, 0));
        let approve = |now| block_on(super::approve(&store, now, serde_json::json!({ "code": code, "runner": "computers" }).to_string().as_bytes(), "me", &["computers".into()])).unwrap().status;
        assert_eq!(approve(until), 404);
        assert_eq!(approve(until - 1), 200);
        let offer = super::Offer { name: "m".into(), job: "job:1".into(), work: serde_json::json!({}), cpu: 4, ram_gb: 8, disk_gb: 20, at_ms: 1_000, taken_ms: None, stop: false, counted_mb: 8192 };
        store.0.borrow_mut().insert("host:h1".into(), serde_json::to_string(&super::Host { last_ms: 10_000, ..h.clone() }).unwrap());
        store.0.borrow_mut().insert(super::work_key("h1", "m"), serde_json::to_string(&offer).unwrap());
        let standing = |now| block_on(super::standing(&store, now, "h1/m")).unwrap();
        assert_eq!((standing(1_000 + 15_000 - 1), standing(1_000 + 15_000)), (super::Standing::Fine, super::Standing::NotRun));
    }

    #[test]
    fn setup_says_the_computers_name_and_the_size() {
        let size = super::Size { cpu: 4, ram_gb: 16, disk_gb: 60, gpu: None };
        let script = "#!/bin/bash\nrun\n";
        let linux = super::with_setup_info(script, "MacBook Pro (8)", size, false);
        assert!(linux.contains("root=/home/runner; machine='MacBook Pro (8), 4 CPU, 16 GB'") && linux.ends_with("\nrun\n"));
        assert!(super::with_setup_info(script, "Mac", size, true).contains("root=/Users/runner/actions-runner;"));
        // (What would end the shell's quotes or the log's JSON left out; none left: said as "your computer".)
        assert!(super::with_setup_info(script, "Dom's \"box\"\\ büro_1+@x", size, false).contains("machine='Doms box büro_1+@x, 4 CPU"));
        assert!(super::with_setup_info(script, " '\"\\ ", size, false).contains("machine='your computer, 4 CPU"));
    }

    #[test]
    fn a_mac_that_runs_x64_jobs_by_rosetta_takes_them_and_one_that_does_not_never_does() {
        let mut mac: super::Host = serde_json::from_value(serde_json::json!({
            "id": "h1", "runner": "computers", "machine": { "name": "Mac", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 32768, "version": "0.24.1" },
            "key_hash": "", "by": "", "joined_ms": 1, "last_ms": 1, "room": { "jobs": 2, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "images": ["ubuntu26"] }
        })).unwrap();
        // (A plain Linux job is x64, as GitHub's ubuntu-latest.)
        let x64 = crate::spec::Spec::parse("superci", "superci").unwrap().unwrap();
        let arm = crate::spec::Spec::parse("superci/arch=arm64", "superci").unwrap().unwrap();
        assert_eq!(x64.arch(), "x64");
        assert!(super::fit(&[mac.clone()], &x64, 2, Some(true)).is_err() && super::fit(&[mac.clone()], &arm, 2, Some(true)).is_ok());
        mac.room.x64 = true;
        assert_eq!(mac.capacity().arch, ["arm64", "x64"]);
        assert!(super::fit(&[mac.clone()], &x64, 2, Some(true)).is_ok() && super::fit(&[mac.clone()], &arm, 2, Some(true)).is_ok());
        // (Said by the computer, read back as it said it; an x64 computer says nothing more.)
        let room: super::Room = serde_json::from_value(serde_json::json!({ "jobs": 1, "cpus": 4, "memory_mb": 8192, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 60, "x64": true })).unwrap();
        assert!(room.x64);
        let mut intel = mac.clone();
        intel.machine.arch = "x64".into();
        assert_eq!(intel.capacity().arch, ["x64"]);
    }

    #[test]
    fn only_a_finishing_host_can_delay_fallback_and_only_comparable_jobs_guide_placement() {
        use futures::executor::block_on;
        use crate::plane::Job;
        let store = Mem::default();
        let now = 100_000;
        assert_eq!(super::wait_left_ms(now, now), 3000);
        assert_eq!(super::wait_left_ms(now, now - 2999), 1);
        assert_eq!(super::wait_left_ms(now, now - 3000), 0);
        assert_eq!(super::wait_left_ms(now, now - 3001), 0);
        let spec = crate::spec::Spec::parse("superci/arch=arm64", "superci").unwrap().unwrap();
        let mut host: super::Host = serde_json::from_value(serde_json::json!({ "id":"a","runner":"computers","machine":{"name":"A","os":"macos","arch":"arm64","cpus":8,"memory_mb":16384,"version":"0.23.5"},
            "key_hash":"","by":"","joined_ms":1,"last_ms":now,"running":["old"],"room":{"jobs":0,"cpus":4,"memory_mb":16384,"job_cpus":4,"job_memory_mb":16384,"job_disk_gb":20}
        })).unwrap();
        let finishing = |h: &super::Host| block_on(super::finishing(&store, std::slice::from_ref(h), &spec, now, Some(true))).unwrap();
        assert!(!block_on(super::finishing(&store, &[], &spec, now, Some(true))).unwrap());
        assert!(!finishing(&host));
        store.0.borrow_mut().insert("hwork:a:old".into(), serde_json::json!({"name":"old","job":"job:1","work":{},"cpu":4,"ram_gb":16,"disk_gb":20,"at_ms":1,"taken_ms":2,"stop":true,"counted_mb":16384}).to_string());
        assert!(finishing(&host));
        host.making.insert("image".into(), "downloading".into());
        assert!(!finishing(&host));
        host.making.clear();
        host.last_ms -= 6000;
        assert!(finishing(&host));
        host.last_ms -= 1;
        assert!(!finishing(&host));
        // (A Mac whose VMs give memory back: its record is half a minute older at most while it asks.)
        host.room.grows = true;
        host.last_ms = now - 36_000;
        assert!(finishing(&host));
        host.last_ms -= 1;
        assert!(!finishing(&host));
        host.room.grows = false;
        host.last_ms = now;
        host.room.jobs = 1;
        assert!(!finishing(&host));
        store.0.borrow_mut().insert("host:a".into(), crate::io::json(&host));
        host.id = "b".into();
        host.room.jobs = 2;
        store.0.borrow_mut().insert("host:b".into(), crate::io::json(&host));
        let j = Job { repo: "org/repo".into(), workflow:"Test".into(), name:"build".into(), label:"superci".into(), ..Job::default() };
        let sample = |id: &str, end| Job { computer: Some(id.into()), machine_id: Some(format!("{id}/runner")), launched_ms: Some(10), ended_ms: Some(end), conclusion: Some("success".into()), ..j.clone() };
        let times = super::durations(&j, &[sample("a",30),sample("a",20),sample("b",60),sample("b",70),sample("c",20),
            sample("a",10), Job { ran:Some(2), ..sample("a",200) }, Job { computer:None, ..sample("a",200) },
            Job { label:"large".into(), ..sample("a",200) }, Job { machine_id:None, ..sample("a",200) },
            Job { name:"test".into(), ..sample("a",200) }, Job { workflow:"Coverage".into(), ..sample("a",200) },
            Job { repo:"other/repo".into(), ..sample("a",200) }, Job { conclusion:Some("failure".into()), ..sample("a",300) }]);
        assert_eq!(times, [("a".into(),15),("b".into(),55)].into());
        let cold = block_on(super::offer(&store, now, "computers", &spec, "cold", "job:1", serde_json::json!({}), Some(true), &[("a".into(), 15)].into(), None)).unwrap().unwrap();
        assert_eq!(cold.0, "b");
        store.0.borrow_mut().insert("host:b".into(), crate::io::json(&host));
        let chosen = block_on(super::offer(&store, now, "computers", &spec, "new", "job:2", serde_json::json!({}), Some(true), &times, None)).unwrap().unwrap();
        assert_eq!(chosen.0, "a");
    }

    /// A run's jobs come at once: one whose room on a computer another took a moment before is offered there again,
    /// a few times, before it goes on to the next row; a computer with no room left, none.
    #[test]
    fn a_job_whose_room_another_took_at_once_is_offered_again() {
        let now = 1_790_000_000_000u64;
        let host = serde_json::json!({ "id": "h1", "runner": "computers", "machine": { "name": "MacBook Pro", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 36_864, "version": "0.23.3" },
            "key_hash": "", "by": "", "joined_ms": now, "last_ms": now, "room": { "jobs": 3, "cpus": 12, "memory_mb": 24_576, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 20 } });
        let spec = crate::spec::Spec::parse("superci/arch=arm64", "superci").unwrap().unwrap();
        let offer = |store: &Mem, name: &str| futures::executor::block_on(super::offer(store, now, "computers", &spec, name, "job:1", serde_json::json!({}), None, &Default::default(), None)).unwrap();
        let store = Mem::default();
        store.0.borrow_mut().insert("host:h1".into(), host.to_string());
        // Two swaps lost (two other jobs took its room): the third try takes the last of it.
        store.1.set(2);
        assert_eq!(offer(&store, "r1").map(|(h, m, _)| (h, m)), Some(("h1".into(), "MacBook Pro".into())));
        let left: super::Host = serde_json::from_str(&store.0.borrow()["host:h1"]).unwrap();
        assert_eq!(left.room.jobs, 0);
        // None left: the next row.
        assert_eq!(offer(&store, "r2"), None);
        // Lost every time: the next row too, after its tries.
        store.0.borrow_mut().insert("host:h1".into(), serde_json::json!({ "room": { "jobs": 99, "cpus": 12, "memory_mb": 24_576, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 20 } }).as_object().unwrap().iter().fold(host.clone(), |mut h, (k, v)| { h[k] = v.clone(); h }).to_string());
        store.1.set(99);
        assert_eq!(offer(&store, "r3"), None);
        assert_eq!(store.1.get(), 99 - super::OFFER_TRIES as u32);
    }

    /// A Mac's memory moves at nearly every ask while a job runs: its record is written at once when it has less than
    /// kept, or a GB more, where a further job could use it, else twice a minute; never kept with more than it said.
    #[test]
    fn a_macs_memory_moving_while_a_job_runs_is_written_only_where_it_could_decide_a_job() {
        use futures::executor::block_on;
        const T: u64 = 1_790_000_000_000;
        let key = format!("{}x", super::KEY_PREFIX);
        let hash = crate::crypto::sha256_hex(key.as_bytes());
        let room = |jobs: u32, memory_mb: u64, grows: bool| serde_json::json!({ "jobs": jobs, "cpus": 8, "memory_mb": memory_mb, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 20, "free_disk_gb": 90, "grows": grows });
        // A computer whose record holds `kept`, written at `T`; then it asks, saying `said`, `after` ms later: whether its
        // record was written, and the memory kept then.
        let joined = |kept: &serde_json::Value| {
            let store = Mem::default();
            store.0.borrow_mut().insert(format!("hkey:{hash}"), "h1".into());
            store.0.borrow_mut().insert("host:h1".into(), serde_json::json!({ "id": "h1", "runner": "computers", "machine": { "name": "Mac", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 32768, "version": "0.28.0" },
                "key_hash": hash, "by": "", "joined_ms": 1, "last_ms": T, "room": kept, "running": ["r1"] }).to_string());
            store.0.borrow_mut().insert("hwork:h1:r1".into(), serde_json::json!({ "name": "r1", "job": "job:1", "work": {}, "cpu": 4, "ram_gb": 8, "disk_gb": 20, "at_ms": 1, "taken_ms": 2, "counted_mb": 4096 }).to_string());
            store
        };
        let ask = |store: &Mem, after: u64, said: &serde_json::Value| {
            let body = serde_json::json!({ "room": said, "running": ["r1"] }).to_string();
            assert_eq!(block_on(super::hello(store, T + after, &key, body.as_bytes())).unwrap().status, 200);
            let h: super::Host = serde_json::from_str(&store.0.borrow()["host:h1"]).unwrap();
            (h.last_ms == T + after, h.room.memory_mb)
        };
        let once = |kept: serde_json::Value, after: u64, said: serde_json::Value| ask(&joined(&kept), after, &said);
        // A slot free, and less memory than a job may ask for: less is written at once, a little more is not, a GB is.
        assert_eq!(once(room(1, 6000, true), 3000, room(1, 5999, true)), (true, 5999));
        assert_eq!(once(room(1, 6000, true), 3000, room(1, 6000, true)), (false, 6000));
        assert_eq!(once(room(1, 6000, true), 3000, room(1, 7023, true)), (false, 6000));
        assert_eq!(once(room(1, 6000, true), 3000, room(1, 7024, true)), (true, 7024));
        // (The little more, at the regular write.)
        assert_eq!(once(room(1, 6000, true), 29_999, room(1, 6001, true)), (false, 6000));
        assert_eq!(once(room(1, 6000, true), 30_000, room(1, 6001, true)), (true, 6001));
        // More than its free slots could use, before and after: it decides nothing. Less than that now: written.
        assert_eq!(once(room(1, 20_000, true), 3000, room(1, 8192, true)), (false, 20_000));
        assert_eq!(once(room(1, 20_000, true), 3000, room(1, 8191, true)), (true, 8191));
        assert_eq!(once(room(2, 20_000, true), 3000, room(2, 16_383, true)), (true, 16_383));
        // No slot free: no job is offered whatever its memory; once one is free, all of its room is written.
        assert_eq!(once(room(0, 9000, true), 3000, room(0, 100, true)), (false, 9000));
        assert_eq!(once(room(0, 9000, true), 3000, room(1, 100, true)), (true, 100));
        // Its free disk is only shown: it waits. Anything else said of its room is written at once.
        let with = |k: &str, v: serde_json::Value| { let mut r = room(1, 6000, true); r[k] = v; r };
        assert_eq!(once(room(1, 6000, true), 3000, with("free_disk_gb", 89.into())), (false, 6000));
        for (k, v) in [("cpus", serde_json::json!(4)), ("notes", serde_json::json!(["Paused on this computer: no further jobs."])), ("disk_budget", serde_json::json!({ "left_gb": 60, "macos_gb": 100 })), ("x64", serde_json::json!(true))] {
            assert!(once(room(1, 6000, true), 3000, with(k, v)).0, "{k}");
        }
        // A computer whose VMs keep all they are given: any change of its room, as before.
        assert_eq!(once(room(1, 6000, false), 3000, room(1, 6000, false)), (false, 6000));
        assert_eq!(once(room(1, 6000, false), 3000, room(1, 6001, false)), (true, 6001));

        // Five minutes of a job, asking every 3 s, its VM's memory up and down each time: with no slot free, or with more
        // than a job may ask for, its record is written twice a minute; before, at each of the 100 asks.
        let writes = |jobs: u32, least: u64, swing: u64| {
            let store = joined(&room(jobs, least, true));
            (1..=100u64).filter(|i| {
                let said = least + i * 1777 % swing;
                let (written, kept) = ask(&store, i * 3000, &room(jobs, said, true));
                assert!(jobs == 0 || kept <= said || said >= 8192, "kept {kept}, said {said}");
                written
            }).count()
        };
        assert_eq!((writes(0, 1000, 5000), writes(1, 8192, 5000)), (10, 10));
        // (With less than that, more often: at each new low too.)
        assert_eq!(writes(1, 1000, 500), 12);
    }

    /// A job offered on a Mac's kept room is taken only if it fits the room the Mac says as it asks.
    #[test]
    fn a_job_is_taken_by_the_room_said_with_the_ask_not_the_room_kept() {
        use futures::executor::block_on;
        const T: u64 = 1_790_000_000_000;
        let key = format!("{}x", super::KEY_PREFIX);
        let hash = crate::crypto::sha256_hex(key.as_bytes());
        let spec = crate::spec::Spec::parse("superci/arch=arm64", "superci").unwrap().unwrap();
        for (memory_mb, taken) in [(4096u64, 1), (4095, 0)] {
            let store = Mem::default();
            let room = |memory_mb: u64| serde_json::json!({ "jobs": 1, "cpus": 8, "memory_mb": memory_mb, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 20, "grows": true });
            let host: super::Host = serde_json::from_value(serde_json::json!({ "id": "h1", "runner": "computers", "machine": { "name": "Mac", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 32768, "version": "0.28.0" },
                "key_hash": hash, "by": "", "joined_ms": 1, "last_ms": T, "room": room(6000) })).unwrap();
            store.0.borrow_mut().insert(format!("hkey:{hash}"), "h1".into());
            store.0.borrow_mut().insert("host:h1".into(), crate::io::json(&host));
            // (Its runs never said: counted at half its 8 GB.)
            assert!(block_on(super::offer(&store, T, "computers", &spec, "r1", "job:1", serde_json::json!({}), None, &BTreeMap::new(), None)).unwrap().is_some());
            let said = block_on(super::hello(&store, T + 3000, &key, serde_json::json!({ "room": room(memory_mb), "running": [] }).to_string().as_bytes())).unwrap();
            let said: serde_json::Value = serde_json::from_slice(&said.body).unwrap();
            assert_eq!(said["work"].as_array().map(Vec::len), Some(taken), "{memory_mb}: {said}");
        }
    }

    #[test]
    fn jobs_waiting_for_off_computers_are_counted_by_runner() {
        let reasons = ["waiting: office has none of its computers on", "waiting: aws runs 2 at once; lab has none of its computers on", "waiting: office has no computers yet", "it failed: office has none of its computers on", "waiting: office has none of its computers on"];
        let n = super::waiting_for_off(reasons.into_iter().map(str::to_string));
        assert_eq!(n.into_iter().collect::<Vec<_>>(), [("lab".to_string(), 1), ("office".to_string(), 2)]);
    }
}
