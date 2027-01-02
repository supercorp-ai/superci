//! What SuperCI's apps for Linux and Windows know of superci-host, as SuperCI for Mac knows it (its Swift, in
//! apps/mac, is the original; each part here says which): the folder the host keeps its key and status in, what it
//! says there (`status.json`, `joining.json`), the settings the app gives it as `serve`'s flags, the jobs it ran (their
//! consoles), and the app's words for each. The Linux app links this; the Windows app reads it as JSON from
//! `superci-host app`.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub mod api;
pub mod host;
pub mod lifecycle;
pub mod log;
pub mod recent;
pub mod standing;
pub mod view;
pub use lifecycle::{HostService, Launch, Quit};
pub use recent::{Outcome, RecentJob};
pub use standing::{Look, Now, Tone};

/// A computer's CPUs and memory (GB).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resources { pub cpus: u32, pub memory_gb: u32 }

/// GitHub's standard Linux runner: for a public repository's jobs, or a private one's.
pub fn github_size(public_repo: bool) -> Resources { if public_repo { Resources { cpus: 4, memory_gb: 16 } } else { Resources { cpus: 2, memory_gb: 8 } } }

impl Resources {
    fn fits(self, job: Resources) -> bool { self.cpus >= job.cpus && self.memory_gb >= job.memory_gb }

    /// What the app gives jobs at first: half of it (one CPU and 2 GB at least), and no less than one job of GitHub's size
    /// takes, where this computer has that and some for itself. (A PC says a little less memory than it was sold with, 15 GB
    /// for 16: at half of that, 7, none of a private repository's jobs would ever come, as they take 8. A Mac says all 16:
    /// Host.swift's is half and no more.)
    pub fn at_first(self) -> Resources {
        let half = Resources { cpus: (self.cpus / 2).max(1), memory_gb: (self.memory_gb / 2).max(2) };
        [(Resources { cpus: 3, memory_gb: 12 }, false), (Resources { cpus: 6, memory_gb: 28 }, true)].into_iter().filter(|(least, _)| self.fits(*least))
            .map(|(_, public_repo)| github_size(public_repo)).fold(half, |r, job| Resources { cpus: r.cpus.max(job.cpus), memory_gb: r.memory_gb.max(job.memory_gb) })
    }
}

/// How many jobs fit (Host.swift's `Capacity`; `Host::capacity` in crates/core/src/hosts.rs counts them so too).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capacity {
    pub slots: u32,
    pub available: Resources,
    pub per_job: Resources,
    /// Whether its Linux VMs give back the memory their jobs don't use: then a job is counted at half the memory it
    /// gets, as the control plane counts one whose runs never said their peak.
    pub grows: bool,
}

impl Capacity {
    fn counted(&self, memory_gb: u32) -> u32 { if self.grows { (memory_gb / 2).max(1) } else { memory_gb } }

    /// The size a job with no size asked for gets: GitHub's standard runner's, within what each job may have.
    pub fn standard(&self) -> Resources { Resources { cpus: self.per_job.cpus.min(4), memory_gb: self.per_job.memory_gb.min(16) } }

    /// Jobs of the standard size at once (never the budget divided among all slots).
    pub fn jobs(&self) -> u32 {
        let s = self.standard();
        if s.cpus == 0 || s.memory_gb == 0 { return 0 }
        self.slots.min(self.available.cpus / s.cpus).min(self.available.memory_gb / self.counted(s.memory_gb))
    }

    /// Jobs of GitHub's size at once: a public repository's (4 CPUs, 16 GB) or a private one's (2 CPUs, 8 GB).
    pub fn github_jobs(&self, public_repo: bool) -> u32 {
        let job = github_size(public_repo);
        if !self.per_job.fits(job) { return 0 }
        self.slots.min(self.available.cpus / job.cpus).min(self.available.memory_gb / self.counted(job.memory_gb))
    }

    /// The same by the cores and memory alone: what there would be room for with nothing else in the way.
    pub fn room_for(&self, public_repo: bool) -> u32 {
        let job = github_size(public_repo);
        if self.available.memory_gb < job.memory_gb { return 0 }
        (self.available.cpus / job.cpus).min(self.available.memory_gb / self.counted(job.memory_gb))
    }

    /// The most all jobs may take at once, each at its largest.
    pub fn peak(&self) -> Resources {
        Resources { cpus: self.available.cpus.min(self.slots * self.per_job.cpus), memory_gb: self.available.memory_gb.min(self.slots * self.per_job.memory_gb) }
    }
}

