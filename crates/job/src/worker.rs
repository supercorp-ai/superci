//! GitHub's worker, given its job as GitHub's listener gives it: the program `Runner.Worker` of the runner's folder,
//! started with the names of two pipes, and on the first a number (what this is), a length and a text in UTF-16
//! (actions/runner: `ProcessChannel.cs`, `StreamString.cs`).
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use superci_core::listener::Task;

use crate::faults::Step;
use crate::image::Image;
use crate::machine::User;

const JOB: i32 = 1;
const CANCEL: i32 = 2;
const MACHINE_ENDS: i32 = 4;

/// What the worker ends with when it did the job, whatever came of that (succeeded, with issues, failed, cancelled,
/// skipped, abandoned); anything else: it broke down, and nobody told GitHub. (GitLab's runner's end is said in the same.)
pub const DID: std::ops::RangeInclusive<i32> = 100..=105;

/// The same in GitHub's words.
pub fn result(code: i32) -> &'static str { match code { 100 => "Succeeded", 101 => "SucceededWithIssues", 102 => "Failed", 103 => "Canceled", 104 => "Skipped", 105 => "Abandoned", _ => "Failed" } }

/// Whoever does a job's steps, at work.
pub enum Steps { GitHub(Worker), GitLab(crate::gitlab::Worker) }

impl Steps {
    /// `runner`: the folder of GitHub's runner; `gitlab`: where GitLab's is, asked only for a job of GitLab's.
    pub fn start(task: &Task, user: &User, runner: &Path, image: &Image, gitlab: impl FnOnce() -> Result<std::path::PathBuf, String>) -> Result<Steps, String> {
        match task {
            Task::GitHub { job, jit } => Worker::start(user, runner, job, jit, &image.env, &image.setup_info()).map(Steps::GitHub),
            Task::GitLab { url, job, said } => crate::gitlab::Worker::start(user, runner, &gitlab()?, url, job.clone(), *said, &image.env).map(Steps::GitLab),
        }
    }

    pub fn finish(self, boss: &dyn Boss) -> i32 { match self { Steps::GitHub(w) => w.finish(boss), Steps::GitLab(w) => w.finish(boss) } }
}

/// What a job's steps find in their environment: this program's own, what the user it goes on as finds, and what its
/// image sets.
pub fn environment(user: &User, more: &[(String, String)]) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    // (Where this program is root: what the user it goes on as finds.)
    if user.ids.is_some() { env.extend(crate::machine::environment(user)); }
    crate::machine::with(env, more)
}

/// The program, by its system's name for it.
const PROGRAM: &str = if cfg!(windows) { "Runner.Worker.exe" } else { "Runner.Worker" };

pub struct Worker { child: std::process::Child, to: std::io::PipeWriter, _from: std::io::PipeReader }

/// Whoever knows whether the job goes on.
pub trait Boss {
    /// By when it must have ended, once it was cancelled.
    fn cancelled(&self) -> Option<Instant>;
    /// Whether the machine is going away.
    fn leaving(&self) -> bool;
}

/// The settings beside the runner (`.env`), which its listener puts in its own environment and so in its worker's.
fn settings(text: &str) -> impl Iterator<Item = (&str, &str)> { text.lines().filter_map(|l| l.split_once('=').filter(|(k, _)| !k.is_empty())) }

