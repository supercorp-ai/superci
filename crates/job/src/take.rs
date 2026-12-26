//! A job taken for a runner, and what its image is made of fetched to this machine: all that comes before the image.
use sha2::Digest;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};
use superci_core::git::{self, Repo};
use superci_core::gitlab_job;
use superci_core::job_image::Named;
use superci_core::listener::{Facts, Given, Recipe, Session, Stop, Taken};
use superci_core::route::Me;

use crate::faults::Step;
use crate::keep::{now, Keep};
use crate::lines::Folder;
use crate::net::{again, done, Net};
use crate::report::said;

/// What this says of itself to GitHub: the version of the runner beside it (whose worker does the job), and the
/// machine it does it on, in GitHub's words.
pub fn me(version: &str, os: &str, arch: &str) -> Me {
    let os = match os { "macos" => "macOS", "windows" => "Windows", _ => "Linux" };
    Me { version: version.into(), os: os.into(), arch: if arch == "arm64" { "ARM64" } else { "X64" }.into(), about: "SuperCI".into(), what: "the job".into() }
}

/// Takes the runner's one job: waits for it until `given_up`, which is asked between two waits (GitHub may have none
/// for it any more: the job was cancelled before a runner had it).
pub fn job(encoded: &str, me: &Me, given_up: &dyn Fn() -> bool) -> Result<Option<Taken>, String> {
    if let Some((url, token)) = gitlab_job::of_ticket(encoded) {
        let cache = gitlab_job::cache_of(encoded);
        return of_gitlab(&url, &token, me, given_up).map(|t| t.map(|t| Taken::GitLab(Box::new(gitlab_job::Held { cache, ..t }))))
    }
    let net = Net::default();
    let mut session = again(4, || done(Session::open(&net, encoded, me.clone(), now()))).step()?;
    let mut lost = 0;
    loop {
        match done(session.take(&net)) {
            Ok(Some(t)) => return Ok(Some(Taken::GitHub(Box::new(t)))),
            Ok(None) => lost = 0,
            // (A question lost on the way is asked again; GitHub that goes on refusing has no job for this runner.)
            Err(e) if lost < 5 => { eprintln!("superci-job: {e}; asked again"); lost += 1; std::thread::sleep(MOMENT * (2 << lost)) }
            Err(e) => { done(session.close(&net)); return Err(e) }
        }
        if given_up() { done(session.close(&net)); return Ok(None) }
    }
}

/// How long a GitLab runner waits for a job: another one with its tags may have taken this one's.
const WAITS: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 300 });
/// The shortest wait before a question is asked again.
const MOMENT: Duration = Duration::from_millis(if cfg!(test) { 1 } else { 1000 });

fn of_gitlab(url: &str, token: &str, me: &Me, given_up: &dyn Fn() -> bool) -> Result<Option<gitlab_job::Held>, String> {
    let (net, began, mut lost) = (Net::default(), Instant::now(), 0);
    let (os, arch) = (me.os.to_lowercase(), me.arch.to_lowercase());
    loop {
        match done(gitlab_job::take(&net, url, token, &os, &arch, now())) {
            Ok(Some(t)) => return Ok(Some(t)),
            Ok(None) => lost = 0,
            Err(e) if lost < 5 => { eprintln!("superci-job: {e}; asked again"); lost += 1; std::thread::sleep(MOMENT * (1 << lost)) }
            Err(e) => return Err(e),
        }
        if given_up() || began.elapsed() > WAITS { return Ok(None) }
        std::thread::sleep(2 * MOMENT);
    }
}

/// A job taken and kept, and what its image is made of. None: it names none, and runs on the machine as it is.
pub struct Begun { pub taken: Taken, pub keep: Keep, pub recipe: Option<Recipe> }

