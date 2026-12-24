//! On a cloud's machine, which is there for this one job: the job is taken there, its image is there or is made, and
//! the job is done, all on that machine. On Linux with systemd in three goes, as the machine starts anew in between:
//!
//! 1. `begin`, at the machine's start: the job is taken and its image's file read. What the image changed on a machine
//!    like this one is fetched, where it is kept, and put over the machine's own disk as a new root, in which systemd
//!    starts again (its soft reboot: everything but the kernel). So what a line installed is running as after any start.
//! 2. `make`, first thing after that: where the image is not kept, its lines are run, and what they changed is packed and
//!    sent to be kept, beside the job.
//! 3. `work`, where the machine's start script starts GitHub's runner: GitHub's worker does the job, as the runner's
//!    user.
//!
//! What one leaves the next is in the machine's memory alone (`RUN`), as are the job's keys. Elsewhere (Windows, a
//! container) `here` does all of it, the lines run for each job.
use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use serde_json::Value;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use superci_core::listener::{Recipe, Stop, Taken};

use crate::faults::Step;
use crate::image::{self, Image};
use crate::keep::Keep;
use crate::lines::{Folder, Place};
use crate::machine::User;
use crate::net::again;
use crate::report::{said, Report};
use crate::take::{self, Begun};
use crate::worker::Steps;

/// Where the machine's start script leaves what this is told, and this what its next go needs.
pub const RUN: &str = if cfg!(windows) { r"C:\ProgramData\SuperCI" } else { "/run/superci" };
/// The machine's disk's own place for an image's files: no part of the image.
pub(crate) const DISK: &str = if cfg!(windows) { r"C:\ProgramData\SuperCI\image" } else { "/var/lib/superci-image" };

/// What the machine is for, as its control plane says it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Order {
    /// The runner's configuration.
    pub jit: String,
    /// The job's image, as its label has it.
    pub image: String,
    /// What this machine started from, by SuperCI's name for it (`ubuntu-26.04`), and which one of those.
    pub base: String,
    pub build: String,
    /// The day that one is of (`20261217`), where it is known.
    #[serde(default)] pub day: String,
    /// The control plane's word on whether the job may run here.
    #[serde(default)] pub check: Option<String>,
    /// The machine's own link to the control plane, which keeps images. None: the lines run for each job.
    #[serde(default)] pub link: Option<String>,
    /// A spot machine's: where it says that AWS takes it back.
    #[serde(default)] pub notice: Option<String>,
    /// It goes on with a job that another took (see `container`).
    #[serde(default)] pub next: bool,
    /// Why no job can be done here: it is taken to say so.
    #[serde(default)] pub why: Option<String>,
}

#[cfg(target_os = "linux")]
#[derive(Serialize, Deserialize)]
struct State {
    order: Order, taken: Taken, folders: Vec<Folder>,
    /// How many of the folders the machine has.
    have: usize,
}

#[cfg(target_os = "linux")]
impl State {
    fn read() -> Result<State, String> { std::fs::read(state()).map_err(|e| format!("{}: {e}", state().display())).and_then(|b| serde_json::from_slice(&b).map_err(said)) }
}

#[cfg(target_os = "linux")]
fn state() -> PathBuf { Path::new(RUN).join("job.json") }
pub(crate) fn files() -> PathBuf { Path::new(DISK).join("files") }

pub fn order(at: &Path) -> Result<Order, String> {
    let text = std::fs::read(at).map_err(|e| format!("{}: {e}", at.display()))?;
    let _ = std::fs::remove_file(at);
    serde_json::from_slice(&text).map_err(|e| format!("what this machine is for is not understood: {e}"))
}

pub(crate) fn me() -> superci_core::route::Me { take::me(superci_core::route::RUNNER_VERSION, std::env::consts::OS, arch()) }
pub(crate) const fn arch() -> &'static str { ARCH }
const ARCH: &str = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };

/// Takes the job and has its image's file read (see `take::begin`).
pub(crate) fn begun(order: &Order, report: &Report) -> Result<Result<Begun, String>, String> {
    let image = if order.image.is_empty() { String::new() } else { format!("; its image is {}", order.image) };
    let begun = take::begin(&order.jit, &me(), order.check.as_deref(), &order.image, &|| false, &mut |f| report.say(&format!("Job {} of {} is taken{image}.", f.name, f.repo)))?;
    if let Ok(b) = &begun { report.also(&b.keep) }
    Ok(begun)
}

