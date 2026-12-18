//! Update only the menu app paired with this user's LaunchAgent. Swapping the two signed bundles leaves
//! a complete app at the installed path even over a crash. A running menu takes the update on relaunch.
use std::{
    ffi::CString,
    fs,
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Path, PathBuf},
    process::Command,
};

const REQUIREMENT: &str = r#"=anchor apple generic and identifier "dev.superci.mac" and certificate leaf[subject.OU] = "BUBFP6C3V8""#;

pub struct Installation {
    app: PathBuf,
    data: PathBuf,
}

fn version(app: &Path) -> Option<String> {
    let output = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn trusted(app: &Path) -> bool {
    let check = |args: &[&str]| {
        Command::new("/usr/bin/codesign")
            .args(args)
            .arg(app)
            .status()
            .is_ok_and(|s| s.success())
    };
    fs::symlink_metadata(app).is_ok_and(|m| m.is_dir() && m.uid() == unsafe { libc::getuid() })
        && check(&["--verify", "--strict", "--deep"])
        && check(&["--verify", "-R", REQUIREMENT])
}

fn swap(a: &Path, b: &Path) -> Result<(), String> {
    let path = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let (a, b) = (path(a)?, path(b)?);
    // SAFETY: both paths are live, NUL-terminated strings. Fail closed if volumes differ.
    if unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

/// Whether the app is not to be updated: `no-app-updates` in SuperCI's folder, unless the app asked for one update
/// anyway (`app-update-once`, its Update Now; taken away once tried).
pub fn opted_out(data: &Path) -> bool {
    data.join("no-app-updates").exists() && !asked_once(data)
}

/// Whether the app asked for one update though updates are off (`app-update-once`).
pub fn asked_once(data: &Path) -> bool {
    data.join("app-update-once").exists()
}

/// Updates the app to `target` on a thread of its own, when this computer's host may (the app in one place, not opted
/// out). The app's Update Now (`app-update-once`) is taken away once tried, whatever came of it, so it is tried once.
pub fn attempt(exe: &Path, folder: &Path, home: &Path, applications: &Path, target: &str) -> Option<std::thread::JoinHandle<()>> {
    let data = home.join(".superci");
    let once = asked_once(&data);
    let done = move || {
        if once {
            let _ = fs::remove_file(data.join("app-update-once"));
        }
    };
    let Some(app) = Installation::find_in(exe, folder, home, applications) else {
        if once {
            println!("SuperCI for Mac cannot update itself here (not in Applications, or installed twice).");
        }
        done();
        return None;
    };
    let target = target.to_owned();
    Some(std::thread::spawn(move || {
        if let Err(e) = app.update_to(&target) {
            println!("SuperCI for Mac could not update: {e}")
        }
        done();
    }))
}

impl Installation {
    pub fn find(exe: &Path, folder: &Path) -> Option<Self> {
        let home = PathBuf::from(std::env::var_os("HOME")?);
        Self::find_in(exe, folder, &home, Path::new("/Applications"))
    }

    fn find_in(exe: &Path, folder: &Path, home: &Path, applications: &Path) -> Option<Self> {
        let data = home.join(".superci");
        if exe != data.join("bin/superci-host")
            || !crate::service::serves(home, folder)
            || unsafe { libc::getuid() } == 0
            || opted_out(&data)
        {
            return None;
        }
        let mut apps = [
            home.join("Applications/SuperCI.app"),
            applications.join("SuperCI.app"),
        ]
        .into_iter()
        .filter(|p| p.is_dir());
        let app = apps.next()?;
        if apps.next().is_some() {
            return None;
        }
        Some(Self { app, data })
    }

    fn backup(&self) -> PathBuf {
        self.data.join("previous-app/SuperCI.app")
    }

    fn install(&self, candidate: &Path, target: &str) -> Result<(), String> {
        if version(candidate).as_deref() != Some(target)
            || !trusted(candidate)
            || !trusted(&self.app)
            || !Command::new("/usr/sbin/spctl")
                .args(["--assess", "--type", "execute"])
                .arg(candidate)
                .output()
                .is_ok_and(|o| o.status.success())
        {
            return Err("untrusted app or wrong version".into());
        }
        let previous = self.backup();
        if candidate != previous {
            fs::create_dir_all(previous.parent().unwrap()).map_err(|e| e.to_string())?;
            if previous.exists() {
                swap(candidate, &previous)?
            } else {
                fs::rename(candidate, &previous).map_err(|e| e.to_string())?
            }
        }
        swap(&self.app, &previous)?;
        if version(&self.app).as_deref() != Some(target) || !trusted(&self.app) {
            swap(&self.app, &previous)?;
            return Err("app verification failed after replacement, restored previous app".into());
        }
        println!("SuperCI for Mac {target} installed. Reopen the app to use it.");
        Ok(())
    }

    fn update_to(&self, target: &str) -> Result<(), String> {
        if version(&self.app).as_deref() == Some(target) || !trusted(&self.app) {
            return Ok(());
        }
        let zip = crate::update::download(target, "SuperCI-mac.zip")?;
        let stage = self.data.join(format!("app-update-{}", std::process::id()));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&stage)
            .map_err(|e| e.to_string())?;
        let unpack = || {
            let path = stage.join("app.zip");
            fs::write(&path, zip).map_err(|e| e.to_string())?;
            if !Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(path)
                .arg(&stage)
                .status()
                .is_ok_and(|s| s.success())
            {
                return Err("could not unpack SuperCI for Mac".into());
            }
            if opted_out(&self.data) {
                return Ok(());
            }
            self.install(&stage.join("SuperCI.app"), target)
        };
        let result = unpack();
        let _ = fs::remove_dir_all(stage);
        result
    }

    // Earlier hosts cannot update the menu. Restore the user's own signed copy on a downgrade.
    pub fn rollback(&self, current: &str, target: &str) -> Result<(), String> {
        let Some(old) = version(&self.backup()) else {
            return Ok(());
        };
        let target = target.to_owned();
        if version(&self.app).as_deref() == Some(current)
            && crate::newest([&old, &target].into_iter()) == Some(&target)
        {
            self.install(&self.backup(), &old)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("superci-app-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join(".superci")).unwrap();
        home
    }

    #[test]
    fn update_now_goes_past_the_opt_out_once() {
        let data = home("once").join(".superci");
        assert!(!opted_out(&data) && !asked_once(&data));
        fs::write(data.join("no-app-updates"), "").unwrap();
        assert!(opted_out(&data));
        fs::write(data.join("app-update-once"), "").unwrap();
        assert!(!opted_out(&data) && asked_once(&data));
        fs::remove_dir_all(data.parent().unwrap()).unwrap();
    }

    #[test]
    fn update_now_is_taken_away_when_this_host_cannot_update_the_app() {
        // (No host program of its own here, so no app it may update: Update Now is said and taken away, not kept.)
        let home = home("cannot");
        let data = home.join(".superci");
        let exe = data.join("bin/superci-host");
        fs::write(data.join("no-app-updates"), "").unwrap();
        fs::write(data.join("app-update-once"), "").unwrap();
        assert!(attempt(&exe, &data.join("host"), &home, &home.join("Applications"), "0.25.3").is_none());
        assert!(!asked_once(&data));
        assert!(opted_out(&data), "the opt-out stays");
        assert!(attempt(&exe, &data.join("host"), &home, &home.join("Applications"), "0.25.3").is_none());
        fs::remove_dir_all(home).unwrap();
    }
    #[test]
    fn signed_mac_upgrade_and_rollback() {
        let Some(root) = std::env::var_os("SUPERCI_SIGNED_APP_FIXTURES") else {
            return;
        };
        let root = PathBuf::from(root);
        let home = root.join("home");
        let data = home.join(".superci");
        let folder = data.join("host");
        let exe = data.join("bin/superci-host");
        let apps = root.join("old");
        let find = || Installation::find_in(&exe, &folder, &home, &apps);
        assert!(find().is_none());
        let agents = home.join("Library/LaunchAgents");
        fs::create_dir_all(&agents).unwrap();
        fs::write(
            agents.join("dev.superci.host.plist"),
            format!("<string>--folder={}</string>", folder.display()),
        )
        .unwrap();
        assert!(Installation::find_in(&home.join("bin/other"), &folder, &home, &apps).is_none());
        assert!(Installation::find_in(&exe, &data, &home, &apps).is_none());
        let second = home.join("Applications/SuperCI.app");
        fs::create_dir_all(&second).unwrap();
        assert!(find().is_none());
        fs::remove_dir(second).unwrap();
        fs::create_dir_all(&folder).unwrap();
        let installed = find().unwrap();
        let new = root.join("new/SuperCI.app");
        assert_eq!(version(&installed.app).as_deref(), Some("0.22.0"));
        assert!(installed.install(&new, "0.23.6").is_err());
        assert!(
            installed
                .install(&root.join("tampered/SuperCI.app"), "0.23.5")
                .is_err()
        );
        assert_eq!(version(&installed.app).as_deref(), Some("0.22.0"));
        assert!(trusted(&installed.app) && trusted(&new));
        let archive = root.join("v0.23.5/SuperCI-mac.zip");
        let bytes = fs::read(&archive).unwrap();
        fs::write(&archive, b"tampered").unwrap();
        assert!(
            installed
                .update_to("0.23.5")
                .unwrap_err()
                .contains("not signed")
        );
        assert_eq!(version(&installed.app).as_deref(), Some("0.22.0"));
        fs::write(&archive, bytes).unwrap();
        let opt_out = installed.data.join("no-app-updates");
        fs::write(&opt_out, "").unwrap();
        assert!(find().is_none());
        installed.update_to("0.23.5").unwrap();
        assert_eq!(version(&installed.app).as_deref(), Some("0.22.0"));
        assert!(!installed.backup().exists());
        fs::remove_file(opt_out).unwrap();
        installed.update_to("0.23.5").unwrap();
        installed.update_to("0.23.5").unwrap();
        assert_eq!(version(&installed.app).as_deref(), Some("0.23.5"));
        assert_eq!(version(&installed.backup()).as_deref(), Some("0.22.0"));
        installed.rollback("0.23.5", "0.21.9").unwrap();
        assert_eq!(version(&installed.app).as_deref(), Some("0.23.5"));
        installed.rollback("0.23.5", "0.23.4").unwrap();
        assert_eq!(version(&installed.app).as_deref(), Some("0.22.0"));
        assert_eq!(version(&installed.backup()).as_deref(), Some("0.23.5"));

        // After a rollback, the next two upgrades must replace an existing backup.
        // Going back one release must restore the immediately previous signed app.
        installed.update_to("0.23.5").unwrap();
        installed.update_to("0.23.6").unwrap();
        assert_eq!(version(&installed.app).as_deref(), Some("0.23.6"));
        assert_eq!(version(&installed.backup()).as_deref(), Some("0.23.5"));
        installed.rollback("0.23.6", "0.23.5").unwrap();
        assert_eq!(version(&installed.app).as_deref(), Some("0.23.5"));
        assert_eq!(version(&installed.backup()).as_deref(), Some("0.23.6"));

        // Update Now, with updates off: one update goes through, then the opt-out holds again.
        fs::write(installed.data.join("no-app-updates"), "").unwrap();
        assert!(attempt(&exe, &folder, &home, &apps, "0.23.6").is_none());
        fs::write(installed.data.join("app-update-once"), "").unwrap();
        attempt(&exe, &folder, &home, &apps, "0.23.6").unwrap().join().unwrap();
        assert_eq!(version(&installed.app).as_deref(), Some("0.23.6"));
        assert!(!asked_once(&installed.data) && opted_out(&installed.data));
    }
}
