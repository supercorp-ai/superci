//! A job taken for a runner, and what its image is made of fetched to this machine: all that comes before the image.
use sha2::Digest;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use superci_core::git::{self, Repo};
use superci_core::job_image::Named;
use superci_core::listener::{Recipe, Session, Stop, Taken};
use superci_core::route::Me;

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
    let net = Net::default();
    let now = || SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut session = again(4, || done(Session::open(&net, encoded, me.clone(), now())))?;
    let mut lost = 0;
    loop {
        match done(session.take(&net)) {
            Ok(Some(t)) => return Ok(Some(t)),
            Ok(None) => lost = 0,
            // (A question lost on the way is asked again; GitHub that goes on refusing has no job for this runner.)
            Err(e) if lost < 5 => { eprintln!("superci-job: {e}; asked again"); lost += 1; std::thread::sleep(Duration::from_secs(2 << lost)) }
            Err(e) => { done(session.close(&net)); return Err(e) }
        }
        if given_up() { done(session.close(&net)); return Ok(None) }
    }
}

/// What the job's image is made of, read with the job's own sign-in.
pub fn recipe(taken: &Taken, image: &Named) -> Result<Recipe, Stop> { done(superci_core::listener::recipe(&Net::default(), taken, image)) }

/// Fetches the files of an image's folders into `to`, each under its hash; the folders, as the machine that makes the
/// image is told of them. `base` and `arch`: what the fingerprints begin with (see `Recipe::fingerprints`).
pub fn folders(recipe: &Recipe, base: &str, arch: &str, to: &Path) -> Result<Vec<Folder>, Stop> {
    let net = Net::default();
    std::fs::create_dir_all(to).map_err(|e| Stop::new(format!("{}: {e}", to.display())))?;
    recipe.parts.iter().zip(recipe.fingerprints(base, arch)).map(|(p, fingerprint)| {
        let no = |e: String| Stop::new(format!("The files of the image {} cannot be read: {e}", p.name));
        if let (Some(text), Some(e)) = (&p.given, p.entries.first()) {
            write(&to.join(&e.id), &mut text.as_bytes()).map_err(|e| no(e.to_string()))?;
            return Ok(Folder { name: p.name.clone(), commit: p.commit.clone(), fingerprint, entries: p.entries.clone() })
        }
        let mut ids: Vec<String> = p.entries.iter().map(|e| e.id.clone()).filter(|i| !to.join(i).exists()).collect();
        ids.sort();
        ids.dedup();
        let mut large = vec![];
        for (id, data) in again(3, || done(p.repo.files(&net, &ids))).map_err(|e| no(e.to_string()))? {
            match git::large(&data) { Some(l) => large.push((id, l)), None => write(&to.join(&id), &mut &data[..]).map(|_| ()).map_err(|e| no(e.to_string()))? }
        }
        fetch_large(&p.repo, large, to).map_err(no)?;
        Ok(Folder { name: p.name.clone(), commit: p.commit.clone(), fingerprint, entries: p.entries.clone() })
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
