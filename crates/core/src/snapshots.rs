//! Images of people's own on Modal and Cloudflare, which keep a container's whole disk themselves and start others from
//! it: a container makes what its job's image lacks, its disk is kept before the job's first step, and the next job's
//! container starts from that.
//!
//! What a job's image is made of is known only once the job is taken, which its container does. So one starts from the
//! disk kept last for that image on the job's branch (else on the default branch), which is nearly always the right one.
//! When it is not, the job goes on in another container, started from the right one or from nothing (see the handing
//! over in `plane`): a container is never an image's with something else on it.
//!
//! A disk is known by the fingerprint of what the image is made of. A pull request from a fork uses the CI's own, and
//! has a set of its own to write.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cache::Machine;
use crate::io::{before, get_json, json, Result, Store};
use crate::kept_images::{asked, Has, NS};

/// How long a kept disk is counted on: both clouds let one go after thirty days (Modal from when it was made, Cloudflare
/// from when one last started from it).
const KEPT_MS: u64 = 29 * 86_400_000;
const DAY_MS: u64 = 86_400_000;

/// A disk kept by its cloud.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot { pub id: String, pub name: String, pub repo: String, pub made: u64, pub used: u64, #[serde(default)] pub bytes: u64, #[serde(default, skip_serializing_if = "Has::is_empty")] pub has: Has }

/// What a container asked, kept until it is gone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub prints: Vec<String>, pub name: String, pub repo: String,
    /// The set it writes to.
    pub ns: String,
    /// What it says to have its disk kept: given only to one that makes something, and good until the job's first step.
    pub key: String,
    #[serde(default)] pub over: bool,
}

/// What a container is told.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// It makes what is left after the first `have` of its folders, or has all.
    Here { have: usize },
    /// The job goes on in another container, started from this disk (None: from nothing).
    Next { from: Option<(String, Snapshot)> },
}

fn snap_at(place: &str, ns: &str, print: &str) -> String { format!("snap:{place}:{ns}:{print}") }
fn ask_at(token: &str) -> String { format!("snapask:{token}") }
fn last_at(place: &str, repo: &str, name: &str, branch: &str) -> String { format!("snaplast:{place}:{}", crate::crypto::sha256_hex(format!("{}\n{name}\n{branch}", repo.to_ascii_lowercase()).as_bytes())) }
/// Until when one is counted on (`cloud`: whose it is).
fn until(cloud: &str, s: &Snapshot) -> u64 { KEPT_MS + if cloud == "cloudflare" { s.used } else { s.made } }

/// A place's kept disk of a fingerprint, in the first of the sets that has it: which set, and what it is.
async fn kept(store: &dyn Store, place: &str, cloud: &str, sets: &[&str], print: &str, now: u64) -> Result<Option<(String, Snapshot)>> {
    for ns in sets {
        if let Some(s) = get_json::<Snapshot>(store, &snap_at(place, ns, print)).await?.filter(|s| before(now, until(cloud, s))) { return Ok(Some((snap_at(place, ns, print), s))) }
    }
    Ok(None)
}

/// Which kept disk a job's container starts from: the last one of its image on its branch, else on the default branch.
pub async fn first(store: &dyn Store, place: &str, cloud: &str, repo: &str, name: &str, branches: &[&str], now: u64) -> Result<Option<(String, Snapshot)>> {
    for b in branches.iter().filter(|b| !b.is_empty()) {
        let Some(print) = store.get(&last_at(place, repo, name, b)).await? else { continue };
        if let Some(s) = kept(store, place, cloud, &[NS], &print, now).await? { return Ok(Some(s)) }
    }
    Ok(None)
}

/// Written down when a container starts from it: when it was last used, once a day.
pub async fn used(store: &dyn Store, cloud: &str, at: &str, s: &Snapshot, now: u64) -> Result<()> {
    if before(now, s.used + DAY_MS) { return Ok(()) }
    let s = Snapshot { used: now, ..s.clone() };
    store.put_until(at, json(&s), until(cloud, &s)).await
}

