//! The images of a run from a computer: its commit may be nowhere but on that computer, so an image's folder is read
//! from the working tree the run was started with, as its checkout is (see `superci_core::runner_service`). Nothing of it
//! is laid down here as the archive has it: a file is known by its path and kept by its hash.
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};
use superci_core::dockerfile::{self, Base, File};
use superci_core::git::{self, Entry, Kind, Repo};
use superci_core::job_image::Shared;
use superci_core::listener::{part, Folder, Given, Held, Part, Source, Stop};
use superci_core::runner_service::Tree;

use crate::faults::Step;
use crate::net::{agent, again, Net};
use crate::report::said;

/// Where a repository's images are.
const IMAGES: &str = ".github/images/";
/// What a later part of the tree says of the files gone since the one before.
const REMOVED: &str = ".superci-removed";
/// How long the tree is waited for: the run is started while it is still on its way from the computer.
const SENT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 600 });
/// The most the images' folders may hold.
const MOST: u64 = if cfg!(test) { 200_000 } else { 1 << 30 };

/// The images' folders of the tree, as it was on the computer.
pub struct Images { files: BTreeMap<String, (Kind, String)>, data: Arc<BTreeMap<String, Vec<u8>>>, site: String, token: Option<String> }

impl Images {
    /// `at`: the job's service, which has the tree.
    pub fn fetch(taken: &Held, at: &str, tree: &Tree) -> Result<Images, Stop> {
        let (files, data) = again(5, || read(at, tree)).map_err(|e| Stop::new(format!("The working tree this run was started with cannot be read: {e}")))?;
        // (GitHub's sign-in, where the run was given one: `--secret=GITHUB_TOKEN=…`.)
        let token = taken.job["variables"]["GITHUB_TOKEN"]["value"].as_str().filter(|t| !t.is_empty()).map(str::to_string);
        Ok(Images { files, data: Arc::new(data), site: taken.facts().site, token })
    }

    fn read(&self, name: &str) -> Result<Part, Stop> {
        let path = format!("{IMAGES}{name}");
        let entries: Vec<Entry> = self.files.iter().filter_map(|(at, (kind, id))| Some(Entry { path: at.strip_prefix(name)?.strip_prefix('/')?.into(), kind: *kind, id: id.clone() })).collect();
        if entries.is_empty() { return Err(Stop::new(format!("There is no {path} in the working tree this run was started with. An image is a folder with a Dockerfile in it"))) }
        let Some(file) = entries.iter().find(|e| e.path == "Dockerfile" && e.kind != Kind::Link) else { return Err(Stop::new(format!("There is no Dockerfile in {path}"))) };
        let text = String::from_utf8(self.data[&file.id].clone());
        let mut part = Part { name: name.into(), repo: Repo { url: String::new(), auth: None }, commit: superci_core::job_image::NOT_COMMITTED.into(), path, own: true, tree: git::tree(&entries), entries,
            file: File { from: Base::Folder(String::new()), from_at: 0, lines: vec![], escape: '\\' }, given: Some(Given::Files(self.data.clone())) };
        part.file = text.map_err(|_| part.stop(1, "it is not a text in UTF-8")).and_then(|t| dockerfile::read(&t).map_err(|w| part.stop(w.at, &w.why)))?;
        Ok(part)
    }
}

#[async_trait::async_trait(?Send)]
impl Source for Images {
    async fn own(&self, name: &str) -> Result<Part, Stop> { self.read(name) }
    async fn beside(&self, last: &Part, name: &str) -> Result<Part, Stop> { if last.repo.url.is_empty() { self.read(name) } else { part(&Net::default(), &Folder::beside(last, name)?).await } }
    /// Another repository's: as anyone may read it, else with the sign-in the run was given.
    async fn shared(&self, image: &Shared) -> Result<Part, Stop> {
        crate::local::shared(&self.site, image, &|_| self.token.clone().map(|t| ("x-access-token".into(), t))).await
            .map_err(|s| if self.token.is_some() { s } else { Stop::new(format!("{}. A private repository's image needs a sign-in in a run from a computer: superci runs create --secret=GITHUB_TOKEN=…", s.why)) })
    }
}

