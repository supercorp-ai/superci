//! Jobs that go past a computer of this CI's, or wait for it, as they ask for another architecture than it runs: a Mac
//! runs arm64 jobs, and a plain `superci` asks for x64 where nothing says otherwise. Only a person changes that: what the
//! computer takes (a Mac can run x64 jobs too), or what the queue's machine is. So a job that only such a computer could
//! run waits until one of them does, and those that went elsewhere are counted for whoever looks why it is idle.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hosts::Host;
use crate::io::{Result, Store};
use crate::spec::Spec;
use crate::ways::{way, To};
use crate::xcodes::{change_at, Wanted};

/// `arch:<runner>:<architecture>`: the jobs that went past a runner's computers, kept as a missing Xcode's are.
const KEY: &str = "arch:";

/// A runner's computers that would run a job, were it not for its architecture.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Lack {
    pub runner: String,
    /// Those computers, by name; what they run ("arm64"), and what the job asks for ("x64").
    pub names: Vec<String>,
    pub runs: String,
    pub arch: String,
    /// They are getting ready for such jobs: what those start from is being made.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub soon: bool,
    /// Why they are not, though they are to take such jobs, in their own words (too little room).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub why: Option<String>,
    /// Its label names no architecture: the queue's machine may ask for another.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub unsaid: bool,
    /// They could take such jobs too, were it turned on there (a Mac with Apple silicon, x64 Linux jobs).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub could: bool,
}

/// Where a computer's note says why it runs no x64 jobs, after this.
pub const NO_X64: &str = "No x64 jobs: ";

/// Whether a Mac runs such jobs once x64 jobs are turned on there: Linux ones, by Rosetta, with no VMs of their own.
fn rosetta(h: &Host, spec: &Spec) -> bool { h.machine.os == "macos" && h.machine.arch == "arm64" && spec.arch() == "x64" && spec.os() == "linux" && !spec.nested_virt }
/// Whether it is making what those start from now.
fn making(h: &Host) -> bool { h.room.x64_soon || h.making.contains_key("x64_image") }

/// Of a runner's computers that are on, with none that can run `spec`: those that lack nothing but its architecture.
pub fn lacking(runner: &str, hosts: &[Host], spec: &Spec, public: Option<bool>, now: u64) -> Option<Lack> {
    let own = |h: &Host| Spec { arch: Some(h.machine.arch.clone()), ..spec.clone() };
    let all: Vec<&Host> = hosts.iter().filter(|h| h.on(now) && h.machine.arch != spec.arch() && h.fit_job(&own(h), public).is_ok()).collect();
    let could: Vec<&Host> = all.iter().copied().filter(|h| rosetta(h, spec)).collect();
    let soon: Vec<&Host> = could.iter().copied().filter(|h| making(h)).collect();
    // (Of those that say why not, the first: the others may only have to be told.)
    let not = could.iter().copied().filter(|_| soon.is_empty()).find_map(|h| Some((vec![h], h.room.notes.iter().find_map(|n| n.strip_prefix(NO_X64))?)));
    let why = not.as_ref().map(|(_, why)| *why);
    let named = if !soon.is_empty() { &soon } else { not.as_ref().map_or(&all, |(it, _)| it) };
    Some(Lack {
        runner: runner.into(), names: named.iter().map(|h| h.machine.name.clone()).collect(), runs: all.first()?.machine.arch.clone(), arch: spec.arch().into(),
        soon: !soon.is_empty(), why: why.map(|w| w.trim_end_matches('.').to_string()), unsaid: spec.arch_unsaid, could: !could.is_empty(),
    })
}

impl Lack {
    /// Whether anybody can change it: what these take, or what its label asks for.
    pub fn changes(&self) -> bool { self.unsaid || self.could }

