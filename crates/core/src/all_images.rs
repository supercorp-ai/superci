//! Every image a CI has made of its repositories' folders, wherever each is kept, in one list: on its own computers, in
//! the bucket on AWS, and as disks Modal and Cloudflare keep. It is what the Images page and `superci images list` show.
//!
//! An image is known by its name and whose folder it is (a shared one, `acme/images/ios@v2`, says that itself). It is
//! kept in several versions at once, as its folder changed on one branch and not on another.
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

use crate::cache;
use crate::hosts::{Host, Making};
use crate::io::{Result, Store};
use crate::kept_images::{self, About};
use crate::snapshots;

/// Where one version of it or more are kept, or it is being made.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct At {
    /// The runner's word: `aws`, `modal`, `cloudflare`, a computers' runner's.
    pub place: String,
    /// The region, or the computer's name; empty where there is one place alone.
    pub whereabouts: String,
    /// The computer's id.
    #[serde(skip_serializing_if = "Option::is_none")] pub host: Option<String>,
    pub versions: usize,
    pub bytes: u64,
    /// When the newest was made, and how long that took, if it is known.
    #[serde(skip_serializing_if = "Option::is_none")] pub made_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub used_ms: Option<u64>,
    /// The commit the newest is of.
    #[serde(skip_serializing_if = "Option::is_none")] pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")] pub making: Option<Making>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Image {
    pub name: String,
    /// Whose folder it is; empty for a shared one's, and for one of SuperCI's own.
    pub repo: String,
    /// One of SuperCI's own, made on a computer for others to be made on.
    pub ours: bool,
    pub at: Vec<At>,
}

impl Image {
    pub fn bytes(&self) -> u64 { self.at.iter().map(|a| a.bytes).sum() }
    pub fn used_ms(&self) -> Option<u64> { self.at.iter().filter_map(|a| a.used_ms.or(a.made_ms)).max() }
}

type Known = (String, String);
fn known(name: &str, repo: &str) -> Known { (name.to_string(), if name.contains('/') || ours(name) { String::new() } else { repo.to_string() }) }
fn ours(name: &str) -> bool { matches!(crate::job_image::named(name), Ok(crate::job_image::Named::Ready(_))) || crate::job_image::BASES.contains(&name) }

impl At {
    /// One more version of it there.
    fn add(&mut self, bytes: u64, made: Option<u64>, used: Option<u64>, seconds: Option<u64>, commit: &str) {
        (self.versions, self.bytes) = (self.versions + 1, self.bytes + bytes);
        if made > self.made_ms || self.versions == 1 { (self.made_ms, self.seconds, self.commit) = (made, seconds, Some(commit.to_string()).filter(|c| !c.is_empty())) }
        self.used_ms = self.used_ms.max(used);
    }
}

/// All of them, the last used first; those a fork's pull request made are its own, and in none.
pub async fn all(store: &dyn Store, hosts: &[Host]) -> Result<Vec<Image>> {
    let mut found: BTreeMap<Known, BTreeMap<(String, String), At>> = BTreeMap::new();
    let mut at = |who: Known, place: &str, whereabouts: &str, what: &mut dyn FnMut(&mut At)| {
        let a = found.entry(who).or_default().entry((place.to_string(), whereabouts.to_string())).or_insert_with(|| At { place: place.into(), whereabouts: whereabouts.into(), ..At::default() });
        what(a);
    };
    for l in cache::list(store, None).await?.iter().filter(|l| l.ns == kept_images::NS && l.entry.done) {
        let about = About::of(&l.entry);
        at(known(&about.image, &about.repo), "aws", &l.entry.region, &mut |a| a.add(l.entry.size, Some(l.entry.made), Some(l.entry.used.max(l.entry.made)), None, ""));
    }
    for (place, s) in snapshots::list(store).await? {
        at(known(&s.name, &s.repo), &place, "", &mut |a| a.add(s.bytes, Some(s.made), Some(s.used), None, ""));
    }
    for h in hosts {
        for i in &h.images {
            at(known(&i.name, &i.repo), &h.runner, &h.machine.name, &mut |a| {
                a.host = Some(h.id.clone());
                match &i.making { Some(m) => a.making = Some(m.clone()), None => a.add(i.bytes.unwrap_or(0), i.made_ms, i.used_ms, i.seconds, &i.commit) }
            });
        }
    }
    let mut all: Vec<Image> = found.into_iter().map(|((name, repo), at)| Image { ours: ours(&name), name, repo, at: at.into_values().collect() }).collect();
    all.sort_by_key(|i| (i.ours, std::cmp::Reverse(i.used_ms())));
    Ok(all)
}

/// Those a word names: an image by its name, one repository's by `owner/repository:name` where several have one of it.
pub fn named<'a>(all: &'a [Image], word: &str) -> Vec<&'a Image> {
    let (repo, name) = match word.split_once(':') { Some((r, n)) if !r.contains('@') => (Some(r), n), _ => (None, word) };
    all.iter().filter(|i| i.name == name && repo.is_none_or(|r| i.repo.eq_ignore_ascii_case(r))).collect()
}

/// Forgets what is kept of an image, so that the next job that names it makes it anew: the bucket's objects that are to
/// be deleted, by region, and how many versions were kept. (A disk at Modal or Cloudflare goes by itself: no job starts
/// from it any more. A computer is told on its next ask.)
pub async fn forget(store: &dyn Store, image: &Image) -> Result<(Vec<(String, Vec<String>)>, usize)> {
    let (mut gone, mut versions) = (vec![], 0);
    let who = (image.name.clone(), image.repo.clone());
    for l in cache::list(store, None).await?.into_iter().filter(|l| l.ns == kept_images::NS) {
        let about = About::of(&l.entry);
        if known(&about.image, &about.repo) != who { continue }
        let (removed, objects) = cache::remove(store, &l.ns, Some(&l.key), None).await?;
        gone.extend(objects);
        versions += removed;
    }
    versions += snapshots::forget(store, &|name, repo| known(name, repo) == who).await?;
    for (key, value) in store.list("host:").await? {
        let Ok(mut h) = serde_json::from_str::<Host>(&value) else { continue };
        let ids: Vec<String> = h.images.iter().filter(|i| i.making.is_none() && known(&i.name, &i.repo) == who).map(|i| i.id.clone()).collect();
        if ids.is_empty() { continue }
        versions += ids.len();
        for id in ids { if !h.drop_images.contains(&id) { h.drop_images.push(id) } }
        store.put(&key, crate::io::json(&h)).await?;
    }
    Ok((gone, versions))
}

/// As it is told to whoever asks.
pub fn shown(all: &[Image]) -> Value {
    all.iter().map(|i| { let mut v = serde_json::to_value(i).unwrap_or_default(); (v["bytes"], v["used_ms"]) = (i.bytes().into(), i.used_ms().into()); v }).collect()
}
