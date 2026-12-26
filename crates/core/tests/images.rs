//! What the control plane keeps of images, and of the Xcodes that Macs lack, with the store failing at each step it
//! takes, one after another: each failure is said to whoever asked, never taken for "none is kept"; and with another
//! request's write between a read and the write over it.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

use async_trait::async_trait;
use futures::executor::block_on;
use serde_json::{json, Value};
use superci_core::cache::Machine;
use superci_core::io::{Result, Store};
use superci_core::kept_images::{self, Has};
use superci_core::snapshots::{self, Answer};
use superci_core::{all_images, xcodes};

/// Records in memory. The operation numbered `fail_at` (counted from 0) fails; the next `lose` swaps find that another
/// request wrote first.
#[derive(Default, Clone)]
struct Memory { kept: RefCell<BTreeMap<String, String>>, ops: Cell<usize>, fail_at: Cell<Option<usize>>, lose: Cell<usize> }

impl Memory {
    fn step(&self) -> Result<()> {
        let n = self.ops.replace(self.ops.get() + 1);
        if self.fail_at.get() == Some(n) { return Err(format!("operation {n} failed")) }
        Ok(())
    }
}

#[async_trait(?Send)]
impl Store for Memory {
    async fn get(&self, key: &str) -> Result<Option<String>> { self.step()?; Ok(self.kept.borrow().get(key).cloned()) }
    async fn put(&self, key: &str, value: String) -> Result<()> { self.step()?; self.kept.borrow_mut().insert(key.into(), value); Ok(()) }
    async fn put_if_absent(&self, key: &str, value: String) -> Result<bool> { self.swap(key, None, value).await }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> Result<bool> {
        self.step()?;
        if self.lose.get() > 0 { self.lose.set(self.lose.get() - 1); return Ok(false) }
        let mut kept = self.kept.borrow_mut();
        if kept.get(key).map(String::as_str) != was { return Ok(false) }
        kept.insert(key.into(), value);
        Ok(true)
    }
    async fn delete(&self, key: &str) -> Result<()> { self.step()?; self.kept.borrow_mut().remove(key); Ok(()) }
    async fn list(&self, prefix: &str) -> Result<Vec<(String, String)>> {
        self.step()?;
        Ok(self.kept.borrow().iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.clone(), v.clone())).collect())
    }
}

/// `what` done with each of its store operations failing in turn, from the same records: that failure is what it says.
/// `spared`: how many it goes on without (when an image was last used is worth no job's failure).
fn each_failure_is_said<T>(store: &Memory, spared: usize, what: impl AsyncFn(&Memory) -> Result<T>) {
    let whole = store.clone();
    whole.ops.set(0);
    assert!(block_on(what(&whole)).is_ok());
    let steps = whole.ops.get();
    let mut went_on = 0;
    for n in 0..steps {
        let s = store.clone();
        s.ops.set(0);
        s.fail_at.set(Some(n));
        match block_on(what(&s)) { Ok(_) => went_on += 1, Err(e) => assert_eq!(e, format!("operation {n} failed")) }
    }
    assert_eq!((went_on, steps > spared), (spared, true), "of {steps} steps");
}

const NOW: u64 = 1_000_000;
fn print(c: char) -> String { c.to_string().repeat(64) }
fn machine(place: &str) -> Machine { Machine { region: "eu-west-1".into(), arch: "x86_64".into(), until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, place: place.into(), ..Default::default() } }
fn question(prints: &[char], fork: Option<u64>, has: Option<u64>) -> Value { json!({ "fingerprints": prints.iter().map(|c| print(*c)).collect::<Vec<_>>(), "name": "api", "repo": "acme/app", "fork": fork, "has": has }) }