/// A job running here, as the host's status says it.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Job {
    pub name: String,
    /// Its CI's runner of computers.
    pub runner: Option<String>,
    pub os: String,
    pub cpu: u32,
    pub memory_mb: u64,
    pub repo: Option<String>,
    pub title: Option<String>,
    pub started_ms: Option<u64>,
    /// The folder its steps' lines come to as it runs (a host that keeps them).
    #[serde(default)]
    pub steps: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_image: Option<OwnImage>,
}

impl Job {
    /// Its image, while that is being made: "Making api · line 2 of 4".
    pub fn making(&self) -> Option<String> {
        let i = self.own_image.as_ref().filter(|i| i.state == "making")?;
        let p = i.progress.clone().unwrap_or_default();
        let name = p.image.filter(|n| !n.is_empty()).or_else(|| i.image.clone()).unwrap_or_else(|| "its image".into());
        // (Before its first line: what it is made on, as macOS downloaded from Apple.)
        let said = p.said.as_deref().unwrap_or_default().trim_end_matches('.');
        Some(match (p.line, p.of) { (Some(line), Some(of)) if of > 0 => format!("Making {name} · line {line} of {of}"), _ if !said.is_empty() => format!("Making {name} · {said}"), _ => format!("Making {name}") })
    }
}

/// How a job's image stands here: the image its label names, and the one being made for it (itself, or one it is on).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct OwnImage { pub state: String, #[serde(default)] pub image: Option<String>, #[serde(default)] pub progress: Option<Line> }

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Line { #[serde(default)] pub image: Option<String>, #[serde(default)] pub line: Option<u32>, #[serde(default)] pub of: Option<u32>, #[serde(default)] pub said: Option<String> }

/// An image being made, made, or not made (why).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Making { pub state: String, pub said: Option<String> }

impl Making {
    /// How far it is, from the host's words, and those said short (Host.swift's `ImageProgress`).
    pub fn progress(&self) -> (Option<f64>, String) {
        let said = self.said.as_deref().unwrap_or_default().trim();
        if let (Some(layer), Some(of)) = (number_after(said, "layer ", " of "), number_after(said, " of ", "").filter(|n| *n > 0)) {
            // ("layer 3 of 16, 86 of 172 MB": and how far that layer is.)
            let part = said.split_once(", ").and_then(|(_, rest)| { let (got, _) = rest.split_once(' ')?; Some((got.parse::<f64>().ok()?, number_after(rest, " of ", " MB").filter(|n| *n > 0)? as f64)) }).map_or(0.0, |(a, b)| (a / b).min(1.0));
            return (Some(((layer.saturating_sub(1) as f64 + part) / of as f64).min(1.0)), format!("Downloading the image · layer {layer} of {of}"));
        }
        (None, if said.is_empty() { "Preparing the image…".into() } else { said.into() })
    }
}

/// The room the host has for jobs now (Host.swift's `Room`).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Room {
    pub jobs: u32,
    pub linux_jobs: Option<u32>,
    pub macos_jobs: Option<u32>,
    pub cpus: u32,
    pub memory_mb: u64,
    pub job_cpus: u32,
    pub job_memory_mb: u64,
    pub github_sizing: Option<bool>,
    pub grows: Option<bool>,
    pub free_disk_gb: Option<u64>,
    pub notes: Option<Vec<String>>,
}

impl Room {
    // (The host has taken running VMs, free disk and the slot limit into account already.)
    fn capacity(&self, grows: bool) -> Capacity {
        Capacity { slots: self.jobs, available: Resources { cpus: self.cpus, memory_gb: (self.memory_mb / 1024) as u32 },
            per_job: Resources { cpus: self.job_cpus, memory_gb: (self.job_memory_mb / 1024) as u32 }, grows }
    }
    /// Linux jobs it can take now.
    pub fn linux_count(&self) -> u32 { self.linux_jobs.unwrap_or(self.jobs).min(self.capacity(self.grows == Some(true)).jobs()) }
    /// Jobs of GitHub's size it can take now.
    pub fn github_count(&self, public_repo: bool) -> u32 { self.linux_jobs.unwrap_or(self.jobs).min(self.capacity(self.grows == Some(true)).github_jobs(public_repo)) }
    /// macOS jobs it can take now (a macOS VM keeps all it is given).
    pub fn mac_count(&self) -> Option<u32> { self.macos_jobs.map(|m| m.min(self.capacity(false).jobs())) }
}