/// Takes the job, has the control plane say whether it may run here (`check`), and reads its image's file (`word`, as
/// the label names it; empty: none). `heard`: which job it is, once it is known. `Err` within: there is no more to do, and GitHub
/// was told so; why, for this machine's log.
pub fn begin(jit: &str, me: &Me, check: Option<&str>, word: &str, given_up: &dyn Fn() -> bool, heard: &mut dyn FnMut(&Facts)) -> Result<Result<Begun, String>, String> {
    let Some(taken) = job(jit, me, given_up).step()? else { return Ok(Err("there was no job for it any more".into())) };
    let keep = Keep::start(&taken, me);
    heard(&taken.facts());
    if let Taken::GitLab(t) = &taken {
        if let Some(docker) = t.image() {
            // (One of GitLab's own Macs' is an image of a machine, and has its place in the tag here.)
            if word.is_empty() && superci_core::job_image::ready(docker).is_some_and(|r| r.os == "macos") { return Ok(Err(over(&taken, &keep, Stop::new(format!("Its machine's image belongs in its tag here: write image={docker} there (superci/os=macos/image={docker}), in place of `image: {docker}`"))))) }
            keep.say(&format!("`image: {docker}` is not used: the steps run on the machine itself{}.\n", if word.is_empty() { String::new() } else { format!(", in {word}, which the job's tag names") }));
        }
        if t.services() {
            let why = if word.is_empty() { "`services:` are Docker containers, which a machine with this system does not start: install what they are in an image (.gitlab/images/NAME/Dockerfile) and name that in the job's tag".to_string() }
                else { format!("`services:` are Docker containers, and this job's steps run on the machine itself, in {word}, which its tag names. Either install what they are in that image, or name no image in the tag and use `image:`") };
            return Ok(Err(over(&taken, &keep, Stop::new(why))))
        }
        if !word.is_empty() { keep.opens(word) }
    }
    if let Some(why) = check.filter(|c| !c.is_empty()).and_then(|link| done(taken.refused(&Net::default(), link))) {
        return Ok(Err(over(&taken, &keep, Stop::machine("SuperCI did not run this job", why))))
    }
    if word.is_empty() { return Ok(Ok(Begun { taken, keep, recipe: None })) }
    // (A job of GitLab's own Macs picks another Xcode than its image's by a variable: that one's image it is, then.)
    let picked = match &taken { Taken::GitLab(t) => t.xcode().and_then(|v| other_xcode(word, &v)), _ => None };
    if let Some(p) = &picked { keep.say(&format!("DEVELOPER_DIR names an Xcode of its own: the image is {p}.\n")) }
    let word = picked.as_deref().unwrap_or(word);
    Ok(match superci_core::job_image::named(word).map_err(Stop::new).and_then(|n| recipe(&taken, &n)) {
        Ok(recipe) => Ok(Begun { taken, keep, recipe: Some(recipe) }),
        Err(stop) => Err(over(&taken, &keep, stop)),
    })
}

/// The image of the Xcode a job names besides (`xcode-26.3`), where its label's is SuperCI's own with the newest of that
/// one's major version. None: the label's stays.
fn other_xcode(word: &str, version: &str) -> Option<String> {
    use superci_core::job_image::{ready, Xcode};
    let newest = ready(word).and_then(|r| match r.xcode { Xcode::Newest(major) => Some(major), _ => None })?;
    Some(format!("xcode-{version}")).filter(|w| version.split('.').next() == Some(&newest.to_string()) && ready(w).is_some())
}

/// Tells the job's site what became of a job that no worker ends; how that went, for this machine's log. (With the job's
/// machine gone the site ends it by itself, later.)
fn told(taken: &Taken, keep: &Keep, tell: impl FnMut() -> Result<(), String>) -> String {
    keep.hand();
    let told = again(4, tell);
    keep.over();
    told.map_or_else(|e| format!(" ({} was not told: {e})", taken.site()), |()| String::new())
}

/// Ends the job as failed, before its steps; the same for this machine's log.
pub fn over(taken: &Taken, keep: &Keep, stop: Stop) -> String { format!("{}: {}{}", stop.title, stop.why, told(taken, keep, || done(taken.stop(&Net::default(), &stop, &keep.end())))) }

/// Ends the job as cancelled, before its steps.
pub fn cancelled(taken: &Taken, keep: &Keep, image: &str) -> String { format!("cancelled while {image} was being made{}", told(taken, keep, || done(taken.cancel(&Net::default())))) }

/// The job's worker is done (`code`: how it ended): where it did not end the job itself, its site is told that it failed.
/// `how`: what is known when there is no such code.
pub fn ended(taken: &Taken, keep: &Keep, code: Option<i32>, how: &str) {
    if code.is_some_and(|c| crate::worker::DID.contains(&c)) { return keep.over() }
    let why = code.map_or_else(|| how.to_string(), |c| format!("{}'s runner stopped by itself in the job's machine (code {c})", taken.site()));
    // (A job GitHub ended meanwhile, as one cancelled, takes no such word: no matter.)
    println!("{}", over(taken, keep, Stop::machine("The job's machine", why)));
}

