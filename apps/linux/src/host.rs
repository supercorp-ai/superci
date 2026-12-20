//! superci-host, as the app runs it (Host.swift's HostProgram): its folder, its program (a copy in SuperCI's folder:
//! it updates itself to its control plane's version), and the commands the app gives it.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use superci_app_model::{host_folder, install_host, superci_home, version_numbers, Folder, HostService, Kept, Settings};

/// SuperCI's folder: SUPERCI_HOME, else ~/.superci.
pub fn home() -> PathBuf {
    let h = std::env::var("HOME").unwrap_or_default();
    superci_home(std::env::var("SUPERCI_HOME").ok().as_deref(), Path::new(&h))
}

pub fn folder() -> Folder { Folder(host_folder(&home())) }

/// The app's settings file: $XDG_CONFIG_HOME/superci/app.json (else ~/.config).
pub fn kept_file() -> PathBuf {
    let config = std::env::var("XDG_CONFIG_HOME").ok().filter(|c| !c.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"));
    config.join("superci/app.json")
}

pub fn kept() -> Kept { Kept::read(&kept_file()) }

/// This computer's CPUs and memory.
pub fn machine() -> superci_app_model::Resources {
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    let kb = std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| m.lines().find_map(|l| l.strip_prefix("MemTotal:").and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok()))).unwrap_or(0);
    superci_app_model::Resources { cpus, memory_gb: (kb >> 20) as u32 }
}

pub fn settings() -> Settings { Settings::load(&kept(), machine()) }

/// The program the app brings: SUPERCI_HOST_PROGRAM, else beside the app (a package's /usr/lib/superci), else none.
fn bundled() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SUPERCI_HOST_PROGRAM").filter(|p| !p.is_empty()) { return Some(PathBuf::from(p)) }
    let me = std::env::current_exe().ok()?;
    let dir = me.parent()?;
    [dir.join("superci-host"), dir.join("../lib/superci/superci-host")].into_iter().find(|p| p.is_file())
}

fn version(p: &Path) -> Vec<u64> {
    Command::new(p).arg("--version").stderr(Stdio::null()).output().ok().filter(|o| o.status.success())
        .map(|o| version_numbers(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
}

/// The program to run: SUPERCI_HOST_PROGRAM as it is; else the copy in SuperCI's folder, installed from the app's
/// once (and again when the app brings a newer one, until it joins: then it follows its control plane).
pub fn program() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("SUPERCI_HOST_PROGRAM").filter(|p| !p.is_empty()) { return Some(PathBuf::from(p)) }
    let inside = bundled()?;
    let copy = home().join("bin/superci-host");
    if install_host(&version(&copy), &version(&inside), folder().joined()) {
        let part = copy.with_extension("part");
        let done = std::fs::create_dir_all(copy.parent()?).and_then(|_| { let _ = std::fs::remove_file(&part); std::fs::copy(&inside, &part) }).and_then(|_| std::fs::rename(&part, &copy));
        if done.is_err() { return Some(inside) }
    }
    Some(copy)
}

/// Runs superci-host with these words: whether it succeeded, and what it said.
pub fn run(args: &[&str]) -> (bool, String) {
    let Some(p) = program() else { return (false, "superci-host is missing from this app.".into()) };
    match Command::new(p).args(args).stdin(Stdio::null()).output() {
        Ok(o) => (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)).trim().to_string()),
        Err(e) => (false, e.to_string()),
    }
}

/// Its service for this computer's folder (none when it cannot say).
pub fn service() -> Option<HostService> {
    let (ok, said) = run(&["service", "retrieve"]);
    if !ok { return None }
    serde_json::from_str(&said).ok()
}

/// Serves with this computer (a systemd user service, started now and at login), with these settings: the app's,
/// unless the command line made the one running (then it stays the command line's, its settings now these).
pub fn serve(s: &Settings) -> (bool, String) {
    let cli = service().is_some_and(|s| s.service && !s.by_app);
    let flags = s.flags_for(false);
    let mut args: Vec<&str> = vec!["service", "create"];
    args.extend(flags.iter().map(String::as_str));
    if !cli { args.push("--by-app") }
    run(&args)
}

/// Stops its service (and the jobs running, when `end_jobs`).
pub fn stop(end_jobs: bool) -> (bool, String) {
    if end_jobs { run(&["service", "delete", "--end-jobs"]) } else { run(&["service", "delete"]) }
}

/// Starts joining a control plane in the background (its code then in `joining.json`).
pub fn join(plane: &str, name: &str) -> std::io::Result<std::process::Child> {
    let p = program().ok_or_else(|| std::io::Error::other("superci-host is missing from this app."))?;
    let mut c = Command::new(p);
    c.arg("join").arg(format!("--plane={plane}"));
    if !name.is_empty() { c.arg(format!("--name={name}")); }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
}

/// This computer's name, as its host name says it.
pub fn machine_name() -> String {
    std::fs::read_to_string("/etc/hostname").map(|h| h.trim().to_string()).ok().filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok()).unwrap_or_default()
}

/// Whether the app opens at login (an XDG autostart entry, opening it in the background).
pub fn autostart_file() -> PathBuf {
    let config = std::env::var("XDG_CONFIG_HOME").ok().filter(|c| !c.is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config"));
    config.join("autostart/dev.superci.SuperCI.desktop")
}

pub fn set_autostart(on: bool) -> std::io::Result<()> {
    let f = autostart_file();
    if !on { return match std::fs::remove_file(&f) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e), _ => Ok(()) } }
    std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")))?;
    let exe = std::env::current_exe()?;
    std::fs::write(f, format!("[Desktop Entry]\nType=Application\nName=SuperCI\nIcon=dev.superci.SuperCI\nExec=\"{}\" --background\nX-GNOME-Autostart-enabled=true\nNoDisplay=true\n", exe.display()))
}