/// A CI this computer joined: its control plane, this computer's id and runner there, whether it answers, and, from one
/// that says so, what it is called and what is left until its jobs come here (Host.swift's `CI`).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Ci {
    pub plane: String,
    pub host: String,
    pub runner: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lacks: Option<Vec<Lack>>,
}

impl Ci {
    /// What it goes by: its own name, or this computer's runner there where it says none (a control plane from before).
    pub fn title(&self) -> &str { self.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(&self.runner) }
    /// Whether it answers.
    pub fn answers(&self) -> bool { self.state != "off" }
}

/// What is left until a CI's jobs come here, in its control plane's words, and the one way on: a page of its dashboard's,
/// or, with a button and no page, something the app does by itself (Host.swift's `Lack`).
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
pub struct Lack {
    /// `github` (no jobs reach it yet), `off` (none are sent to this computer), `arch` (they ask for another kind of
    /// machine), `size` (for more than a job gets here), `order` (another place is asked first).
    pub what: String,
    pub title: String,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub button: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

impl Lack {
    /// Whether no job of its CI's can come at all until it is done.
    pub fn all(&self) -> bool { matches!(self.what.as_str(), "github" | "off") }
    /// Whether it wants doing: one that only says who is asked first does not.
    pub fn bad(&self) -> bool { self.what != "order" }
    /// Its button's words and the page they open. (With a button and no page, it is this app that does it, or a Mac's:
    /// see `here`. And nothing but a page of the web is opened for what a control plane says.)
    pub fn way(&self) -> Option<(&str, &str)> { self.button.as_deref().zip(self.page.as_deref().filter(|p| p.starts_with("https://") || p.starts_with("http://"))) }
    /// Its button's words and the page of this app's own that does it: what a job gets here.
    pub fn here(&self) -> Option<(&str, Page)> { self.button.as_deref().filter(|_| self.what == "size" && self.page.is_none()).map(|b| (b, Page::Resources)) }
}

/// What the host takes on this computer's disk now, in bytes (Host.swift's `Takes`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Takes { pub linux: u64, pub x64: u64, pub macos: u64, pub own_images: u64, pub downloads: u64, pub caches: u64, pub jobs: u64, pub all: u64 }

impl Takes {
    /// Each part that takes room worth a word, by what it is.
    pub fn parts(&self) -> Vec<(&'static str, u64)> {
        [("Linux image", self.linux), ("x64 Linux image", self.x64), ("macOS image", self.macos), ("Your own images", self.own_images), ("Downloads, until the image is made", self.downloads),
            ("Caches and artifacts", self.caches), ("Running jobs", self.jobs)].into_iter().filter(|(_, b)| *b >= 50 << 20).collect()
    }
}

/// Room on a disk, in GB as everything else here is said: tenths under 10.
pub fn gb(bytes: u64) -> String {
    let tenths = (bytes as f64 / (1u64 << 30) as f64 * 10.0).round() as u64;
    match tenths { 0 if bytes > 0 => "under 0.1 GB".into(), 0..=99 if !tenths.is_multiple_of(10) => format!("{}.{} GB", tenths / 10, tenths % 10), _ => format!("{} GB", (tenths + 5) / 10) }
}

/// `status.json`: where the host stands (written every few seconds while it serves): on, paused, off (no control plane
/// answers) or removed, for the CIs it joined.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Status {
    pub version: Option<String>,
    pub state: String,
    pub at_ms: Option<u64>,
    pub joins: Option<Vec<Ci>>,
    pub room: Option<Room>,
    pub running: Option<Vec<Job>>,
    pub image: Option<Making>,
    pub macos_image: Option<Making>,
    pub x64_image: Option<Making>,
    pub takes: Option<Takes>,
}

impl Status {
    fn idle(&self) -> bool { self.state == "on" && self.running.as_deref().unwrap_or_default().is_empty() }
    /// The CIs it is in that answer.
    fn heard(&self) -> impl Iterator<Item = &Ci> { self.joins.iter().flatten().filter(|c| c.answers()) }
    /// What is left until jobs come here, each CI's.
    pub fn lacks(&self) -> Vec<&Lack> { self.heard().flat_map(|c| c.lacks.iter().flatten()).collect() }
    /// On, nothing running, and no job can come from any of its CIs until something is done there.
    pub fn unheard(&self) -> bool {
        self.idle() && self.heard().count() > 0 && self.heard().all(|c| c.lacks.iter().flatten().any(Lack::all))
    }
    /// On, nothing running, and its jobs' image still being made: none fits until it is, which is no fault.
    pub fn getting_ready(&self) -> bool { self.idle() && self.image.as_ref().is_some_and(|i| i.state == "making") }
    /// On, nothing running, and no room for a job for a reason the host gives (pausing is said apart).
    pub fn blocked(&self) -> bool {
        self.idle() && self.room.as_ref().is_some_and(|r| r.linux_count() == 0 && r.notes.as_deref().unwrap_or_default().iter().any(|n| !n.starts_with("Paused")))
    }
}