type Files = (BTreeMap<String, (Kind, String)>, BTreeMap<String, Vec<u8>>);

fn read(at: &str, tree: &Tree) -> Result<Files, String> {
    let net = agent(Duration::from_secs(1800));
    let (mut files, mut data) = Files::default();
    let one = |n: u32| -> Result<Box<dyn Read>, String> {
        let began = Instant::now();
        loop {
            let r = net.get(format!("{at}superci/tree?part={n}")).call().step().map_err(said)?;
            match r.status().as_u16() {
                200 => return Ok(Box::new(r.into_body().into_with_config().limit(u64::MAX).reader())),
                425 if began.elapsed() < SENT => std::thread::sleep(Duration::from_secs(1)),
                s => return Err(format!("part {} of {} was answered with {s}", n + 1, tree.parts)),
            }
        }
    };
    let mut lays = |from: Box<dyn Read>| lay(from, &mut files, &mut data).map_err(said);
    let mut parts = 0..tree.parts;
    if tree.layered { parts.try_for_each(|n| one(n).and_then(&mut lays)) } else {
        parts.try_fold(Box::new(std::io::empty()) as Box<dyn Read>, |all, n| one(n).map(|r| Box::new(all.chain(r)) as Box<dyn Read>)).and_then(lays)
    }.map(|()| (files, data))
}

