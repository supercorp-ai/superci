//! A job with an image of its own in a container of Modal's or Cloudflare's, whose whole disk the cloud keeps for the
//! next ones (see `superci_core::snapshots`). The container was started from the disk kept last for this image, before
//! anyone knew the job's commit. So, once the job is taken and its image's file read:
//!
//! - it has what the file says: the job is done at once;
//! - it has the first folders of it, or nothing: the rest is made here, the disk kept, then the job is done;
//! - it has something else, or less than is kept: the job is handed to a container started from the right disk (`hand`).
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};
use superci_core::listener::{Stop, Taken};

use crate::cloud::{self, Order};
use crate::hand::{self, Handed};
use crate::image::{self, Image};
use crate::keep::Keep;
use crate::net::again;
use crate::report::{post, Report};
use crate::take;

/// How long a disk may take to be kept before the job goes on without that.
const KEEPING: Duration = Duration::from_secs(300);

/// What this container is for: from its environment, which nothing it starts then has.
pub fn order() -> Result<Order, String> {
    let of = |n: &str| { let v = std::env::var(n).unwrap_or_default(); unsafe { std::env::remove_var(n) }; v };
    let (text, build, why) = (of("SUPERCI_ORDER"), of("SUPERCI_BUILD"), of("SUPERCI_WHY"));
    // (Nor who `sudo` started this for: tools look at that.)
    std::env::vars_os().filter_map(|(n, _)| n.into_string().ok()).filter(|n| n.starts_with("SUDO_") || n.starts_with("SUPERCI_") && !stands_in(n)).for_each(|n| { of(&n); });
    let mut order: Order = serde_json::from_str(&text).map_err(|e| format!("what this container is for is not understood: {e}"))?;
    if order.build.is_empty() { order.build = build }
    if !why.is_empty() { order.why = Some(why) }
    Ok(order)
}

/// What a test has here for this program and those it starts: in a debug build alone.
#[cfg(debug_assertions)]
fn stands_in(name: &str) -> bool { name.starts_with("SUPERCI_STAND_IN") }
#[cfg(not(debug_assertions))]
fn stands_in(_: &str) -> bool { false }

/// How many of the folders this disk has, from the lowest. None: it has something else.
fn has(image: &Image, prints: &[String]) -> Option<usize> {
    (image.parts.len() <= prints.len() && image.parts.iter().zip(prints).all(|(p, f)| p.fingerprint == *f)).then_some(image.parts.len())
}

pub fn run(order: Order, runner: &Path, leaving: fn() -> bool) -> Result<(), String> {
    let report = Report::new(order.link.as_deref(), &order.image);
    let done = goes(&order, runner, leaving, &report);
    if let Err(e) = &done { report.say(&format!("superci-job: {e}")) }
    report.over();
    done
}

fn goes(order: &Order, runner: &Path, leaving: fn() -> bool, report: &Report) -> Result<(), String> {
    let link = order.link.as_deref().ok_or("this container has no link to its control plane")?;
    let me = cloud::me();
    let (taken, keep, recipe) = if order.next {
        let (h, keep) = hand::take(link, |h| { report.goes_on(&h.said); Keep::start(&h.taken, &me) })?;
        let recipe = superci_core::job_image::named(&order.image).map_err(Stop::new).and_then(|n| take::recipe(&h.taken, &n)).map(Some);
        report.also(&keep);
        (h.taken, keep, recipe)
    } else {
        match cloud::begun(order, report)? { Ok(b) => (b.taken, b.keep, Ok(b.recipe)), Err(why) => { report.say(&why); return Ok(()) } }
    };
    let ends = |stop: Stop| { report.say(&take::over(&taken, &keep, stop)); Ok(()) };
    // (What the image is made on could not be had here: the machine's trouble, which GitLab's `retry:` can go by.)
    if let Some(why) = &order.why { return ends(Stop::machine("The job's image", why.clone())) }
    let recipe = match recipe.and_then(|r| r.map(|r| cloud::fits(order, r)).transpose()) { Ok(r) => r, Err(stop) => return ends(stop) };
    // (One of SuperCI's as it is, or none.)
    let Some(recipe) = recipe.filter(|r| !r.parts.is_empty()) else { return does(&taken, &keep, runner, leaving, report) };
    let base = format!("{} {}", order.base, order.build);
    let prints = recipe.fingerprints(&base, cloud::arch());
    let has = has(&Image::read(Path::new(image::FILE)), &prints);
    let facts = taken.facts();
    let asked = json!({ "fingerprints": prints, "name": order.image, "repo": facts.repo, "fork": facts.fork, "private": facts.private, "has": has });
    // (Asked once: the control plane answers no second time, as that might be the job's.)
    let said = again(3, || post(link, "image", &asked, Duration::from_secs(60))).unwrap_or_else(|e| json!({ "ok": false, "why": e }));
    if said["go"] == "next" {
        report.say(&format!("This container has {}: the job goes on in one that has the right disk.", if has.is_none() { format!("another version of {}", order.image) } else { format!("not all that is kept of {}", order.image) }));
        return match hand::give(link, &Handed { taken: taken.clone(), said: report.so_far() }, &|| keep.cancelled_within(Duration::ZERO).is_some()) {
            // (Nothing is told of its end: it goes on there.)
            Ok(()) => { keep.over(); Ok(()) }
            Err(_) if keep.cancelled_within(Duration::ZERO).is_some() => { report.say(&take::cancelled(&taken, &keep, &order.image)); Ok(()) }
            Err(e) => ends(Stop::new(format!("The image {} has no machine to be made on: {e}", order.image))),
        }
    }
    let have = match has {
        Some(n) => n,
        None => return ends(Stop::new(format!("The image {} has no machine to be made on: {}", order.image, said["why"].as_str().unwrap_or("its container has another one")))),
    };
    if have == prints.len() { report.say(&format!("{} is kept: this container started from it.", order.image)) }
    else {
        if said["ok"] != true { report.say(&format!("Whether {} is kept is not known ({}): it is made here.", order.image, said["why"].as_str().unwrap_or_default())) }
        let folders = match take::folders(&recipe, &base, cloud::arch(), &cloud::files(), have) { Ok(f) => f, Err(stop) => return ends(stop) };
        if !cloud::lines(&taken, &keep, order, &folders, have, report) { return Ok(()) }
        let _ = crate::copy::gone(Path::new(cloud::DISK));
        if let Some(key) = said["key"].as_str() { kept(link, key, &order.image, &keep, report) }
    }
    if keep.cancelled_within(Duration::ZERO).is_some() { report.say(&take::cancelled(&taken, &keep, &order.image)); return Ok(()) }
    // (After the disk is kept: a database's files are kept as it was installed, not as it runs.)
    if let Some(down) = crate::services::up(&Image::read(Path::new(image::FILE)).starts) { report.say(&down) }
    does(&taken, &keep, runner, leaving, report)
}