/// `joining.json`: a join under way (its code) or refused (why).
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Joining { pub state: String, pub plane: Option<String>, pub code: Option<String>, pub said: Option<String>, pub at_ms: Option<u64> }

/// SuperCI's folder: SUPERCI_HOME, else `.superci` in the home folder.
pub fn superci_home(env_home: Option<&str>, home: &Path) -> PathBuf {
    env_home.filter(|h| !h.is_empty()).map_or_else(|| home.join(".superci"), PathBuf::from)
}

/// Where the host keeps its key and status: the folder it last served from (`host-at` in SuperCI's folder), when it
/// joined there; else `host` in SuperCI's folder.
pub fn host_folder(superci: &Path) -> PathBuf {
    if let Ok(at) = std::fs::read_to_string(superci.join("host-at")) {
        let folder = PathBuf::from(at.trim_end_matches(['\n', '\r']));
        if folder.join("host.json").is_file() { return folder }
    }
    superci.join("host")
}

/// What the host says in its folder now.
pub struct Folder(pub PathBuf);

impl Folder {
    /// Its status, and whether it is fresh (written in the last 20 s: serve runs).
    pub fn status(&self, now_ms: u64) -> (Option<Status>, bool) {
        let s: Option<Status> = std::fs::read(self.0.join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let fresh = s.as_ref().is_some_and(|s| now_ms.saturating_sub(s.at_ms.unwrap_or(0)) < 20_000);
        (s, fresh)
    }
    /// A join waiting for its approval (its code lasts ten minutes), if one is.
    pub fn joining(&self, now_ms: u64) -> Option<Joining> {
        let j: Joining = serde_json::from_slice(&std::fs::read(self.0.join("joining.json")).ok()?).ok()?;
        (j.state == "joining" && now_ms.saturating_sub(j.at_ms.unwrap_or(0)) < 600_000).then_some(j)
    }
    /// Whether this computer joined a CI (its keys kept).
    pub fn joined(&self) -> bool { self.0.join("host.json").is_file() }
    /// Whether it is paused (takes no new jobs).
    pub fn paused(&self) -> bool { self.0.join("paused").exists() }
    /// Pauses it, or resumes it.
    pub fn set_paused(&self, paused: bool) -> std::io::Result<()> {
        let f = self.0.join("paused");
        if paused { std::fs::create_dir_all(&self.0)?; std::fs::write(f, b"") } else {
            match std::fs::remove_file(f) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok(()) }
        }
    }
}

/// What this computer gives jobs: superci-host serve's flags, kept in the app's settings (Host.swift's `Settings`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    pub jobs: u32,
    pub cpus: u32,
    pub memory_gb: u32,
    pub disk_gb: u32,
    pub macos_jobs: u32,
    pub slim: bool,
    pub total: Resources,
    pub total_disk_gb: u32,
    /// The most jobs' caches and artifacts may keep, in GB; 0: automatic (up to half the free disk, 30 GB left free).
    pub cache_gb: u32,
    /// x64 Linux jobs too, on a Mac with Apple silicon.
    pub x64_jobs: bool,
}

/// The app's settings as kept (the Mac app's defaults' keys), each missing one its default.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Kept {
    #[serde(rename = "totalCPUs")]
    pub total_cpus: Option<u32>,
    #[serde(rename = "totalMemoryGB")]
    pub total_memory_gb: Option<u32>,
    pub jobs: Option<u32>,
    pub cpus: Option<u32>,
    #[serde(rename = "memoryGB")]
    pub memory_gb: Option<u32>,
    #[serde(rename = "diskGB")]
    pub disk_gb: Option<u32>,
    pub macos_jobs: Option<u32>,
    pub slim: Option<bool>,
    #[serde(rename = "totalDiskGB")]
    pub total_disk_gb: Option<u32>,
    #[serde(rename = "cacheGB")]
    pub cache_gb: Option<u32>,
    pub x64_jobs: Option<bool>,
    /// The service found unmarked was taken as the app's once.
    pub adopted: Option<bool>,
    /// The app paused the host only to quit (not the person: so not paused when it opens again).
    pub paused_to_quit: Option<bool>,
}