    /// "MacBook Pro runs arm64 jobs, and this one asks for x64"; "MacBook Pro is getting ready for x64 jobs".
    pub fn said(&self) -> String {
        let one = self.names.len() == 1;
        let who = match self.names.as_slice() { [a] => a.clone(), [a, b] => format!("{a} and {b}"), [a, b, c] => format!("{a}, {b} and {c}"), all => format!("Your {} computers", all.len()) };
        let run = if one { "runs" } else { "run" };
        match &self.why {
            _ if self.soon => format!("{who} {} getting ready for {} jobs", if one { "is" } else { "are" }, self.arch),
            Some(why) => format!("{who} {run} no {} jobs yet: {why}", self.arch),
            None => format!("{who} {run} {} jobs, and this one asks for {}", self.runs, self.arch),
        }
    }
}

impl Lack {
    /// The same for a job that only these could run, with what changes it: x64 jobs turned on there, or what the plain
    /// label of its queue (`label`) asks for.
    pub fn said_how(&self, label: &str, queue: &str) -> String {
        let on = (self.could && !self.soon && self.why.is_none()).then(|| format!("turn on {} jobs on {}", self.arch, match self.names.as_slice() { [one] => one, _ => "one of them" }));
        let asks = (self.unsaid && !self.soon).then(|| format!("let runs-on: {label} ask for {} instead ({})", self.runs, way(To::Arch { queue, arch: &self.runs })));
        let how: Vec<String> = on.into_iter().chain(asks).collect();
        if how.is_empty() { self.said() } else { format!("{}: {}", self.said(), how.join(", or ")) }
    }

    /// How it is kept: by the runner and what its jobs asked for.
    pub fn key(&self) -> String { format!("{}:{}", self.runner, self.arch) }
}

/// So many jobs went to other places, past a runner's computers.
pub async fn went(store: &dyn Store, lack: &Lack, jobs: u32, now: u64) -> Result<()> { change_at(store, &format!("{KEY}{}", lack.key()), &lack.arch, now, &|w| w.count(jobs, now)).await }