/// The user jobs run as here. In a container that lets no program become another user (Modal's: `sudo` cannot), the one
/// it starts as, root, as its jobs without an image of their own do.
fn user() -> Result<User, String> {
    #[cfg(target_os = "linux")]
    if std::fs::read_to_string("/proc/self/status").is_ok_and(|s| s.lines().any(|l| l.starts_with("NoNewPrivs:") && l.ends_with('1'))) {
        return Ok(User { name: std::env::var("USER").unwrap_or("root".into()), home: std::env::var_os("HOME").map_or("/root".into(), PathBuf::from), ids: None, env: None })
    }
    User::find("runner")
}

/// Takes the job and reads what its image is made of. None: there is no more to do, and GitHub was told so.
fn taken(order: &Order, report: &Report) -> Result<Option<(Begun, Vec<Folder>)>, String> {
    let begun = match begun(order, report)? {
        Ok(b) => b,
        Err(why) => { report.say(&why); return Ok(None) }
    };
    let folders = match begun.recipe.clone() { None => Ok(vec![]), Some(r) => fits(order, r).and_then(|r| take::folders(&r, &format!("{} {}", order.base, order.build), arch(), &files(), 0)) };
    Ok(match folders { Ok(f) => Some((begun, f)), Err(stop) => { report.say(&take::over(&begun.taken, &begun.keep, stop)); None } })
}

/// The image's file is for a machine like this one.
pub(crate) fn fits(order: &Order, recipe: Recipe) -> Result<Recipe, Stop> {
    if recipe.base.name != order.base { return Err(recipe.elsewhere(&order.base, &order.image)) }
    if let Some(day) = recipe.day.as_ref().filter(|d| **d != order.day) {
        let has = if order.day.is_empty() { String::new() } else { format!(": the job's machine has the one of {0}. Write :{0}, or", order.day) };
        return Err(recipe.stop(&format!("This is made on the {} of {day}{}", recipe.base.name, if has.is_empty() { ", which the job's machine does not have. Leave the day out for the newest".into() } else { format!("{has} leave it out for the newest") })))
    }
    Ok(recipe)
}

fn told(what: &str) { println!("{}: {what}", crate::time::now()); }

/// The image's lines run on this very machine, for one job: its files from the disk, what it says to the log.
struct Here<'a> { keep: &'a Keep, report: &'a Report, name: std::cell::RefCell<String>, back: Arc<AtomicBool> }

impl Place for Here<'_> {
    fn file(&self, id: &str) -> Result<Box<dyn Read>, String> { std::fs::File::open(files().join(id)).map(|f| Box::new(f) as Box<dyn Read>).map_err(said) }
    fn begins(&self, line: usize, of: usize, said: &str) { self.report.begins(&self.name.borrow(), line, of, said) }
    fn output(&self, text: &str) { self.report.output(text) }
    fn stopped(&self) -> bool { self.back.load(Relaxed) || self.keep.cancelled().is_some() }
}

/// Says when AWS takes this spot machine back (its instance metadata has it two minutes before), and tells the control
/// plane so. (While the job runs, the machine's start script looks.)
fn back(notice: &Option<String>) -> Arc<AtomicBool> {
    let said = Arc::new(AtomicBool::new(false));
    let (s, Some(notice)) = (said.clone(), notice.clone()) else { return said };
    std::thread::spawn(move || {
        let (agent, data) = (crate::net::agent(Duration::from_secs(4)), metadata());
        let taken = || {
            let token = agent.put(format!("{data}/api/token")).header("x-aws-ec2-metadata-token-ttl-seconds", "60").send_empty().and_then(|mut r| r.body_mut().read_to_string()).unwrap_or_default();
            agent.get(format!("{data}/meta-data/spot/instance-action")).header("x-aws-ec2-metadata-token", token).call().is_ok_and(|r| r.status() == 200)
        };
        loop {
            if Path::new(FILE_BACK).exists() || taken() { break }
            std::thread::sleep(LOOKS);
        }
        s.store(true, Relaxed);
        let _ = again(4, || agent.post(&notice).send_empty());
    });
    said
}
/// Counts as that word, to rehearse it (the start script's own).
/// How often a spot machine asks AWS whether it is taken back.
const LOOKS: Duration = Duration::from_secs(if cfg!(debug_assertions) { 1 } else { 5 });
const FILE_BACK: &str = "/tmp/superci-interrupted";

/// Where a machine of AWS's asks about itself; in a debug build a test's own.
const METADATA: &str = "http://169.254.169.254/latest";
#[cfg(debug_assertions)]
fn metadata() -> String { std::env::var("SUPERCI_STAND_IN_METADATA").unwrap_or(METADATA.into()) }
#[cfg(not(debug_assertions))]
fn metadata() -> String { METADATA.into() }

