//! `superci-host service create|delete`: `serve` started with this computer and kept running (a systemd user unit on
//! Linux, a LaunchAgent on a Mac), or no longer. Either leaves the jobs' VMs running when it stops or starts `serve`
//! again (their processes are their own: see `job`), so an update or a restart disrupts no job.
use crate::faults::Step;
use std::path::{Path, PathBuf};
use std::process::Command;

const UNIT: &str = "superci-host.service";
const AGENT: &str = "dev.superci.host";

/// Where its file goes: the user's systemd units, or LaunchAgents.
fn file(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") { return home.join("Library/LaunchAgents").join(format!("{AGENT}.plist")) }
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map_or_else(|| home.join(".config"), PathBuf::from).join("systemd/user").join(UNIT)
}

/// Runs a system tool; why not, when it failed.
fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(program).args(args).output().step().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("`{program} {}` failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim())) }
}

/// The user's id (for launchd's domain).
fn uid() -> u32 { unsafe { libc::getuid() } }

/// Writes the service for `serve` with these arguments and starts it (again, when it ran: with them now).
pub fn create(home: &Path, exe: &Path, serve: &[String], log: &Path) -> Result<PathBuf, String> {
    let at = file(home);
    std::fs::create_dir_all(at.parent().unwrap_or(home)).step().map_err(|e| e.to_string())?;
    let program: Vec<String> = std::iter::once(exe.display().to_string()).chain(std::iter::once("serve".to_string())).chain(serve.iter().cloned()).collect();
    if cfg!(target_os = "macos") {
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let args: String = program.iter().map(|a| format!("<string>{}</string>", esc(a))).collect();
        // (AbandonProcessGroup: its jobs' VMs outlive it.)
        std::fs::write(&at, format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>{AGENT}</string><key>ProgramArguments</key><array>{args}</array><key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>AbandonProcessGroup</key><true/><key>StandardOutPath</key><string>{log}</string><key>StandardErrorPath</key><string>{log}</string></dict></plist>
"#, log = esc(&log.display().to_string()))).map_err(|e| e.to_string())?;
        let domain = format!("gui/{}", uid());
        let _ = run("launchctl", &["bootout", &format!("{domain}/{AGENT}")]);
        run("launchctl", &["bootstrap", &domain, &at.to_string_lossy()]).step()?;
    } else {
        let quote = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"));
        let exec: Vec<String> = program.iter().map(|a| quote(a)).collect();
        // (KillMode=process: its jobs' VMs outlive it.)
        std::fs::write(&at, format!("[Unit]\nDescription=SuperCI: this computer's jobs\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nExecStart={}\nRestart=always\nRestartSec=5\nKillMode=process\nStandardOutput=append:{log}\nStandardError=append:{log}\n\n[Install]\nWantedBy=default.target\n", exec.join(" "), log = log.display())).step().map_err(|e| e.to_string())?;
        run("systemctl", &["--user", "daemon-reload"]).step()?;
        run("systemctl", &["--user", "enable", UNIT]).step()?;
        run("systemctl", &["--user", "restart", UNIT]).step()?;
    }
    Ok(at)
}

/// Stops the service and removes it; whether there was one.
pub fn delete(home: &Path) -> Result<bool, String> {
    let at = file(home);
    if !at.exists() { return Ok(false) }
    if cfg!(target_os = "macos") {
        let _ = run("launchctl", &["bootout", &format!("gui/{}/{AGENT}", uid())]);
    } else {
        run("systemctl", &["--user", "disable", "--now", UNIT]).step()?;
    }
    std::fs::remove_file(&at).step().map_err(|e| e.to_string())?;
    if !cfg!(target_os = "macos") { run("systemctl", &["--user", "daemon-reload"]).step()? }
    Ok(true)
}
