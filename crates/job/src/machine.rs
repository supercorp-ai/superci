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
        if unsafe { libc::geteuid() } != 0 { return Ok(User { name: std::env::var("USER").unwrap_or_default(), home: std::env::var_os("HOME").map_or("/".into(), PathBuf::from), ids: None, env: None }) }
        let c = std::ffi::CString::new(name).unwrap_or_default();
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
                    let went = ids.as_ref().map_or([0; 3], |(uid, gid, name)| [libc::initgroups(name.as_ptr(), *gid as _), libc::setgid(*gid), libc::setuid(*uid)]);
                    (went == [0; 3]).then_some(()).ok_or(std::io::Error::last_os_error())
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
    let env = user.env.clone().unwrap_or_else(|| system(user));
    #[cfg(not(windows))]
    let env = env.into_iter().chain([("HOME", user.home.to_string_lossy().into_owned()), ("USER", user.name.clone()), ("LOGNAME", user.name.clone())].map(|(k, v)| (k.to_string(), v))).collect();
    env
}

/// What this system has there for everybody.
#[cfg(windows)]
fn system(_: &User) -> BTreeMap<String, String> { std::env::vars().chain(registry()).collect() }
#[cfg(target_os = "macos")]
fn system(_: &User) -> BTreeMap<String, String> { [("SHELL", "/bin/bash"), ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin"), ("LANG", "en_US.UTF-8")].map(|(k, v)| (k.into(), v.into())).into() }
#[cfg(not(any(windows, target_os = "macos")))]
fn system(user: &User) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = [("SHELL", "/bin/bash"), ("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"), ("LANG", "C.UTF-8")].map(|(k, v)| (k.into(), v.into())).into();
    // (GitHub's small image names the user's folder there as a shell would.)
    env.extend(etc_environment(&std::fs::read_to_string("/etc/environment").unwrap_or_default()).into_iter().map(|(k, v)| (k, v.replace("$HOME", &user.home.to_string_lossy()))));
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

/// Puts what an image's `ENV` lines set over it.
pub fn with(mut env: BTreeMap<String, String>, more: &[(String, String)]) -> BTreeMap<String, String> {
    for (k, v) in more {
        #[cfg(windows)]
        env.retain(|n, _| n == k || !crate::image::same(n, k));
        env.insert(k.clone(), v.clone());
    }
    env
}

#[test]
fn the_systems_environment_is_read_as_a_sign_in_reads_it() {
    let is = etc_environment("# X=1\n=2\nnothing\nexport A=\"b c\"\nB='d'\nC=\"e\nD = f\n");
    assert_eq!(is, [("A", "b c"), ("B", "d"), ("C", "\"e"), ("D", "f")].map(|(k, v)| (k.to_string(), v.to_string())));
}
