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
use crate::kept_images::{self, About, Has};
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
    /// What the lines of the newest installed.
    #[serde(skip_serializing_if = "Has::is_empty")] pub has: Has,
    #[serde(skip_serializing_if = "Option::is_none")] pub making: Option<Making>,
}

/// A package that is another version at one place than at another, in images made from the same files.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Differs { pub name: String, pub at: Vec<Version> }
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Version { pub place: String, pub whereabouts: String, #[serde(skip_serializing_if = "Option::is_none")] pub host: Option<String>, pub version: String }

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
    /// Where two places have not the same, though they made it from the same files: those of the newest are compared.
    pub fn differs(&self) -> Vec<Differs> {
        let Some(newest) = self.at.iter().filter(|a| !a.has.files.is_empty()).max_by_key(|a| a.made_ms) else { return vec![] };
        let same: Vec<&At> = self.at.iter().filter(|a| a.has.files == newest.has.files).collect();
        newest.has.installed.iter().filter_map(|(name, version)| {
            let at: Vec<Version> = same.iter().filter_map(|a| Some(Version { place: a.place.clone(), whereabouts: a.whereabouts.clone(), host: a.host.clone(), version: a.has.installed.get(name)?.clone() })).collect();
            at.iter().any(|v| v.version != *version).then(|| Differs { name: name.clone(), at })
        }).collect()
    }
    pub fn used_ms(&self) -> Option<u64> { self.at.iter().filter_map(|a| a.used_ms.or(a.made_ms)).max() }
}

type Known = (String, String);
fn known(name: &str, repo: &str) -> Known { (name.to_string(), if name.contains('/') || ours(name) { String::new() } else { repo.to_string() }) }
fn ours(name: &str) -> bool { crate::job_image::ready(name).is_some() }