/// What went past each runner's computers this week, by what it asked for: `[{ "runner", "arch", "week" }]`.
pub async fn past(store: &dyn Store, now: u64) -> Result<Vec<Value>> {
    Ok(store.list(KEY).await?.into_iter().filter_map(|(k, v)| {
        let (runner, arch) = k.strip_prefix(KEY)?.split_once(':')?;
        let week = serde_json::from_str::<Wanted>(&v).ok()?.went_week(now);
        (week > 0).then(|| json!({ "runner": runner, "arch": arch, "week": week }))
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A computer of 8 CPUs and 32 GB, last heard from then, with this in its room besides.
    fn computer(name: &str, os: &str, arch: &str, more: Value) -> Host {
        let mut h = json!({ "id": name, "runner": "computers", "machine": { "name": name, "os": os, "arch": arch, "cpus": 12, "memory_mb": 65536, "version": "0.34.0" }, "key_hash": "", "by": "", "joined_ms": 1, "last_ms": 1_000_000,
            "room": { "jobs": 2, "cpus": 8, "memory_mb": 32768, "job_cpus": 8, "job_memory_mb": 32768, "job_disk_gb": 60 } });
        for (k, v) in more.as_object().into_iter().flatten() { if k == "making" { h["making"] = v.clone() } else { h["room"][k] = v.clone() } }
        serde_json::from_value(h).unwrap()
    }
    fn mac(name: &str, more: Value) -> Host { computer(name, "macos", "arm64", more) }

    #[test]
    fn a_job_whose_architecture_is_all_a_computer_lacks() {
        let config = crate::plane::Config::new("abc123def456".into());
        let of = |hosts: &[Host], label: &str| lacking("computers", hosts, &config.machine_for(&Spec::parse(label, "superci").unwrap().unwrap()), Some(false), 1_000_000);
        let said = |hosts: &[Host], label: &str| of(hosts, label).map(|l| (l.said(), l.changes()));
        let (pro, mini) = (mac("MacBook Pro", json!({})), mac("Mac mini", json!({})));
        let asks = |who: &str| Some((format!("{who} arm64 jobs, and this one asks for x64"), true));
        assert_eq!(said(&[pro.clone()], "superci"), asks("MacBook Pro runs"));
        assert_eq!(said(&[pro.clone(), mini.clone()], "superci"), asks("MacBook Pro and Mac mini run"));
        assert_eq!(said(&[pro.clone(), mini.clone(), mac("a", json!({}))], "superci"), asks("MacBook Pro, Mac mini and a run"));
        assert_eq!(said(&["a", "b", "c", "d"].map(|n| mac(n, json!({}))), "superci"), asks("Your 4 computers run"));
        // Its label says so itself: a Mac can take such jobs too, unless they start VMs of their own.
        let named = of(&[pro.clone()], "superci/arch=x64").unwrap();
        assert_eq!((named.unsaid, named.could, named.changes()), (false, true, true));
        let nested = of(&[mac("M4", json!({ "nested_virt": true }))], "superci/arch=x64/nested-virt=true").unwrap();
        assert_eq!((nested.could, nested.changes()), (false, false));
        // An x64 computer runs no arm64 jobs, ever: only what the label leaves unsaid can change.
        let pc = computer("Office PC", "linux", "x64", json!({}));
        assert_eq!(said(&[pc.clone()], "superci/arch=arm64"), Some(("Office PC runs x64 jobs, and this one asks for arm64".into(), false)));
        // Nothing to say: it takes it, is off, is too small for it whatever its architecture, or is none.
        assert_eq!([of(&[pc], "superci"), of(&[Host { last_ms: 0, ..pro.clone() }], "superci"), of(&[pro.clone()], "superci/cpu=64"), of(&[pro], "superci/os=windows"), of(&[], "superci")], [const { None }; 5]);
    }

    #[test]
    fn a_mac_getting_ready_for_x64_jobs_says_so_and_one_that_cannot_says_why() {
        let config = crate::plane::Config::new("abc123def456".into());
        let of = |hosts: &[Host]| lacking("computers", hosts, &config.machine_for(&Spec::parse("superci", "superci").unwrap().unwrap()), None, 1_000_000).unwrap();
        let (off, soon, older) = (mac("off", json!({})), mac("soon", json!({ "x64_soon": true })), mac("older", json!({ "making": { "x64_image": "Getting it" } })));
        assert_eq!((of(&[off.clone(), soon.clone()]).said(), of(&[soon.clone(), older]).said()), ("soon is getting ready for x64 jobs".into(), "soon and older are getting ready for x64 jobs".into()));
        let full = of(&[mac("full", json!({ "notes": ["No x64 jobs: 91 GB is free here. Free some room."] })), off]);
        assert_eq!((full.said(), full.soon), ("full runs no x64 jobs yet: 91 GB is free here. Free some room".into(), false));
        // What changes it, as a job that waits says: what the Mac takes, what its label asks for, or neither from here.
        let how = |hosts: &[Host], label: &str| lacking("computers", hosts, &config.machine_for(&Spec::parse(label, "superci").unwrap().unwrap()), None, 1_000_000).unwrap().said_how("superci/queue=ios", "ios");
        let (pro, mini) = (mac("MacBook Pro", json!({})), mac("Mac mini", json!({})));
        let arm = "let runs-on: superci/queue=ios ask for arm64 instead (`superci machine update --arch=arm64 --queue=ios`)";
        assert_eq!(how(&[pro.clone()], "superci"), format!("MacBook Pro runs arm64 jobs, and this one asks for x64: turn on x64 jobs on MacBook Pro, or {arm}"));
        assert_eq!(how(&[pro.clone(), mini], "superci/arch=x64"), "MacBook Pro and Mac mini run arm64 jobs, and this one asks for x64: turn on x64 jobs on one of them");
        assert_eq!(full.said_how("superci", "standard"), "full runs no x64 jobs yet: 91 GB is free here. Free some room: let runs-on: superci ask for arm64 instead (`superci machine update --arch=arm64`)");
        assert_eq!((how(&[soon], "superci"), how(&[mac("MacBook Pro", json!({ "nested_virt": true }))], "superci/arch=x64/nested-virt=true")), ("soon is getting ready for x64 jobs".into(), "MacBook Pro runs arm64 jobs, and this one asks for x64".into()));
    }
}