impl Kept {
    /// As kept in its file (none, or not read: all defaults).
    pub fn read(file: &Path) -> Kept { std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    /// Written to its file, whole, at once (a reader never sees half of it).
    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() { std::fs::create_dir_all(dir)? }
        let part = file.with_extension("part");
        std::fs::write(&part, format!("{:#}", serde_json::json!(self)))?;
        std::fs::rename(part, file)
    }
}

/// What the numbers of Resources are, under them in every app (SettingsPages.swift's).
pub const JOB_DISKS: &str = "The most disk space all running jobs can use together. Each job's disk is created when it starts and deleted when it ends.";
pub const GITHUB_SIZES: &str = "Jobs get the same size as on GitHub, unless their workflow sets another. Each count is for that kind of job alone.";

/// What the image jobs start from is, under it in every app: GitHub's for x64 has more in it than the one for arm64.
pub fn image_words(arch: &str) -> String {
    format!("What jobs start from, kept once for all of them. Full has GitHub's tools and takes about {} GB; Slim has fewer and takes about 3 GB.", if arch == "aarch64" { 32 } else { 55 })
}

/// What a job needs that is more than there is of it, and how much there is: "4 cores and 16 GB of memory", "2 cores and
/// 12 GB"; none where it has enough of both.
fn short_of(job: Resources, has: Resources) -> Option<(String, String)> {
    let (cores, memory) = (job.cpus > has.cpus, job.memory_gb > has.memory_gb);
    let said = |r: Resources, of: &str| [cores.then(|| format!("{} core{}", r.cpus, if r.cpus == 1 { "" } else { "s" })), memory.then(|| format!("{} GB{of}", r.memory_gb))].into_iter().flatten().collect::<Vec<_>>().join(" and ");
    (cores || memory).then(|| (said(job, " of memory"), said(has, "")))
}

/// A job of GitHub's size that gets no room by the cores and memory given, on a computer that has them: of a public
/// repository, or a private one; why; and the words of the button that allows it (`allow_job`).
#[derive(Clone, Debug, PartialEq)]
pub struct Allow { pub public: bool, pub why: String, pub label: String }

/// Why it gets none, and with how much: "A job from a public repository needs 16 GB of memory. You allow 12 GB per job."
fn needs(public_repo: bool, needs: &str, has: &str) -> String {
    format!("A job from a {} repository needs {needs}. {has}.", if public_repo { "public" } else { "private" })
}

impl Settings {
    pub fn valid(&self) -> bool { self.cpus <= self.total.cpus && self.memory_gb <= self.total.memory_gb && (14..=16000).contains(&self.total_disk_gb) }
    pub fn linux_disk_gb(&self) -> u32 { self.disk_gb.min(self.total_disk_gb.max(14)) }

    /// How many jobs' disks there is room for, given the disk free now (10 GB kept free beyond them).
    fn disks(&self, free_gb: Option<u32>) -> u32 { self.total_disk_gb.min(free_gb.map_or(self.total_disk_gb, |f| f.saturating_sub(10))) / self.linux_disk_gb() }

    /// What keeps jobs from using all the cores and memory given, in a few words; none where nothing does.
    pub fn held(&self, free_gb: Option<u32>) -> Option<String> {
        let (plan, disks, each) = (self.capacity(free_gb), self.disks(free_gb), self.linux_disk_gb());
        if ![false, true].iter().any(|p| plan.github_jobs(*p) == plan.slots && plan.room_for(*p) > plan.slots) { return None }
        let fits = match disks { 0 => "no jobs".to_string(), 1 => "1 job".into(), n => format!("{n} jobs") };
        if self.jobs <= disks { return Some(format!("Limited to {} job{} at once.", self.jobs, if self.jobs == 1 { "" } else { "s" })) }
        Some(match free_gb.filter(|f| f.saturating_sub(10) < self.total_disk_gb) {
            Some(f) => format!("{f} GB is free on this disk. That fits {fits}: each needs {each} GB, and 10 GB stays free."),
            None => format!("Job disks are limited to {} GB. That fits {fits}: each needs {each} GB.", self.total_disk_gb),
        })
    }

    /// How many jobs fit with these settings, given the disk free now. (Each counted at all its memory: Windows' and
    /// Linux's VMs keep what they are given. A Mac's give it back, and its app counts them at half.)
    pub fn capacity(&self, free_gb: Option<u32>) -> Capacity {
        let slots = self.jobs.min(self.disks(free_gb));
        // (Even a custom request needs at least one CPU and one GB a VM.)
        Capacity { slots: slots.min(self.total.cpus).min(self.total.memory_gb), available: self.total, per_job: Resources { cpus: self.cpus, memory_gb: self.memory_gb }, grows: false }
    }

