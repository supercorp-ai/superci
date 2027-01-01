//! Jobs that go past a computer of this CI's, or wait for it, as it does not take them as it is set: they ask for another
//! architecture than it runs (a Mac runs arm64 jobs, and a plain `superci` asks for x64 where nothing says otherwise), or for
//! more CPUs or memory than it gives a job. Only a person changes that: what the computer takes or gives (a Mac can run x64
//! jobs too), or what the queue's machine is. So a job that only such a computer could run waits until one of them does, and
//! those that went elsewhere are counted for whoever looks why it is idle.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hosts::Host;
use crate::io::{Result, Store};
use crate::spec::Spec;
use crate::ways::{way, To};
use crate::xcodes::{change_at, Wanted};

/// `arch:<runner>:<architecture, or "size">`: the jobs that went past a runner's computers, kept as a missing Xcode's are.
const KEY: &str = "arch:";
/// What stands in an architecture's place for jobs that ask only for more than these give a job.
pub const SIZE: &str = "size";

/// A runner's computers that would run a job, were it not for its architecture, or for how little they give one.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Lack {
    pub runner: String,
    /// Those computers, by name; what they run ("arm64"), and what the job asks for ("x64"; the same: its size is all).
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
    /// What they give a job, where it is too little for this one.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub small: Option<Small>,
}

/// Too little for a job: the most one gets there (CPUs, and GB of memory), and what this one asks for.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Small {
    pub gives: (u32, u32),
    pub asks: (u32, u32),
    /// They have that much: were they set to give it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub could: bool,
    /// Its label names no size: the queue's machine may ask for less.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub unsaid: bool,
    /// Nothing names one: it gets GitHub's, by whether its repository is public.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub public: Option<bool>,
}

/// A way to have them take such a job: changed on the computer (`there`), or in what its label asks for; and what of it that
/// settles, its architecture, its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way { pub there: bool, pub arch: bool, pub size: bool }

/// Where a computer's note says why it runs no x64 jobs, after this.
pub const NO_X64: &str = "No x64 jobs: ";

/// "2 CPUs and 8 GB of memory".
pub fn size_said(size: (u32, u32)) -> String { format!("{} of memory", size_short(size)) }
/// "2 CPUs and 8 GB".
pub fn size_short((cpu, gb): (u32, u32)) -> String { format!("{} and {gb} GB", cpus(cpu)) }
fn cpus(n: u32) -> String { format!("{n} CPU{}", if n == 1 { "" } else { "s" }) }

impl Small {
    /// What the job asks for, short or whole ("of memory"): its CPUs alone, where only those are too few.
    pub fn asks_short(&self) -> String { if self.asks.1 > self.gives.1 { size_short(self.asks) } else { cpus(self.asks.0) } }
    pub fn asks_said(&self) -> String { if self.asks.1 > self.gives.1 { size_said(self.asks) } else { cpus(self.asks.0) } }
}

/// Whether a Mac runs such jobs once x64 jobs are turned on there: Linux ones, by Rosetta, with no VMs of their own.
fn rosetta(h: &Host, spec: &Spec) -> bool { h.machine.os == "macos" && h.machine.arch == "arm64" && spec.os() == "linux" && !spec.nested_virt }
/// Whether it is making what those start from now.
fn making(h: &Host) -> bool { h.room.x64_soon || h.making.contains_key("x64_image") }

/// What a computer gives a job, where that alone keeps `spec` from it and somebody can change it.
fn small(h: &Host, spec: &Spec, public: Option<bool>) -> Option<Small> {
    let mut whole = h.clone();
    (whole.room.job_cpus, whole.room.job_memory_mb) = (u32::MAX / 1024, u64::from(u32::MAX));
    let size = whole.fit_job(spec, public).ok()?;
    let gives = (h.room.job_cpus, (h.room.job_memory_mb / 1024) as u32);
    // (Memory that only follows the CPUs asked for is cut to what is given: never too much.)
    let asks = (size.cpu, if spec.ram_gb.is_none() && spec.cpu.is_some() { size.ram_gb.min(gives.1) } else { size.ram_gb });
    let could = h.machine.cpus >= asks.0 && h.machine.memory_mb / 1024 >= u64::from(asks.1);
    let of_github = h.room.github_sizing && spec.os() == "linux" && spec.cpu.is_none() && spec.ram_gb.is_none();
    (could || spec.size_unsaid).then_some(Small { gives, asks, could, unsaid: spec.size_unsaid, public: public.filter(|_| of_github) })
}