/// One that its cloud has no more.
pub async fn gone(store: &dyn Store, at: &str) -> Result<()> { store.delete(at).await }

/// The container's one question: what of its image is kept, `has` being how many of the folders its own disk has (none:
/// it has something else). `last`: another was asked before it, and it is the one that goes on whatever is kept.
/// None: it asked before (or something of its job's did).
pub async fn ask(store: &dyn Store, token: &str, machine: &Machine, cloud: &str, branch: &str, body: &Value, now: u64) -> Result<Option<(Ask, Answer)>> {
    let (prints, name, repo, ns) = asked(body)?;
    let has = body["has"].as_u64().map(|n| n as usize).filter(|n| *n <= prints.len());
    let sets: Vec<&str> = if ns == NS { vec![NS] } else { vec![NS, &ns] };
    let mut best = None;
    for n in (has.unwrap_or(0) + 1..=prints.len()).rev() {
        if let Some(s) = kept(store, &machine.place, cloud, &sets, &prints[n - 1], now).await? { best = Some(s); break }
    }
    let answer = match (has, best) {
        (Some(have), None) => Answer::Here { have },
        (Some(have), Some(_)) if machine.next => Answer::Here { have },
        (None, _) if machine.next => return Err("this container has another image than the one it was started for".into()),
        (_, from) => Answer::Next { from },
    };
    let have = match &answer { Answer::Here { have } => Some(*have), Answer::Next { .. } => None };
    let ask = Ask { over: have.is_none_or(|h| h == prints.len()), prints, name, repo, ns, key: crate::crypto::random_token(18) };
    if !store.swap_until(&ask_at(token), None, json(&ask), Some(machine.until + DAY_MS)).await? { return Ok(None) }
    if have == Some(ask.prints.len()) { point(store, &machine.place, &ask, branch, now).await? }
    Ok(Some((ask, answer)))
}

/// The next job of this image on this branch starts from what this one has. (Not a fork's: its branch may have any name.)
async fn point(store: &dyn Store, place: &str, ask: &Ask, branch: &str, now: u64) -> Result<()> {
    let (at, top) = (last_at(place, &ask.repo, &ask.name, branch), ask.prints.last().cloned().unwrap_or_default());
    if ask.ns != NS || branch.is_empty() || store.get(&at).await?.as_deref() == Some(top.as_str()) { return Ok(()) }
    store.put_until(&at, top, now + 2 * KEPT_MS).await
}

/// Whether a container may still have its disk kept, by what it was given to say.
pub async fn may(store: &dyn Store, token: &str, body: &Value) -> Result<Option<Ask>> {
    Ok(get_json::<Ask>(store, &ask_at(token)).await?.filter(|a| !a.over && body["key"] == a.key.as_str()))
}

/// Its disk is kept (`made`), or is not to be: nothing more of this container's is. Whether that was still open.
pub async fn over(store: &dyn Store, token: &str, machine: &Machine, cloud: &str, branch: &str, ask: &Ask, made: Option<(String, u64)>, has: Has, now: u64) -> Result<bool> {
    let closed = Ask { over: true, ..ask.clone() };
    if !store.swap_until(&ask_at(token), Some(&json(ask)), json(&closed), Some(machine.until + DAY_MS)).await? { return Ok(false) }
    let Some((id, bytes)) = made else { return Ok(true) };
    let s = Snapshot { id, name: ask.name.clone(), repo: ask.repo.clone(), made: now, used: now, bytes, has };
    store.put_until(&snap_at(&machine.place, &ask.ns, ask.prints.last().map_or("", String::as_str)), json(&s), until(cloud, &s)).await?;
    point(store, &machine.place, ask, branch, now).await?;
    Ok(true)
}