/// An image on AWS made by a machine: its folders `prints`, the top one's pieces kept.
fn made(store: &Memory, token: &str, prints: &[char]) {
    let ask = block_on(kept_images::ask(store, token, &machine(""), &question(prints, None, None), NOW)).unwrap().unwrap().0;
    block_on(kept_images::keep(store, token, &machine(""), &pieces(&ask.key), NOW)).unwrap().unwrap();
    assert!(block_on(kept_images::kept(store, token, &pieces(&ask.key))).unwrap());
}
fn pieces(key: &str) -> Value { json!({ "key": key, "pieces": [[5, print('0')]] }) }

#[test]
fn what_is_kept_on_aws_is_asked_for_and_kept_with_each_step_failing() {
    let store = Memory::default();
    made(&store, "t1", &['a']);
    made(&store, "t2", &['a', 'b']);
    let ask = |now: u64| async move |s: &Memory| kept_images::ask(s, "t3", &machine(""), &question(&['a', 'b', 'c'], None, None), now).await;
    each_failure_is_said(&store, 0, ask(NOW + 5));
    // Hours later, that each of its two layers was used is written too: a job goes on without that.
    each_failure_is_said(&store, 2, ask(NOW + 9 * 3_600_000));
    // The one it lies on gone from the bucket: it is none, and is let go of.
    let short = store.clone();
    let below = short.kept.borrow().keys().find(|k| k.starts_with("cache:") && k.ends_with(&print('a'))).cloned().unwrap();
    short.kept.borrow_mut().remove(&below);
    each_failure_is_said(&short, 0, ask(NOW + 5));
    let (given, layers) = block_on(ask(NOW + 5)(&short)).unwrap().unwrap();
    assert_eq!((given.have, layers.len(), short.kept.borrow().keys().any(|k| k.starts_with("cache:"))), (0, 0, false));

    // What it made on top: kept, unless another machine's word came in between.
    let (given, layers) = block_on(ask(NOW + 5)(&store)).unwrap().unwrap();
    assert_eq!((given.have, layers.len()), (2, 2));
    each_failure_is_said(&store, 0, async |s| kept_images::keep(s, "t3", &machine(""), &pieces(&given.key), NOW + 6).await);
    let raced = store.clone();
    // (Its entry is begun with the first write, and what it asked for is written over with the second.)
    let keep = |s: &Memory| block_on(kept_images::keep(s, "t3", &machine(""), &pieces(&given.key), NOW + 6)).unwrap();
    raced.lose.set(1);
    assert_eq!(keep(&raced).unwrap_err(), "another machine keeps it already");
    let second = Late(store.clone(), Cell::new(1));
    assert_eq!(block_on(kept_images::keep(&second, "t3", &machine(""), &pieces(&given.key), NOW + 6)).unwrap().unwrap_err(), "it was said twice");
    assert!(keep(&store).is_ok());
    each_failure_is_said(&store, 0, async |s| kept_images::kept(s, "t3", &pieces(&given.key)).await);
    for wrong in ["", "another"] { assert!(!block_on(kept_images::kept(&store, "t3", &pieces(wrong))).unwrap()) }
    assert!(!block_on(kept_images::kept(&store, "t9", &pieces(&given.key))).unwrap());

    // Its record cut short: said as a failure, not as "it asked for no image". One given that did not come whole.
    let broken = store.clone();
    broken.kept.borrow_mut().retain(|k, _| !k.ends_with("t3"));
    let at = store.kept.borrow().keys().find(|k| k.ends_with("t3")).cloned().unwrap();
    broken.kept.borrow_mut().insert(at, "{".into());
    assert!(block_on(kept_images::keep(&broken, "t3", &machine(""), &pieces(&given.key), NOW)).is_err());
    assert!(block_on(kept_images::lost(&broken, "t3", &pieces(&given.key), NOW)).is_err());
    each_failure_is_said(&store, 0, async |s| kept_images::lost(s, "t3", &pieces(&given.key), NOW + 7).await);
    // Links to its pieces, layer by layer.
    let said = kept_images::answer(&given, &layers, &|region, object| format!("{region} {object}"));
    assert_eq!((said["have"].as_u64(), said["layers"].as_array().map(Vec::len), said["layers"][0]["pieces"][0]["url"].as_str().map(|u| u.starts_with("eu-west-1 c/images/"))), (Some(2), Some(2), Some(true)), "{said}");
}