/// Runs the lines of the folders this machine has not. False: there is no more to do, and GitHub was told so.
pub(crate) fn lines(taken: &Taken, keep: &Keep, order: &Order, folders: &[Folder], have: usize, report: &Report) -> bool {
    let place = Here { keep, report, name: Default::default(), back: back(&order.notice) };
    let user = match user().step() { Ok(u) => u, Err(e) => { report.say(&take::over(taken, keep, Stop::new(e))); return false } };
    crate::lines::reaper();
    for f in &folders[have..] {
        *place.name.borrow_mut() = f.name.clone();
        let Err(broken) = crate::lines::make(f, 0, &place, &user, Path::new(image::FILE)) else { tidied(); continue };
        if place.back.load(Relaxed) { report.say(&take::over(taken, keep, Stop::machine("SuperCI", format!("AWS took this spot machine back while {} was being made", order.image)))) } else if place.stopped() { report.say(&take::cancelled(taken, keep, &order.image)) } else {
            report.say(&take::over(taken, keep, superci_core::listener::broken(&f.name, &f.file, f.own, broken.at, &broken.why)));
        }
        return false
    }
    true
}

/// What a line left in the folder for temporary files goes: it is no part of the image. (Not the folders the system's
/// own services have there: they run on.)
#[cfg(not(windows))]
fn tidied() {
    let stays = |name: &str| ["systemd-private-", "snap", ".", "superci"].iter().any(|n| name.starts_with(n));
    std::fs::read_dir("/tmp").into_iter().flatten().flatten().filter(|e| !stays(&e.file_name().to_string_lossy())).for_each(|e| { let _ = crate::copy::gone(&e.path()); });
}
#[cfg(windows)]
fn tidied() {}

/// The job's worker does it, as whoever runs this. `gitlab`: where GitLab's runner is, for a job of GitLab's.
pub(crate) fn does(taken: &Taken, keep: &Keep, runner: &Path, leaving: fn() -> bool, gitlab: impl FnOnce() -> Result<PathBuf, String>) -> Result<(), String> {
    struct Boss<'a>(&'a Keep, fn() -> bool);
    impl crate::worker::Boss for Boss<'_> { fn cancelled(&self) -> Option<Instant> { self.0.cancelled() } fn leaving(&self) -> bool { (self.1)() } }
    let image = Image::read(Path::new(image::FILE));
    let task = taken.task(keep.hand(), crate::keep::now());
    let name = task.name();
    told(&format!("Running job: {name}"));
    let ended = user().and_then(|user| Steps::start(&task, &user, runner, &image, gitlab)).map(|w| w.finish(&Boss(keep, leaving)));
    let code = ended.unwrap_or_else(|e| { eprintln!("superci-job: {e}"); -1 });
    told(&format!("Job {name} completed with result: {}", crate::worker::result(code)));
    take::ended(taken, keep, Some(code), "");
    Ok(())
}

/// All of it in one go: the job taken, its image's lines run on the machine as it is, and the job done.
pub fn here(order: Order, runner: &Path, leaving: fn() -> bool) -> Result<(), String> {
    let report = Report::new(order.link.as_deref(), &order.image);
    let gitlab = Fetching::of(&order);
    let (begun, folders) = match taken(&order, &report).inspect_err(|e| report.say(e)) { Ok(Some(t)) => t, none => { report.over(); return none.map(|_| ()) } };
    let made = lines(&begun.taken, &begun.keep, &order, &folders, 0, &report);
    report.over();
    if !made { return Ok(()) }
    told("Listening for Jobs");
    does(&begun.taken, &begun.keep, runner, leaving, || gitlab.put(Path::new(RUN)))
}

/// GitLab's runner, on its way while the job is taken and its image made; for a job of GitLab's alone.
pub(crate) struct Fetching(Option<std::thread::JoinHandle<Result<Vec<u8>, String>>>);
impl Fetching {
    pub(crate) fn of(order: &Order) -> Fetching { Fetching::when(superci_core::gitlab_job::of_ticket(&order.jit).is_some()) }
    pub(crate) fn when(gitlab: bool) -> Fetching { Fetching(gitlab.then(crate::gitlab::fetching)) }
    pub(crate) fn put(self, folder: &Path) -> Result<PathBuf, String> {
        self.0.map_or(Err("this is no job of GitLab's".into()), |h| h.join().unwrap_or(Err("GitLab's runner was not fetched".into()))).and_then(|what| crate::gitlab::put(&what, folder))
    }
}

