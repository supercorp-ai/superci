//! Images of people's own that a cloud's machines made, kept in the control plane's bucket: what each folder's lines
//! changed on the machine, as one file in pieces, under the fingerprint of what they are made of. A machine asks once,
//! before anything of its job's runs, what is kept of its job's image, and gets links to that; or it makes the rest, and
//! gives that to be kept, by its size and checksums, before the job's own steps.
//!
//! They are entries of the cache's index (see `cache`), so they go as its entries do: unused for as long as is set, or
//! the one unused longest for want of room. All of a CI's are one set: a name is worth nothing here, only what an image
//! is made of. A pull request from a fork reads them, and has a set of its own to write.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::cache::{self, Access, Entry, Hit, Machine, Scope};
use crate::io::{get_json, Result, Store};

/// The set of a CI's own, in the cache's index.
pub const NS: &str = "images";
/// Its entries' scope and version there.
const SCOPE: &str = "all";
const VERSION: &str = "1";
/// The most folders one image is made of.
const MOST: usize = 5;

/// What a machine asked for, kept until it is gone: what it may give to be kept, and what it said that is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub prints: Vec<String>,
    pub name: String,
    pub repo: String,
    /// The set it writes to.
    pub ns: String,
    /// How many of the folders are kept.
    pub have: usize,
    /// What it has to say to have the rest kept: given with the answer alone, so nothing of the job's knows it.
    pub key: String,
    /// The pieces it gives: each by its checksum, and its size.
    #[serde(default)] pub pieces: Vec<(String, u64)>,
}

/// What is written down with a kept image: whose it is, and the ones it lies on, the lowest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct About { pub image: String, pub repo: String, #[serde(default, skip_serializing_if = "Vec::is_empty")] pub on: Vec<String>, #[serde(default, skip_serializing_if = "Has::is_empty")] pub has: Has }

/// What an image has, as the machine that made it says it: of which files it is (the same wherever it is made), and
/// what its lines installed ("npm eslint": "10.1.0"). Two places that made one from the same files show by it where
/// they differ.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Has { #[serde(default)] pub files: String, #[serde(default)] pub installed: BTreeMap<String, String> }

/// The kinds of packages as they are kept, where there are more than can be: those a day's newest is taken of first.
const KINDS: [&str; 7] = ["npm", "pip", "cargo", "choco", "brew", "apt", "gem"];
/// How many are kept of one image.
const HAS: usize = 40;

impl Has {
    pub fn new(files: &str, installed: &BTreeMap<String, String>) -> Has {
        let clean = |s: &str| s.chars().filter(|c| !c.is_control()).take(80).collect::<String>();
        let mut all: Vec<(&String, &String)> = installed.iter().collect();
        all.sort_by_key(|(n, _)| KINDS.iter().position(|k| n.split(' ').next() == Some(k)).unwrap_or(KINDS.len()));
        Has { files: clean(files).chars().take(16).collect(), installed: all.into_iter().take(HAS).map(|(n, v)| (clean(n), clean(v))).collect() }
    }
    /// As a machine says it: no more of it than is kept.
    pub fn said(v: &Value) -> Has { serde_json::from_value::<Has>(v.clone()).map(|h| Has::new(&h.files, &h.installed)).unwrap_or_default() }
    pub fn is_empty(&self) -> bool { self.files.is_empty() && self.installed.is_empty() }
}

impl About { pub fn of(e: &Entry) -> About { e.meta.as_deref().and_then(|m| serde_json::from_str(m).ok()).unwrap_or_default() } }

fn at(token: &str) -> String { format!("imageask:{token}") }
fn access(ns: &str) -> Access { Access { ns: ns.into(), scopes: vec![Scope { name: SCOPE.into(), write: true }], run: None, job: None, results: None } }
fn print_ok(p: &str) -> bool { p.len() == 64 && p.bytes().all(|b| b.is_ascii_hexdigit()) }
fn short(v: &Value) -> String { v.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(200).collect() }

/// One kept image, and the set it is in.
pub type Layer = (String, Hit);

