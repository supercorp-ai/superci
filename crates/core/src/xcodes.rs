//! An Xcode jobs asked for that a Mac of this CI's does not have. Nobody can put it there but a person (Apple gives it
//! to those who sign in), so what it holds up is kept until then: the jobs that wait for it, how many went to another
//! place, and those a Mac stopped, which are run again when somebody says so.
//!
//! A job says which Xcode it needs by its label (`image=xcode-26.3`), or its image's own file does, which only the
//! computer that makes the image reads: that one says it here.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;

use crate::hosts::Host;
use crate::io::{get_json, json as written, Result, Store};
use crate::job_image::Xcode;
use crate::plane::Job;
use crate::spec::Spec;

/// `xcode:<version>`: what is kept of one, two weeks after a job last asked for it.
const KEY: &str = "xcode:";
const KEPT_MS: u64 = 14 * 86_400_000;
const DAY_MS: u64 = 86_400_000;
/// The most stopped jobs kept of one, the newest.
const STOPPED: usize = 50;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    pub version: String,
    /// How many jobs went to another place in their order for want of it, by the day (days since 1970).
    #[serde(default)] pub went: BTreeMap<u64, u32>,
    /// The jobs a Mac stopped for want of it.
    #[serde(default)] pub stopped: Vec<Stopped>,
    pub last_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Stopped {
    /// The job's record (`job:7`).
    pub job: String,
    pub repo: String,
    pub name: String,
    /// The Mac that stopped it.
    pub host: String,
    pub at_ms: u64,
    /// When it was run again from here, and why not, where that was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub again_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub refused: Option<String>,
}

impl Wanted {
    /// The jobs that went elsewhere in the last seven days.
    pub fn went_week(&self, now: u64) -> u32 { self.went.range((now / DAY_MS).saturating_sub(6)..).map(|(_, n)| n).sum() }
    /// So many more went elsewhere.
    pub(crate) fn count(&mut self, jobs: u32, now: u64) { *self.went.entry(now / DAY_MS).or_insert(0) += jobs }
}

/// The page of one: how to get it.
pub fn page(version: &str) -> String { format!("https://superci.dev/xcode/{version}") }

