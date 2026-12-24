//! `COPY`, as Docker does it: a file to a name or into a folder, a folder's insides into a folder, several by `*` and
//! `?`. What it puts down belongs to the user jobs run as.
use std::io::Read;
use std::path::{Path, PathBuf};
use superci_core::git::{Entry, Kind};

use crate::faults::Step;
use crate::machine::User;

/// Takes a file away, or a folder with all in it: but nothing where something is mounted, at it or anywhere in it. What
/// is there is another folder's (a line may have put the machine's own `/dev` there), and would be gone from that one.
pub fn gone(at: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    if let Some(m) = mounted(at, &std::fs::read_to_string("/proc/self/mountinfo").step()?) { return Err(std::io::Error::other(format!("{} is mounted there", m.display()))) }
    if at.symlink_metadata()?.is_dir() { std::fs::remove_dir_all(at) } else { std::fs::remove_file(at) }
}

/// What is mounted at a folder or in it, by what the system says of all its mounts (each at the fifth word of a line).
#[cfg(any(target_os = "linux", test))]
fn mounted(at: &Path, all: &str) -> Option<PathBuf> {
    // (A space, a tab, a new line and a backslash in a name are written as numbers there.)
    let named = |m: &str| [("\\040", " "), ("\\011", "\t"), ("\\012", "\n"), ("\\134", "\\")].iter().fold(m.to_string(), |m, (n, c)| m.replace(n, c));
    all.lines().filter_map(|l| l.split(' ').nth(4)).map(|m| PathBuf::from(named(m))).find(|m| m.starts_with(at))
}

/// Whether a name fits a pattern: `*` for any letters, `?` for one.
fn fits(pattern: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pattern.chars().collect(), name.chars().collect());
    // (Where the last `*` was, and how far it reached: tried again one letter further on.)
    let (mut i, mut j, mut star) = (0, 0, None);
    while j < n.len() {
        if i < p.len() && (p[i] == '?' || p[i] == n[j]) && p[i] != '*' { i += 1; j += 1 }
        else if i < p.len() && p[i] == '*' { star = Some((i, j)); i += 1 }
        else if let Some((at, reached)) = star { i = at + 1; j = reached + 1; star = Some((at, j)) }
        else { return false }
    }
    p[i..].iter().all(|c| *c == '*')
}

/// The files `what` names in a folder, each with where it goes from the place copied to; none of a name when `what`
/// is one file, which takes the name of where it goes.
pub fn named<'a>(entries: &'a [Entry], what: &str) -> Vec<(&'a Entry, Option<String>)> {
    let what: Vec<&str> = what.split(['/', '\\']).filter(|p| !p.is_empty() && *p != ".").collect();
    entries.iter().filter_map(|e| {
        let path: Vec<&str> = e.path.split('/').collect();
        if path.len() < what.len() || !what.iter().zip(&path).all(|(w, p)| fits(w, p)) { return None }
        Some((e, (path.len() > what.len()).then(|| path[what.len()..].join("/"))))
    }).collect()
}

/// Where a `COPY` goes: its place, and whether that is a folder to put things in.
pub fn into(to: &str, dir: &Path) -> (PathBuf, bool) {
    let at = dir.join(to);
    let folder = to.ends_with(['/', '\\']) || to == "." || to.ends_with("/.") || at.is_dir();
    (at, folder)
}

/// Makes a folder and those it is in, where they are not there.
pub fn folder(at: &Path, user: &User) -> std::io::Result<()> {
    if at.is_dir() { return Ok(()) }
    above(at, user)?;
    std::fs::create_dir(at)?;
    user.owns(at)
}

/// Makes the folders something is in, where they are not there.
fn above(at: &Path, user: &User) -> std::io::Result<()> { at.parent().map_or(Ok(()), |up| folder(up, user)) }