/// What the job's image is made of, read with the job's own sign-in.
pub fn recipe(taken: &Taken, image: &Named) -> Result<Recipe, Stop> {
    if let Taken::GitHub(t) = taken { if let Some((at, tree)) = t.tree() {
        // (One of SuperCI's own is in no tree.)
        return match image { Named::Ready(_) => done(superci_core::listener::recipe(&Net::default(), taken, image)), _ => done(superci_core::listener::read(&crate::tree::Images::fetch(t, &at, &tree)?, image)) }
    } }
    done(superci_core::listener::recipe(&Net::default(), taken, image))
}

/// Fetches the files of an image's folders into `to`, each under its hash; the folders, as the machine that makes the
/// image is told of them. `base` and `arch`: what the fingerprints begin with (see `Recipe::fingerprints`). `have`: how
/// many of them are there, so that their files are not fetched.
pub fn folders(recipe: &Recipe, base: &str, arch: &str, to: &Path, have: usize) -> Result<Vec<Folder>, Stop> {
    let net = Net::default();
    std::fs::create_dir_all(to).step().map_err(|e| Stop::new(format!("{}: {e}", to.display())))?;
    recipe.parts.iter().zip(recipe.fingerprints(base, arch)).enumerate().map(|(n, (p, fingerprint))| {
        let folder = Folder { name: p.name.clone(), commit: p.commit.clone(), fingerprint, entries: p.entries.clone(), file: p.place(), own: p.own };
        if n < have { return Ok(folder) }
        let no = |e: String| Stop::new(format!("The files of the image {} cannot be read: {e}", p.name));
        if let Some(given) = &p.given {
            let puts = |of: &dyn Fn(&str) -> Vec<u8>| p.entries.iter().try_for_each(|e| write(&to.join(&e.id), &mut &of(&e.id)[..]).map(|_| ())).step().map_err(said);
            return match given { Given::Text(text) => puts(&|_| text.clone().into()), Given::Files(data) => puts(&|id| data[id].clone()), Given::Disk(at) => crate::local::put(at, &p.entries, to) }.map(|()| folder).map_err(no)
        }
        let mut ids: Vec<String> = p.entries.iter().map(|e| e.id.clone()).filter(|i| !to.join(i).exists()).collect();
        ids.sort();
        ids.dedup();
        let mut large = vec![];
        again(3, || done(p.repo.files(&net, &ids)).map_err(said)).step().map_err(no)?.into_iter().try_for_each(|(id, data)| match git::large(&data) {
            Some(l) => { large.push((id, l)); Ok(()) }
            None => write(&to.join(&id), &mut &data[..]).map(|_| ()),
        }).step().map_err(said).map_err(no)?;
        fetch_large(&p.repo, large, to).map(|()| folder).map_err(no)
    }).collect()
}

/// Files kept with Git LFS, from where they are kept: each checked against the hash that names it.
fn fetch_large(repo: &Repo, files: Vec<(String, git::Large)>, to: &Path) -> Result<(), String> {
    let (net, agent) = (Net::default(), crate::net::agent(Duration::from_secs(3600)));
    let links = again(3, || done(repo.links(&net, &files.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>())).map_err(said)).step()?;
    files.iter().zip(links).try_for_each(|((id, l), link)| {
        again(3, || {
            let mut r = link.headers.iter().fold(agent.get(&link.url), |b, (k, v)| b.header(k, v)).call().step().map_err(said)?;
            if r.status() != 200 { return Err(format!("its large files' site answered {}", r.status().as_u16())) }
            let mut body = r.body_mut().with_config().limit(l.size + 1).reader();
            let sum = write(&to.join(id), &mut body).step().map_err(said)?;
            if sum != l.sha256 { let _ = std::fs::remove_file(to.join(id)); return Err("a large file came other than it should be".to_string()) }
            Ok(())
        })
    })
}

/// What is read, and the SHA-256 of what was read of it.
struct Summed<'a>(&'a mut dyn Read, sha2::Sha256);
impl Read for Summed<'_> { fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> { self.0.read(b).inspect(|n| self.1.update(&b[..*n])) } }