impl At {
    /// One more version of it there.
    fn add(&mut self, bytes: u64, made: Option<u64>, used: Option<u64>, seconds: Option<u64>, commit: &str, has: &Has) {
        (self.versions, self.bytes) = (self.versions + 1, self.bytes + bytes);
        if made > self.made_ms || self.versions == 1 { (self.made_ms, self.seconds, self.commit, self.has) = (made, seconds, Some(commit.to_string()).filter(|c| !c.is_empty()), has.clone()) }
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
    for l in cache::list(store, None).await?.iter().filter(|l| l.ns == kept_images::NS).filter(|l| l.entry.done) {
        let about = About::of(&l.entry);
        at(known(&about.image, &about.repo), "aws", &l.entry.region, &mut |a| a.add(l.entry.size, Some(l.entry.made), Some(l.entry.used.max(l.entry.made)), None, "", &about.has));
    }
    for (place, s) in snapshots::list(store).await? {
        at(known(&s.name, &s.repo), &place, "", &mut |a| a.add(s.bytes, Some(s.made), Some(s.used), None, "", &s.has));
    }
    for h in hosts {
        for i in &h.images {
            at(known(&i.name, &i.repo), &h.runner, &h.machine.name, &mut |a| {
                a.host = Some(h.id.clone());
                match &i.making { Some(m) => a.making = Some(m.clone()), None => a.add(i.bytes.unwrap_or(0), i.made_ms, i.used_ms, i.seconds, &i.commit, &i.has) }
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
        let told = std::mem::take(&mut h.drop_images);
        h.drop_images = told.iter().cloned().chain(ids.into_iter().filter(|id| !told.contains(id))).collect();
        store.put(&key, crate::io::json(&h)).await?;
    }
    Ok((gone, versions))
}

/// As it is told to whoever asks.
pub fn shown(all: &[Image]) -> Value {
    all.iter().map(|i| { let mut v = serde_json::to_value(i).unwrap_or_default(); (v["bytes"], v["used_ms"]) = (i.bytes().into(), i.used_ms().into());
        let differs = i.differs();
        if !differs.is_empty() { v["differs"] = serde_json::to_value(differs).unwrap_or_default() }
        v }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache::Machine;
    use serde_json::json;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Mem(RefCell<BTreeMap<String, String>>);
    #[async_trait::async_trait(?Send)]
    impl Store for Mem {
        async fn get(&self, key: &str) -> Result<Option<String>> { Ok(self.0.borrow().get(key).cloned()) }
        async fn put(&self, key: &str, value: String) -> Result<()> { self.0.borrow_mut().insert(key.into(), value); Ok(()) }
        async fn put_if_absent(&self, key: &str, value: String) -> Result<bool> { let mut m = self.0.borrow_mut(); if m.contains_key(key) { return Ok(false) } m.insert(key.into(), value); Ok(true) }
        async fn delete(&self, key: &str) -> Result<()> { self.0.borrow_mut().remove(key); Ok(()) }
        async fn list(&self, prefix: &str) -> Result<Vec<(String, String)>> { Ok(self.0.borrow().iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
    }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }
    const NOW: u64 = 1_000_000;

    /// An image kept in the bucket, as a machine there makes one.
    fn on_aws(store: &Mem, name: &str, repo: &str, print: char, now: u64) {
        let token = format!("{name}{repo}{print}");
        let machine = Machine { region: "eu-west-1".into(), arch: "x86_64".into(), until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, ..Default::default() };
        let said = json!({ "fingerprints": [print.to_string().repeat(64)], "name": name, "repo": repo, "fork": null });
        let (ask, _) = run(kept_images::ask(store, &token, &machine, &said, now)).unwrap().unwrap();
        run(kept_images::keep(store, &token, &machine, &json!({ "key": ask.key, "pieces": [[5, "0".repeat(64)]] }), now)).unwrap().unwrap();
        assert!(run(kept_images::kept(store, &token, &json!({ "key": ask.key }))).unwrap());
    }
    /// One a machine there has begun, and not made yet.
    fn begun_on_aws(store: &Mem, name: &str) {
        let machine = Machine { region: "eu-west-1".into(), arch: "x86_64".into(), until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, ..Default::default() };
        let (ask, _) = run(kept_images::ask(store, name, &machine, &json!({ "fingerprints": ["f".repeat(64)], "name": name, "repo": "acme/app", "fork": null }), NOW)).unwrap().unwrap();
        run(kept_images::keep(store, name, &machine, &json!({ "key": ask.key, "pieces": [[5, "0".repeat(64)]] }), NOW)).unwrap().unwrap();
    }
    /// One kept as a disk at Modal.
    fn at_modal(store: &Mem, name: &str, repo: &str, now: u64) {
        let machine = Machine { until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, place: "modal".into(), ..Default::default() };
        let said = json!({ "fingerprints": ["a".repeat(64)], "name": name, "repo": repo, "fork": null, "has": 0 });
        let (ask, _) = run(snapshots::ask(store, name, &machine, "modal", "main", &said, now)).unwrap().unwrap();
        assert!(run(snapshots::over(store, name, &machine, "modal", "main", &ask, Some(("disk".into(), 7)), Has::default(), now)).unwrap());
    }
    fn mac(store: &Mem, images: Value) {
        let h = json!({ "id": "h1", "runner": "computers", "machine": { "name": "Mac studio", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 65536, "version": "0.29.0" }, "key_hash": "", "by": "", "joined_ms": 1, "last_ms": NOW, "images": images });
        store.0.borrow_mut().insert("host:h1".into(), h.to_string());
    }
    fn hosts(store: &Mem) -> Vec<Host> { run(crate::hosts::all(store)).unwrap() }
    fn listed(store: &Mem) -> Vec<Image> { run(all(store, &hosts(store))).unwrap() }

    /// Two places that made one image from the same files, a week apart: what is another version there is said; of
    /// other files, or from before this was told, nothing is.
    #[test]
    fn where_two_places_have_another_version_of_what_an_image_installed_is_said() {
        let store = Mem::default();
        let has = |files: &str, eslint: &str| json!({ "files": files, "installed": { "npm eslint": eslint, "apt jq": "1.8" } });
        let images = |of: Value| { mac(&store, json!([{ "name": "api", "repo": "acme/app", "commit": "abc", "id": "aa", "made_ms": NOW, "bytes": 1000, "has": of }])); listed(&store) };
        let machine = Machine { until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, place: "modal".into(), ..Default::default() };
        let said = json!({ "fingerprints": ["a".repeat(64)], "name": "api", "repo": "acme/app", "fork": null, "has": 0 });
        let (ask, _) = run(snapshots::ask(&store, "t", &machine, "modal", "main", &said, NOW)).unwrap().unwrap();
        run(snapshots::over(&store, "t", &machine, "modal", "main", &ask, Some(("disk".into(), 7)), Has::said(&has("f1", "10.2.0")), NOW + 20)).unwrap();
        let all = images(has("f1", "10.1.0"));
        assert_eq!(shown(&all)[0]["differs"], json!([{ "name": "npm eslint", "at": [{ "place": "computers", "whereabouts": "Mac studio", "host": "h1", "version": "10.1.0" }, { "place": "modal", "whereabouts": "", "version": "10.2.0" }] }]));
        assert_eq!(all[0].at[0].has.installed["apt jq"], "1.8");
        for of in [has("f1", "10.2.0"), has("f2", "10.1.0"), json!({}), Value::Null] { assert!(images(of).iter().all(|i| i.differs().is_empty())) }
    }

    #[test]
    fn an_image_is_one_line_wherever_it_is_kept_and_goes_from_everywhere_at_once() {
        let store = Mem::default();
        on_aws(&store, "api", "acme/app", 'a', NOW);
        on_aws(&store, "api", "acme/app", 'b', NOW + 10);
        on_aws(&store, "api", "acme/other", 'c', NOW + 5);
        on_aws(&store, "acme/images/ios@v2", "acme/images", 'd', NOW + 1);
        at_modal(&store, "api", "acme/app", NOW + 20);
        mac(&store, json!([{ "name": "api", "repo": "acme/app", "commit": "abc", "id": "aa", "made_ms": NOW, "used_ms": NOW + 30, "seconds": 75, "bytes": 1000 },
            { "name": "api", "repo": "acme/app", "commit": "def", "id": "bb", "making": { "line": 2, "of": 3, "said": "RUN make" } },
            { "name": "xcode-27", "id": "cc", "made_ms": NOW, "used_ms": NOW + 99, "bytes": 5000 }]));

        let all = listed(&store);
        assert_eq!(all.iter().map(|i| (i.name.as_str(), i.repo.as_str(), i.ours, i.at.len())).collect::<Vec<_>>(),
            [("api", "acme/app", false, 3), ("api", "acme/other", false, 1), ("acme/images/ios@v2", "", false, 1), ("xcode-27", "", true, 1)], "the last used first, SuperCI's own last");
        let api = &all[0];
        assert_eq!((api.bytes(), api.used_ms()), (5 + 5 + 7 + 1000, Some(NOW + 30)));
        let at = |place: &str| api.at.iter().find(|a| a.place == place).unwrap();
        assert_eq!((at("aws").whereabouts.as_str(), at("aws").versions, at("aws").made_ms), ("eu-west-1", 2, Some(NOW + 10)));
        assert_eq!((at("modal").whereabouts.as_str(), at("modal").bytes), ("", 7));
        let here = at("computers");
        assert_eq!((here.whereabouts.as_str(), here.host.as_deref(), here.versions, here.seconds, here.commit.as_deref()), ("Mac studio", Some("h1"), 1, Some(75), Some("abc")));
        assert_eq!(here.making.as_ref().map(|m| (m.line, m.of)), Some((2, 3)));
        assert_eq!((named(&all, "api").len(), named(&all, "Acme/Other:api").len(), named(&all, "acme/images/ios@v2").len(), named(&all, "none").len()), (2, 1, 1, 0));
        assert!(named(&all, "x@acme/other:api").is_empty(), "a digest's or a version's colon parts no repository from a name");
        let exact = [Image { name: "acme/images/ios@sha256:ab".into(), ..Default::default() }];
        assert_eq!((named(&exact, "acme/images/ios@sha256:ab").len(), named(&exact, "ab").len()), (1, 0));
        assert_eq!((shown(&all)[0]["bytes"].as_u64(), shown(&all)[0]["used_ms"].as_u64(), shown(&all)[2]["at"][0].get("making")), (Some(1017), Some(NOW + 30), None));

        // Forgotten: that one alone, and the Mac is told which to delete, once.
        let (gone, versions) = run(forget(&store, api)).unwrap();
        assert_eq!((versions, gone.iter().map(|(r, o)| (r.as_str(), o.len())).collect::<Vec<_>>()), (4, vec![("eu-west-1", 1), ("eu-west-1", 1)]));
        run(forget(&store, api)).unwrap();
        assert_eq!(hosts(&store)[0].drop_images, ["aa"], "not the one being made, and once");
        let left = listed(&store);
        assert_eq!(left.iter().map(|i| (i.name.as_str(), i.repo.as_str(), i.at.len())).collect::<Vec<_>>(),
            [("api", "acme/app", 1), ("api", "acme/other", 1), ("acme/images/ios@v2", "", 1), ("xcode-27", "", 1)], "on the Mac still, till it asks");
    }

    /// What is not an image of a folder kept there is not in the list, nor taken with one: a cache of the jobs', an image
    /// still being kept, a Mac without it; a commit of a shared one stays part of its name.
    #[test]
    fn only_what_is_kept_of_the_image_is_listed_and_taken() {
        let store = Mem::default();
        on_aws(&store, "api", "acme/app", 'a', NOW + 10);
        on_aws(&store, "api", "acme/app", 'b', NOW);
        on_aws(&store, "web", "acme/app", 'c', NOW);
        // One that a machine is keeping now: not done. And the cache of the repository's jobs, kept the same way.
        let machine = Machine { region: "eu-west-1".into(), arch: "x86_64".into(), until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, ..Default::default() };
        run(kept_images::ask(&store, "t", &machine, &json!({ "fingerprints": ["d".repeat(64)], "name": "half", "repo": "acme/app", "fork": null }), NOW)).unwrap();
        let (key, entry) = store.0.borrow().iter().find(|(k, _)| k.starts_with("cache:")).map(|(k, v)| (k.clone(), v.clone())).unwrap();
        store.0.borrow_mut().insert(key.replacen(kept_images::NS, "77", 1), entry);
        begun_on_aws(&store, "begun");
        mac(&store, json!([{ "name": "macos-27-base", "id": "cc", "made_ms": NOW, "bytes": 5000 }]));
        store.0.borrow_mut().insert("host:broken".into(), "{".into());
        let all = listed(&store);
        assert_eq!(all.iter().map(|i| (i.name.as_str(), i.ours, i.at[0].versions, i.at[0].made_ms)).collect::<Vec<_>>(), [("api", false, 2, Some(NOW + 10)), ("web", false, 1, Some(NOW)), ("macos-27-base", true, 1, Some(NOW))]);
        assert!(named(&all, "acme/images/ios@sha256:api").is_empty() && named(&all, "acme/app:web").len() == 1);
        assert_eq!(run(forget(&store, &all[0])).unwrap().1, 2);
        assert_eq!((listed(&store).len(), hosts(&store)[0].drop_images.len()), (2, 0));
    }

    /// Two places of the same files, one of which said nothing of a package the other has: that one is not compared.
    #[test]
    fn a_package_one_place_alone_told_of_is_no_difference() {
        let at = |place: &str, made: u64, installed: Value| At { place: place.into(), made_ms: Some(made), has: Has::said(&json!({ "files": "f", "installed": installed })), ..At::default() };
        let image = |at: Vec<At>| Image { name: "api".into(), at, ..Image::default() };
        assert!(image(vec![at("aws", 2, json!({ "apt jq": "1.8" })), at("modal", 1, json!({ "apt curl": "8" }))]).differs().is_empty());
        assert!(image(vec![]).differs().is_empty() && image(vec![]).used_ms().is_none());
        // One whose making has no time told has its commit all the same; the newest of several is what it says.
        let store = Mem::default();
        let said = |images: Value| { mac(&store, images); let at = listed(&store)[0].at[0].clone(); (at.versions, at.made_ms, at.commit) };
        assert_eq!(said(json!([{ "name": "api", "repo": "acme/app", "commit": "abc", "id": "aa", "bytes": 1 }])), (1, None, Some("abc".into())));
        let two = |a: u64, b: u64| said(json!([{ "name": "api", "repo": "acme/app", "commit": "one", "id": "aa", "made_ms": a, "bytes": 1 }, { "name": "api", "repo": "acme/app", "commit": "two", "id": "bb", "made_ms": b, "bytes": 1 }]));
        assert_eq!((two(5, 9), two(9, 5)), ((2, Some(9), Some("two".into())), (2, Some(9), Some("one".into()))));
    }
}