/// Puts one file, program or link there, in place of what is.
pub fn put(kind: Kind, mut from: impl Read, at: &Path, user: &User) -> std::io::Result<()> {
    above(at, user)?;
    if std::fs::symlink_metadata(at).is_ok() { std::fs::remove_file(at).step()? }
    #[cfg(unix)]
    if kind == Kind::Link {
        let mut to = String::new();
        from.read_to_string(&mut to).step()?;
        std::os::unix::fs::symlink(to, at).step()?;
        return user.owns(at)
    }
    // (On Windows git leaves a link as a small file that says where it leads: so here.)
    std::io::copy(&mut from, &mut std::fs::File::create(at).step()?).step()?;
    #[cfg(unix)]
    std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(if kind == Kind::Program { 0o755 } else { 0o644 })).step()?;
    #[cfg(windows)]
    let _ = kind;
    user.owns(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry { Entry { path: path.into(), kind: Kind::File, id: String::new() } }

    #[test]
    fn a_folder_with_something_mounted_in_it_is_left_as_it_is() {
        let all = "22 1 0:21 / /proc rw - proc proc rw\n31 1 259:1 / / rw,relatime - ext4 /dev/root rw\n90 31 259:1 / /var/lib/it/base rw - ext4 /dev/root rw\n91 31 0:5 / /tmp/a\\040b/dev rw - devtmpfs udev rw\n";
        let at = |p: &str| mounted(Path::new(p), all).map(|m| m.display().to_string());
        assert_eq!((at("/var/lib/it"), at("/var/lib/it/base"), at("/tmp/a b")), (Some("/var/lib/it/base".into()), Some("/var/lib/it/base".into()), Some("/tmp/a b/dev".into())));
        assert_eq!((at("/var/lib/i"), at("/var/lib/it/base/x"), at("/tmp/a")), (None, None, None));
        // Nothing mounted: a file goes, a link and not what it leads to, a folder with all in it.
        let d = std::env::temp_dir().canonicalize().unwrap().join(format!("superci-gone-{}", std::process::id()));
        std::fs::create_dir_all(d.join("a/b")).unwrap();
        for f in ["a/b/c", "f"] { std::fs::write(d.join(f), "x").unwrap() }
        #[cfg(unix)]
        std::os::unix::fs::symlink(d.join("a"), d.join("l")).unwrap();
        #[cfg(unix)]
        gone(&d.join("l")).unwrap();
        gone(&d.join("f")).unwrap();
        assert!(d.join("a/b/c").exists() && !d.join("f").exists() && d.join("l").symlink_metadata().is_err());
        gone(&d).unwrap();
        assert!(!d.exists() && gone(&d).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_put_there_is_an_error() {
        let d = std::env::temp_dir().join(format!("superci-put-{}", std::process::id()));
        std::fs::create_dir_all(d.join("folder/in it")).unwrap();
        let me = User { name: String::new(), home: d.clone(), ids: None, env: None };
        assert!(put(Kind::File, &b"x"[..], &d.join("folder"), &me).is_err() && d.join("folder/in it").is_dir());
        for no in [&b"\xff"[..], b"a\0b"] { assert!(put(Kind::Link, no, &d.join("link"), &me).is_err()) }
        put(Kind::Link, &b"folder"[..], &d.join("link"), &me).unwrap();
        assert_eq!(std::fs::read_link(d.join("link")).unwrap(), Path::new("folder"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn names_as_docker_reads_them() {
        for (p, n) in [("*", "a"), ("*", ""), ("*.sh", "x.sh"), ("a*b*c", "a1b2b3c"), ("?x", "ax"), ("**", "a"), ("a", "a"), ("*", "*a")] { assert!(fits(p, n), "{p} {n}") }
        for (p, n) in [("*.sh", "x.sh2"), ("?", ""), ("?", "ab"), ("a", "b"), ("a*b", "ac"), ("", "a")] { assert!(!fits(p, n), "{p} {n}") }
    }

    #[test]
    fn a_folder_to_put_things_in_is_named_as_one_or_is_one() {
        let d = std::env::temp_dir();
        assert_eq!(["a/", ".", "a/.", "", "superci-none"].map(|to| into(to, &d).1), [true, true, true, true, false]);
    }

    #[test]
    fn a_file_a_folder_s_insides_and_several() {
        let all = [entry("Dockerfile"), entry("a.sh"), entry("b.sh"), entry("tools/one"), entry("tools/deep/two")];
        let got = |what: &str| named(&all, what).into_iter().map(|(e, to)| (e.path.clone(), to)).collect::<Vec<_>>();
        let s = |a: &str, b: Option<&str>| (a.to_string(), b.map(str::to_string));
        assert_eq!(got("a.sh"), [s("a.sh", None)]);
        assert_eq!(got("./tools/"), [s("tools/one", Some("one")), s("tools/deep/two", Some("deep/two"))]);
        assert_eq!(got("*.sh"), [s("a.sh", None), s("b.sh", None)]);
        assert_eq!(got("tools/*"), [s("tools/one", None), s("tools/deep/two", Some("two"))]);
        assert_eq!(got(".").len(), 5);
        assert_eq!(got("nothing"), []);
        assert_eq!(got("tools/one/x"), []);
    }
}
