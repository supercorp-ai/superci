//! SuperCI for Windows updated by its host, as SuperCI for Mac is: once the host runs its control plane's version, the
//! app installed for this person (`%LOCALAPPDATA%\Programs\SuperCI`, its version in `version` there) is moved to it
//! with that release's installer, checked by the signature made with SuperCI's release key (as the host's own update
//! is), run silently. An app that was open is opened again, in the tray. `no-app-updates` in SuperCI's folder turns this
//! off; `app-update-once` (the app's Update Now) asks for one update all the same.
use std::path::{Path, PathBuf};

/// The installer's file on each release.
pub const SETUP: &str = "SuperCI-windows-x64-setup.exe";

/// Where the installer puts the app for this person.
pub fn installed(local_app_data: &Path) -> PathBuf { local_app_data.join("Programs").join("SuperCI") }

/// The version of the app installed there (none: no app, or one that says none).
pub fn version(app: &Path) -> Option<String> {
    std::fs::read_to_string(app.join("version")).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Whether the app at `installed` is moved to `target`: older than it, and updates not turned off (or asked for once).
pub fn wanted(data: &Path, installed: Option<&str>, target: &str) -> bool {
    let Some(have) = installed else { return false };
    let off = data.join("no-app-updates").exists() && !data.join("app-update-once").exists();
    let (target, have) = (target.to_string(), have.to_string());
    !off && target != have && crate::newest([&target, &have].into_iter()) == Some(&target)
}

/// Updates the app to `target` on a thread of its own when `wanted`; the app's Update Now taken away once tried.
pub fn attempt(data: &Path, local_app_data: &Path, target: &str) -> Option<std::thread::JoinHandle<()>> {
    let app = installed(local_app_data);
    let once = data.join("app-update-once");
    if !wanted(data, version(&app).as_deref(), target) {
        let _ = std::fs::remove_file(&once);
        return None
    }
    let (data, target) = (data.to_path_buf(), target.to_string());
    Some(std::thread::spawn(move || {
        match update(&data, &app, &target) {
            Ok(()) => println!("SuperCI for Windows is {target} now."),
            Err(e) => println!("SuperCI for Windows could not update: {e}"),
        }
        let _ = std::fs::remove_file(once);
    }))
}

fn update(data: &Path, app: &Path, target: &str) -> Result<(), String> {
    let body = crate::update::download(target, SETUP)?;
    let setup = data.join(format!("{SETUP}.{}", std::process::id()));
    std::fs::write(&setup, body).map_err(|e| format!("{}: {e}", setup.display()))?;
    let open = running();
    // (The installer closes the app, puts the new one in its place and keeps the choices made when it was installed.)
    let ran = run(&setup, &["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS"]);
    let _ = std::fs::remove_file(&setup);
    ran?;
    if version(app).as_deref() != Some(target) { return Err(format!("its installer left {:?}", version(app))) }
    if open { crate::os::spawn_apart(std::process::Command::new(app.join("SuperCI.exe")).arg("--background")).map_err(|e| e.to_string())?; }
    Ok(())
}

/// Runs the installer, five minutes at most.
fn run(setup: &Path, args: &[&str]) -> Result<(), String> {
    let mut c = std::process::Command::new(setup).args(args).spawn().map_err(|e| e.to_string())?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(300);
    loop {
        match c.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(s)) => return Err(format!("its installer ended with {s}")),
            Ok(None) if std::time::Instant::now() > until => { let _ = c.kill(); return Err("its installer did not end in five minutes".into()) }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(500)),
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// Whether the app runs now (for this person: Task Scheduler runs the host in their session).
fn running() -> bool {
    let out = std::process::Command::new("tasklist").args(["/FI", "IMAGENAME eq SuperCI.exe", "/FO", "CSV", "/NH"]).output();
    out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("\"SuperCI.exe\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_older_app_is_updated_and_only_when_updates_are_on_or_asked_for_once() {
        let data = std::env::temp_dir().join(format!("superci-app-update-windows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        assert!(wanted(&data, Some("0.26.0"), "0.27.0"));
        assert!(!wanted(&data, Some("0.27.0"), "0.27.0"));
        assert!(!wanted(&data, Some("0.28.0"), "0.27.0"));
        assert!(!wanted(&data, None, "0.27.0"));
        std::fs::write(data.join("no-app-updates"), "").unwrap();
        assert!(!wanted(&data, Some("0.26.0"), "0.27.0"));
        std::fs::write(data.join("app-update-once"), "").unwrap();
        assert!(wanted(&data, Some("0.26.0"), "0.27.0"));
        let app = installed(Path::new("C:/Users/me/AppData/Local"));
        assert_eq!(app, Path::new("C:/Users/me/AppData/Local").join("Programs").join("SuperCI"));
        std::fs::write(data.join("version"), "0.27.0\r\n").unwrap();
        assert_eq!(version(&data).as_deref(), Some("0.27.0"));
        assert_eq!(version(&data.join("none")), None);
    }
}