/// Every kept disk, by its place.
pub async fn list(store: &dyn Store) -> Result<Vec<(String, Snapshot)>> {
    Ok(store.list("snap:").await?.into_iter().filter_map(|(k, v)| Some((k.split(':').nth(1).unwrap_or_default().to_string(), serde_json::from_str(&v).ok()?))).collect())
}

/// Every version of those `which` says (by name and repository) counted on no more; how many there were. (Their clouds
/// let the disks go by themselves.)
pub async fn forget(store: &dyn Store, which: &dyn Fn(&str, &str) -> bool) -> Result<usize> {
    let mut gone = 0;
    for (key, value) in store.list("snap:").await? {
        if !serde_json::from_str::<Snapshot>(&value).is_ok_and(|s| which(&s.name, &s.repo)) { continue }
        store.delete(&key).await?;
        gone += 1;
    }
    Ok(gone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Mem(RefCell<BTreeMap<String, String>>, RefCell<BTreeMap<String, u64>>);
    #[async_trait::async_trait(?Send)]
    impl Store for Mem {
        async fn get(&self, key: &str) -> Result<Option<String>> { Ok(self.0.borrow().get(key).cloned()) }
        async fn put(&self, key: &str, value: String) -> Result<()> { self.0.borrow_mut().insert(key.into(), value); Ok(()) }
        async fn put_until(&self, key: &str, value: String, until_ms: u64) -> Result<()> { self.1.borrow_mut().insert(key.into(), until_ms); self.put(key, value).await }
        async fn put_if_absent(&self, key: &str, value: String) -> Result<bool> { let mut m = self.0.borrow_mut(); if m.contains_key(key) { return Ok(false) } m.insert(key.into(), value); Ok(true) }
        async fn delete(&self, key: &str) -> Result<()> { self.0.borrow_mut().remove(key); Ok(()) }
        async fn list(&self, prefix: &str) -> Result<Vec<(String, String)>> { Ok(self.0.borrow().iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
    }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }
    fn machine(next: bool) -> Machine { Machine { until: 9_000_000, runner: "r".into(), job: "job:1".into(), image: true, place: "modal".into(), next, ..Default::default() } }
    fn print(c: char) -> String { c.to_string().repeat(64) }
    fn asks(prints: &[char], has: Option<usize>, fork: Option<u64>) -> Value { json!({ "fingerprints": prints.iter().map(|c| print(*c)).collect::<Vec<_>>(), "name": "api", "repo": "acme/app", "fork": fork, "has": has }) }
    const NOW: u64 = 1_000_000;

    /// A container that has none of its image asks, and has what it makes kept as `id`. How many of its folders it had.
    fn makes(store: &Mem, token: &str, cloud: &str, branch: &str, q: &Value, id: &str) -> Answer {
        let (ask, answer) = run(super::ask(store, token, &machine(false), cloud, branch, q, NOW)).unwrap().unwrap();
        if let Answer::Here { .. } = answer {
            let ask = run(may(store, token, &json!({ "key": ask.key }))).unwrap().unwrap();
            assert!(run(over(store, token, &machine(false), cloud, branch, &ask, Some((id.into(), 7)), Has::default(), NOW)).unwrap());
            assert!(!run(over(store, token, &machine(false), cloud, branch, &ask, Some((id.into(), 7)), Has::default(), NOW)).unwrap(), "it is kept once");
        }
        answer
    }
    fn starts_from(store: &Mem, cloud: &str, branches: &[&str], now: u64) -> Option<String> { run(first(store, "modal", cloud, "Acme/App", "api", branches, now)).unwrap().map(|(_, s)| s.id) }

    #[test]
    fn a_container_starts_from_the_disk_kept_last_on_its_branch_else_on_the_default_one() {
        let store = Mem::default();
        assert_eq!(starts_from(&store, "modal", &["main"], NOW), None);
        assert!(run(super::kept(&store, "modal", "modal", &[], &print('a'), NOW)).unwrap().is_none(), "of no set, none");
        assert_eq!(makes(&store, "one", "modal", "main", &asks(&['a'], Some(0), None), "disk-a"), Answer::Here { have: 0 });
        assert_eq!(makes(&store, "two", "modal", "new", &asks(&['b'], Some(0), None), "disk-b"), Answer::Here { have: 0 });
        assert_eq!([starts_from(&store, "modal", &["main", "main"], NOW), starts_from(&store, "modal", &["new", "main"], NOW), starts_from(&store, "modal", &["else", "main"], NOW), starts_from(&store, "modal", &["else", ""], NOW)],
            [Some("disk-a".into()), Some("disk-b".into()), Some("disk-a".into()), None]);
        // (Which one a branch's was last is known for longer than any disk is counted on.)
        assert_eq!(store.1.borrow().get(&last_at("modal", "acme/app", "api", "main")), Some(&(NOW + 2 * KEPT_MS)));
        // Back to what is kept already: the next starts from that, though nothing was made.
        let (ask, answer) = run(super::ask(&store, "three", &machine(false), "modal", "new", &asks(&['a'], Some(1), None), NOW)).unwrap().unwrap();
        assert_eq!((answer, ask.over), (Answer::Here { have: 1 }, true));
        assert_eq!(starts_from(&store, "modal", &["new"], NOW).as_deref(), Some("disk-a"));
        // (A job of no branch leaves none to start from.)
        assert!(run(super::ask(&store, "four", &machine(false), "modal", "", &asks(&['a'], Some(1), None), NOW)).unwrap().is_some_and(|(ask, _)| ask.over));
        assert!(!store.1.borrow().contains_key(&last_at("modal", "acme/app", "api", "")));
        assert_eq!(run(list(&store)).unwrap().iter().map(|(place, s)| (place.as_str(), s.id.as_str(), s.bytes)).collect::<Vec<_>>(), [("modal", "disk-a", 7), ("modal", "disk-b", 7)]);
    }

    #[test]
    fn a_fork_s_disks_are_its_own() {
        let store = Mem::default();
        makes(&store, "ours", "modal", "main", &asks(&['a'], Some(0), None), "disk-a");
        // (Its branch has the default one's name: the repository's jobs start from none of what it made.)
        assert_eq!(makes(&store, "fork", "modal", "main", &asks(&['a', 'b'], Some(1), Some(7)), "disk-7"), Answer::Here { have: 1 });
        assert_eq!(starts_from(&store, "modal", &["main"], NOW).as_deref(), Some("disk-a"));
        assert_eq!(makes(&store, "main", "modal", "main", &asks(&['a', 'b'], Some(1), None), "disk-b"), Answer::Here { have: 1 });
        // It goes on from its own, and another pull request does not.
        let from = |token: &str, fork: u64| match run(super::ask(&store, token, &machine(false), "modal", "x", &asks(&['a', 'c'], None, Some(fork)), NOW)).unwrap().unwrap().1 { Answer::Next { from } => from.map(|(_, s)| s.id), a => panic!("{a:?}") };
        makes(&store, "again", "modal", "x", &asks(&['a', 'c'], Some(1), Some(7)), "disk-7c");
        assert_eq!([from("mine", 7), from("yours", 8)], [Some("disk-7c".into()), Some("disk-a".into())]);
    }

    #[test]
    fn a_job_moves_on_once_at_most() {
        let store = Mem::default();
        makes(&store, "one", "modal", "main", &asks(&['a'], Some(0), None), "disk-a");
        let ask = |token: &str, next: bool, q: &Value| run(super::ask(&store, token, &machine(next), "modal", "main", q, NOW)).map(|a| a.map(|(_, a)| a));
        // Less than is kept: on in one that has more. The one after it makes what it lacks, whatever is kept by then.
        assert!(matches!(ask("two", false, &asks(&['a'], Some(0), None)), Ok(Some(Answer::Next { from: Some(_) }))));
        assert_eq!(ask("two", false, &asks(&['a'], Some(0), None)), Ok(None), "it asks once");
        assert_eq!(ask("three", true, &asks(&['a'], Some(0), None)), Ok(Some(Answer::Here { have: 0 })));
        assert_eq!(ask("four", false, &asks(&['c'], None, None)), Ok(Some(Answer::Next { from: None })));
        assert!(ask("five", true, &asks(&['c'], None, None)).unwrap_err().contains("another image than the one it was started for"));
        assert_eq!(ask("six", false, &asks(&['c'], Some(4), None)), Ok(Some(Answer::Next { from: None })), "a count that cannot be is something else");
    }

    #[test]
    fn a_disk_is_counted_on_as_long_as_its_cloud_keeps_it() {
        for (cloud, day_30) in [("modal", None), ("cloudflare", Some("disk-a"))] {
            let store = Mem::default();
            makes(&store, "one", cloud, "main", &asks(&['a'], Some(0), None), "disk-a");
            let day = |n: u64| NOW + n * DAY_MS;
            let (at, s) = run(first(&store, "modal", cloud, "acme/app", "api", &["main"], day(20))).unwrap().unwrap();
            run(used(&store, cloud, &at, &s, NOW + 5)).unwrap();
            assert_eq!(run(list(&store)).unwrap()[0].1.used, NOW, "written down once a day");
            run(used(&store, cloud, &at, &s, day(20))).unwrap();
            assert_eq!(starts_from(&store, cloud, &["main"], day(30)).as_deref(), day_30, "{cloud}");
            assert_eq!(starts_from(&store, cloud, &["main"], day(50)), None);
            run(gone(&store, &at)).unwrap();
            assert_eq!(starts_from(&store, cloud, &["main"], day(1)), None);
        }
    }

    #[test]
    fn a_disk_s_every_version_is_forgotten_by_its_name() {
        let store = Mem::default();
        makes(&store, "one", "modal", "main", &asks(&['a'], Some(0), None), "disk-a");
        makes(&store, "two", "modal", "", &asks(&['b'], Some(0), None), "disk-b");
        // (A job with no branch leaves none to start from; the same one again on a branch changes nothing.)
        assert_eq!(run(first(&store, "modal", "modal", "acme/app", "api", &["main"], NOW)).unwrap().unwrap().1.id, "disk-a");
        run(super::ask(&store, "again", &machine(false), "modal", "main", &asks(&['a'], Some(1), None), NOW)).unwrap().unwrap();
        run(store.put("snap:modal:images:odd", "not one".into())).unwrap();
        run(store.put("snap:", "nor this".into())).unwrap();
        assert_eq!(run(list(&store)).unwrap().len(), 2);
        assert_eq!((run(forget(&store, &|name, _| name == "other")), run(forget(&store, &|name, repo| (name, repo) == ("api", "acme/app"))), run(list(&store)).unwrap().len()), (Ok(0), Ok(2), 0));
        assert_eq!(run(super::ask(&store, "odd", &machine(false), "modal", "main", &json!({ "fingerprints": [] }), NOW)).map(|_| ()), Err("no image is asked for".into()));
    }

    #[test]
    fn one_that_is_not_kept_is_not_counted_on() {
        let store = Mem::default();
        let (ask, _) = run(super::ask(&store, "t", &machine(false), "modal", "main", &asks(&['a'], Some(0), None), NOW)).unwrap().unwrap();
        assert_eq!(run(may(&store, "t", &json!({ "key": "guess" }))).unwrap(), None);
        assert!(run(over(&store, "t", &machine(false), "modal", "main", &ask, None, Has::default(), NOW)).unwrap());
        assert_eq!((run(may(&store, "t", &json!({ "key": ask.key }))).unwrap(), starts_from(&store, "modal", &["main"], NOW)), (None, None));
    }
}