/// What is kept of an image: its layers, the lowest first, and how many of the folders they are. An image whose lower
/// layers are gone is none any more.
async fn found(store: &dyn Store, sets: &[&str], prints: &[String], now: u64) -> Result<(usize, Vec<Layer>)> {
    let one = async |print: &str| -> Result<Option<Layer>> {
        for ns in sets { if let Some(h) = cache::lookup(store, &access(ns), print, &[], VERSION, now).await? { return Ok(Some((ns.to_string(), h))) } }
        Ok(None)
    };
    'which: for n in (0..prints.len()).rev() {
        let Some(top) = one(&prints[n]).await? else { continue };
        let mut layers = vec![];
        for on in About::of(&top.1.entry).on {
            match one(&on).await? { Some(l) => layers.push(l), None => { store.delete(&top.1.index).await?; continue 'which } }
        }
        layers.push(top);
        return Ok((n + 1, layers))
    }
    Ok((0, vec![]))
}

/// What a machine asks for: its image's fingerprints, the lowest first, its name, whose it is, and the set it writes to.
pub fn asked(body: &Value) -> Result<(Vec<String>, String, String, String)> {
    let prints: Vec<String> = body["fingerprints"].as_array().into_iter().flatten().filter_map(|p| p.as_str().filter(|p| print_ok(p)).map(str::to_string)).collect();
    if prints.is_empty() || prints.len() > MOST { return Err("no image is asked for".into()) }
    let repo = short(&body["repo"]);
    let ns = match body["fork"].as_u64() { Some(n) => format!("{NS}-{}", &crate::crypto::sha256_hex(format!("{repo} {n}").as_bytes())[..20]), None => NS.into() };
    Ok((prints, short(&body["name"]), repo, ns))
}

/// The machine's one question. None: it asked before (or something of its job's did).
pub async fn ask(store: &dyn Store, token: &str, machine: &Machine, body: &Value, now: u64) -> Result<Option<(Ask, Vec<Layer>)>> {
    let (prints, name, repo, ns) = asked(body)?;
    let mut ask = Ask { prints, name, repo, ns, have: 0, key: crate::crypto::random_token(18), pieces: vec![] };
    let sets: Vec<&str> = if ask.ns == NS { vec![NS] } else { vec![NS, &ask.ns] };
    let (have, layers) = found(store, &sets, &ask.prints, now).await?;
    ask.have = have;
    if !store.swap_until(&at(token), None, crate::io::json(&ask), Some(machine.until + 86_400_000)).await? { return Ok(None) }
    for (_, l) in &layers { let _ = cache::used(store, l, now).await; }
    Ok(Some((ask, layers)))
}

/// Where the pieces of what the machine made go, by their checksums; or why they are not kept.
pub async fn keep(store: &dyn Store, token: &str, machine: &Machine, body: &Value, now: u64) -> Result<std::result::Result<(Ask, Entry), String>> {
    let Some(was) = store.get(&at(token)).await? else { return Ok(Err("no image was asked for".into())) };
    let mut ask: Ask = serde_json::from_str(&was).map_err(|e| e.to_string())?;
    if body["key"] != ask.key.as_str() || !ask.pieces.is_empty() || ask.have == ask.prints.len() { return Ok(Err("nothing is to be kept of this machine's".into())) }
    let pieces: Vec<(String, u64)> = body["pieces"].as_array().into_iter().flatten().filter_map(|p| Some((p[1].as_str().filter(|s| print_ok(s))?.to_string(), p[0].as_u64()?))).collect();
    if pieces.is_empty() || pieces.len() > cache::MOST_PIECES || Some(pieces.len()) != body["pieces"].as_array().map(Vec::len) { return Ok(Err("its pieces are not understood".into())) }
    let top = ask.prints.last().cloned().unwrap_or_default();
    let entry = match cache::begin(store, &access(&ask.ns), &top, VERSION, &machine.region, now).await {
        Ok((_, e)) => e,
        Err(cache::Refused::Bad(e)) => return Err(e),
        // (A machine of an image may always write to its own set.)
        Err(cache::Refused::Exists | cache::Refused::NoWrite) => return Ok(Err("another machine keeps it already".into())),
    };
    ask.pieces = pieces;
    if !store.swap_until(&at(token), Some(&was), crate::io::json(&ask), Some(machine.until + 86_400_000)).await? { return Ok(Err("it was said twice".into())) }
    Ok(Ok((ask, entry)))
}

/// All of it is in the bucket: from now on it is what other machines get.
pub async fn kept(store: &dyn Store, token: &str, body: &Value) -> Result<bool> {
    let Some(ask) = get_json::<Ask>(store, &at(token)).await?.filter(|a| body["key"] == a.key.as_str() && !a.pieces.is_empty()) else { return Ok(false) };
    let top = ask.prints.last().cloned().unwrap_or_default();
    let Some((index, entry)) = cache::begun(store, &access(&ask.ns), &top, VERSION).await? else { return Ok(false) };
    // (What it lies on, all of it: the kept one's own layers, and that one.)
    let mut on = vec![];
    if let Some(below) = ask.have.checked_sub(1).and_then(|n| ask.prints.get(n)) {
        for ns in [NS, &ask.ns] {
            let Some(h) = cache::lookup(store, &access(ns), below, &[], VERSION, entry.made).await? else { continue };
            on = About::of(&h.entry).on;
            break
        }
        on.push(below.clone());
    }
    let about = About { image: ask.name.clone(), repo: ask.repo.clone(), on, has: Has::said(&body["has"]) };
    cache::finish_with(store, &index, &entry, ask.pieces.clone(), Some(crate::io::json(&about))).await.map(|_| true)
}

/// What the machine was given did not come whole: it is no image any more, and the next machine makes it.
pub async fn lost(store: &dyn Store, token: &str, body: &Value, now: u64) -> Result<bool> {
    let Some(was) = store.get(&at(token)).await? else { return Ok(false) };
    let mut ask: Ask = serde_json::from_str(&was).map_err(|e| e.to_string())?;
    if body["key"] != ask.key.as_str() || ask.have == 0 { return Ok(false) }
    // (A fork's job has no word on what the repository's own go on with: only its own set's.)
    if let Some(h) = cache::lookup(store, &access(&ask.ns), &ask.prints[ask.have - 1], &[], VERSION, now).await? { store.delete(&h.index).await? }
    // (It makes all of it itself now, and that may be kept.)
    ask.have = 0;
    store.swap(&at(token), Some(&was), crate::io::json(&ask)).await
}

/// A set's name, as one of the cache's: whether it is one of images.
pub fn is_set(ns: &str) -> bool { ns == NS || ns.starts_with("images-") }

/// The answer to `ask`, with a link to each piece (`link`: of an object in a region's bucket).
pub fn answer(ask: &Ask, layers: &[Layer], link: &dyn Fn(&str, &str) -> String) -> Value {
    let layers = layers.iter().map(|(ns, h)| {
        let prefix = h.entry.prefix(ns);
        json!({ "pieces": h.entry.pieces.iter().map(|(sum, size)| json!({ "url": link(&h.entry.region, &format!("{prefix}/{sum}")), "size": size, "sha256": sum })).collect::<Vec<_>>() })
    }).collect::<Vec<_>>();
    json!({ "ok": true, "have": ask.have, "key": ask.key, "layers": layers })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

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
    fn machine() -> Machine { Machine { region: "eu-west-1".into(), arch: "x86_64".into(), until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, ..Default::default() } }
    fn print(c: char) -> String { c.to_string().repeat(64) }
    fn question(prints: &[char], fork: Option<u64>) -> Value { json!({ "fingerprints": prints.iter().map(|c| print(*c)).collect::<Vec<_>>(), "name": "api", "repo": "acme/app", "fork": fork }) }
    const NOW: u64 = 1_000_000;

    /// A machine that asks, makes what is not there and gives it to be kept: how many it was given, and in how many layers.
    fn makes(store: &Mem, token: &str, prints: &[char], fork: Option<u64>, sum: char) -> (usize, usize) {
        let (ask, layers) = run(super::ask(store, token, &machine(), &question(prints, fork), NOW)).unwrap().unwrap();
        if ask.have < prints.len() {
            run(keep(store, token, &machine(), &json!({ "key": ask.key, "pieces": [[5, print(sum)]] }), NOW)).unwrap().unwrap();
            assert!(run(kept(store, token, &json!({ "key": ask.key }))).unwrap());
        }
        (ask.have, layers.len())
    }

    #[test]
    fn of_no_set_and_of_no_folder_nothing_is_kept() {
        let store = Mem::default();
        makes(&store, "one", &['a'], None, '1');
        let n = |sets: &[&str], prints: &[String]| run(found(&store, sets, prints, NOW)).unwrap().0;
        assert_eq!((n(&[NS], &[print('a')]), n(&[], &[print('a')]), n(&[NS], &[])), (1, 0, 0));
    }

    /// What a machine says an image has is kept as far as it goes: those a day's newest is taken of first, forty at most.
    #[test]
    fn what_an_image_has_is_kept_as_far_as_it_goes() {
        let mut all: BTreeMap<String, String> = (0..60).map(|n| (format!("apt p{n:02}"), "1".to_string())).collect();
        all.insert("npm eslint".into(), "10.1.0\n".into());
        all.insert("gem rake".into(), "13".into());
        let has = Has::said(&serde_json::to_value(Has { files: "f".repeat(64), installed: all }).unwrap());
        assert_eq!((has.files.len(), has.installed.len(), has.installed["npm eslint"].as_str(), has.installed.contains_key("gem rake"), has.installed.contains_key("apt p38"), has.installed.contains_key("apt p39")), (16, 40, "10.1.0", false, true, false));
        for none in [Value::Null, json!("x"), json!({ "installed": 5 }), json!({})] { assert!(Has::said(&none).is_empty(), "{none}") }
    }

    #[test]
    fn an_image_is_made_once_and_given_to_the_next() {
        let store = Mem::default();
        assert_eq!(makes(&store, "one", &['a'], None, '1'), (0, 0));
        assert_eq!(makes(&store, "two", &['a'], None, '1'), (1, 1));
        // One made on it: only its own lines are run, and it is given with what it lies on.
        assert_eq!(makes(&store, "three", &['a', 'b'], None, '2'), (1, 1));
        assert_eq!(makes(&store, "four", &['a', 'b', 'c'], None, '3'), (2, 2));
        let (ask, layers) = run(super::ask(&store, "five", &machine(), &question(&['a', 'b', 'c'], None), NOW)).unwrap().unwrap();
        let said = answer(&ask, &layers, &|region, object| format!("{region}/{}", object.rsplit('/').next().unwrap_or_default()));
        let sums: Vec<String> = said["layers"].as_array().unwrap().iter().map(|l| l["pieces"][0]["sha256"].as_str().unwrap()[..1].to_string()).collect();
        assert_eq!((said["have"].as_u64(), sums.join("").as_str(), said["layers"][0]["pieces"][0]["url"].as_str()), (Some(3), "123", Some(format!("eu-west-1/{}", print('1')).as_str())));
        assert_eq!(About::of(&layers[2].1.entry), About { image: "api".into(), repo: "acme/app".into(), on: vec![print('a'), print('b')], ..About::default() });
        // With a lower one gone, the ones on it are none any more.
        run(store.delete(&layers[0].1.index)).unwrap();
        assert_eq!(run(found(&store, &[NS], &[print('a'), print('b'), print('c')], NOW)).unwrap().0, 0);
    }

    #[test]
    fn a_fork_s_are_its_own() {
        let store = Mem::default();
        makes(&store, "ours", &['a'], None, '1');
        assert_eq!(makes(&store, "fork", &['a', 'b'], Some(7), '2'), (1, 1), "it reads the CI's own");
        assert_eq!(makes(&store, "again", &['a', 'b'], Some(7), '2'), (2, 2));
        assert_eq!(makes(&store, "other", &['a', 'b'], Some(8), '2'), (1, 1), "another pull request has none of it");
        assert_eq!(makes(&store, "main", &['a', 'b'], None, '3'), (1, 1), "nor has the repository");
        assert!(run(cache::list(&store, None)).unwrap().iter().all(|l| is_set(&l.ns)) && !is_set("gh7"));
    }

    #[test]
    fn a_machine_asks_once_and_keeps_only_that() {
        let store = Mem::default();
        let ask = |token: &str, q: &Value| run(super::ask(&store, token, &machine(), q, NOW));
        assert_eq!(ask("t", &json!({ "fingerprints": ["x"] })).unwrap_err(), "no image is asked for");
        let (a, _) = ask("t", &question(&['a'], None)).unwrap().unwrap();
        assert_eq!(ask("t", &question(&['b'], None)).unwrap(), None, "the job's own steps get no answer");
        let keeps = |token: &str, body: Value| run(keep(&store, token, &machine(), &body, NOW)).unwrap().map(|(a, _)| a.pieces.len());
        let pieces = json!([[5, print('1')]]);
        assert_eq!(keeps("none", json!({ "pieces": pieces })), Err("no image was asked for".into()));
        assert_eq!(keeps("t", json!({ "key": "guess", "pieces": pieces })), Err("nothing is to be kept of this machine's".into()));
        assert_eq!(keeps("t", json!({ "key": a.key, "pieces": [[5, "x"]] })), Err("its pieces are not understood".into()));
        assert!(!run(kept(&store, "t", &json!({ "key": a.key }))).unwrap(), "nothing was given yet");
        // Two make it at once: the first to be done keeps it.
        let (b, _) = ask("u", &question(&['a'], None)).unwrap().unwrap();
        assert_eq!(keeps("t", json!({ "key": a.key, "pieces": pieces })), Ok(1));
        assert_eq!(keeps("u", json!({ "key": b.key, "pieces": pieces })), Err("another machine keeps it already".into()));
        assert_eq!(keeps("t", json!({ "key": a.key, "pieces": pieces })), Err("nothing is to be kept of this machine's".into()), "it is said once");
        assert!(run(kept(&store, "t", &json!({ "key": a.key }))).unwrap());
        assert!(!run(kept(&store, "t", &json!({ "key": a.key }))).unwrap(), "it is kept already");
        // One that did not come whole is made anew.
        let (c, l) = ask("v", &question(&['a'], None)).unwrap().unwrap();
        assert_eq!((c.have, l.len(), keeps("v", json!({ "key": c.key, "pieces": pieces }))), (1, 1, Err("nothing is to be kept of this machine's".into())));
        assert!(!run(lost(&store, "v", &json!({ "key": "guess" }), NOW)).unwrap());
        assert!(run(lost(&store, "v", &json!({ "key": c.key }), NOW)).unwrap());
        assert_eq!(keeps("v", json!({ "key": c.key, "pieces": pieces })), Ok(1));
        assert!(!run(lost(&store, "none", &json!({}), NOW)).unwrap());
        assert!(!run(lost(&store, "v", &json!({ "key": c.key }), NOW)).unwrap(), "it was given none since");
    }

    #[test]
    fn a_fork_s_word_forgets_none_of_the_repository_s() {
        let store = Mem::default();
        makes(&store, "ours", &['a'], None, '1');
        makes(&store, "fork", &['a', 'b'], Some(7), '2');
        let says = |token: &str, prints: &[char]| {
            let (ask, _) = run(super::ask(&store, token, &machine(), &question(prints, Some(7)), NOW)).unwrap().unwrap();
            assert!(run(lost(&store, token, &json!({ "key": ask.key }), NOW)).unwrap());
            ask.have
        };
        let has = |prints: &[char]| run(found(&store, &[NS], &prints.iter().map(|c| print(*c)).collect::<Vec<_>>(), NOW)).unwrap().0;
        assert_eq!((says("one", &['a']), has(&['a'])), (1, 1), "the repository's stays, whatever a fork says of it");
        // Its own goes, and it makes that again.
        assert_eq!((says("two", &['a', 'b']), makes(&store, "three", &['a', 'b'], Some(7), '3')), (2, (1, 1)));
    }

    #[test]
    fn what_a_machine_says_of_its_pieces_is_taken_whole_or_not_at_all() {
        let store = Mem::default();
        let many = |n: usize| json!({ "fingerprints": vec![print('a'); n] });
        assert!(run(super::ask(&store, "many", &machine(), &many(MOST + 1), NOW)).is_err() && asked(&many(MOST)).is_ok());
        assert!(asked(&json!({ "fingerprints": ["g".repeat(64)] })).is_err());
        let (a, _) = run(super::ask(&store, "t", &machine(), &question(&['a'], None), NOW)).unwrap().unwrap();
        let keeps = |pieces: Value| run(keep(&store, "t", &machine(), &json!({ "key": a.key, "pieces": pieces }), NOW)).unwrap().map(|(a, _)| a.pieces.len());
        for odd in [json!([]), json!(null), json!([[5, print('1')], [5, "x"]]), json!([["5", print('1')]]), json!(vec![json!([5, print('1')]); cache::MOST_PIECES + 1])] { assert_eq!(keeps(odd), Err("its pieces are not understood".into())) }
        assert_eq!(keeps(json!([[5, print('1')], [6, print('2')]])), Ok(2));
        // What it lies on went meanwhile: what is kept says so, and is none itself once it is asked for.
        makes(&store, "below", &['c'], None, '1');
        let (b, _) = run(super::ask(&store, "u", &machine(), &question(&['c', 'd'], None), NOW)).unwrap().unwrap();
        run(keep(&store, "u", &machine(), &json!({ "key": b.key, "pieces": [[5, print('1')]] }), NOW)).unwrap().unwrap();
        let below = run(cache::lookup(&store, &access(NS), &print('c'), &[], VERSION, NOW)).unwrap().unwrap();
        run(store.delete(&below.index)).unwrap();
        assert!(run(kept(&store, "u", &json!({ "key": b.key }))).unwrap());
        assert_eq!(run(found(&store, &[NS], &[print('c'), print('d')], NOW)).unwrap().0, 0);
        // Only what is installed, with no files named, is something still.
        assert!(!Has { files: String::new(), installed: [("npm a".to_string(), "1".to_string())].into() }.is_empty());
    }
}