/// An archive's files of the images' folders, over what is there of the archives before it.
fn lay(from: impl Read, files: &mut BTreeMap<String, (Kind, String)>, data: &mut BTreeMap<String, Vec<u8>>) -> std::io::Result<()> {
    // (One gzip, and what comes after it is nothing: macOS's `tar` fills its last block of 10 KB up with zeros.)
    let mut all = tar::Archive::new(flate2::read::GzDecoder::new(from));
    // (What is gone since the one before is an archive of its own after the files'.)
    all.set_ignore_zeros(true);
    let (mut gone, mut held) = (String::new(), 0);
    let named = |p: &[u8]| String::from_utf8_lossy(p).trim_start_matches("./").to_string();
    all.entries().step()?.try_for_each(|e| {
        let mut e = e?;
        let path = named(&e.path_bytes());
        if path == REMOVED { return e.read_to_string(&mut gone).map(|_| ()) }
        let Some(path) = path.strip_prefix(IMAGES).map(str::to_string) else { return Ok(()) };
        let kind = e.header().entry_type();
        let to = e.link_name_bytes().map(|l| l.into_owned()).unwrap_or_default();
        // (Two names of one file: the second says the first's.)
        if kind.is_hard_link() {
            let first = named(&to).strip_prefix(IMAGES).and_then(|f| files.get(f).cloned());
            files.insert(path.clone(), first.ok_or_else(|| std::io::Error::other(format!("{IMAGES}{path} is another name of a file outside the images' folders: make it a file of its own")))?);
            return Ok(())
        }
        let (kind, what) = if kind.is_symlink() { (Kind::Link, to) } else if kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse() {
            held += e.size();
            if held > MOST { return Err(std::io::Error::other(format!("{IMAGES} holds more than {} GB", MOST >> 30))) }
            let mut what = vec![];
            e.read_to_end(&mut what)?;
            (if e.header().mode().is_ok_and(|m| m & 0o100 != 0) { Kind::Program } else { Kind::File }, what)
        } else { return Ok(()) };
        let id = git::blob(&what);
        data.insert(id.clone(), what);
        files.insert(path, (kind, id));
        Ok(())
    })?;
    gone.lines().filter_map(|l| l.strip_prefix(IMAGES)).for_each(|p| { files.remove(p); });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::stands;
    use std::io::Write;
    use superci_core::job_image::named;
    use superci_core::listener;

    /// What an archive has at a path: a file's text and whether it runs, or where a link goes.
    enum Has<'a> { Text(&'a str, bool), Link(&'a str), Same(&'a str), /** Of another kind: a file still, or none. */ Kind(tar::EntryType, &'a [u8]) }
    use Has::{Link, Same, Text};

    fn archive(files: &[(&str, Has)]) -> Vec<u8> {
        let mut all = tar::Builder::new(vec![]);
        for (path, has) in files {
            let mut h = tar::Header::new_gnu();
            let text = match has { Text(t, _) => t.as_bytes(), Has::Kind(_, t) => t, _ => b"" };
            h.set_size(text.len() as u64);
            h.set_mode(if matches!(has, Text(_, true)) { 0o755 } else { 0o644 });
            match has {
                Text(..) => all.append_data(&mut h, path, text),
                Has::Kind(k, _) => { h.set_entry_type(*k); h.as_gnu_mut().unwrap().realsize = *b"00000000000\0"; all.append_data(&mut h, path, text) }
                Link(to) => { h.set_entry_type(tar::EntryType::Symlink); all.append_link(&mut h, path, to) }
                Same(to) => { h.set_entry_type(tar::EntryType::Link); all.append_link(&mut h, path, to) }
            }.unwrap();
        }
        all.into_inner().unwrap()
    }
    fn packed(what: &[u8]) -> Vec<u8> { let mut z = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()); z.write_all(what).unwrap(); z.finish().unwrap() }
    /// The same as macOS's `tar` gives it on its standard output: whole blocks of 10 KB, the last filled up with zeros.
    fn from_a_mac(what: &[u8]) -> Vec<u8> { let mut z = packed(what); z.resize(z.len().next_multiple_of(10_240), 0); z }

    /// A job of a run from a computer, whose service has these parts of its tree; `first`: what it answers at first.
    fn job(parts: Vec<Vec<u8>>, layered: bool, first: u16) -> (Held, String, Tree) {
        let (tree, asked) = (Tree { parts: parts.len() as u32, layered }, std::sync::atomic::AtomicUsize::new(0));
        let at = stands(move |what, _| {
            let n: usize = what.rsplit('=').next().unwrap().parse().unwrap();
            if asked.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 && first != 200 { return (first, vec![]) }
            (200, parts[n].clone())
        });
        let job = serde_json::json!({ "variables": { superci_core::runner_service::TREE: { "value": serde_json::to_string(&tree).unwrap() } },
            "resources": { "endpoints": [{ "name": "SystemVssConnection", "url": format!("{at}/"), "authorization": { "parameters": { "AccessToken": "t" } } }] } });
        let held = Held { jit: String::new(), broker: String::new(), token: String::new(), session: String::new(), request: superci_core::route::JobRequest { runner_request_id: String::new(), run_service_url: String::new(), billing_owner_id: None }, job };
        let (at, tree) = held.tree().unwrap();
        (held, at, tree)
    }
    fn recipe(held: &Held, name: &str) -> Result<listener::Recipe, Stop> { crate::take::recipe(&listener::Taken::GitHub(Box::new(held.clone())), &named(name).unwrap()) }

    #[test]
    fn an_image_is_read_from_the_working_tree_a_run_was_started_with() {
        let dir = std::env::temp_dir().join(format!("superci-tree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let base = [("src/main.rs", Text("fn main() {}", false)), (".github/images/tools/Dockerfile", Text("FROM superci/ubuntu-26.04\nRUN true\n", false)), (".github/images/api/Dockerfile", Text("FROM tools\nCOPY setup.sh a /x/\n", false)),
            (".github/images/api/setup.sh", Text("#!/bin/sh\n", true)), (".github/images/api/a", Text("1", false)), (".github/images/api/b", Same(".github/images/api/a")), (".github/images/api/link", Link("setup.sh")),
            // (Another folder whose name begins with this one's; and what is no file.)
            (".github/images/api-2/Dockerfile", Text("FROM tools\n", false)), (".github/images/api/kept", Has::Kind(tar::EntryType::Continuous, b"")), (".github/images/api/holes", Has::Kind(tar::EntryType::GNUSparse, b"")), (".github/images/api/pipe", Has::Kind(tar::EntryType::Fifo, b""))];
        let whole = from_a_mac(&archive(&base));
        let ids = |r: &listener::Recipe| r.parts[1].entries.iter().map(|e| (e.path.clone(), e.kind)).collect::<Vec<_>>();
        // In pieces of one archive, still on its way at first; its files put where an image is made from.
        let (held, ..) = job(whole.chunks(whole.len() / 2 + 1).map(<[u8]>::to_vec).collect(), false, 425);
        let one = recipe(&held, "api").unwrap();
        assert_eq!((one.base.name.as_str(), one.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()), ("ubuntu-26.04", vec!["tools", "api"]));
        assert_eq!(ids(&one), [("Dockerfile", Kind::File), ("a", Kind::File), ("b", Kind::File), ("holes", Kind::File), ("kept", Kind::File), ("link", Kind::Link), ("setup.sh", Kind::Program)].map(|(p, k)| (p.to_string(), k)));
        let folders = crate::take::folders(&one, "base", "x64", &dir, 0).unwrap();
        let read = |name: &str| std::fs::read_to_string(dir.join(&folders[1].entries.iter().find(|e| e.path == name).unwrap().id)).unwrap();
        assert_eq!((read("setup.sh").as_str(), read("b").as_str(), read("link").as_str()), ("#!/bin/sh\n", "1", "setup.sh"));
        // The very image a commit of the same files gives: the folder's own hash is git's.
        assert_eq!(one.parts[1].tree, git::tree(&one.parts[1].entries));
        // A base and what changed since, with what is gone: an archive after the other in one.
        let next = [archive(&[("./.github/images/api/a", Text("2", false))]), archive(&[(REMOVED, Text(".github/images/api/b\nsrc/main.rs\n", false))])].concat();
        let (held, ..) = job(vec![whole.clone(), from_a_mac(&next)], true, 200);
        let two = recipe(&held, "api").unwrap();
        assert_eq!(ids(&two).into_iter().map(|e| e.0).collect::<Vec<_>>(), ["Dockerfile", "a", "holes", "kept", "link", "setup.sh"]);
        assert!(two.parts[0].tree == one.parts[0].tree && two.parts[1].tree != one.parts[1].tree);
        // One of SuperCI's own asks for no tree.
        let (held, ..) = job(vec![], false, 200);
        assert!(recipe(&held, "ubuntu-26.04").unwrap().parts.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_is_wrong_with_the_folder_of_a_run_from_a_computer_is_said() {
        let of = |files: &[(&str, Has)], name: &str| { let (held, ..) = job(vec![packed(&archive(files))], false, 200); recipe(&held, name).unwrap_err() };
        assert!(of(&[("a", Text("1", false))], "api").why.starts_with("There is no .github/images/api in the working tree this run was started with"));
        // (A Dockerfile that is a link is none, wherever it goes on this machine.)
        for has in [Link("/etc/passwd"), Text("x", false)] { let path = if matches!(has, Link(_)) { ".github/images/api/Dockerfile" } else { ".github/images/api/other" }; assert_eq!(of(&[(path, has)], "api").why, "There is no Dockerfile in .github/images/api") }
        let bad = of(&[(".github/images/api/Dockerfile", Text("FROM superci/ubuntu-26.04\nNO x\n", false))], "api");
        assert_eq!(bad.file, Some((".github/images/api/Dockerfile".into(), 2)));
        let (_, at, tree) = job(vec![packed(&archive(&[(".github/images/api/b", Same("elsewhere"))]))], false, 200);
        assert!(read(&at, &tree).unwrap_err().contains(".github/images/api/b is another name of a file outside the images' folders"));
        // Empty; cut short; and never sent.
        let (_, at, tree) = job(vec![vec![]], false, 200);
        assert!(read(&at, &tree).is_err());
        let whole = packed(&archive(&[(".github/images/api/a", Text(&"x".repeat(100_000), false))]));
        let (_, at, tree) = job(vec![whole[..whole.len() - 20].to_vec()], false, 200);
        assert!(read(&at, &tree).is_err());
        // (In the middle of a file, too.)
        let many: String = (0..100_000u32).map(|n| char::from(b'a' + (n.wrapping_mul(2_654_435_761) >> 24) as u8 % 26)).collect();
        let whole = packed(&archive(&[(".github/images/api/a", Text(&many, false))]));
        assert_eq!(lay(&whole[..whole.len() / 2], &mut BTreeMap::new(), &mut BTreeMap::new()).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
        // (Not there yet: asked for again, by this alone.)
        let (_, at, tree) = job(vec![packed(&archive(&[(".github/images/api/a", Text("1", false))]))], false, 425);
        assert_eq!(read(&at, &tree).unwrap().0.len(), 1);
        for layered in [false, true] { assert_eq!(read(&format!("{}/", stands(|_, _| (425, ""))), &Tree { layered, ..tree }).unwrap_err(), "part 1 of 1 was answered with 425") }
        let (held, ..) = job(vec![], false, 200);
        let (broken, ..) = job(vec![b"no archive".to_vec()], false, 200);
        assert!(recipe(&broken, "api").err().unwrap().why.starts_with("The working tree this run was started with cannot be read: "));
        assert!(Images::fetch(&held, &format!("{}/", stands(|_, _| (500, ""))), &tree).err().unwrap().why.starts_with("The working tree this run was started with cannot be read: part 1 of 1 was answered with 500"));
        // A file that is no text; words of what is gone that are none; and more than the folders may hold.
        let no_text = || Has::Kind(tar::EntryType::Regular, b"FROM \xff\n");
        let bad = of(&[(".github/images/api/Dockerfile", no_text())], "api");
        assert_eq!((bad.why.as_str(), bad.file), ("it is not a text in UTF-8", Some((".github/images/api/Dockerfile".into(), 1))));
        for files in [vec![(REMOVED, no_text())], vec![(".github/images/api/large", Text(&"x".repeat(MOST as usize + 1), false))]] { let (_, at, tree) = job(vec![packed(&archive(&files))], false, 200); assert!(read(&at, &tree).is_err()) }
    }

    /// Another repository's image is read as anyone may, or with the sign-in the run was given; one it is made on, beside
    /// it, from there too.
    #[test]
    fn a_run_from_a_computer_reads_another_repositorys_image_with_the_sign_in_it_was_given() {
        let shared = |signed: bool| {
            let (mut held, ..) = job(vec![packed(&archive(&[(".github/images/api/Dockerfile", Text("FROM acme/images/ios@v2\nRUN true\n", false))]))], false, 200);
            let asked = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
            let own = asked.clone();
            let site = stands(move |what, _| { own.lock().unwrap().push(what.to_string()); (404, "") });
            held.job["contextData"]["github"] = superci_core::runner_service::context(&serde_json::json!({ "server_url": site }));
            if signed { held.job["variables"]["GITHUB_TOKEN"] = serde_json::json!({ "value": "t" }) }
            let why = recipe(&held, "api").unwrap_err().why;
            let asked = asked.lock().unwrap().len();
            (why, asked)
        };
        let ((without, once), (with, twice)) = (shared(false), shared(true));
        assert!(without.contains("cannot be read: ") && without.ends_with("superci runs create --secret=GITHUB_TOKEN=…"), "{without}");
        assert!(with.contains("cannot be read: ") && !with.contains("--secret") && twice == 2 * once, "{with} {once} {twice}");
    }
}
