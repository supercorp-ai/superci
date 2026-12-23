//! `COPY`, as Docker does it: a file to a name or into a folder, a folder's insides into a folder, several by `*` and
//! `?`. What it puts down belongs to the user jobs run as.
use std::io::Read;
use std::path::{Path, PathBuf};
use superci_core::git::{Entry, Kind};

use crate::machine::User;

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
    if let Some(up) = at.parent() { folder(up, user)? }
    std::fs::create_dir(at)?;
    user.owns(at)
}

/// Puts one file, program or link there, in place of what is.
pub fn put(kind: Kind, mut from: impl Read, at: &Path, user: &User) -> std::io::Result<()> {
    if let Some(up) = at.parent() { folder(up, user)? }
    if std::fs::symlink_metadata(at).is_ok() { std::fs::remove_file(at)? }
    #[cfg(unix)]
    if kind == Kind::Link {
        let mut to = String::new();
        from.read_to_string(&mut to)?;
        std::os::unix::fs::symlink(to, at)?;
        return user.owns(at)
    }
    // (On Windows git leaves a link as a small file that says where it leads: so here.)
    std::io::copy(&mut from, &mut std::fs::File::create(at)?)?;
    #[cfg(unix)]
    std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(if kind == Kind::Program { 0o755 } else { 0o644 }))?;
    #[cfg(windows)]
    let _ = kind;
    user.owns(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry { Entry { path: path.into(), kind: Kind::File, id: String::new() } }

    #[test]
    fn names_as_docker_reads_them() {
        for (p, n) in [("*", "a"), ("*", ""), ("*.sh", "x.sh"), ("a*b*c", "a1b2b3c"), ("?x", "ax"), ("**", "a"), ("a", "a")] { assert!(fits(p, n), "{p} {n}") }
        for (p, n) in [("*.sh", "x.sh2"), ("?", ""), ("?", "ab"), ("a", "b"), ("a*b", "ac"), ("", "a")] { assert!(!fits(p, n), "{p} {n}") }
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