    /// Whose jobs of GitHub's size get no room by the cores and memory given, on a computer that has them: a private
    /// repository's before a public one's, which take more.
    pub fn room_to_make(&self, machine: Resources) -> Option<Allow> {
        let gets = Resources { cpus: self.total.cpus.min(self.cpus), memory_gb: self.total.memory_gb.min(self.memory_gb) };
        [false, true].into_iter().filter(|p| machine.fits(github_size(*p))).find_map(|public| {
            let (more, has) = short_of(github_size(public), gets)?;
            Some(Allow { public, why: needs(public, &more, &format!("You allow {has} per job")), label: format!("Allow {more} per job") })
        })
    }

    /// Whose jobs of GitHub's size no computer of this one's size can run, however it is set.
    pub fn beyond(machine: Resources, computer: &str) -> Option<String> {
        [false, true].into_iter().find_map(|public| short_of(github_size(public), machine).map(|(more, has)| needs(public, &more, &format!("This {computer} has {has}"))))
    }

    /// Raises only the limits that a job of GitHub's size needs (a private repository's: 2 CPUs, 8 GB; a public one's: 4
    /// CPUs, 16 GB), on a computer that has them.
    pub fn allow_job(&mut self, machine: Resources, public_repo: bool) {
        let job = github_size(public_repo);
        if !machine.fits(job) { return }
        self.total.cpus = self.total.cpus.max(job.cpus);
        self.total.memory_gb = self.total.memory_gb.max(job.memory_gb);
        self.cpus = self.cpus.max(job.cpus);
        self.memory_gb = self.memory_gb.max(job.memory_gb);
    }

    /// As kept, within what this computer has.
    pub fn load(k: &Kept, machine: Resources) -> Settings {
        let first = machine.at_first();
        let total = Resources { cpus: machine.cpus.min(k.total_cpus.unwrap_or(first.cpus).max(1)), memory_gb: machine.memory_gb.min(k.total_memory_gb.unwrap_or(first.memory_gb).max(2)) };
        let jobs = k.jobs.unwrap_or(2).clamp(1, 16);
        let disk = k.disk_gb.unwrap_or(60).clamp(14, 1000);
        let macos = k.macos_jobs.unwrap_or(1).min(2);
        // (The old most across all the VMs that may run at once, on first use.)
        let slots = jobs.min(total.cpus).min(total.memory_gb);
        let shared = slots * disk + slots.min(macos) * 100u32.saturating_sub(disk);
        Settings { jobs, cpus: total.cpus.min(k.cpus.unwrap_or(4).max(1)), memory_gb: total.memory_gb.min(k.memory_gb.unwrap_or(16).max(2)), disk_gb: disk, macos_jobs: if macos > 0 { 2 } else { 0 },
            slim: k.slim.unwrap_or(false), total, total_disk_gb: k.total_disk_gb.unwrap_or(shared).clamp(14, 16000), cache_gb: k.cache_gb.unwrap_or(0).min(1000), x64_jobs: k.x64_jobs.unwrap_or(false) }
    }

    /// Kept, the rest of what is kept as it was.
    pub fn save(&self, k: &mut Kept) {
        k.total_disk_gb = Some(self.total_disk_gb);
        k.total_cpus = Some(self.total.cpus);
        k.total_memory_gb = Some(self.total.memory_gb);
        k.jobs = Some(self.jobs); k.cpus = Some(self.cpus); k.memory_gb = Some(self.memory_gb); k.disk_gb = Some(self.disk_gb);
        k.macos_jobs = Some(self.macos_jobs); k.slim = Some(self.slim); k.cache_gb = Some(self.cache_gb); k.x64_jobs = Some(self.x64_jobs);
    }

    /// superci-host serve's flags, on a Mac.
    pub fn flags(&self) -> Vec<String> { self.flags_for(true) }