/// Of a runner's computers that are on, with none that can run `spec`: those that lack nothing but its architecture, or
/// give a job too little for it; the nearest to taking it, where they differ.
pub fn lacking(runner: &str, hosts: &[Host], spec: &Spec, public: Option<bool>, now: u64) -> Option<Lack> {
    // (Each with whether it runs another architecture, and what it gives a job where that is too little.)
    let near = |h: &Host| {
        let other = !h.capacity().arch.iter().any(|a| a == spec.arch());
        let own = if other { Spec { arch: Some(h.machine.arch.clone()), ..spec.clone() } } else { spec.clone() };
        if h.fit_job(&own, public).is_ok() { return other.then_some((other, None)) }
        Some((other, Some(small(h, &own, public)?)))
    };
    let all: Vec<(&Host, bool, Option<Small>)> = hosts.iter().filter(|h| h.on(now)).filter_map(|h| near(h).map(|(other, small)| (h, other, small))).collect();
    // (First one that gets ready for such jobs, then one that has only to give a job more, then one that only runs another
    // architecture; one that has no more to give, and one that is both, last.)
    let far = |(h, other, small): &(&Host, bool, Option<Small>)| match (*other, small) {
        (true, None) if rosetta(h, spec) && making(h) => 0,
        (true, None) => 2,
        (true, Some(_)) => 4,
        (false, s) => if s.is_some_and(|s| s.could) { 1 } else { 3 },
    };
    let nearest = all.iter().map(far).min()?;
    // (And of those too small, the ones that give the most.)
    let gives = |x: &(&Host, bool, Option<Small>)| x.2.map(|s| (s.gives.1, s.gives.0));
    let most = all.iter().filter(|x| far(x) == nearest).filter_map(gives).max();
    let its: Vec<(&Host, bool, Option<Small>)> = all.iter().copied().filter(|x| far(x) == nearest && gives(x) == most).collect();
    let (_, other, small) = its[0];
    let could: Vec<&Host> = its.iter().map(|x| x.0).filter(|h| other && rosetta(h, spec)).collect();
    // (Of those that say why not, the first: the others may only have to be told.)
    let not = could.iter().filter(|_| nearest != 0).find_map(|h| Some((h, h.room.notes.iter().find_map(|n| n.strip_prefix(NO_X64))?)));
    let names = match not { Some((h, _)) => vec![h.machine.name.clone()], None => its.iter().map(|x| x.0.machine.name.clone()).collect() };
    Some(Lack {
        runner: runner.into(), names, runs: if other { its[0].0.machine.arch.clone() } else { spec.arch().into() }, arch: spec.arch().into(),
        soon: nearest == 0, why: not.map(|(_, why)| why.trim_end_matches('.').to_string()), unsaid: other && spec.arch_unsaid, could: !could.is_empty(), small,
    })
}

impl Lack {
    /// Whether they are of another architecture than it asks for (else what they give a job is all).
    pub fn other(&self) -> bool { self.runs != self.arch }

    /// Whether its label says none of it: it asks for what its queue's plain label does.
    pub fn plain(&self) -> bool { (!self.other() || self.unsaid) && self.small.is_none_or(|s| s.unsaid) }

    /// Whether anybody can change it: what these take or give, or what its label asks for.
    pub fn changes(&self) -> bool { (!self.other() || self.unsaid || self.could) && self.small.is_none_or(|s| s.unsaid || s.could) }

    /// What changes it, on the computer first: each way that does by itself, or, where none does, all that is to be done.
    pub fn ways(&self) -> Vec<Way> {
        if self.soon || !self.changes() { return vec![] }
        let small = |of: fn(&Small) -> bool| self.small.as_ref().is_some_and(of);
        let mut all = vec![Way { there: true, arch: self.other() && self.could && self.why.is_none(), size: small(|s| s.could) }, Way { there: false, arch: self.other() && self.unsaid, size: small(|s| s.unsaid) }];
        all.retain(|w| w.arch || w.size);
        if all.iter().any(|w| self.settles(w)) { all.retain(|w| self.settles(w)) }
        all
    }
    fn settles(&self, w: &Way) -> bool { w.arch == self.other() && w.size == self.small.is_some() }
    /// Whether each of its `ways` changes it by itself; else it takes all of them.
    pub fn whole(&self) -> bool { self.ways().iter().all(|w| self.settles(w)) }

