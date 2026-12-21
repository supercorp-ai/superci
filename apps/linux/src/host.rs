//! superci-host, as the app runs it (Host.swift's HostProgram): its folder, its program (a copy in SuperCI's folder:
//! it updates itself to its control plane's version), and the commands the app gives it.
use std::path::{Path, PathBuf};
use superci_app_model::host::Host;
use superci_app_model::{host_folder, superci_home, Folder, HostService, Kept, Settings};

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

/// superci-host as this app runs it (the app model's `Host`): the program it brings is SUPERCI_HOST_PROGRAM, else
/// beside the app (a package's /usr/lib/superci).
pub fn host() -> Host {
    let given = std::env::var_os("SUPERCI_HOST_PROGRAM").filter(|p| !p.is_empty()).map(PathBuf::from);
    let bundled = std::env::current_exe().ok().and_then(|me| {
        let dir = me.parent()?.to_path_buf();
        [dir.join("superci-host"), dir.join("../lib/superci/superci-host")].into_iter().find(|p| p.is_file())
    });
    Host { superci: home(), kept_file: kept_file(), bundled, given, mac: false }
}

/// Runs superci-host with these words: whether it succeeded, and what it said.
pub fn run(args: &[&str]) -> (bool, String) { host().run(args) }

/// Its service for this computer's folder (none when it cannot say).
pub fn service() -> Option<HostService> { host().service() }

/// Serves with this computer (a systemd user service, started now and at login), with these settings: the app's,
/// unless the command line made the one running (then it stays the command line's, its settings now these).
pub fn serve(s: &Settings) -> (bool, String) { host().serve(s) }

/// Stops its service (and the jobs running, when `end_jobs`).
pub fn stop(end_jobs: bool) -> (bool, String) { host().stop(end_jobs) }

/// Starts joining a control plane in the background (its code then in `joining.json`).
pub fn join(plane: &str, name: &str) -> std::io::Result<std::process::Child> { host().join(plane, name) }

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
