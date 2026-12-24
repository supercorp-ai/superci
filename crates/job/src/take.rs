//! A job taken for a runner, and what its image is made of fetched to this machine: all that comes before the image.
use sha2::Digest;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};
use superci_core::git::{self, Repo};
use superci_core::gitlab_job;
use superci_core::job_image::Named;
use superci_core::listener::{Facts, Given, Recipe, Session, Stop, Taken};
use superci_core::route::Me;

use crate::keep::{now, Keep};
use crate::lines::Folder;
use crate::net::{again, done, Net};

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
    let mut session = again(4, || done(Session::open(&net, encoded, me.clone(), now())))?;
    let mut lost = 0;
    loop {
        match done(session.take(&net)) {
            Ok(Some(t)) => return Ok(Some(Taken::GitHub(Box::new(t)))),
            Ok(None) => lost = 0,
            // (A question lost on the way is asked again; GitHub that goes on refusing has no job for this runner.)
            Err(e) if lost < 5 => { eprintln!("superci-job: {e}; asked again"); lost += 1; std::thread::sleep(Duration::from_secs(2 << lost)) }
            Err(e) => { done(session.close(&net)); return Err(e) }
        }
        if given_up() { done(session.close(&net)); return Ok(None) }
    }
}

/// How long a GitLab runner waits for a job: another one with its tags may have taken this one's.
const WAITS: Duration = Duration::from_secs(300);