    /// "MacBook Pro runs arm64 jobs, and this one asks for x64"; "MacBook Pro is getting ready for x64 jobs"; "Office PC gives
    /// a job at most 2 CPUs and 7 GB of memory, and this one asks for 2 CPUs and 8 GB".
    pub fn said(&self) -> String {
        let one = self.names.len() == 1;
        let who = match self.names.as_slice() { [a] => a.clone(), [a, b] => format!("{a} and {b}"), [a, b, c] => format!("{a}, {b} and {c}"), all => format!("Your {} computers", all.len()) };
        let run = if one { "runs" } else { "run" };
        match (&self.why, self.small) {
            _ if self.soon => format!("{who} {} getting ready for {} jobs", if one { "is" } else { "are" }, self.arch),
            (Some(why), _) => format!("{who} {run} no {} jobs yet: {why}", self.arch),
            (None, None) => format!("{who} {run} {} jobs, and this one asks for {}", self.runs, self.arch),
            (None, Some(s)) if self.other() => format!("{who} {run} {} jobs of at most {}, and this one asks for {}, {}", self.runs, size_said(s.gives), self.arch, s.asks_short()),
            (None, Some(s)) => format!("{who} {} a job at most {}, and this one asks for {}", if one { "gives" } else { "give" }, size_said(s.gives), s.asks_short()),
        }
    }

    /// The same for a job that only these could run, with what changes it: x64 jobs turned on there, or more given to each;
    /// or what the plain label of its queue (`label`) asks for.
    pub fn said_how(&self, label: &str, queue: &str) -> String {
        let there = match self.names.as_slice() { [one] => one, _ => "one of them" };
        let how: Vec<String> = self.ways().iter().map(|w| match (w.there, w.arch, w.size) {
            (true, true, false) => format!("turn on {} jobs on {there}", self.arch),
            (true, true, true) => format!("turn on {} jobs on {there} and give each more (under Resources)", self.arch),
            (true, false, _) => format!("give a job more on {there} (SuperCI's Resources, or superci-host's --cpus and --memory-gb)"),
            (false, arch, size) => {
                let size = self.small.filter(|_| size).map(|s| s.gives);
                let to = Some(self.runs.as_str()).filter(|_| arch);
                let what = match (to, size) { (Some(to), None) => format!("{to} instead"), (Some(to), Some(s)) => format!("{to}, {} instead", size_short(s)), _ => format!("{} instead", size.map(size_short).unwrap_or_default()) };
                format!("let runs-on: {label} ask for {what} ({})", way(To::Machine { queue, arch: to, size }))
            }
        }).collect();
        if how.is_empty() { self.said() } else { format!("{}: {}", self.said(), how.join(if self.whole() { ", or " } else { ", and " })) }
    }

    /// What it is they do not take: an architecture, or `SIZE`.
    pub fn what(&self) -> &str { if self.other() { &self.arch } else { SIZE } }
    /// How it is kept: by the runner and what its jobs asked for.
    pub fn key(&self) -> String { format!("{}:{}", self.runner, self.what()) }
}

/// So many jobs went to other places, past a runner's computers.
pub async fn went(store: &dyn Store, lack: &Lack, jobs: u32, now: u64) -> Result<()> { change_at(store, &format!("{KEY}{}", lack.key()), lack.what(), now, &|w| w.count(jobs, now)).await }