/// Records where the write over what was read, after `1` others, finds another's there.
struct Late(Memory, Cell<usize>);
#[async_trait(?Send)]
impl Store for Late {
    async fn get(&self, key: &str) -> Result<Option<String>> { self.0.get(key).await }
    async fn put(&self, key: &str, value: String) -> Result<()> { self.0.put(key, value).await }
    async fn put_if_absent(&self, key: &str, value: String) -> Result<bool> { self.0.put_if_absent(key, value).await }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> Result<bool> {
        if was.is_some() && self.1.get() > 0 { self.1.set(self.1.get() - 1); return Ok(false) }
        self.0.swap(key, was, value).await
    }
    async fn delete(&self, key: &str) -> Result<()> { self.0.delete(key).await }
    async fn list(&self, prefix: &str) -> Result<Vec<(String, String)>> { self.0.list(prefix).await }
}

#[test]
fn a_disk_kept_at_modal_is_asked_for_kept_and_forgotten_with_each_step_failing() {
    let (store, m) = (Memory::default(), machine("modal"));
    let ask = async |s: &Memory, token: &str, has: u64| snapshots::ask(s, token, &m, "modal", "main", &question(&['a', 'b'], None, Some(has)), NOW).await;
    each_failure_is_said(&store, 0, async |s| ask(s, "t1", 0).await);
    let (first, answer) = block_on(ask(&store, "t1", 0)).unwrap().unwrap();
    assert_eq!(answer, Answer::Here { have: 0 });
    each_failure_is_said(&store, 0, async |s| snapshots::may(s, "t1", &json!({ "key": first.key })).await);
    let over = async |s: &Memory| snapshots::over(s, "t1", &m, "modal", "main", &first, Some(("disk".into(), 7)), Has::default(), NOW).await;
    each_failure_is_said(&store, 0, over);
    assert!(block_on(over(&store)).unwrap() && !block_on(over(&store)).unwrap(), "once");
    // The next one is started from it, on its branch or, where that has none, on the default one.
    let from = async |s: &Memory| snapshots::first(s, "modal", "modal", "acme/app", "api", &["other", "", "main"], NOW).await;
    each_failure_is_said(&store, 0, from);
    assert_eq!(block_on(from(&store)).unwrap().unwrap().1.id, "disk");
    assert!(block_on(snapshots::first(&store, "modal", "modal", "acme/app", "api", &[], NOW)).unwrap().is_none());
    each_failure_is_said(&store, 0, async |s| ask(s, "t2", 0).await);
    assert!(matches!(block_on(ask(&store, "t2", 0)).unwrap().unwrap().1, Answer::Next { from: Some(_) }));
    // One that has all of it says so for its branch.
    each_failure_is_said(&store, 0, async |s| snapshots::ask(s, "t4", &m, "modal", "new", &question(&['a', 'b'], None, Some(2)), NOW).await);
    each_failure_is_said(&store, 0, async |s| snapshots::list(s).await);
    each_failure_is_said(&store, 0, async |s| snapshots::forget(s, &|name, _| name == "api").await);
    assert_eq!((block_on(snapshots::forget(&store, &|name, _| name == "web")).unwrap(), block_on(snapshots::forget(&store, &|name, _| name == "api")).unwrap()), (0, 1));
}