fn of_gitlab(url: &str, token: &str, me: &Me, given_up: &dyn Fn() -> bool) -> Result<Option<gitlab_job::Held>, String> {
    let (net, began, mut lost) = (Net::default(), Instant::now(), 0);
    let (os, arch) = (me.os.to_lowercase(), if me.arch == "ARM64" { "arm64" } else { "x64" });
    loop {
        match done(gitlab_job::take(&net, url, token, &os, arch, now())) {
            Ok(Some(t)) => return Ok(Some(t)),
            Ok(None) => lost = 0,
            Err(e) if lost < 5 => { eprintln!("superci-job: {e}; asked again"); lost += 1; std::thread::sleep(Duration::from_secs(1 << lost)) }
            Err(e) => return Err(e),
        }
        if given_up() || began.elapsed() > WAITS { return Ok(None) }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// A job taken and kept, and what its image is made of. None: it names none, and runs on the machine as it is.
pub struct Begun { pub taken: Taken, pub keep: Keep, pub recipe: Option<Recipe> }

/// Takes the job, has the control plane say whether it may run here (`check`), and reads its image's file (`word`, as
/// the label names it; empty: none). `heard`: which job it is, once it is known. `Err` within: there is no more to do, and GitHub
/// was told so; why, for this machine's log.
pub fn begin(jit: &str, me: &Me, check: Option<&str>, word: &str, given_up: &dyn Fn() -> bool, heard: &mut dyn FnMut(&Facts)) -> Result<Result<Begun, String>, String> {
    let Some(taken) = job(jit, me, given_up)? else { return Ok(Err("there was no job for it any more".into())) };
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
pub fn over(taken: &Taken, keep: &Keep, stop: Stop) -> String { format!("{}: {}{}", stop.title, stop.why, told(taken, keep, || done(taken.stop(&Net::default(), &stop)))) }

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
pub fn recipe(taken: &Taken, image: &Named) -> Result<Recipe, Stop> { done(superci_core::listener::recipe(&Net::default(), taken, image)) }

/// Fetches the files of an image's folders into `to`, each under its hash; the folders, as the machine that makes the
/// image is told of them. `base` and `arch`: what the fingerprints begin with (see `Recipe::fingerprints`). `have`: how
/// many of them are there, so that their files are not fetched.
pub fn folders(recipe: &Recipe, base: &str, arch: &str, to: &Path, have: usize) -> Result<Vec<Folder>, Stop> {
    let net = Net::default();
    std::fs::create_dir_all(to).map_err(|e| Stop::new(format!("{}: {e}", to.display())))?;
    recipe.parts.iter().zip(recipe.fingerprints(base, arch)).enumerate().map(|(n, (p, fingerprint))| {
        if n < have { return Ok(Folder { name: p.name.clone(), commit: p.commit.clone(), fingerprint, entries: p.entries.clone(), file: p.place(), own: p.own }) }
        let no = |e: String| Stop::new(format!("The files of the image {} cannot be read: {e}", p.name));
        if let Some(given) = &p.given {
            match given {
                Given::Text(text) => for e in &p.entries { write(&to.join(&e.id), &mut text.as_bytes()).map_err(|e| no(e.to_string()))?; },
                Given::Disk(folder) => crate::local::put(folder, &p.entries, to).map_err(no)?,
            }
            return Ok(Folder { name: p.name.clone(), commit: p.commit.clone(), fingerprint, entries: p.entries.clone(), file: p.place(), own: p.own })
        }
        let mut ids: Vec<String> = p.entries.iter().map(|e| e.id.clone()).filter(|i| !to.join(i).exists()).collect();
        ids.sort();
        ids.dedup();
        let mut large = vec![];
        for (id, data) in again(3, || done(p.repo.files(&net, &ids))).map_err(|e| no(e.to_string()))? {
            match git::large(&data) { Some(l) => large.push((id, l)), None => write(&to.join(&id), &mut &data[..]).map(|_| ()).map_err(|e| no(e.to_string()))? }
        }
        fetch_large(&p.repo, large, to).map_err(no)?;
        Ok(Folder { name: p.name.clone(), commit: p.commit.clone(), fingerprint, entries: p.entries.clone(), file: p.place(), own: p.own })
    }).collect()
}

/// Files kept with Git LFS, from where they are kept: each checked against the hash that names it.
fn fetch_large(repo: &Repo, files: Vec<(String, git::Large)>, to: &Path) -> Result<(), String> {
    let (net, agent) = (Net::default(), crate::net::agent(Duration::from_secs(3600)));
    let links = again(3, || done(repo.links(&net, &files.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>()))).map_err(|e| e.to_string())?;
    for ((id, l), link) in files.iter().zip(links) {
        again(3, || {
            let mut b = agent.get(&link.url);
            for (k, v) in &link.headers { b = b.header(k, v) }
            let mut r = b.call().map_err(|e| e.to_string())?;
            if r.status() != 200 { return Err(format!("its large files' site answered {}", r.status().as_u16())) }
            let mut body = r.body_mut().with_config().limit(l.size + 1).reader();
            let sum = write(&to.join(id), &mut body).map_err(|e| e.to_string())?;
            if sum != l.sha256 { let _ = std::fs::remove_file(to.join(id)); return Err("a large file came other than it should be".to_string()) }
            Ok(())
        })?;
    }
    Ok(())
}

/// Writes a file whole or not at all; the SHA-256 of what it holds.
fn write(at: &Path, from: &mut dyn Read) -> std::io::Result<String> {
    let part = at.with_extension("part");
    let mut f = std::fs::File::create(&part)?;
    let (mut sum, mut b) = (sha2::Sha256::new(), vec![0; 64 << 10]);
    loop {
        let n = from.read(&mut b)?;
        if n == 0 { break }
        sum.update(&b[..n]);
        f.write_all(&b[..n])?;
    }
    drop(f);
    std::fs::rename(&part, at)?;
    Ok(superci_core::crypto::hex(&sum.finalize()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_job_that_names_an_xcode_besides_gets_that_ones_image_in_place_of_the_newest() {
        let of = |word: &str, v: &str| super::other_xcode(word, v);
        assert_eq!((of("macos-26-xcode-26", "26.3"), of("macos-26", "26.4.1")), (Some("xcode-26.3".into()), Some("xcode-26.4.1".into())));
        // Another macOS's, an image that says its own, one of a repository's, a system alone: as the label says.
        for (word, v) in [("macos-27-xcode-27", "26.3"), ("xcode-26.2", "26.3"), ("ios", "26.3"), ("macos-26-base", "26.3"), ("", "26.3")] { assert_eq!(of(word, v), None, "{word}") }
    }
}