    /// superci-host serve's flags: off a Mac with no macOS jobs nor x64 by Rosetta (the host refuses those flags there).
    pub fn flags_for(&self, mac: bool) -> Vec<String> {
        if !mac {
            let s = Settings { macos_jobs: 0, x64_jobs: false, ..self.clone() };
            return s.flags_for(true).into_iter().filter(|f| !f.starts_with("--macos-jobs=")).collect();
        }
        // (A service rolled back before shared limits takes only --jobs: safe even when every job takes its largest.)
        let mac_slots = self.macos_jobs.min(self.total_disk_gb / 100);
        let disk = self.linux_disk_gb().max(if mac_slots > 0 { 100 } else { 0 });
        let legacy = self.jobs.min(self.total.cpus / self.cpus.max(1)).min(self.total.memory_gb / self.memory_gb.max(1)).min(self.total_disk_gb / disk.max(1)).max(1);
        let mut f = vec!["--github-sizing=true".to_string(), format!("--total-cpus={}", self.total.cpus), format!("--total-memory-gb={}", self.total.memory_gb),
            format!("--total-disk-gb={}", self.total_disk_gb), format!("--jobs={legacy}"), format!("--shared-jobs={}", self.jobs),
            format!("--cpus={}", self.cpus), format!("--memory-gb={}", self.memory_gb), format!("--disk-gb={}", self.linux_disk_gb()),
            format!("--macos-jobs={mac_slots}"), format!("--image={}", if self.slim { "slim" } else { "full" })];
        if self.cache_gb > 0 { f.push(format!("--cache-gb={}", self.cache_gb)) }
        if self.x64_jobs { f.push("--x64-jobs=true".into()) }
        f
    }
}

/// superci://join?plane=https://… (the dashboard's "Add a computer"): its control plane, its %-escapes read. (Windows
/// hands it on as superci://join/?plane=…, so up to 0.33.1 no such link ever opened the pairing there.)
pub fn join_link(uri: &str) -> Option<String> {
    let (at, q) = uri.trim().split_once('?')?;
    if !at.trim_end_matches('/').eq_ignore_ascii_case("superci://join") { return None }
    let v = q.split('&').find_map(|kv| kv.strip_prefix("plane="))?;
    let b = v.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = b.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match (b[i], hex) { (b'%', Some(c)) => { out.push(c); i += 3 } (c, _) => { out.push(c); i += 1 } }
    }
    Some(String::from_utf8_lossy(&out).into_owned()).filter(|p| !p.is_empty())
}

/// superci://resources (the dashboard's, where jobs ask for more than one gets here): the page where that is set.
pub fn page_link(uri: &str) -> Option<Page> { uri.trim().trim_end_matches('/').eq_ignore_ascii_case("superci://resources").then_some(Page::Resources) }

/// A page of the app's window, by its name (MainWindow.swift's `Page`; "This Mac" is this computer's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page { ThisComputer, Recent, Resources, Images, Workspaces, General }

impl Page {
    pub const ALL: [Page; 6] = [Page::ThisComputer, Page::Recent, Page::Resources, Page::Images, Page::Workspaces, Page::General];
    pub fn title(self, computer: &str) -> String {
        match self {
            Page::ThisComputer => format!("This {computer}"),
            Page::Recent => "Recent jobs".into(),
            Page::Resources => "Resources".into(),
            Page::Images => "Images & cache".into(),
            Page::Workspaces => "Workspaces".into(),
            Page::General => "General".into(),
        }
    }
    /// What a page fixes, said on its button under a note.
    pub fn fixing(self, computer: &str) -> String {
        match self { Page::Resources => "Smaller job disks".into(), Page::Images => "Image settings".into(), p => p.title(computer) }
    }
}

/// A note of the host's, said short (Popover.swift's `Issue`): what does not run, why in a few words, and the pages
/// that fix it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Issue { pub title: String, pub detail: String, pub fixes: Vec<Page> }

impl Issue {
    /// (`free`: the disk free now, which the shortfall is counted against: the note's own figure is from when it tried.)
    pub fn of(note: &str, free: Option<u64>) -> Issue {
        let (head, rest) = match note.split_once(": ") { Some((h, r)) => (Some(h), r), None => (None, note) };
        let title = head.map_or_else(|| note.trim_matches('.').to_string(), str::to_string);
        let detail = if head.is_none() { String::new() } else { Issue::reason(rest, free) };
        let fixes = if !rest.contains("GB is free") { vec![] } else if title.starts_with("No macOS") { vec![Page::Images] } else { vec![Page::Resources, Page::Images] };
        Issue { title, detail, fixes }
    }

