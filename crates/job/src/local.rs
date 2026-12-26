//! An image's folder as it is on this computer's disk, for one tried before it is pushed: read as git would keep it, so
//! what is made of it here is the very image a job gets once it is committed.
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use superci_core::dockerfile::{self, Base, File};
use superci_core::git::{self, Entry, Kind, Repo};
use superci_core::job_image::Shared;
use superci_core::listener::{part, Folder, Given, Part, Source, Stop};

use crate::faults::Step;
use crate::net::Net;
use crate::report::said as why;

/// The folders of a checkout on this disk: `top`, the one its images are in (`.github/images`).
pub struct Disk { pub top: PathBuf, checkout: Option<PathBuf>, pub site: String, /** Its repository's name at its site ("acme/app"), where git says it. */ pub repo: String }

/// Where a repository's own images are, at each of the two.
pub const FOLDERS: [&str; 2] = [".github/images", ".gitlab/images"];

fn git(at: &Path, args: &[&str]) -> Option<Vec<u8>> {
    Command::new("git").arg("-C").arg(at).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok().filter(|o| o.status.success()).map(|o| o.stdout)
}
fn said(at: &Path, args: &[&str]) -> Option<String> { git(at, args).map(|o| String::from_utf8_lossy(&o).trim().to_string()).filter(|t| !t.is_empty()) }

/// A repository's site and name by its address (`git@github.com:acme/app.git`, `https://gitlab.com/acme/ios/app`).
pub fn named_by(url: &str) -> Option<(String, String)> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split_once('@').map_or(rest, |(_, r)| r);
    let (host, path) = rest.split_once([':', '/'])?;
    // (A port of its own is ssh's, not the site's.)
    let path = path.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches('/').trim_end_matches('/').trim_end_matches(".git");
    (host.contains('.') && path.contains('/')).then(|| (format!("https://{host}"), path.to_string()))
}

impl Disk {
    /// No folder at all: for one of SuperCI's own images alone.
    pub fn none() -> Disk { Disk { top: PathBuf::new(), checkout: None, site: "https://github.com".into(), repo: String::new() } }

    /// The images' folder an image of this name is in, from `from` (any folder of a checkout) up to its top; or `name` as a
    /// folder itself (`./images/ios`). With the image's name.
    pub fn find(from: &Path, name: &str) -> Result<(Disk, String), String> {
        let checkout = said(from, &["rev-parse", "--show-toplevel"]).map(PathBuf::from);
        let of = |folder: &Path| {
            let folder = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
            let name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or("a disk's own top is no image")?;
            let origin = checkout.as_ref().and_then(|c| said(c, &["remote", "get-url", "origin"])).and_then(|u| named_by(&u));
            let (site, repo) = origin.unwrap_or(("https://github.com".into(), String::new()));
            let checkout = checkout.as_ref().and_then(|c| c.canonicalize().ok()).filter(|c| folder.starts_with(c));
            Ok((Disk { top: folder.parent().unwrap_or(Path::new("/")).into(), checkout, site, repo }, name))
        };
        if name.contains(['/', '\\']) || name == "." { return of(&from.join(name)) }
        let top = checkout.clone().unwrap_or_else(|| from.into());
        match FOLDERS.iter().map(|f| top.join(f).join(name)).find(|p| p.join("Dockerfile").is_file()) {
            Some(p) => of(&p),
            None => Err(format!("There is no {}/{name}/Dockerfile in {}. An image is a folder with a Dockerfile in it", FOLDERS[0], top.display())),
        }
    }

