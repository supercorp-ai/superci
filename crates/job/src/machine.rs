//! The machine this is on, as a job's steps find it: the user they run as, and what is in their environment before
//! anything of the job or its image is.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The user jobs run as. (`ids`: none where this program is that user already, or on Windows. `env`: what their programs
/// find in the environment, where that is known, as in a job's step; else read from the machine.)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct User { pub name: String, pub home: PathBuf, pub ids: Option<(u32, u32)>, pub env: Option<BTreeMap<String, String>> }

impl User {
    #[cfg(unix)]
    pub fn find(name: &str) -> Result<User, String> {
        // (Not root: a person's own trial, or a test. The lines and the job run as who started it.)
        if unsafe { libc::geteuid() } != 0 { return Ok(User { name: std::env::var("USER").unwrap_or_default(), home: std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into()), ids: None, env: None }) }
        let c = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
        let p = unsafe { libc::getpwnam(c.as_ptr()) };
        if p.is_null() { return Err(format!("this machine has no user {name}")) }
        let (uid, gid, home) = unsafe { ((*p).pw_uid, (*p).pw_gid, std::ffi::CStr::from_ptr((*p).pw_dir)) };
        Ok(User { name: name.into(), home: home.to_string_lossy().into_owned().into(), ids: Some((uid, gid)), env: None })
    }
    #[cfg(windows)]
    pub fn find(_: &str) -> Result<User, String> {
        Ok(User { name: std::env::var("USERNAME").unwrap_or_default(), home: std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| r"C:\".into()), ids: None, env: None })
    }

    /// Has a program run as this user, in all their groups, and in a session of its own (so all it leaves can be found).
    pub fn runs(&self, c: &mut std::process::Command) {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let ids = self.ids.map(|(u, g)| (u, g, std::ffi::CString::new(self.name.as_str()).unwrap_or_default()));
            unsafe {
                c.pre_exec(move || {
                    libc::setsid();
                    if let Some((uid, gid, name)) = &ids {
                        if libc::initgroups(name.as_ptr(), *gid as _) != 0 || libc::setgid(*gid) != 0 || libc::setuid(*uid) != 0 { return Err(std::io::Error::last_os_error()) }
                    }
                    Ok(())
                });
            }
        }
        #[cfg(windows)]
        let _ = c;
    }

    /// Gives a file or folder to this user (a link itself, not what it names).
    pub fn owns(&self, path: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        if let Some((uid, gid)) = self.ids { return std::os::unix::fs::lchown(path, Some(uid), Some(gid)) }
        let _ = path;
        Ok(())
    }
}

/// `/etc/environment` as a sign-in reads it (GitHub's images say there where their tools are): `NAME=value`, the value
/// perhaps in quotes.
pub fn etc_environment(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| {
        let l = l.trim().trim_start_matches("export ");
        let (k, v) = l.split_once('=').filter(|(k, _)| !k.is_empty() && !l.starts_with('#'))?;
        let v = v.trim();
        let v = ['"', '\''].iter().find_map(|q| v.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(v);
        Some((k.trim().to_string(), v.to_string()))
    }).collect()
}

/// What a program of a job's finds in its environment on this machine as it is now (a line may have changed it).
pub fn environment(user: &User) -> BTreeMap<String, String> {
    let home = user.home.to_string_lossy().into_owned();
    if let Some(known) = &user.env {
        let mut env = known.clone();
        for (k, v) in [("HOME", &home), ("USER", &user.name), ("LOGNAME", &user.name)] { if !cfg!(windows) { env.insert(k.into(), v.clone()); } }
        return env
    }
    let mut env: BTreeMap<String, String> = BTreeMap::new();
    if cfg!(windows) {
        env.extend(std::env::vars());
        env.extend(registry());
        return env
    }
    for (k, v) in [("HOME", home.as_str()), ("USER", &user.name), ("LOGNAME", &user.name), ("SHELL", "/bin/bash")] { env.insert(k.into(), v.into()); }
    if cfg!(target_os = "macos") {
        env.insert("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin".into());
        env.insert("LANG".into(), "en_US.UTF-8".into());
    } else {
        env.insert("PATH".into(), "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into());
        env.insert("LANG".into(), "C.UTF-8".into());
        // (GitHub's small image names the user's folder there as a shell would.)
        env.extend(etc_environment(&std::fs::read_to_string("/etc/environment").unwrap_or_default()).into_iter().map(|(k, v)| (k, v.replace("$HOME", &home))));
    }
    env
}

/// Windows keeps its environment in its registry, and an installer writes there: read anew, the machine's then the
/// user's, whose PATH comes after the machine's.
#[cfg(windows)]
fn registry() -> BTreeMap<String, String> {
    let script = "$e = @{}; foreach ($t in 'Machine', 'User') { [Environment]::GetEnvironmentVariables($t).GetEnumerator() | % { if ($_.Key -eq 'Path' -and $e.Path) { $e.Path += ';' + $_.Value } else { $e[$_.Key] = $_.Value } } }; $e | ConvertTo-Json -Compress";
    let o = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", script]).output();
    o.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default()
}
#[cfg(not(windows))]
fn registry() -> BTreeMap<String, String> { BTreeMap::new() }

/// Puts what an image's `ENV` lines set over it.
pub fn with(mut env: BTreeMap<String, String>, more: &[(String, String)]) -> BTreeMap<String, String> {
    for (k, v) in more {
        env.retain(|n, _| n == k || !crate::image::same(n, k));
        env.insert(k.clone(), v.clone());
    }
    env
}