/// A version as it can be asked for: "26.3", "27.4_beta_2", or a major version alone.
pub fn valid(v: &str) -> bool { (1..=20).contains(&v.len()) && v.as_bytes()[0].is_ascii_digit() && v.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._".contains(&b)) }

/// Which Xcode a job's label asks for, if it does.
pub fn of(spec: &Spec) -> Option<String> {
    let r = spec.ready_image().filter(|r| r.os == "macos")?;
    match r.xcode { Xcode::None => None, Xcode::Exact(v) => Some(v), Xcode::Newest(_) => Some(r.version.to_string()) }
}

/// Whether one of these is what is asked for: that very one, or for a major version alone any of it that is no beta.
pub fn there(version: &str, has: &[String]) -> bool { has.iter().any(|x| x == version || (!version.contains('.') && !x.contains('_') && x.split('.').next() == Some(version))) }

/// Whether a Mac makes images on the macOS an Xcode is used on, so that the Xcode is all it lacks.
fn could(h: &Host, version: &str) -> bool {
    let major = version.split('.').next().unwrap_or_default();
    h.room.own_images.iter().any(|o| o.strip_prefix("macos-") == Some(major))
}

/// Names in a sentence: three at most.
fn names(all: &[String]) -> String {
    match all { [a, b] => format!("{a} and {b}"), [a, b, c] => format!("{a}, {b} and {c}"), all if all.len() > 3 => format!("{} Macs", all.len()), all => all.concat() }
}

/// Of the Macs that are on: that none has the Xcode a job asks for, though it is all they lack, in words.
/// ("Mac studio has no Xcode 26.3")
pub fn lacking(hosts: &[Host], spec: &Spec, now: u64) -> Option<(String, String)> {
    let version = of(spec)?;
    let on: Vec<&Host> = hosts.iter().filter(|h| h.on(now) && could(h, &version)).collect();
    if on.is_empty() || on.iter().any(|h| there(&version, &h.room.xcodes)) { return None }
    let of: Vec<String> = on.iter().map(|h| h.machine.name.clone()).collect();
    let said = match of.len() { 1 => format!("{} has no Xcode {version}", of[0]), 2 | 3 => format!("{} have no Xcode {version}", names(&of)), n => format!("None of {n} Macs has Xcode {version}") };
    Some((version, said))
}

/// Changes what is kept of one: read, changed and written over what was read, a few times where others do too.
async fn change(store: &dyn Store, version: &str, now: u64, what: &dyn Fn(&mut Wanted)) -> Result<()> {
    if !valid(version) { return Ok(()) }
    change_at(store, &format!("{KEY}{version}"), version, now, what).await
}

/// The same of what is kept there, called `version` (see `archs` too).
pub(crate) async fn change_at(store: &dyn Store, key: &str, version: &str, now: u64, what: &dyn Fn(&mut Wanted)) -> Result<()> {
    for _ in 0..5 {
        let was = store.get(key).await?;
        let mut w: Wanted = was.as_deref().and_then(|t| serde_json::from_str(t).ok()).unwrap_or_else(|| Wanted { version: version.into(), ..Default::default() });
        what(&mut w);
        w.last_ms = w.last_ms.max(now);
        w.went.retain(|day, _| *day + KEPT_MS / DAY_MS > now / DAY_MS);
        if store.swap_until(key, was.as_deref(), written(&w), Some(w.last_ms + KEPT_MS)).await? { return Ok(()) }
    }
    Ok(())
}

/// A job went to another place, as no Mac before that in its order has this Xcode.
pub async fn went(store: &dyn Store, version: &str, now: u64) -> Result<()> { change(store, version, now, &|w| w.count(1, now)).await }

/// A Mac stopped a job, as the job's image needs this Xcode and the Mac has it not.
pub async fn stopped(store: &dyn Store, version: &str, job: &str, host: &str, now: u64) -> Result<()> {
    let Some(j) = get_json::<Job>(store, job).await? else { return Ok(()) };
    let new = Stopped { job: job.into(), repo: j.repo, name: j.name, host: host.into(), at_ms: now, ..Default::default() };
    change(store, version, now, &|w| {
        // (Said twice, where the answer to the first was lost.)
        if w.stopped.iter().any(|s| s.job == new.job) { return }
        w.stopped.insert(0, new.clone());
        w.stopped.truncate(STOPPED);
    }).await
}

/// A stopped job was run again, or could not be.
pub async fn again(store: &dyn Store, version: &str, jobs: &[(String, Option<String>)], now: u64) -> Result<()> {
    change(store, version, now, &|w| for (job, refused) in jobs {
        let Some(s) = w.stopped.iter_mut().find(|s| s.job == *job) else { continue };
        s.refused = refused.clone();
        if refused.is_none() { s.again_ms = Some(now) }
    }).await
}

pub async fn one(store: &dyn Store, version: &str) -> Result<Option<Wanted>> { if valid(version) { get_json(store, &format!("{KEY}{version}")).await } else { Ok(None) } }

/// All that is kept, the newest version first.
pub async fn all(store: &dyn Store) -> Result<Vec<Wanted>> {
    let mut all: Vec<Wanted> = store.list(KEY).await?.into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    all.sort_by(|a, b| crate::ours::newer(&b.version, &a.version));
    Ok(all)
}

/// What a Mac that is behind the others holds back, in words (`b`: one of `hosts::behind`'s; `mac`: how it is called
/// here): "Mac studio has Xcode 27.4. Jobs that name no number stay on 27.3 until this Mac has it too."
pub fn behind_said(b: &Value, mac: &str) -> String {
    let on: Vec<String> = b["on"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
    let who = match on.len() { 0 => "Another Mac has".into(), 1 => format!("{} has", on[0]), 2 | 3 => format!("{} have", names(&on)), n => format!("{n} Macs have") };
    let version = b["version"].as_str().unwrap_or_default();
    match b["stays"].as_str() {
        Some(s) => format!("{who} Xcode {version}. Jobs that name no number stay on {s} until {mac} has it too."),
        None => format!("{who} Xcode {version}, {mac} not. A job that names no number gets another one on each until they have one in common."),
    }
}

/// What a missing one holds up, in words: "2 jobs waiting, 1 job stopped, 8 jobs ran elsewhere this week" (`w`: one of
/// `shown`'s).
pub fn held_up(w: &Value) -> String {
    let n = |k: &str| w[k].as_array().map_or(0, Vec::len) as u64;
    [(n("waiting"), "waiting"), (n("stopped"), "stopped"), (w["went_week"].as_u64().unwrap_or(0), "ran elsewhere this week")].into_iter().filter(|(n, _)| *n > 0)
        .map(|(n, what)| format!("{n} job{} {what}", if n == 1 { "" } else { "s" })).collect::<Vec<_>>().join(", ")
}

/// The Xcodes images here need, as their own files said it (a job of theirs was stopped for want of one): a job with
/// such an image goes where they are.
pub fn needed(all: &[Wanted]) -> Vec<String> { all.iter().filter(|w| !w.stopped.is_empty()).map(|w| w.version.clone()).collect() }

/// Each Xcode a Mac here lacks that jobs ask for, as it is shown: which Macs have it, which could use it, and what it
/// holds up. `waiting`: the jobs that wait for one. For one Mac alone (`host`): what that one lacks.
pub fn shown(all: &[Wanted], hosts: &[Host], waiting: &[(String, String, &Job)], host: Option<&str>, now: u64) -> Vec<Value> {
    let mut versions: Vec<&str> = all.iter().map(|w| w.version.as_str()).chain(waiting.iter().map(|w| w.0.as_str())).collect();
    versions.sort_by(|a, b| crate::ours::newer(b, a));
    versions.dedup();
    versions.into_iter().filter_map(|version| {
        let kept = all.iter().find(|w| w.version == version);
        let of = |has: bool| hosts.iter().filter(|h| could(h, version) && there(version, &h.room.xcodes) == has).collect::<Vec<_>>();
        let (have, lack) = (of(true), of(false));
        let mut stopped: Vec<&Stopped> = kept.into_iter().flat_map(|w| &w.stopped).filter(|s| s.again_ms.is_none()).collect();
        if let Some(h) = host {
            // (One that another Mac lacks is no matter of this one's; one it has now is, while there is something to run again.)
            stopped.retain(|s| s.host == h || have.is_empty());
            if !lack.iter().any(|l| l.id == h) && !(have.iter().any(|x| x.id == h) && !stopped.is_empty()) { return None }
        }
        let waiting: Vec<Value> = waiting.iter().filter(|w| w.0 == version).map(|(_, key, j)| json!({ "job": key, "repo": j.repo, "name": j.name })).collect();
        let mac = |h: &&Host| json!({ "id": h.id, "name": h.machine.name, "on": h.on(now), "xcodes": h.room.xcodes });
        Some(json!({ "version": version, "page": page(version), "have": have.iter().map(mac).collect::<Vec<_>>(), "lack": lack.iter().map(mac).collect::<Vec<_>>(),
            "went_week": kept.map_or(0, |w| w.went_week(now)), "waiting": waiting, "stopped": stopped }))
    }).filter(|v| v["went_week"] != 0 || [&v["waiting"], &v["stopped"]].iter().any(|l| l.as_array().is_some_and(|l| !l.is_empty()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_behind_the_others_is_told_what_it_holds_back() {
        assert_eq!(behind_said(&json!({ "version": "27.4", "on": ["Mac studio"], "stays": "27.3" }), "this Mac"), "Mac studio has Xcode 27.4. Jobs that name no number stay on 27.3 until this Mac has it too.");
        assert_eq!(behind_said(&json!({ "version": "27.4", "on": ["a", "b", "c", "d"], "stays": null }), "e"), "4 Macs have Xcode 27.4, e not. A job that names no number gets another one on each until they have one in common.");
    }

    #[test]
    fn what_a_label_asks_for_and_which_macs_lack_it_in_words() {
        let spec = |l: &str| Spec::parse(l, "superci").unwrap().unwrap();
        assert_eq!([of(&spec("superci/image=xcode-26.3")), of(&spec("superci/image=xcode-27")), of(&spec("superci/image=macos-26")), of(&spec("superci/image=macos-26-base")), of(&spec("superci/image=ubuntu-24.04"))],
            [Some("26.3".into()), Some("27".into()), Some("26".into()), None, None]);
        let has = ["27.3".to_string(), "27.4_beta".into(), "26.6".into()];
        assert_eq!(["27.3", "27", "26", "26.3", "27.4", "27.4_beta"].map(|v| there(v, &has)), [true, true, true, false, false, true]);
        assert!(!there("27", &["27.4_beta".into()]), "a beta is asked for by its name");
        assert_eq!(["26.3", "27.4_beta_2", "", "x", "26.3/..", "26.3 "].map(valid), [true, true, false, false, false, false]);
        assert_eq!([1, 2, 3, 4].map(|n| names(&["a", "b", "c", "d"][..n].iter().map(|s| s.to_string()).collect::<Vec<_>>())), ["a", "a and b", "a, b and c", "4 Macs"].map(String::from));
    }

    /// A Mac that makes images on these macOS, with these Xcodes, last heard from then.
    fn mac(id: &str, on: &[&str], xcodes: &[&str], last_ms: u64) -> Host {
        serde_json::from_value(json!({
            "id": id, "runner": "computers", "machine": { "name": id, "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 65536, "version": "0.29.0" }, "key_hash": "", "by": "", "joined_ms": 1, "last_ms": last_ms,
            "room": { "jobs": 2, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "macos_jobs": 2, "own_images": on, "xcodes": xcodes }
        })).unwrap()
    }

    #[test]
    fn the_macs_that_lack_an_xcode_are_named_only_while_it_is_all_they_lack() {
        let now = 1_000_000_000;
        let want = |hosts: &[Host], label: &str| lacking(hosts, &Spec::parse(label, "superci").unwrap().unwrap(), now).map(|(_, said)| said);
        let lack = |id: &str| mac(id, &["macos-26"], &["26.2"], now);
        assert_eq!(want(&[lack("a")], "superci/image=xcode-26.3").as_deref(), Some("a has no Xcode 26.3"));
        assert_eq!(want(&[lack("a"), lack("b")], "superci/image=xcode-26.3").as_deref(), Some("a and b have no Xcode 26.3"));
        assert_eq!(want(&[lack("a"), lack("b"), lack("c"), lack("d")], "superci/image=xcode-26.3").as_deref(), Some("None of 4 Macs has Xcode 26.3"));
        // One that has it is on, or none that could use it is, or the job asks for none.
        assert_eq!(want(&[lack("a"), mac("b", &["macos-26"], &["26.3"], now)], "superci/image=xcode-26.3"), None);
        assert_eq!(want(&[mac("off", &["macos-26"], &["26.3"], 1), lack("a")], "superci/image=xcode-26.3").as_deref(), Some("a has no Xcode 26.3"));
        assert_eq!((want(&[mac("off", &["macos-26"], &[], 1), mac("new", &["macos-27"], &[], now)], "superci/image=xcode-26.3"), want(&[lack("a")], "superci/image=macos-26-base"), want(&[], "superci/cpu=2")), (None, None, None));
        // (Nobody else named, or one left without a common version.)
        assert_eq!(behind_said(&json!({ "version": "27.4", "stays": "27.3" }), "b"), "Another Mac has Xcode 27.4. Jobs that name no number stay on 27.3 until b has it too.");
        assert!(behind_said(&json!({ "version": "27.4", "on": ["a", "c"], "stays": "27.3" }), "b").starts_with("a and c have Xcode 27.4."));
    }

    #[test]
    fn a_missing_xcode_is_shown_with_what_it_holds_up_and_on_the_macs_it_is_a_matter_of() {
        let now = 40 * DAY_MS;
        let stopped = |job: &str, host: &str, again: Option<u64>| Stopped { job: job.into(), repo: "acme/app".into(), name: "ios".into(), host: host.into(), at_ms: now, again_ms: again, ..Default::default() };
        let wanted = |version: &str, went: u32, stopped: Vec<Stopped>| Wanted { version: version.into(), went: if went > 0 { [(40, went)].into() } else { Default::default() }, stopped, last_ms: now };
        let hosts = [mac("has", &["macos-26"], &["26.3"], now), mac("lacks", &["macos-26"], &["26.2"], now), mac("other", &["macos-27"], &["27.3"], now)];
        let of = |all: &[Wanted], hosts: &[Host], host: Option<&str>| shown(all, hosts, &[], host, now).into_iter().map(|v| (v["version"].as_str().unwrap().to_string(), held_up(&v))).collect::<Vec<_>>();
        let went = [wanted("26.3", 8, vec![])];
        assert_eq!(of(&went, &hosts, None), [("26.3".into(), "8 jobs ran elsewhere this week".into())]);
        assert_eq!((of(&went, &hosts, Some("lacks")).len(), of(&went, &hosts, Some("has")).len(), of(&went, &hosts, Some("other")).len()), (1, 0, 0));
        // A job a Mac stopped stays that Mac's matter once it has the Xcode, until the job is run again; not another's.
        let kept = [wanted("26.3", 0, vec![stopped("job:1", "has", None), stopped("job:2", "has", Some(now))])];
        assert_eq!((of(&kept, &hosts, Some("has")), of(&kept, &hosts, Some("lacks"))), (vec![("26.3".into(), "1 job stopped".into())], vec![]));
        // (With none that has it, it is every such Mac's.)
        assert_eq!(of(&kept, &hosts[1..], Some("lacks")), [("26.3".into(), "1 job stopped".into())]);
        // Nothing held up: not shown. Versions in order, each once.
        assert_eq!(of(&[wanted("26.3", 0, vec![stopped("job:2", "has", Some(now))])], &hosts, None), []);
        let job: Job = serde_json::from_value(json!({ "repo": "acme/app", "name": "ios", "label": "superci", "state": "queued", "run_id": 1, "job_id": 1, "installation_id": 1, "at_ms": now, "queued_ms": now, "cloud": "", "seen_in_progress": false })).unwrap();
        let both = shown(&went, &hosts, &[("27.4".into(), "job:9".into(), &job), ("26.3".into(), "job:3".into(), &job), ("26.3".into(), "job:4".into(), &job)], None, now);
        assert_eq!(both.iter().map(|v| (v["version"].as_str().unwrap(), held_up(v))).collect::<Vec<_>>(), [("27.4", "1 job waiting".to_string()), ("26.3", "2 jobs waiting, 8 jobs ran elsewhere this week".into())]);
        assert_eq!(needed(&kept), ["26.3"]);
    }

    #[test]
    fn the_jobs_of_a_week_are_counted_by_their_day() {
        let day = 86_400_000;
        let w = Wanted { went: [(93, 9), (94, 1), (100, 2)].into(), ..Default::default() };
        assert_eq!((w.went_week(100 * day + 5), w.went_week(103 * day)), (3, 2));
    }
}