    /// A folder as git would keep it now: its files with their hashes, those git leaves out left out.
    fn entries(&self, folder: &Path) -> Result<Vec<Entry>, String> {
        let listed = self.checkout.as_ref().and_then(|c| git(c, &["-c", "core.quotepath=false", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", &folder.strip_prefix(c).unwrap_or(folder).to_string_lossy()]).map(|o| (c, o)));
        let mut all = vec![];
        let mut files: Vec<PathBuf> = match &listed {
            Some((c, o)) => String::from_utf8_lossy(o).split('\0').filter(|f| !f.is_empty()).map(|f| c.join(f)).collect(),
            None => walk(folder, &mut all).step().map(|()| all).map_err(why)?,
        };
        files.sort();
        files.dedup();
        let mut out = vec![];
        let mut plain = vec![];
        // (One deleted since it was added is listed still.)
        files.iter().filter_map(|f| f.symlink_metadata().ok().filter(|m| !m.is_dir()).map(|m| (f, m))).try_for_each(|(f, meta)| {
            let path = f.strip_prefix(folder).unwrap_or(f).to_string_lossy().replace('\\', "/");
            if meta.is_symlink() {
                let to = std::fs::read_link(f).step().map_err(why)?.to_string_lossy().replace('\\', "/");
                out.push(Entry { path, kind: Kind::Link, id: git::blob(to.as_bytes()) });
                return Ok(())
            }
            #[cfg(unix)]
            let runs = std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0;
            #[cfg(not(unix))]
            let runs = false;
            plain.push(out.len());
            out.push(Entry { path, kind: if runs { Kind::Program } else { Kind::File }, id: String::new() });
            Ok::<(), String>(())
        })?;
        let each: Vec<PathBuf> = plain.iter().map(|n: &usize| folder.join(&out[*n].path)).collect();
        let ids = match &listed { Some((c, _)) => hashed(c, &each), None => each.iter().map(|f| std::fs::read(f).map(|b| git::blob(&b)).map_err(why)).collect::<Result<_, _>>() }?;
        plain.into_iter().zip(ids).for_each(|(n, id)| out[n].id = id);
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn read(&self, name: &str) -> Result<Part, Stop> {
        let folder = self.top.join(name);
        let no = |e: String| Stop::new(format!("{} cannot be read: {e}", folder.display()));
        if !folder.join("Dockerfile").is_file() { return Err(Stop::new(format!("There is no Dockerfile in {}", folder.display()))) }
        let entries = self.entries(&folder).map_err(no)?;
        let tree = git::tree(&entries);
        let path = self.checkout.as_ref().and_then(|c| folder.strip_prefix(c).ok()).unwrap_or(Path::new(name)).to_string_lossy().replace('\\', "/");
        // (As it is in the last commit: that one's. Else it is in none yet.)
        let commit = self.checkout.as_ref().filter(|c| said(c, &["rev-parse", &format!("HEAD:{path}")]).is_some_and(|t| t == tree)).and_then(|c| said(c, &["rev-parse", "HEAD"])).unwrap_or_else(|| superci_core::job_image::NOT_COMMITTED.into());
        let mut part = Part { name: name.into(), repo: Repo { url: String::new(), auth: None }, commit, path, own: true, tree, entries, file: File { from: Base::Folder(String::new()), from_at: 0, lines: vec![], escape: '\\' }, given: Some(Given::Disk(folder.clone())) };
        let text = std::fs::read_to_string(folder.join("Dockerfile")).map_err(why).map_err(no)?;
        part.file = dockerfile::read(&text).map_err(|w| part.stop(w.at, &w.why))?;
        Ok(part)
    }
}

/// Git's names for files as it would keep them (its filters done: line ends, large files), by git itself.
fn hashed(checkout: &Path, files: &[PathBuf]) -> Result<Vec<String>, String> {
    let names: String = files.iter().map(|f| format!("{}\n", f.strip_prefix(checkout).unwrap_or(f).display())).collect();
    let mut c = Command::new("git").arg("-C").arg(checkout).args(["hash-object", "--stdin-paths"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().step().map_err(why)?;
    let mut to = c.stdin.take().expect("piped");
    // (Written beside the reading: git says as it goes.)
    let writes = std::thread::spawn(move || to.write_all(names.as_bytes()));
    let o = c.wait_with_output().step().map_err(why)?;
    let _ = writes.join();
    let ids: Vec<String> = String::from_utf8_lossy(&o.stdout).lines().map(str::to_string).collect();
    if !o.status.success() || ids.len() != files.len() { return Err(format!("git: {}", Some(String::from_utf8_lossy(&o.stderr).trim()).filter(|t| !t.is_empty()).unwrap_or("a file's name has the end of a line in it"))) }
    Ok(ids)
}

fn walk(at: &Path, all: &mut Vec<PathBuf>) -> std::io::Result<()> {
    let there = std::fs::read_dir(at).and_then(|d| d.map(|e| e.map(|e| e.path())).collect::<std::io::Result<Vec<_>>>())?;
    there.into_iter().filter(|p| !p.ends_with(".DS_Store")).try_for_each(|p| if p.is_dir() && !p.is_symlink() { walk(&p, all) } else { all.push(p); Ok(()) })
}

/// Puts a folder's files where an image is made from, each under its hash; not as they were read: told.
pub fn put(folder: &Path, entries: &[Entry], to: &Path) -> Result<(), String> {
    entries.iter().map(|e| (e, folder.join(&e.path), to.join(&e.id))).filter(|(_, _, at)| !at.exists()).try_for_each(|(e, from, at)| {
        if e.kind == Kind::Link { return std::fs::read_link(&from).and_then(|to| std::fs::write(&at, to.to_string_lossy().as_bytes())).step().map_err(why) }
        // (A large file git keeps apart, not fetched to this disk: its place holder only.)
        let small = from.metadata().is_ok_and(|m| m.len() < 1024);
        if small && std::fs::read(&from).is_ok_and(|b| git::large(&b).is_some()) { return Err(format!("{} is not on this disk, only its place holder is. Fetch it first: git lfs pull", e.path)) }
        std::fs::copy(&from, &at).step().map(|_| ()).map_err(|x| format!("{}: {x}", e.path))
    })
}

/// What git itself would sign in with there, where the person has that set up; nobody is asked anything.
fn sign_in(site: &str, repo: &str) -> Option<(String, String)> {
    let host = site.split("://").last().unwrap_or(site);
    let mut c = Command::new("git").args(["credential", "fill"]).env("GIT_TERMINAL_PROMPT", "0").env("GCM_INTERACTIVE", "never").env("GIT_ASKPASS", "true").env("SSH_ASKPASS", "true").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().step().ok()?;
    let _ = c.stdin.take().expect("piped").write_all(format!("protocol=https\nhost={host}\npath={repo}.git\n\n").as_bytes());
    signed(&c.wait_with_output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default())
}

/// The name and password git said. (Where it has none, it says none, or empty ones.)
fn signed(text: &str) -> Option<(String, String)> {
    let of = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).filter(|v| !v.is_empty()).map(str::to_string);
    of("username=").zip(of("password="))
}

#[async_trait::async_trait(?Send)]
impl Source for Disk {
    async fn own(&self, name: &str) -> Result<Part, Stop> { self.read(name) }
    async fn beside(&self, last: &Part, name: &str) -> Result<Part, Stop> { if last.repo.url.is_empty() { self.read(name) } else { part(&Net::default(), &Folder::beside(last, name)?).await } }
    /// Another repository's: read as anyone may, else with what git has for it.
    async fn shared(&self, image: &Shared) -> Result<Part, Stop> { shared(&self.site, image, &|repo| sign_in(&self.site, repo)).await }
}

/// Another repository's image: read as anyone may, else with what `sign_in` has for that repository.
pub async fn shared(site: &str, image: &Shared, sign_in: &dyn Fn(&str) -> Option<(String, String)>) -> Result<Part, Stop> {
    let http = Net::default();
    let whole = format!("{}@{}", image.path, image.at);
    let mut why = String::new();
    // (Where GitLab's project ends and its folder begins is not said: the shortest that is one.)
    let mut places = image.places(site == "https://github.com").into_iter();
    loop {
        let Some((repo, path)) = places.next() else { return Err(Stop::new(format!("{whole} cannot be read: {why}"))) };
        let url = format!("{site}/{repo}");
        let mut auth = None;
        for signed in [false, true] {
            if signed { match sign_in(&repo) { Some(a) => auth = Some(a), None => continue } }
            let r = Repo { url: url.clone(), auth: auth.clone() };
            let mut commit = r.commit(&http, &image.at).await;
            // (No answer of its site's: asked once more.)
            if matches!(commit, Err(git::Trouble::Other(_))) { commit = r.commit(&http, &image.at).await }
            match commit {
                Ok(commit) => return part(&http, &Folder { whole, repo: r, commit, path, name: repo, own: false }).await,
                Err(t) => why = t.to_string(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::done;
    use superci_core::job_image::Named;

    fn run(at: &Path, args: &[&str]) { assert!(Command::new("git").arg("-C").arg(at).args(["-c", "user.name=a", "-c", "user.email=a@example.com", "-c", "commit.gpgsign=false"]).args(args).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap().success(), "git {args:?}") }

    #[test]
    fn a_sign_in_is_what_git_says_whole() {
        assert_eq!(signed("protocol=https\nhost=github.com\nusername=me\npassword=key\n"), Some(("me".into(), "key".into())));
        for none in ["", "username=me\n", "username=\npassword=\n", "username=me\npassword=\n"] { assert_eq!(signed(none), None, "{none:?}") }
    }

    #[test]
    fn a_folder_on_the_disk_is_read_as_git_keeps_it() {
        let dir = std::env::temp_dir().join(format!("superci-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let ios = dir.join(".github/images/ios");
        std::fs::create_dir_all(ios.join("a.b/deep")).unwrap();
        std::fs::create_dir_all(dir.join(".github/images/tools")).unwrap();
        std::fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(ios.join("Dockerfile"), "FROM tools\nCOPY setup.sh /tmp/\nRUN /tmp/setup.sh\n").unwrap();
        for (f, t) in [("setup.sh", "#!/bin/sh\n"), ("a.b/deep/x", "1"), ("a/y", "2"), ("a-b", "3")] { std::fs::create_dir_all(ios.join(f).parent().unwrap()).unwrap(); std::fs::write(ios.join(f), t).unwrap() }
        std::fs::write(dir.join(".github/images/tools/Dockerfile"), "FROM superci/ubuntu-26.04\nRUN true\n").unwrap();
        #[cfg(unix)]
        { std::fs::set_permissions(ios.join("setup.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap(); std::os::unix::fs::symlink("setup.sh", ios.join("link")).unwrap(); }
        // With no git at all: all of it.
        let (disk, name) = Disk::find(&dir, "ios").unwrap();
        let plain = done(superci_core::listener::read(&disk, &Named::Own(name.clone()))).unwrap();
        run(&dir, &["init", "-q"]);
        run(&dir, &["remote", "add", "origin", "git@github.com:acme/app.git"]);
        std::fs::write(ios.join("left.log"), "not git's").unwrap();
        let of = |from: &Path| { let (d, n) = Disk::find(from, "ios").unwrap(); (done(superci_core::listener::read(&d, &Named::Own(n))).unwrap(), d.repo) };
        let (new, repo) = of(&ios);
        assert_eq!((repo.as_str(), new.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()), ("acme/app", vec!["tools", "ios"]));
        assert_eq!((new.parts[1].commit.as_str(), &new.parts[1].tree), ("not committed", &plain.parts[1].tree));
        // Committed: the very hash git has for the folder, so the same image.
        run(&dir, &["add", "-A"]);
        run(&dir, &["commit", "-qm", "images"]);
        let (kept, _) = of(&dir);
        assert_eq!(Some(kept.parts[1].tree.clone()), said(&dir, &["rev-parse", "HEAD:.github/images/ios"]));
        assert_eq!((Some(kept.parts[1].commit.clone()), &kept.parts[1].tree), (said(&dir, &["rev-parse", "HEAD"]), &new.parts[1].tree));
        assert_eq!(kept.fingerprints("base", "arm64"), new.fingerprints("base", "arm64"));
        // Its files, put where an image is made from.
        let to = dir.join("files");
        std::fs::create_dir_all(&to).unwrap();
        put(&ios, &kept.parts[1].entries, &to).unwrap();
        let setup = kept.parts[1].entries.iter().find(|e| e.path == "setup.sh").unwrap();
        assert_eq!(std::fs::read_to_string(to.join(&setup.id)).unwrap(), "#!/bin/sh\n");
        assert!(Disk::find(&dir, "tv").err().unwrap().contains("There is no .github/images/tv/Dockerfile"));
        assert_eq!([Disk::find(&ios, "../tools").unwrap().1, Disk::find(&ios, ".").unwrap().1], ["tools", "ios"]);
        assert!(Disk::find(&dir, "./none").err().unwrap().contains("none: ") && Disk::find(&dir, "/").err().unwrap() == "a disk's own top is no image");
        // What cannot be read of one is said: made on a folder with no image in it; a file that is no text, or no
        // Dockerfile; one git has no name for; a large one of its own is copied like any.
        let has = |name: &str, files: &[(&str, &[u8])]| { let at = dir.join(".github/images").join(name); std::fs::create_dir_all(&at).unwrap(); files.iter().for_each(|(f, t)| std::fs::write(at.join(f), t).unwrap()); let top = dir.canonicalize().unwrap(); Disk { top: top.join(".github/images"), checkout: Some(top), ..Disk::none() }.read(name) };
        let why = |name: &str, files: &[(&str, &[u8])]| has(name, files).err().unwrap();
        assert!(why("empty", &[]).why.starts_with("There is no Dockerfile in "));
        assert!(why("binary", &[("Dockerfile", b"FROM \xff\n")]).why.contains("binary cannot be read: "));
        assert_eq!(why("wrong", &[("Dockerfile", b"FROM tools\nNO x\n")]).file, Some((".github/images/wrong/Dockerfile".into(), 2)));
        std::fs::write(dir.join("b"), "").unwrap();
        let line = why("line", &[("Dockerfile", b"FROM tools\n"), ("a", b""), ("a\nb", b"")]).why;
        assert!(line.ends_with("git: a file's name has the end of a line in it"), "{line}");
        assert!(why("other", &[("Dockerfile", b"FROM tools\n"), ("no\nsuch", b"")]).why.contains("cannot be read: git: "));
        let big = has("big", &[("Dockerfile", b"FROM tools\n"), ("data", &[1; 5000])]).unwrap();
        put(&dir.join(".github/images/big"), &big.entries, &to).unwrap();
        assert_eq!(std::fs::read(to.join(&big.entries.iter().find(|e| e.path == "data").unwrap().id)).unwrap(), [1; 5000]);
        // No git there (and a Mac's own file in the folder, which is no part of it).
        std::fs::write(ios.join(".DS_Store"), "").unwrap();
        std::fs::remove_file(ios.join("left.log")).unwrap();
        let bare = Disk { checkout: None, top: dir.join(".github/images"), ..Disk::none() };
        assert_eq!(bare.read("ios").unwrap().tree, plain.parts[1].tree);
        // (A link to a folder is one entry, not what is in it; and what is not there is an error.)
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("a.b", ios.join("same")).unwrap();
            let mut all = vec![];
            walk(&ios, &mut all).unwrap();
            assert!(all.contains(&ios.join("same")) && !all.contains(&ios.join("same/deep/x")) && all.contains(&ios.join("a.b/deep/x")), "{all:?}");
        }
        assert!(walk(&dir.join("nowhere"), &mut vec![]).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn another_repositorys_image_is_asked_for_again_when_its_site_does_not_answer() {
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let n = asked.clone();
        let at = crate::net::stands(move |_, _| { n.fetch_add(1, std::sync::atomic::Ordering::Relaxed); (500, "down") });
        let Named::Shared(image) = superci_core::job_image::named("acme/images/ios@v2").unwrap() else { panic!() };
        let why = done(shared(&at, &image, &|_| None)).err().unwrap().why;
        assert!(why.starts_with("acme/images/ios@v2 cannot be read: ") && asked.load(std::sync::atomic::Ordering::Relaxed) >= 2 * image.places(false).len(), "{why}");
    }

    #[test]
    fn a_repository_is_named_by_its_address() {
        for (url, is) in [("git@github.com:acme/app.git", Some(("https://github.com", "acme/app"))), ("https://gitlab.com/acme/ios/app", Some(("https://gitlab.com", "acme/ios/app"))), ("ssh://git@git.acme.com:2222/a/b.git", Some(("https://git.acme.com", "a/b"))), ("/srv/app.git", None), ("app", None), ("git.acme.com:app", None), ("https://user:x@github.com/a/b.git", Some(("https://github.com", "a/b")))] {
            assert_eq!(named_by(url), is.map(|(a, b)| (a.to_string(), b.to_string())), "{url}");
        }
    }
}
