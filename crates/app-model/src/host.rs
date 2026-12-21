//! superci-host, as an app runs it (Host.swift's HostProgram): its folder, its program (a copy in SuperCI's folder: it
//! updates itself to its control plane's version), the commands the app gives it, and the host following the app (it
//! starts as the app opens, and stops as the app quits, after its jobs when the person asks so).
use crate::lifecycle::{self, HostService, Launch, Quit};
use crate::{host_folder, install_host, version_numbers, Folder, Kept, Settings};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// Where an app finds superci-host and keeps its own settings.
#[derive(Clone, Debug)]
pub struct Host {
    /// SuperCI's folder (`superci_home`).
    pub superci: PathBuf,
    /// The app's settings file.
    pub kept_file: PathBuf,
    /// The program the app brings (beside it, or in its package), if any.
    pub bundled: Option<PathBuf>,
    /// A program given to run as it is (`SUPERCI_HOST_PROGRAM`), in place of the copy.
    pub given: Option<PathBuf>,
    /// Whether this is a Mac (its `--macos-jobs` and x64 flags given).
    pub mac: bool,
}

/// superci-host's version, as `--version` says it (none: not one that runs).
fn version(p: &std::path::Path) -> Vec<u64> {
    Command::new(p).arg("--version").stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())
        .map(|o| version_numbers(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

impl Host {
    pub fn folder(&self) -> Folder { Folder(host_folder(&self.superci)) }
    pub fn kept(&self) -> Kept { Kept::read(&self.kept_file) }

    /// The program to run: the one given as it is; else the copy in SuperCI's folder, installed from the app's once
    /// (and again when the app brings a newer one, until it joins: then it follows its control plane).
    pub fn program(&self) -> Option<PathBuf> {
        if let Some(p) = &self.given { return Some(p.clone()) }
        let inside = self.bundled.clone()?;
        let copy = self.superci.join(format!("bin/superci-host{}", std::env::consts::EXE_SUFFIX));
        if install_host(&version(&copy), &version(&inside), self.folder().joined()) {
            let part = copy.with_extension("part");
            let parent = copy.parent().map(PathBuf::from).unwrap_or_default();
            let done = std::fs::create_dir_all(parent).and_then(|_| { let _ = std::fs::remove_file(&part); std::fs::copy(&inside, &part) }).and_then(|_| std::fs::rename(&part, &copy));
            if done.is_err() { return Some(inside) }
        }
        Some(copy)
    }

    /// superci-host run with these words: whether it succeeded, and what it said.
    pub fn run(&self, args: &[&str]) -> (bool, String) {
        let Some(p) = self.program() else { return (false, "superci-host is missing from this app.".into()) };
        let mut c = Command::new(p);
        c.args(args).stdin(Stdio::null());
        hidden(&mut c);
        match c.output() {
            Ok(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_string()),
            Err(e) => (false, e.to_string()),
        }
    }

    /// Its service for this computer's folder (none when it cannot say).
    pub fn service(&self) -> Option<HostService> {
        let (ok, said) = self.run(&["service", "retrieve"]);
        if !ok { return None }
        serde_json::from_str(&said).ok()
    }

    /// Serves with this computer (started now and at sign-in), with these settings: the app's, unless the command line
    /// made the one running (then it stays the command line's, its settings now these).
    pub fn serve(&self, s: &Settings) -> (bool, String) {
        let cli = self.service().is_some_and(|s| s.service && !s.by_app);
        let flags = s.flags_for(self.mac);
        let mut args: Vec<&str> = vec!["service", "create"];
        args.extend(flags.iter().map(String::as_str));
        if !cli { args.push("--by-app") }
        self.run(&args)
    }

    /// Stops its service (and the jobs running, when `end_jobs`).
    pub fn stop(&self, end_jobs: bool) -> (bool, String) {
        if end_jobs { self.run(&["service", "delete", "--end-jobs"]) } else { self.run(&["service", "delete"]) }
    }

    /// Starts joining a control plane in the background (its code then in `joining.json`).
    pub fn join(&self, plane: &str, name: &str) -> std::io::Result<Child> {
        let p = self.program().ok_or_else(|| std::io::Error::other("superci-host is missing from this app."))?;
        let mut c = Command::new(p);
        c.arg("join").arg(format!("--plane={plane}"));
        if !name.is_empty() { c.arg(format!("--name={name}")); }
        hidden(&mut c);
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
    }

    /// Takes this computer out of every CI it joined: its jobs ended, its key, images and caches removed.
    pub fn leave(&self) -> (bool, String) { self.run(&["delete", "--confirm"]) }

    /// As the app opens: a pause made only to quit taken back, then its service started, or taken as the app's. What
    /// went wrong, if anything.
    pub fn opened(&self, machine: crate::Resources) -> Option<String> {
        let mut k = self.kept();
        let f = self.folder();
        if k.paused_to_quit == Some(true) { let _ = f.set_paused(false); k.paused_to_quit = None; }
        let joined = f.joined();
        let adopted = k.adopted == Some(true);
        k.adopted = Some(true);
        let _ = k.write(&self.kept_file);
        let service = if joined { self.service() } else { None };
        match lifecycle::launch(joined, service, adopted) {
            Launch::Start | Launch::Adopt => {
                let (ok, said) = self.serve(&Settings::load(&self.kept(), machine));
                (!ok).then(|| format!("Not started: {said}"))
            }
            Launch::Nothing => None,
        }
    }

    /// The app asked to quit, with `running` jobs: quit now (its service stopped first, when it is the app's), or ask.
    pub fn quit(&self, running: usize) -> Quit {
        let q = lifecycle::quit(self.service(), running);
        if let Quit::Now { stop: true } = q { let _ = self.stop(false); }
        q
    }

    /// Quitting once its jobs finish: paused now (by the app, for quitting only, unless the person paused it).
    pub fn wait_to_quit(&self) {
        let f = self.folder();
        if f.paused() { return }
        let mut k = self.kept();
        k.paused_to_quit = Some(true);
        let _ = k.write(&self.kept_file);
        let _ = f.set_paused(true);
    }

    /// Keeps running after all, or quits now its jobs are done: the pause made to quit taken back.
    pub fn unpause_from_quit(&self) {
        let mut k = self.kept();
        if k.paused_to_quit.take() == Some(true) { let _ = self.folder().set_paused(false); let _ = k.write(&self.kept_file); }
    }

    /// Its jobs done while waiting to quit: its service stopped and the pause made to quit taken back.
    pub fn finish_quitting(&self) {
        let _ = self.stop(false);
        self.unpause_from_quit();
    }

    /// Paused, or resumed: what it is now.
    pub fn toggle_pause(&self) -> std::io::Result<bool> {
        let f = self.folder();
        let now = !f.paused();
        f.set_paused(now)?;
        Ok(now)
    }
}

/// On Windows, no console window for the program it runs.
fn hidden(c: &mut Command) {
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; c.creation_flags(0x0800_0000); }
    #[cfg(not(windows))]
    let _ = c;
}