/// What went past each runner's computers this week, by what it asked for (see `Lack::what`): `[{ "runner", "arch", "week" }]`.
pub async fn past(store: &dyn Store, now: u64) -> Result<Vec<Value>> {
    Ok(store.list(KEY).await?.into_iter().filter_map(|(k, v)| {
        let (runner, arch) = k[KEY.len()..].split_once(':')?;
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
        // Nor does an Intel Mac, nor any Mac macOS jobs for x64.
        assert_eq!(said(&[computer("Old Mac", "macos", "x64", json!({}))], "superci/arch=arm64"), Some(("Old Mac runs x64 jobs, and this one asks for arm64".into(), false)));
        let macos = Spec { os: Some("macos".into()), arch: Some("x64".into()), ..Default::default() };
        let l = lacking("computers", &[mac("MacBook Pro", json!({ "macos_jobs": 2 }))], &macos, None, 1_000_000).unwrap();
        assert_eq!((l.said().as_str(), l.could, l.ways()), ("MacBook Pro runs arm64 jobs, and this one asks for x64", false, vec![]));
        // Nothing to say: it takes it, is off, has not that much whatever its architecture, or is none.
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

    /// A computer that has so much and gives jobs so much of it, sized as GitHub does where they name none (as SuperCI's
    /// apps have it).
    fn giving(name: &str, os: &str, arch: &str, has: (u32, u64), gives: (u32, u64)) -> Host {
        let mut h = computer(name, os, arch, json!({ "github_sizing": true, "cpus": gives.0, "memory_mb": gives.1 * 1024, "job_cpus": gives.0, "job_memory_mb": gives.1 * 1024 }));
        (h.machine.cpus, h.machine.memory_mb) = (has.0, has.1 * 1024);
        h
    }

    #[test]
    fn a_job_that_a_computer_gives_too_little_for() {
        let config = crate::plane::Config::new("abc123def456".into());
        let of = |hosts: &[Host], label: &str, public: Option<bool>| lacking("computers", hosts, &config.machine_for(&Spec::parse(label, "superci").unwrap().unwrap()), public, 1_000_000);
        // A PC sold with 16 GB, as an app before 0.34.0 set it: half of the 15 it has, and a private repository's job takes 8.
        let office = giving("Office PC", "windows", "x64", (4, 15), (2, 7));
        let l = of(&[office.clone()], "superci", Some(false)).unwrap();
        assert_eq!(serde_json::to_value(&l).unwrap(), json!({ "runner": "computers", "names": ["Office PC"], "runs": "x64", "arch": "x64", "small": { "gives": [2, 7], "asks": [2, 8], "could": true, "unsaid": true, "public": false } }));
        assert_eq!((l.said().as_str(), l.what(), l.key().as_str()), ("Office PC gives a job at most 2 CPUs and 7 GB of memory, and this one asks for 2 CPUs and 8 GB", SIZE, "computers:size"));
        assert_eq!((l.other(), l.plain(), l.changes(), l.ways()), (false, true, true, vec![Way { there: true, arch: false, size: true }, Way { there: false, arch: false, size: true }]));
        let more = "give a job more on Office PC (SuperCI's Resources, or superci-host's --cpus and --memory-gb)";
        assert_eq!(l.said_how("superci", "standard"), format!("{}: {more}, or let runs-on: superci ask for 2 CPUs and 7 GB instead (`superci machine update --cpu=2 --ram=7`)", l.said()));
        // A public one's takes 16, more than it has: only what the label asks for is left to change.
        let l = of(&[office.clone()], "superci", Some(true)).unwrap();
        assert_eq!((l.small, l.ways()), (Some(Small { gives: (2, 7), asks: (4, 16), could: false, unsaid: true, public: Some(true) }), vec![Way { there: false, arch: false, size: true }]));
        // A label that says what it asks for, itself: CPUs alone (its memory follows, as far as there is), or both.
        let l = of(&[office.clone()], "superci/cpu=4", Some(false)).unwrap();
        assert_eq!((l.said().as_str(), l.plain(), l.small.unwrap().asks_said().as_str()), ("Office PC gives a job at most 2 CPUs and 7 GB of memory, and this one asks for 4 CPUs", false, "4 CPUs"));
        assert_eq!(l.said_how("superci/cpu=4", "standard"), format!("{}: {more}", l.said()));
        let l = of(&[office.clone()], "superci/cpu=1/ram=12", Some(false)).unwrap();
        assert_eq!((l.said().as_str(), l.small.unwrap().public, l.small.unwrap().asks_said().as_str()), ("Office PC gives a job at most 2 CPUs and 7 GB of memory, and this one asks for 1 CPU and 12 GB", None, "1 CPU and 12 GB of memory"));
        // More than it has: nobody can change that, and nothing is said.
        assert_eq!([of(&[office.clone()], "superci/cpu=64", Some(false)), of(&[office.clone()], "superci/ram=16", Some(false))], [const { None }; 2]);
        // Several: those that give the most. One that sizes jobs by what it gives takes those that name none.
        let few = giving("Den PC", "windows", "x64", (4, 15), (1, 7));
        assert_eq!(of(&[few.clone(), office.clone()], "superci", Some(false)).unwrap().names, ["Office PC"]);
        assert_eq!(of(&[office.clone(), giving("Lab PC", "linux", "x64", (8, 15), (2, 7))], "superci", Some(false)).unwrap().said(), "Office PC and Lab PC give a job at most 2 CPUs and 7 GB of memory, and this one asks for 2 CPUs and 8 GB");
        assert_eq!(of(&[Host { room: crate::hosts::Room { github_sizing: false, ..office.room.clone() }, ..office.clone() }], "superci", Some(false)), None);
    }

    /// A macOS job that asks for more than a Mac gives one: what it asks for, and that the Mac has it. (GitHub's sizes are
    /// of Linux jobs alone.)
    #[test]
    fn a_macos_job_that_a_mac_gives_too_little_for() {
        let mut pro = giving("MacBook Pro", "macos", "arm64", (12, 64), (6, 32));
        pro.room.macos_jobs = Some(2);
        let of = |cpu: u32| lacking("computers", &[pro.clone()], &Spec { os: Some("macos".into()), arch: Some("arm64".into()), cpu: Some(cpu), ..Default::default() }, Some(true), 1_000_000);
        let l = of(8).unwrap();
        assert_eq!((l.small, l.said().as_str()), (Some(Small { gives: (6, 32), asks: (8, 32), could: true, unsaid: false, public: None }), "MacBook Pro gives a job at most 6 CPUs and 32 GB of memory, and this one asks for 8 CPUs"));
        assert_eq!(of(4), None);
    }

    /// The computer that is nearest to taking the job is the one said: one that has only to give more, then one of another
    /// architecture, then one that has no more to give, then one that is both.
    #[test]
    fn the_nearest_to_taking_a_job_is_said_and_both_where_it_lacks_both() {
        let config = crate::plane::Config::new("abc123def456".into());
        let of = |hosts: &[&Host], label: &str, public: Option<bool>| lacking("computers", &hosts.iter().map(|h| (*h).clone()).collect::<Vec<_>>(), &config.machine_for(&Spec::parse(label, "superci").unwrap().unwrap()), public, 1_000_000).unwrap();
        let (office, pro, air) = (giving("Office PC", "windows", "x64", (4, 15), (2, 7)), giving("MacBook Pro", "macos", "arm64", (12, 64), (6, 32)), giving("MacBook Air", "macos", "arm64", (8, 8), (4, 4)));
        assert_eq!(of(&[&air, &pro, &office], "superci", Some(false)).names, ["Office PC"]);
        assert_eq!(of(&[&air, &office, &pro], "superci", Some(true)).names, ["MacBook Pro"]);
        assert_eq!(of(&[&air, &office], "superci", Some(true)).names, ["Office PC"]);
        // Both: each way settles both.
        let l = of(&[&air], "superci", Some(false));
        assert_eq!((l.said().as_str(), l.what(), l.other(), l.plain()), ("MacBook Air runs arm64 jobs of at most 4 CPUs and 4 GB of memory, and this one asks for x64, 2 CPUs and 8 GB", "x64", true, true));
        assert_eq!(l.said_how("superci/queue=ios", "ios"), format!("{}: turn on x64 jobs on MacBook Air and give each more (under Resources), or let runs-on: superci/queue=ios ask for arm64, 4 CPUs and 4 GB instead (`superci machine update --arch=arm64 --cpu=4 --ram=4 --queue=ios`)", l.said()));
        // (Its label names the architecture: what is there alone settles it.)
        let l = of(&[&air], "superci/arch=x64", Some(false));
        assert_eq!((l.plain(), l.ways()), (false, vec![Way { there: true, arch: true, size: true }]));
        // None settles both alone: what is given there, and what the label asks for. (A job that starts VMs of its own, which
        // no Mac runs for x64.)
        let mut nested = air.clone();
        nested.room.nested_virt = true;
        let l = of(&[&nested], "superci/cpu=6/nested-virt=true", Some(false));
        assert_eq!((l.unsaid, l.could, l.whole(), l.ways()), (true, false, false, vec![Way { there: true, arch: false, size: true }, Way { there: false, arch: true, size: false }]));
        assert_eq!(l.said_how("superci", "standard"), "MacBook Air runs arm64 jobs of at most 4 CPUs and 4 GB of memory, and this one asks for x64, 6 CPUs: give a job more on MacBook Air (SuperCI's Resources, or superci-host's --cpus and --memory-gb), and let runs-on: superci ask for arm64 instead (`superci machine update --arch=arm64`)");
        // An x64 PC takes no arm64 job whatever it gives one: nothing changes that.
        let l = of(&[&office], "superci/arch=arm64", Some(false));
        assert_eq!((l.changes(), l.ways(), l.said_how("superci", "standard")), (false, vec![], "Office PC runs x64 jobs of at most 2 CPUs and 7 GB of memory, and this one asks for arm64, 2 CPUs and 8 GB".into()));
    }
}