fn does(taken: &Taken, keep: &Keep, runner: &Path, leaving: fn() -> bool, report: &Report) -> Result<(), String> {
    report.over();
    println!("{}: Listening for Jobs", crate::time::now());
    // (Fetched only now: before, it would be on the disk that is kept.)
    let gitlab = cloud::Fetching::when(matches!(taken, Taken::GitLab(_)));
    let folder = Path::new("/opt/superci");
    let cache = match taken { Taken::GitLab(t) => t.cache.clone(), Taken::GitHub(_) => None };
    cloud::does(taken, keep, runner, leaving, || {
        if let Some(Err(e)) = cache.map(|link| crate::gitlab::serve_cache(&link, folder, runner)) { eprintln!("superci-job: without a cache: {e}") }
        gitlab.put(folder)
    })
}

/// Has this container's disk kept, before anything of the job's is on it. Not kept, the next job makes the image again.
fn kept(link: &str, key: &str, image: &str, keep: &Keep, report: &Report) {
    let (began, said) = (Instant::now(), json!({ "key": key, "has": Image::read(Path::new(image::FILE)).has() }));
    #[cfg(unix)]
    unsafe { libc::sync() };
    let mut kept = Err(format!("it took over {} minutes", KEEPING.as_secs() / 60));
    crate::time::until(KEEPING, Duration::from_secs(1), || {
        if keep.cancelled_within(Duration::ZERO).is_some() { kept = Err("the job was cancelled".into()); return true }
        kept = match again(3, || post(link, "image-snap", &said, Duration::from_secs(60))) {
            Ok(v) if v["ok"] != true => Err(v["why"].as_str().unwrap_or("its cloud did not").to_string()),
            Ok(v) if v["done"] != true => return false,
            r => r.map(|_| ()),
        };
        true
    });
    let Err(why) = kept else { return report.say(&format!("{image} is kept for the next jobs ({:.1} s).", began.elapsed().as_secs_f32())) };
    let _: Result<Value, String> = again(3, || post(link, "image-lost", &said, Duration::from_secs(20)));
    report.say(&format!("{image} is not kept for the next jobs: {why}."));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Made;

    #[test]
    fn a_disk_has_the_first_of_its_folders_or_something_else() {
        let image = |prints: &[&str]| Image { parts: prints.iter().map(|p| Made { fingerprint: p.to_string(), ..Made::default() }).collect(), ..Image::default() };
        let of = |parts: &[&str], prints: &[&str]| has(&image(parts), &prints.iter().map(|p| p.to_string()).collect::<Vec<_>>());
        assert_eq!([of(&[], &["a", "b"]), of(&["a"], &["a", "b"]), of(&["a", "b"], &["a", "b"])], [Some(0), Some(1), Some(2)]);
        assert_eq!([of(&["x"], &["a", "b"]), of(&["a", "x"], &["a", "b"]), of(&["a", "b"], &["a"])], [None, None, None]);
    }
}