#[test]
fn an_image_is_listed_and_forgotten_everywhere_with_each_step_failing() {
    let store = Memory::default();
    made(&store, "t1", &['a']);
    let (ask, _) = block_on(snapshots::ask(&store, "t2", &machine("modal"), "modal", "main", &question(&['a'], None, Some(0)), NOW)).unwrap().unwrap();
    block_on(snapshots::over(&store, "t2", &machine("modal"), "modal", "main", &ask, Some(("disk".into(), 7)), Has::default(), NOW)).unwrap();
    // Two Macs: one was told to delete it before, and not yet asked; one that never said when it made SuperCI's own.
    let mac = |id: &str, images: Value, drop: Value| json!({ "id": id, "runner": "computers", "machine": { "name": id, "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 65536, "version": "0.29.0" }, "key_hash": "", "by": "", "joined_ms": 1, "last_ms": NOW, "images": images, "drop_images": drop }).to_string();
    store.kept.borrow_mut().insert("host:h1".into(), mac("h1", json!([{ "name": "api", "repo": "acme/app", "id": "aa", "made_ms": NOW, "bytes": 1000 }]), json!(["aa"])));
    store.kept.borrow_mut().insert("host:h2".into(), mac("h2", json!([{ "name": "macos-26-base", "id": "cc", "bytes": 5000 }]), json!([])));
    let hosts = block_on(superci_core::hosts::all(&store)).unwrap();
    each_failure_is_said(&store, 0, async |s| all_images::all(s, &hosts).await);
    let all = block_on(all_images::all(&store, &hosts)).unwrap();
    assert_eq!(all.iter().map(|i| (i.name.as_str(), i.ours, i.at.len(), i.at[0].versions, i.used_ms())).collect::<Vec<_>>(), [("api", false, 3, 1, Some(NOW)), ("macos-26-base", true, 1, 1, None)]);
    each_failure_is_said(&store, 0, async |s| all_images::forget(s, &all[0]).await);
    assert_eq!(block_on(all_images::forget(&store, &all[0])).unwrap().1, 3);
    let told = block_on(superci_core::hosts::all(&store)).unwrap().into_iter().map(|h| h.drop_images).collect::<Vec<_>>();
    assert_eq!(told, [vec!["aa".to_string()], vec![]], "told once, and the other Mac nothing");
}

#[test]
fn a_missing_xcode_is_written_down_with_each_step_failing_and_with_others_writing() {
    let store = Memory::default();
    let went = async |s: &Memory| xcodes::went(s, "26.3", NOW).await;
    each_failure_is_said(&store, 0, went);
    // Another request wrote in between: read again and written over that. Always another: given up on, and no job fails.
    store.lose.set(2);
    block_on(went(&store)).unwrap();
    assert_eq!(block_on(xcodes::one(&store, "26.3")).unwrap().unwrap().went_week(NOW), 1);
    store.lose.set(1000);
    block_on(went(&store)).unwrap();
    store.lose.set(0);
    assert_eq!(block_on(xcodes::one(&store, "26.3")).unwrap().unwrap().went_week(NOW), 1);
    // (By the day, and none of those before the last two weeks.)
    let days = |s: &Memory| block_on(xcodes::one(s, "26.3")).unwrap().unwrap().went.into_keys().collect::<Vec<_>>();
    let day = NOW / 86_400_000;
    assert_eq!(days(&store), [day]);
    let later = Memory::default();
    for d in [0, 13, 14] { block_on(xcodes::went(&later, "26.3", NOW + d * 86_400_000)).unwrap(); assert_eq!(days(&later), if d == 14 { vec![day + 13, day + 14] } else { [day, day + d].into_iter().collect::<std::collections::BTreeSet<_>>().into_iter().collect() }, "{d}"); }
    // A job stopped for want of it: one that is no record any more stops nothing. Run again, by its own name only.
    each_failure_is_said(&store, 0, async |s| xcodes::stopped(s, "26.3", "job:gone", "h1", NOW).await);
    assert!(block_on(xcodes::one(&store, "26.3")).unwrap().unwrap().stopped.is_empty());
    block_on(xcodes::again(&store, "26.3", &[("job:gone".into(), None)], NOW)).unwrap();
    each_failure_is_said(&store, 0, async |s| xcodes::all(s).await);
    assert_eq!(block_on(xcodes::all(&store)).unwrap().len(), 1);
}