impl Worker {
    /// Started in the runner's folder, as `user`, with this program's environment and `more` over it.
    /// `encoded`: the runner's just-in-time configuration, whose files it finds beside it as it would after GitHub's
    /// own listener. `info`: what "Set up job" shows of the image.
    pub fn start(user: &User, runner: &Path, job: &Value, encoded: &str, more: &[(String, String)], info: &Value) -> Result<Worker, String> {
        let at = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
        superci_core::route::files(encoded).step()?.into_iter().try_for_each(|(name, what)| {
            let p = runner.join(name);
            private(&p, &what).and_then(|()| user.owns(&p)).step().map_err(|e| at(&p, e))
        })?;
        if info.as_array().is_some_and(|i| !i.is_empty()) {
            let p = runner.join(".setup_info");
            // (The image's own groups stay: GitHub's say which image it is.)
            let mut all: Vec<Value> = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice(b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b)).ok()).unwrap_or_default();
            all.extend(info.as_array().into_iter().flatten().cloned());
            // (The one there may be root's, in a folder that is the runner's.)
            let _ = std::fs::remove_file(&p);
            let _ = std::fs::write(&p, Value::from(all).to_string()).and_then(|()| user.owns(&p));
        }
        let text = std::fs::read_to_string(runner.join(".env")).unwrap_or_default();
        let mut env = crate::machine::with(environment(user, &[]), &settings(&text).map(|(k, v)| (k.into(), v.into())).collect::<Vec<_>>());
        env = crate::machine::with(env, more);
        let program = runner.join("bin").join(PROGRAM);
        let ((its_in, to), (from, its_out)) = std::io::pipe().and_then(|a| std::io::pipe().map(|b| (a, b))).step().map_err(crate::report::said)?;
        let mut c = std::process::Command::new(&program);
        c.arg("spawnclient").args(names(&its_in, &its_out).step()?).current_dir(runner).env_clear().envs(&env).stdin(std::process::Stdio::null());
        inherit(&mut c, &its_in, &its_out);
        if user.ids.is_some() { user.runs(&mut c); }
        let child = c.spawn().map_err(|e| at(&program, e))?;
        drop((its_in, its_out));
        let mut w = Worker { child, to, _from: from };
        w.tell(JOB, &job.to_string()).step().map_err(|e| format!("GitHub's worker did not take the job: {e}"))?;
        Ok(w)
    }

    fn tell(&mut self, what: i32, text: &str) -> std::io::Result<()> {
        let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        self.to.write_all(&[&what.to_le_bytes()[..], &(text.len() as i32).to_le_bytes(), &text].concat())
    }

    /// Waits for the job's end, passing on a cancel; what the worker ended with. One that does not end in the time a
    /// cancelled job has is ended.
    pub fn finish(mut self, boss: &dyn Boss) -> i32 {
        let (mut cancelled, mut leaving) = (None, false);
        loop {
            match self.child.try_wait() { Ok(None) => {} ended => return ended.ok().flatten().and_then(|e| e.code()).unwrap_or(-1) }
            if cancelled.is_none() { if let Some(by) = boss.cancelled() { cancelled = Some(by); let _ = self.tell(CANCEL, ""); } }
            if !leaving && boss.leaving() { leaving = true; let _ = self.tell(MACHINE_ENDS, ""); }
            if cancelled.is_some_and(|by| Instant::now() > by) { let _ = self.child.kill(); }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// Writes a file that is its owner's alone.
fn private(at: &Path, what: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(at);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(at).and_then(|mut f| f.write_all(what))
}

/// The two pipes' names, as .NET's own pipes are named to a program: the number of each end.
#[cfg(unix)]
fn names(a: &std::io::PipeReader, b: &std::io::PipeWriter) -> Result<[String; 2], String> {
    use std::os::fd::AsRawFd;
    Ok([a.as_raw_fd().to_string(), b.as_raw_fd().to_string()])
}
#[cfg(windows)]
fn names(a: &std::io::PipeReader, b: &std::io::PipeWriter) -> Result<[String; 2], String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
    let of = |h: std::os::windows::io::RawHandle| {
        if unsafe { SetHandleInformation(h as _, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 { return Err(std::io::Error::last_os_error().to_string()) }
        Ok((h as usize).to_string())
    };
    Ok([of(a.as_raw_handle())?, of(b.as_raw_handle())?])
}

/// Leaves the two ends open in the program started (a pipe's are closed there otherwise).
fn inherit(c: &mut std::process::Command, a: &std::io::PipeReader, b: &std::io::PipeWriter) {
    #[cfg(unix)]
    {
        use std::os::{fd::AsRawFd, unix::process::CommandExt};
        let ends = [a.as_raw_fd(), b.as_raw_fd()];
        unsafe { c.pre_exec(move || (ends.map(|e| libc::fcntl(e, libc::F_SETFD, 0)) == [0; 2]).then_some(()).ok_or(std::io::Error::last_os_error())); }
    }
    #[cfg(windows)]
    let _ = (c, a, b);
}

/// One that goes on after its job was cancelled is told each thing once, and ended when its time is over.
#[cfg(unix)]
#[test]
fn a_worker_that_does_not_end_in_a_cancelled_jobs_time_is_ended() {
    struct Over(Instant);
    impl Boss for Over { fn cancelled(&self) -> Option<Instant> { Some(self.0) } fn leaving(&self) -> bool { true } }
    let ((mut said, to), (from, _its)) = (std::io::pipe().unwrap(), std::io::pipe().unwrap());
    let child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
    let began = Instant::now();
    assert_eq!(Worker { child, to, _from: from }.finish(&Over(began + Duration::from_millis(500))), -1);
    assert!(began.elapsed() < Duration::from_secs(20));
    let mut told = vec![];
    std::io::Read::read_to_end(&mut said, &mut told).unwrap();
    assert_eq!(told, [CANCEL.to_le_bytes(), [0; 4], MACHINE_ENDS.to_le_bytes(), [0; 4]].concat());
}

#[test]
fn how_a_worker_ended_is_said_as_github_says_it() {
    assert_eq!([100, 101, 102, 103, 104, 105, 1, -1].map(result), ["Succeeded", "SucceededWithIssues", "Failed", "Canceled", "Skipped", "Abandoned", "Failed", "Failed"]);
}