#[cfg(target_os = "linux")]
pub use layered::{begin, make, send, sent, work, LICENSES};

/// The part with layers: Linux, on a machine that systemd runs.
#[cfg(target_os = "linux")]
mod layered {
    use super::*;
    use serde_json::json;
    use sha2::Digest;
    use std::io::Write;
    use std::os::unix::fs::{symlink, FileExt, OpenOptionsExt};

    /// How large a piece of a layer's file is: each is sent and fetched by itself, several at once.
    const PIECE: u64 = 32 << 20;
    const AT_ONCE: usize = 8;

    fn post(link: &str, what: &str, body: &Value) -> Result<Value, String> { crate::report::post(link, what, body, Duration::from_secs(20)) }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    struct Piece { #[serde(default)] url: String, size: u64, sha256: String }

    /// Where a layer that is to be kept is sent, while the job runs.
    #[derive(Serialize, Deserialize)]
    struct Sending { file: PathBuf, pieces: Vec<Piece>, link: String, key: String }
    fn sending() -> PathBuf { Path::new(RUN).join("sending.json") }
    /// What the control plane goes by when this machine gives it an image: root's alone, and gone before the job's steps.
    fn key() -> PathBuf { Path::new(RUN).join("key.json") }

    fn private(at: &Path, what: &impl Serialize) -> Result<(), String> {
        let what = serde_json::to_vec(what).expect("plain JSON");
        std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(at).and_then(|mut f| f.write_all(&what)).step().map_err(|e| format!("{}: {e}", at.display()))
    }

    fn run(what: &str, args: &[&str]) -> Result<String, String> {
        let o = std::process::Command::new(what).args(args).stdin(std::process::Stdio::null()).output().step().map_err(|e| format!("{what}: {e}"))?;
        if o.status.success() { return Ok(String::from_utf8_lossy(&o.stdout).trim().to_string()) }
        Err(format!("{what}: {}", String::from_utf8_lossy(&o.stderr).trim().lines().last().unwrap_or("it failed")))
    }

    /// Takes the job, has the machine's new root made and starts the machine anew in it; there `UNIT` runs the script
    /// that the machine's start left.
    pub fn begin(order: Order) -> Result<(), String> {
        let report = Report::new(order.link.as_deref(), &order.image);
        match anew(order, &report) {
            // (Nothing to start anew for: the machine is as the job wants it.)
            Ok(true) if !Path::new("/run/nextroot").exists() => {
                report.now();
                let e = std::os::unix::process::CommandExt::exec(std::process::Command::new("/bin/bash").arg(Path::new(RUN).join("start.sh")));
                Err(format!("the machine's start script did not run: {e}"))
            }
            Ok(true) => {
                report.say("The machine starts anew in it.");
                report.now();
                // (Ended with the rest; the job is kept alive till then.)
                run("systemctl", &["soft-reboot"]).and_then(|_| { std::thread::sleep(ANEW); Err("the machine did not start anew".into()) })
            }
            Ok(false) => { report.over(); poweroff() }
            Err(e) => { report.say(&format!("superci-job: {e}")); report.over(); Err(e) }
        }
    }

    /// How long a machine may take to end this program once it starts anew.
    const ANEW: Duration = Duration::from_secs(if cfg!(debug_assertions) { 3 } else { 60 });

    /// Whether the machine is ready to start anew. False: there is no more to do, and GitHub was told so.
    fn anew(order: Order, report: &Report) -> Result<bool, String> {
        let gitlab = superci_core::gitlab_job::of_ticket(&order.jit).map(|_| Fetching::of(&order));
        let Some((begun, folders)) = taken(&order, report)? else { return Ok(false) };
        let ends = |why: String| { report.say(&take::over(&begun.taken, &begun.keep, Stop::new(why))); Ok(false) };
        if let Some(Err(e)) = gitlab.map(|g| g.put(Path::new(DISK))) { return ends(e) }
        if folders.is_empty() {
            let state = State { order, taken: begun.taken.clone(), folders, have: 0 };
            begun.keep.flush();
            return match private(&super::state(), &state).step() { Ok(()) => Ok(true), Err(e) => ends(e) }
        }
        let prints: Vec<&str> = folders.iter().map(|f| f.fingerprint.as_str()).collect();
        let facts = begun.taken.facts();
        let asked = json!({ "fingerprints": prints, "name": order.image, "repo": facts.repo, "fork": facts.fork, "private": facts.private });
        // (Asked once: the control plane answers no second time, as that might be the job's.)
        let kept = order.link.as_deref().map(|l| again(3, || post(l, "image", &asked)));
        let (mut have, mut layers) = (0, vec![]);
        match kept {
            Some(Ok(v)) => {
                have = v["have"].as_u64().unwrap_or(0) as usize;
                if let Err(e) = private(&key(), &v["key"]).step() { return ends(e) }
                let began = Instant::now();
                for (n, l) in v["layers"].as_array().into_iter().flatten().enumerate() {
                    let pieces: Vec<Piece> = serde_json::from_value(l["pieces"].clone()).unwrap_or_default();
                    let to = Path::new(DISK).join(format!("{n}.erofs"));
                    match fetch(&pieces, &to) {
                        Ok(()) => layers.push(to),
                        Err(e) => {
                            report.say(&format!("What is kept of {} did not come whole ({e}): it is made here.", order.image));
                            let _ = post(order.link.as_deref().unwrap_or_default(), "image-lost", &json!({ "key": v["key"] }));
                            (have, layers) = (0, vec![]);
                            break
                        }
                    }
                }
                if have > 0 { report.say(&format!("{} is kept: fetched in {:.1} s.", order.image, began.elapsed().as_secs_f32())) }
            }
            Some(Err(e)) => report.say(&format!("Whether {} is kept is not known ({e}): it is made here.", order.image)),
            None => {}
        }
        if begun.keep.cancelled_within(Duration::ZERO).is_some() { report.say(&take::cancelled(&begun.taken, &begun.keep, &order.image)); return Ok(false) }
        let making = have < folders.len();
        if !making { let _ = std::fs::remove_file(key()); }
        let state = State { order, taken: begun.taken.clone(), folders, have };
        if let Err(e) = private(&super::state(), &state).and_then(|()| root(&layers)).and_then(|()| units(making)) { return ends(format!("The machine could not be started in it: {e}")) }
        begun.keep.flush();
        // (Amazon's own agent takes six seconds to stop when asked: ended, it starts again with the rest.)
        for u in ["amazon-ssm-agent.service", "snap.amazon-ssm-agent.amazon-ssm-agent.service"] { let _ = run("systemctl", &["kill", "-s", "KILL", u]); }
        Ok(true)
    }

    /// This machine is of no use any more.
    fn poweroff() -> Result<(), String> { run("systemctl", &["poweroff", "--no-block"]).map(|_| ()) }

    /// The machine's new root, for systemd to start in: its disk, the layers over it, and an empty one on top for what is
    /// written from now on. Docker's own folders stay on the disk (its own layers cannot be on these).
    fn root(layers: &[PathBuf]) -> Result<(), String> {
        let at = |n: &str| Path::new(DISK).join(n);
        let new = Path::new("/run/nextroot");
        let made = |p: &Path| std::fs::create_dir_all(p).step().map_err(|e| format!("{}: {e}", p.display()));
        ["up", "work", "base"].iter().try_for_each(|d| made(&at(d)))?;
        made(new).step()?;
        let text = |p: &Path| p.to_string_lossy().into_owned();
        run("mount", &["--bind", "/", &text(&at("base"))])?;
        let mut low = vec![];
        for (n, l) in layers.iter().enumerate() {
            let on = at(&format!("layer{n}"));
            made(&on).step()?;
            run("mount", &["-t", "erofs", "-o", "loop,ro", &text(l), &text(&on)]).step()?;
            low.insert(0, text(&on));
        }
        low.push(text(&at("base")));
        run("mount", &["-t", "overlay", "overlay", "-o", &format!("lowerdir={},upperdir={},workdir={}", low.join(":"), text(&at("up")), text(&at("work"))), &text(new)]).step()?;
        ["/var/lib/docker", "/var/lib/containerd", DISK].iter().try_for_each(|d| {
            let there = new.join(d.trim_start_matches('/'));
            made(Path::new(d)).and_then(|()| made(&there)).step()?;
            run("mount", &["--bind", d, &text(&there)]).step().map(|_| ())
        })
    }

    /// What does not start again with the machine: the cloud's own setup (this is the same machine, however it looks from
    /// an image made on another), and while an image is made, Docker.
    const SET_UP: [&str; 7] = ["cloud-init-local.service", "cloud-init-main.service", "cloud-init-network.service", "cloud-init.service", "cloud-config.service", "cloud-final.service", "cloud-init-hotplugd.socket"];
    const DOCKER: [&str; 3] = ["docker.service", "docker.socket", "containerd.service"];
    const UNITS: &str = "/run/systemd/system";

    fn masked(units: &[&str]) -> Result<(), String> {
        units.iter().try_for_each(|u| { let at = Path::new(UNITS).join(u); let _ = std::fs::remove_file(&at); symlink("/dev/null", &at).step().map_err(|e| format!("{}: {e}", at.display())) })
    }

    fn units(making: bool) -> Result<(), String> {
        let wants = Path::new(UNITS).join("multi-user.target.wants");
        std::fs::create_dir_all(&wants).step().map_err(said)?;
        masked(&SET_UP)?;
        if making { masked(&DOCKER).step()? }
        // (A job that uses all of the memory has the process at fault ended, and goes on: by default systemd stops the whole
        // service then, the job's runner with it. See `OWN_GROUP` in the core.)
        let unit = format!("[Unit]\nDescription=The job of this SuperCI machine\nAfter=network.target systemd-resolved.service local-fs.target\n[Service]\nExecStart=/bin/bash {RUN}/start.sh\nKillMode=process\nOOMPolicy=continue\n");
        let at = Path::new(UNITS).join("superci-job.service");
        std::fs::write(&at, unit).step().map_err(said)?;
        let _ = std::fs::remove_file(wants.join("superci-job.service"));
        symlink(&at, wants.join("superci-job.service")).step().map_err(said)
    }

    /// The services that run.
    fn running() -> Vec<String> {
        run("systemctl", &["list-units", "--type=service", "--state=running,activating", "--no-legend", "--plain", "--no-pager"]).unwrap_or_default().lines().filter_map(|l| l.split_whitespace().next().map(str::to_string)).collect()
    }

    /// First thing in the machine started anew: what is not there of the image is made, and packed to be kept.
    pub fn make() -> Result<(), String> {
        let s = State::read()?;
        let report = Report::new(s.order.link.as_deref(), &s.order.image);
        // (One of these may have been at work when the machine started anew: a failure to nobody.)
        let _ = run("systemctl", &["reset-failed"].into_iter().chain(SET_UP).collect::<Vec<_>>());
        if s.have < s.folders.len() {
            let keep = Keep::start(&s.taken, &me());
            report.also(&keep);
            if let Err(e) = rest(&s, &keep, &report) {
                if let Some(e) = e { report.say(&take::over(&s.taken, &keep, Stop::new(e))) }
                report.over();
                return Err("no job any more".into())
            }
            keep.flush();
            keep.over();
        }
        // (What a line set to run at a start of the machine is there from the job's first step, also where the image was
        // kept. One that only a line started is not, on neither.)
        if let Some(down) = crate::services::up(&Image::read(Path::new(image::FILE)).starts) { report.say(&down) }
        if !s.folders.is_empty() { report.say(&format!("{} is there.", s.order.image)) }
        report.over();
        // (Its next go is the runner's user.)
        User::find("runner").step()?.owns(&state()).step().map_err(said)
    }

    /// What is not there of the image, made. An error: what GitHub is still to be told, if anything.
    fn rest(s: &State, keep: &Keep, report: &Report) -> Result<(), Option<String>> {
        let before = running();
        if !lines(&s.taken, keep, &s.order, &s.folders, s.have, report) { return Err(None) }
        // (A service a line installed is running, a database perhaps: ended as it would be, so that what is kept of it is
        // whole, and started again below.)
        let new: Vec<String> = running().into_iter().filter(|u| !before.contains(u) && !u.starts_with("user@") && !u.starts_with("systemd-")).collect();
        if !new.is_empty() { let _ = run("systemctl", &["stop"].into_iter().chain(new.iter().map(String::as_str)).collect::<Vec<_>>()); }
        if let Some(link) = &s.order.link { match pack(link, &s.order.image) { Ok(said) => report.say(&said), Err(e) => report.say(&format!("{} is not kept: {e}", s.order.image)) } }
        let _ = std::fs::remove_file(key());
        for u in DOCKER { let _ = std::fs::remove_file(Path::new(UNITS).join(u)); }
        run("systemctl", &["daemon-reload"]).map_err(Some)?;
        // (The machine's own that a line had started; and Docker, which nothing before the runner waits for.)
        let wanted = crate::services::wanted();
        let there = |u: &String| wanted.contains(u);
        let docker: Vec<String> = DOCKER.map(String::from).into_iter().filter(there).collect();
        if !docker.is_empty() { let _ = run("systemctl", &["start", "--no-block"].into_iter().chain(docker.iter().map(String::as_str)).collect::<Vec<_>>()); }
        let _ = crate::services::up(&new.into_iter().filter(there).collect::<Vec<_>>());
        Ok(())
    }

    /// What is the machine's own, and no part of an image: its name, keys and random seed, what its cloud set up on it,
    /// its journal, what is temporary, and packages' downloads.
    const OWN: [&str; 14] = ["^etc/machine-id$", "^etc/hostname$", "^etc/ssh/ssh_host_", "^root/\\.ssh", "^var/lib/cloud(/|$)", "^var/lib/amazon(/|$)", "^var/log/journal/.", "^var/log/superci", "^var/lib/systemd/random-seed$", "^tmp/.", "^run/.", "^var/tmp/.", "^var/cache/apt/archives/.*\\.deb$", "^var/cache/apt/.*pkgcache\\.bin$"];

    /// What the lines changed as one file, and word of what is in it to the control plane, which says where it is sent:
    /// before the first of the job's own steps, so nothing of the job's can be in it or say another.
    fn pack(link: &str, name: &str) -> Result<String, String> {
        let began = Instant::now();
        unsafe { libc::sync() }
        let tool = tool().step()?;
        let file = Path::new(DISK).join("new.erofs");
        let mut args: Vec<String> = vec!["-zlz4".into(), "--quiet".into()];
        args.extend(OWN.iter().map(|o| format!("--exclude-regex={o}")));
        args.extend([file.to_string_lossy().into_owned(), format!("{DISK}/up")]);
        run(&tool.to_string_lossy(), &args.iter().map(String::as_str).collect::<Vec<_>>()).step()?;
        let secret: Value = std::fs::read(key()).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or("the control plane did not say whether it is there")?;
        let (f, size) = std::fs::File::open(&file).and_then(|f| f.metadata().map(|m| (f, m.len()))).step().map_err(said)?;
        let piece = |_| {
            let mut sum = sha2::Sha256::new();
            std::io::copy(&mut (&f).take(PIECE), &mut sum).map(|size| Piece { url: String::new(), size, sha256: superci_core::crypto::hex(&sum.finalize()) })
        };
        let mut pieces = (0..size.div_ceil(PIECE)).map(piece).collect::<std::io::Result<Vec<_>>>().step().map_err(said)?;
        let v = again(3, || post(link, "image-keep", &json!({ "key": secret, "pieces": pieces.iter().map(|p| json!([p.size, p.sha256])).collect::<Vec<_>>() }))).step()?;
        if v["ok"] != true { return Ok(format!("{name}: {} MB; {}", size / 1_000_000, v["why"].as_str().unwrap_or("not kept"))) }
        pieces.iter_mut().zip(v["urls"].as_array().into_iter().flatten()).for_each(|(p, u)| p.url = u.as_str().unwrap_or_default().into());
        let sent = format!("{name}: {} MB, packed in {:.1} s; sent to be kept beside the job.", size / 1_000_000, began.elapsed().as_secs_f32());
        let secret = secret.as_str().unwrap_or_default().into();
        // (Not begun: nothing the machine should wait for at its end.)
        off(&Sending { file, pieces, link: link.into(), key: secret }).inspect_err(|_| { let _ = std::fs::remove_file(sending()); }).map(|()| sent)
    }

    /// Has it sent by a program of its own: this one's go ends here.
    fn off(what: &Sending) -> Result<(), String> {
        private(&sending(), what).step()?;
        let mut c = std::process::Command::new(std::env::current_exe().step().map_err(said)?);
        c.args(["send"]).stdin(std::process::Stdio::null());
        unsafe { std::os::unix::process::CommandExt::pre_exec(&mut c, || { libc::setsid(); libc::nice(10); Ok(()) }) };
        c.spawn().step().map(|_| ()).map_err(said)
    }

    /// Several of a list's done at once, each tried three times; the first that will not go ends it.
    fn each(pieces: &[Piece], what: impl Fn(usize, &Piece) -> Result<(), String> + Sync) -> Result<(), String> {
        let (next, wrong) = (std::sync::atomic::AtomicUsize::new(0), std::sync::Mutex::new(None::<String>));
        let goes = || loop {
            let n = next.fetch_add(1, Relaxed);
            let Some(p) = pieces.get(n) else { return };
            // (There is no next one then.)
            if let Err(e) = again(3, || what(n, p)) { next.store(pieces.len(), Relaxed); wrong.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert(e); }
        };
        std::thread::scope(|s| (0..AT_ONCE.min(pieces.len())).for_each(|_| { s.spawn(goes); }));
        wrong.into_inner().unwrap_or_default().map_or(Ok(()), Err)
    }

    fn fetch(pieces: &[Piece], to: &Path) -> Result<(), String> {
        let f = std::fs::create_dir_all(DISK).and_then(|()| std::fs::File::create(to)).step().map_err(said)?;
        let agent = crate::net::agent(Duration::from_secs(300));
        let starts: Vec<u64> = pieces.iter().scan(0, |at, p| { let was = *at; *at += p.size; Some(was) }).collect();
        if pieces.is_empty() { return Err("it is of nothing".into()) }
        each(pieces, |n, p| {
            let r = agent.get(&p.url).call().step().map_err(said)?;
            if r.status() != 200 { return Err(format!("the bucket answered {}", r.status().as_u16())) }
            let mut from = r.into_body().into_with_config().limit(p.size + 1).reader();
            let (mut sum, mut at, mut b) = (sha2::Sha256::new(), starts[n], vec![0; 256 << 10]);
            loop {
                let got = from.read(&mut b).step().map_err(said)?;
                if got == 0 { break }
                sum.update(&b[..got]);
                f.write_all_at(&b[..got], at).step().map_err(said)?;
                at += got as u64;
            }
            if superci_core::crypto::hex(&sum.finalize()) != p.sha256 { return Err("a part of it is not what was kept".into()) }
            Ok(())
        })
    }

    /// Sends a packed layer, beside the job.
    pub fn send() -> Result<(), String> {
        let began = Instant::now();
        let went = sends();
        println!("{}", match &went { Ok(()) => format!("The image is kept, sent in {:.1} s.", began.elapsed().as_secs_f32()), Err(e) => format!("The image is not kept: {e}") });
        // (However it went: the machine waits for this to be gone.)
        let _ = std::fs::remove_file(sending());
        went
    }

    fn sends() -> Result<(), String> {
        let s: Sending = std::fs::read(sending()).map_err(said).and_then(|b| serde_json::from_slice(&b).map_err(said))?;
        let (f, agent) = (std::fs::File::open(&s.file).step().map_err(said)?, crate::net::agent(Duration::from_secs(600)));
        each(&s.pieces, |n, p| {
            let mut b = vec![0; p.size as usize];
            f.read_exact_at(&mut b, n as u64 * PIECE).step().map_err(said)?;
            let r = agent.put(&p.url).send(&b[..]).step().map_err(said)?;
            if r.status() == 200 { Ok(()) } else { Err(format!("the bucket answered {}", r.status().as_u16())) }
        }).and_then(|()| again(3, || post(&s.link, "image-kept", &json!({ "key": s.key, "has": Image::read(Path::new(image::FILE)).has() }))).map(|_| ()))
    }

    /// Waits until a layer on its way is sent, a few minutes at most: the machine goes off after this.
    pub fn sent() { crate::time::until(Duration::from_secs(300), Duration::from_millis(300), || !sending().exists()); }

    /// Where the start script starts GitHub's runner: the job, done by GitHub's worker.
    pub fn work(runner: &Path, leaving: fn() -> bool) -> Result<(), String> {
        let s = State::read()?;
        let _ = std::fs::write(state(), "{}");
        let keep = Keep::start(&s.taken, &me());
        // (Docker starts beside what comes before this: up for the job's first step, as on any machine.)
        crate::services::settled(&DOCKER);
        // (The words GitHub's own listener says: what the machine's start record goes by.)
        told("Listening for Jobs");
        does(&s.taken, &keep, runner, leaving, || Ok(Path::new(DISK).join("gitlab-runner")))
    }

    /// `mkfs.erofs`, which GitHub's images do not have (see build.rs).
    #[cfg(carries_erofs)]
    fn tool() -> Result<PathBuf, String> {
        let tool = Path::new(RUN).join("mkfs.erofs");
        std::fs::write(&tool, include_bytes!(env!("MKFS_EROFS"))).and_then(|()| std::fs::set_permissions(&tool, std::os::unix::fs::PermissionsExt::from_mode(0o755))).map(|()| tool).map_err(said)
    }
    #[cfg(not(carries_erofs))]
    fn tool() -> Result<PathBuf, String> { Err("this build of superci-job carries no mkfs.erofs".into()) }
    #[cfg(carries_erofs)]
    pub const LICENSES: &str = include_str!(concat!(env!("MKFS_EROFS"), ".LICENSES"));
    #[cfg(not(carries_erofs))]
    pub const LICENSES: &str = "";
}