    /// Why, in a few words: how short of disk it is, when its words give the sums; else its first clause.
    pub fn reason(s: &str, free_now: Option<u64>) -> String {
        if let (Some(said), Some(kept)) = (number_before(s, " GB is free"), number_after(s, "with ", " GB kept free")) {
            let need = ["needs about ", "a job ", "a job's disk is ", "the disk of one can grow to "].iter().filter_map(|w| number_after(s, w, " GB")).sum::<u64>() + kept;
            let free = free_now.unwrap_or(said);
            return if need > free { format!("Needs {} GB more disk", need - free) } else { "Not enough disk".into() };
        }
        // (A download that met the network failing: said so, not in the error's own words.)
        const OFFLINE: [&str; 8] = ["failed to lookup address", "nodename nor servname", "network is unreachable", "dns error", "could not resolve host", "connection refused", "timed out", "no route to host"];
        let lower = s.to_lowercase();
        if OFFLINE.iter().any(|o| lower.contains(o)) { return "Couldn't download its image".into() }
        // (Its first sentence or clause: a version's dots are not a sentence's end.)
        let first = s.split("; ").next().unwrap_or_default().split(". ").next().unwrap_or_default();
        let first = first.strip_suffix('.').unwrap_or(first);
        let mut c = first.chars();
        c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
    }
}

/// The number just before `tail` (its first place): "41 GB is free" → 41.
fn number_before(s: &str, tail: &str) -> Option<u64> {
    let at = s.find(tail)?;
    let digits: String = s[..at].chars().rev().take_while(char::is_ascii_digit).collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse().ok()
}

/// The number between `head` and `tail` (the first `head` followed by digits, then `tail`).
fn number_after(s: &str, head: &str, tail: &str) -> Option<u64> {
    s.match_indices(head).find_map(|(i, _)| {
        let rest = &s[i + head.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty() && rest[digits.len()..].starts_with(tail)).then(|| digits.parse().ok()).flatten()
    })
}

/// The app's name and version, and the host's when it is another (`SuperCI 0.27.0 · Host 0.27.1`).
pub fn versions(app: Option<&str>, host: Option<&str>) -> String {
    let name = format!("SuperCI {}", app.unwrap_or("Development"));
    match host { Some(h) if Some(h) != app => format!("{name} · Host {h}"), _ => name }
}

/// Where the app stands against the host (MainWindow.swift's `AppVersion`): a newer one installed (restart), one the
/// host runs (available), or neither.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppVersion { Current, Restart(String), Available(String) }

/// A version's numbers, compared as numbers ("0.25.10" after "0.25.9").
fn numbers(v: &str) -> Vec<u64> { v.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty()).map(|p| p.parse().unwrap_or(0)).collect() }

impl AppVersion {
    /// (A build with no version is current; so is one older on disk than running.)
    pub fn of(host: Option<&str>, running: Option<&str>, on_disk: Option<&str>) -> AppVersion {
        let Some(run) = running else { return AppVersion::Current };
        if let Some(disk) = on_disk.filter(|d| numbers(d) > numbers(run)) { return AppVersion::Restart(disk.into()) }
        if let Some(h) = host.filter(|h| numbers(h) > numbers(run)) { return AppVersion::Available(h.into()) }
        AppVersion::Current
    }
}

/// A program's version as `--version` says it ("superci-host 0.22.0-rc.1"), as numbers: a release's, then 1 for a
/// release and 0 for one of its candidates (`0.22.0-rc.1` before `0.22.0`), then the candidate's. None: never ran.
pub fn version_numbers(said: &str) -> Vec<u64> {
    let v = said.split_whitespace().last().unwrap_or("");
    if v.is_empty() { return vec![] }
    let nums = |s: &str| s.split('.').map(|p| p.trim_start_matches(|c: char| !c.is_ascii_digit()).chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)).collect::<Vec<u64>>();
    match v.split_once('-') {
        None => [nums(v), vec![1]].concat(),
        Some((release, candidate)) => [nums(release), vec![0], nums(candidate)].concat(),
    }
}

/// Whether to copy the program the app brings over the one in SuperCI's folder: none there yet, or (not joined) an
/// older one. A joined host follows its control plane, a rollback included.
pub fn install_host(current: &[u64], bundled: &[u64], joined: bool) -> bool { current.is_empty() || (!joined && current < bundled) }

/// A time in seconds, said short: 59s, 1m 13s, 1h 13m.
pub fn took(s: u64) -> String {
    if s < 60 { format!("{s}s") } else if s < 3600 { format!("{}m {:02}s", s / 60, s % 60) } else { format!("{}h {:02}m", s / 3600, s % 3600 / 60) }
}

/// A job's time since it started, said as `took` (a clock behind its start says none).
pub fn since(started_ms: u64, now_ms: u64) -> String { took(now_ms.saturating_sub(started_ms) / 1000) }

#[cfg(test)]
mod tests;