/// Writes a file whole or not at all; the SHA-256 of what it holds.
fn write(at: &Path, from: &mut dyn Read) -> std::io::Result<String> {
    let part = at.with_extension("part");
    let mut from = Summed(from, sha2::Sha256::new());
    std::fs::File::create(&part).and_then(|mut to| std::io::copy(&mut from, &mut to)).and_then(|_| std::fs::rename(&part, at)).map(|()| superci_core::crypto::hex(&from.1.finalize()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_job_that_names_an_xcode_besides_gets_that_ones_image_in_place_of_the_newest() {
        let of = |word: &str, v: &str| super::other_xcode(word, v);
        assert_eq!((of("macos-26-xcode-26", "26.3"), of("macos-26", "26.4.1")), (Some("xcode-26.3".into()), Some("xcode-26.4.1".into())));
        // Another macOS's, an image that says its own, one of a repository's, a system alone: as the label says.
        for (word, v) in [("macos-27-xcode-27", "26.3"), ("xcode-26.2", "26.3"), ("ios", "26.3"), ("macos-26-base", "26.3"), ("", "26.3"), ("macos-26-xcode-26", "26.beta")] { assert_eq!(of(word, v), None, "{word}") }
    }

    use super::*;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_machine_says_what_it_is_in_githubs_words() {
        let of = |os: &str, arch: &str| { let m = me("2.330.0", os, arch); (m.version, m.os, m.arch) };
        assert_eq!([of("macos", "arm64"), of("windows", "x64"), of("linux", "x64")], [("macOS", "ARM64"), ("Windows", "X64"), ("Linux", "X64")].map(|(o, a)| ("2.330.0".to_string(), o.to_string(), a.to_string())));
    }

    /// Their site, where a question for a job is answered with the first of `says` still there (the last one stays), and
    /// what it was asked.
    fn site(says: &[(u16, &str)]) -> (String, Arc<Mutex<Vec<String>>>) {
        let (asked, says) = (Arc::new(Mutex::new(vec![])), Mutex::new(says.iter().map(|(s, t)| (*s, t.to_string())).collect::<Vec<_>>()));
        let own = asked.clone();
        let at = crate::net::stands(move |what, _| {
            own.lock().unwrap().push(what.split('?').next().unwrap().to_string());
            if what.contains("/token") { return (200, r#"{ "access_token": "t", "expires_in": 3600 }"#.into()) }
            if what.contains("/session") { return (200, r#"{ "sessionId": "s-1" }"#.into()) }
            let mut says = says.lock().unwrap();
            if says.len() > 1 { says.remove(0) } else { says[0].clone() }
        });
        (at, asked)
    }
    /// A runner's configuration, as GitHub gives one.
    fn configuration(at: &str) -> String {
        use base64::{engine::general_purpose::STANDARD, Engine};
        use serde_json::{json, Value};
        let read = |v: &Value| -> Value { serde_json::from_slice(&STANDARD.decode(v.as_str().unwrap()).unwrap()).unwrap() };
        let put = |v: &Value| json!(STANDARD.encode(v.to_string()));
        let mut all = read(&json!(superci_core::runner_service::jit_config(at, "job-1")));
        let (mut runner, mut signs) = (read(&all[".runner"]), read(&all[".credentials"]));
        runner["ServerUrlV2"] = json!(format!("{at}/broker/"));
        signs["Data"]["AuthorizationUrl"] = json!(format!("{at}/token"));
        (all[".runner"], all[".credentials"]) = (put(&runner), put(&signs));
        put(&all).as_str().unwrap().into()
    }

    #[test]
    fn a_runner_waits_for_its_job_until_there_is_none_for_it_or_its_site_goes_on_refusing() {
        for (gitlab, me) in [(false, me("2.339.1", "linux", "arm64")), (true, me("2.339.1", "windows", "x64"))] {
            let runner = |at: &str| if gitlab { gitlab_job::ticket(at, "glrt-1") } else { configuration(at) };
            let nothing = if gitlab { (204, "") } else { (202, "") };
            let waits = |says: &[(u16, &str)], given_up: &dyn Fn() -> bool| {
                let (at, asked) = site(says);
                let got = job(&runner(&at), &me, given_up).map(|t| t.is_some());
                let asked = asked.lock().unwrap().clone();
                (got, asked.iter().filter(|a| a.contains("/message") || a.contains("/jobs/request")).count(), asked.iter().filter(|a| a.starts_with("DELETE ")).count())
            };
            // (GitHub is told that this runner is gone, each time.)
            let closed = usize::from(!gitlab);
            // Refused six times on end: there is no job for it. One answer between them, and it is counted anew.
            let (got, asked, bye) = waits(&[(500, "down")], &|| false);
            assert!(got.is_err() && (asked, bye) == (6, closed), "{got:?} {asked} {bye}");
            let down = (500, "down");
            let (got, asked, _) = waits(&[down, down, down, nothing, down], &|| false);
            assert!(got.is_err() && asked == 10, "{got:?} {asked}");
            // None yet, and whoever started it needs it no more.
            let left = std::cell::Cell::new(3);
            assert_eq!(waits(&[nothing], &|| { left.set(left.get() - 1); left.get() == 0 }), (Ok(false), 3, closed));
            let (at, _) = site(&[nothing]);
            assert_eq!(begin(&runner(&at), &me, None, "", &|| true, &mut |_| panic!("no job")).unwrap().err().unwrap(), "there was no job for it any more");
        }
        // Another runner of GitLab's took its job: not waited for without end.
        let began = Instant::now();
        assert!(job(&gitlab_job::ticket(&site(&[(204, "")]).0, "glrt-1"), &me("2.339.1", "macos", "arm64"), &|| false).unwrap().is_none() && began.elapsed() >= WAITS);
    }

    /// What a job of GitLab's says of images besides its tag's: said in its log, or the reason it does not run.
    #[test]
    fn what_a_gitlab_jobs_file_says_of_images_is_answered_in_its_log() {
        // Each: the tag's image and the job's file; what became of it, and what its log and its end say.
        let begins = |word: &str, more: serde_json::Value, ends: u16| {
            let (told, mut job) = (Arc::new(Mutex::new(String::new())), serde_json::json!({ "id": 5, "token": "t", "variables": [] }));
            more.as_object().unwrap().iter().for_each(|(k, v)| job[k] = v.clone());
            let t = told.clone();
            let at = crate::net::stands(move |what, said| {
                if what.ends_with("/jobs/request") { return (201, job.to_string()) }
                t.lock().unwrap().push_str(&String::from_utf8_lossy(said));
                if what.starts_with("PUT ") { (ends, String::new()) } else { (202, String::new()) }
            });
            let got = begin(&gitlab_job::ticket(&at, "glrt-1"), &me("2.339.1", "macos", "arm64"), None, word, &|| false, &mut |_| {}).unwrap();
            let got = got.map(|b| { b.keep.flush(); b.keep.over(); b.recipe.map(|r| r.base.name) });
            let said = crate::time::until(Duration::from_secs(9), Duration::from_millis(5), || got.is_err() || !told.lock().unwrap().is_empty());
            let told = told.lock().unwrap().clone();
            assert!(said, "{told}");
            (got, told)
        };
        let docker = |name: &str| serde_json::json!({ "image": { "name": name } });
        let (got, told) = begins("", docker("node:24"), 200);
        assert!(got == Ok(None) && told.contains("`image: node:24` is not used: the steps run on the machine itself.\n"), "{got:?} {told}");
        let (got, told) = begins("macos-26", docker("node:24"), 200);
        assert!(got == Ok(Some("macos-26".into())) && told.contains("is not used: the steps run on the machine itself, in macos-26, which the job's tag names.\n"), "{got:?} {told}");
        let (got, _) = begins("", docker("macos-26-xcode-26"), 200);
        assert!(got.as_ref().is_err_and(|e| e.contains("write image=macos-26-xcode-26 there")), "{got:?}");
        let services = serde_json::json!({ "services": [{ "name": "postgres:18" }] });
        for (word, says) in [("", "install what they are in an image"), ("macos-26", "in macos-26, which its tag names")] { let (got, _) = begins(word, services.clone(), 200); assert!(got.as_ref().is_err_and(|e| e.contains(says)), "{got:?}") }
        let xcode = serde_json::json!({ "variables": [{ "key": "DEVELOPER_DIR", "value": "/Applications/Xcode-26.3.0.app/Contents/Developer" }] });
        let (got, told) = begins("macos-26-xcode-26", xcode, 200);
        assert!(got == Ok(Some("xcode-26.3".into())) && told.contains("DEVELOPER_DIR names an Xcode of its own: the image is xcode-26.3."), "{got:?} {told}");
        // A word that is no image's; and GitLab, away when it is told.
        let (got, _) = begins("no such/image", serde_json::json!({}), 500);
        assert!(got.as_ref().is_err_and(|e| e.contains("(GitLab was not told: ")), "{got:?}");
    }
}
