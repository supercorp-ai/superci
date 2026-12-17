//! Label rows: providers of GitHub Actions machines reached by a label of their own (GitHub's standard machines,
//! Blacksmith, Namespace, …), next to the API rows SuperCI starts machines on itself (AWS, Modal, Cloudflare). A job
//! reaches one through its `runs-on` line and the `SUPERCI` map variable; SuperCI only decides which label each of
//! its own labels stands for, from each vendor's machines, free minutes and how its free amount is kept to.
//!
//! Sizes are as measured from a job on each label (`nproc`, memory seen, 2026-12-03) or, for sizes not run, from the
//! vendor's own page; the minute rules are the vendors' own (Blacksmith's checked against its usage page).

use crate::spec::Spec;
use crate::catalog::{GITHUB_ARM64_USD_PER_MINUTE as ARM64, GITHUB_WINDOWS_USD_PER_MINUTE as WINDOWS, GITHUB_X64_USD_PER_MINUTE as X64};

/// One of a vendor's machines, by its label: what it is, how many of the vendor's free minutes a minute of it uses
/// (GitHub: a Windows minute is two; Blacksmith: a 4-CPU minute is two), and what a minute of it costs past the free
/// amount, in dollars (each vendor's own pricing page, 2026-12-05; Celesto's hourly rate over 60).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Machine { pub label: &'static str, pub os: &'static str, pub arch: &'static str, pub cpu: u32, pub ram_gb: u32, pub ubuntu: &'static str, pub factor: f64, pub usd_min: f64 }

/// How a vendor's free amount comes: minutes each month (GitHub's by the organization's plan), minutes once for some
/// days, or credit in dollars (each month or once).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Free { Monthly(u32), Plan, Trial { minutes: u32, days: u32 }, Credit { usd: u32, monthly: bool } }

/// How using more than the free amount is kept from costing anything: the vendor stops by itself (no card, a trial
/// that ends), a budget the team sets at the vendor stops it (GitHub's "stop usage"), or SuperCI counts and stops
/// sending jobs while what is left could still be used by the jobs running.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cap { StopsItself, Budget, Counted }

#[derive(Debug, PartialEq)]
pub struct Vendor {
    /// SuperCI's word for it, as in the order list.
    pub word: &'static str,
    pub name: &'static str,
    /// Its GitHub App (slug, owner), taken from the vendor's own page: a look-alike exists for some. None: GitHub's.
    pub app: Option<(&'static str, &'static str)>,
    pub free: Free,
    pub cap: Cap,
    /// The longest a job may run there, in minutes, on its free tier.
    pub longest_min: u32,
    /// Whether a job of a run from a computer can be carried there: proven live for every service but Avrea
    /// (2026-12-06). Avrea binds each machine to the job GitHub gave it, by design.
    pub carrier: bool,
    pub machines: &'static [Machine],
}

const fn m(label: &'static str, os: &'static str, arch: &'static str, cpu: u32, ram_gb: u32, ubuntu: &'static str, factor: f64, usd_min: f64) -> Machine { Machine { label, os, arch, cpu, ram_gb, ubuntu, factor, usd_min } }

/// The vendors SuperCI routes to, in no order (the team's order list decides).
pub const VENDORS: &[Vendor] = &[
    // Private repositories' standard machines (public ones get 4 CPUs and are free). Included minutes by plan; a
    // Windows minute counts two, macOS ten.
    Vendor { word: "github", name: "GitHub", app: None, free: Free::Plan, cap: Cap::Budget, longest_min: 6 * 60, carrier: true, machines: &[
        // (26.04 first: GitHub's `ubuntu-latest` since 2026-11-19, so a job naming no Ubuntu gets it, as on SuperCI's
        // own machines.)
        m("ubuntu-26.04", "linux", "x64", 2, 8, "ubuntu26", 1.0, X64[0].1),
        m("ubuntu-24.04", "linux", "x64", 2, 8, "ubuntu24", 1.0, X64[0].1),
        m("ubuntu-24.04-arm", "linux", "arm64", 2, 8, "ubuntu24", 1.0, ARM64[0].1),
        m("ubuntu-26.04-arm", "linux", "arm64", 2, 8, "ubuntu26", 1.0, ARM64[0].1),
        m("windows-2025", "windows", "x64", 2, 7, "", 2.0, WINDOWS[0].1),
        m("macos-15", "macos", "arm64", 3, 7, "", 10.0, crate::catalog::GITHUB_MACOS_USD_PER_MINUTE),
    ] },
    // 2-CPU minutes: a minute counts CPUs / 2, an Arm one 0.625 of that. With a card it bills past the free amount.
    Vendor { word: "blacksmith", name: "Blacksmith", app: Some(("blacksmith-sh", "useblacksmith")), free: Free::Monthly(3000), cap: Cap::Counted, longest_min: 6 * 60, carrier: true, machines: &[
        m("blacksmith-2vcpu-ubuntu-2404", "linux", "x64", 2, 8, "ubuntu24", 1.0, 0.004),
        m("blacksmith-4vcpu-ubuntu-2404", "linux", "x64", 4, 16, "ubuntu24", 2.0, 0.008),
        m("blacksmith-8vcpu-ubuntu-2404", "linux", "x64", 8, 32, "ubuntu24", 4.0, 0.016),
        m("blacksmith-16vcpu-ubuntu-2404", "linux", "x64", 16, 64, "ubuntu24", 8.0, 0.032),
        m("blacksmith-32vcpu-ubuntu-2404", "linux", "x64", 32, 128, "ubuntu24", 16.0, 0.064),
        m("blacksmith-2vcpu-ubuntu-2404-arm", "linux", "arm64", 2, 6, "ubuntu24", 0.625, 0.0025),
        m("blacksmith-4vcpu-ubuntu-2404-arm", "linux", "arm64", 4, 12, "ubuntu24", 1.25, 0.005),
        m("blacksmith-8vcpu-ubuntu-2404-arm", "linux", "arm64", 8, 24, "ubuntu24", 2.5, 0.01),
        m("blacksmith-16vcpu-ubuntu-2404-arm", "linux", "arm64", 16, 48, "ubuntu24", 5.0, 0.02),
    ] },
    // A 30-day trial; its default profiles run Ubuntu 22.04 (a team's own profiles may differ).
    Vendor { word: "namespace", name: "Namespace", app: Some(("namespace-managed-runners", "namespacelabs")), free: Free::Trial { minutes: 0, days: 30 }, cap: Cap::StopsItself, longest_min: 6 * 60, carrier: true, machines: &[
        m("namespace-profile-default", "linux", "x64", 4, 16, "ubuntu22", 1.0, 0.004),
        m("namespace-profile-default-arm64", "linux", "arm64", 4, 16, "ubuntu22", 1.0, 0.004),
    ] },
    // 2-CPU minutes; jobs up to an hour on the free tier; no card, so it stops.
    Vendor { word: "groundbox", name: "Groundbox", app: Some(("groundbox-dev", "Ground-box")), free: Free::Monthly(3000), cap: Cap::StopsItself, longest_min: 60, carrier: true, machines: &[
        m("groundbox-2vcpu-ubuntu-2404", "linux", "x64", 2, 8, "ubuntu24", 1.0, 0.0035),
        m("groundbox-4vcpu-ubuntu-2404", "linux", "x64", 4, 16, "ubuntu24", 2.0, 0.007),
        m("groundbox-8vcpu-ubuntu-2404", "linux", "x64", 8, 32, "ubuntu24", 4.0, 0.013),
        m("groundbox-16vcpu-ubuntu-2404", "linux", "x64", 16, 64, "ubuntu24", 8.0, 0.0245),
    ] },
    // 5,000 minutes over a 14-day trial; builds stop when it ends.
    Vendor { word: "monkci", name: "Monk CI", app: Some(("monk-ci-runners", "MonkCi-Inc")), free: Free::Trial { minutes: 5000, days: 14 }, cap: Cap::StopsItself, longest_min: 6 * 60, carrier: true, machines: &[
        m("monkci-ubuntu-24.04-2", "linux", "x64", 2, 7, "ubuntu24", 1.0, 0.004),
        m("monkci-ubuntu-24.04-8", "linux", "x64", 8, 32, "ubuntu24", 4.0, 0.016),
    ] },
    // $5 for 30 days, no card; small machines for their names (standard: 2 CPUs, 4 GB). Starts take 1–2 minutes.
    Vendor { word: "celesto", name: "Celesto", app: Some(("celesto-ci", "CelestoAI")), free: Free::Credit { usd: 5, monthly: false }, cap: Cap::StopsItself, longest_min: 6 * 60, carrier: true, machines: &[
        m("celesto-micro", "linux", "x64", 1, 2, "ubuntu24", 1.0, 0.00025),
        m("celesto-small", "linux", "x64", 1, 4, "ubuntu24", 1.0, 0.000333),
        m("celesto-standard", "linux", "x64", 2, 4, "ubuntu24", 1.0, 0.0005),
    ] },
    // $12 a month; without a card, two hours a job. Refuses carried jobs.
    Vendor { word: "avrea", name: "Avrea", app: Some(("avrea-organizations", "avrea-com")), free: Free::Credit { usd: 12, monthly: true }, cap: Cap::StopsItself, longest_min: 2 * 60, carrier: false, machines: &[
        m("avrea-ubuntu-24.04-2-vcpu", "linux", "x64", 2, 8, "ubuntu24", 1.0, 0.004),
        m("avrea-ubuntu-24.04-4-vcpu", "linux", "x64", 4, 16, "ubuntu24", 2.0, 0.008),
        m("avrea-ubuntu-24.04-8-vcpu", "linux", "x64", 8, 32, "ubuntu24", 4.0, 0.016),
    ] },
];

/// A vendor by its word.
pub fn vendor(word: &str) -> Option<&'static Vendor> { VENDORS.iter().find(|v| v.word == word) }

/// The vendor and machine a job's label is (from GitHub's `workflow_job`: to count what it used).
pub fn of_label(label: &str) -> Option<(&'static Vendor, &'static Machine)> {
    VENDORS.iter().find_map(|v| v.machines.iter().find(|m| m.label == label).map(|m| (v, m)))
}

/// GitHub's included minutes a month by the organization's plan (as `GET /orgs/{org}` names it).
pub fn github_free_minutes(plan: &str) -> u32 { match plan { "free" => 2000, "pro" | "team" => 3000, "enterprise" => 50_000, _ => 0 } }

/// Why a machine can only run on SuperCI's own clouds, if it can: what it names is theirs alone (a provider, region,
/// machine family, GPU, an image of the control plane's own, disk speed, scratch space, Docker's image cache).
pub fn pinned(s: &Spec) -> Option<&'static str> {
    if s.cloud.is_some() { return Some("it names a provider") }
    if s.region.is_some() { return Some("it names a region") }
    if !s.families.is_empty() { return Some("it names machine families") }
    if s.gpu.is_some() { return Some("it asks for a GPU") }
    if s.own_image().is_some() { return Some("it runs an image of the control plane's own") }
    if s.disk_mibs.is_some() || s.disk_iops.is_some() { return Some("it sets its disk's speed") }
    if s.scratch.is_some() { return Some("it asks for scratch space") }
    if s.docker_cache.is_some() { return Some("it sets Docker's image cache") }
    None
}

impl Vendor {
    /// The machine of this vendor's for a machine as asked (its unset parts taken from the default already): the same
    /// system, architecture and Ubuntu (when it names one), at least the memory it names, and its CPUs, or with
    /// `bigger` the fewest above them (none named: the smallest). None: no such machine here, or it is pinned to SuperCI's own clouds.
    pub fn machine(&self, s: &Spec, bigger: bool) -> Option<&'static Machine> {
        if pinned(s).is_some() { return None }
        // (Nested virtualisation: GitHub's x64 Linux runners have it; no other runner service's label says it.)
        let nested = |m: &&Machine| !s.nested_virt || (self.word == "github" && m.os == "linux" && m.arch == "x64");
        let fits = |m: &&Machine| m.os == s.os() && m.arch == s.arch() && s.image.as_deref().is_none_or(|u| u == m.ubuntu) && s.ram_gb.is_none_or(|r| m.ram_gb >= r) && nested(m);
        // (No CPUs named: its smallest of the kind.)
        let size = |m: &&Machine| s.cpu.is_none_or(|c| m.cpu == c || (bigger && m.cpu > c));
        let mut found: Vec<&'static Machine> = self.machines.iter().filter(fits).filter(size).collect();
        found.sort_by_key(|m| m.cpu);
        found.first().copied()
    }

    /// GitHub assigns a different machine to the same Linux label in a public repo. Preserve the
    /// existing two-CPU request as well: that label already runs on the larger machine there.
    pub fn carrier_machine(&self, spec: &Spec, public: bool) -> Option<Machine> {
        if self.word != "github" || !public || spec.os() != "linux" { return self.machine(spec, false).copied() }
        if !matches!(spec.cpu, None | Some(2 | 4)) || spec.ram_gb.is_some_and(|ram| ram > 16) { return None }
        let label = self.machine(&Spec { cpu: None, ram_gb: None, ..spec.clone() }, false)?;
        Some(Machine { cpu: 4, ram_gb: 16, ..*label })
    }

    /// Its free amount in a few words ("3000 minutes a month", "a 30-day trial").
    pub fn free_words(&self) -> String {
        match self.free {
            Free::Monthly(n) => format!("{n} minutes a month"),
            Free::Plan => "the plan's included minutes".into(),
            Free::Trial { minutes: 0, days } => format!("a {days}-day trial"),
            Free::Trial { minutes, days } => format!("{minutes} minutes over a {days}-day trial"),
            Free::Credit { usd, monthly: true } => format!("${usd} a month"),
            Free::Credit { usd, .. } => format!("${usd} once"),
        }
    }

    /// The vendor's free minutes a job used: whole minutes, rounded up, times the machine's factor.
    pub fn minutes(&self, m: &Machine, seconds: u64) -> f64 { seconds.div_ceil(60) as f64 * m.factor }
}

/// A vendor's free minutes left this month, by its rule: `used` as counted (its free amount's own unit), `plan` the
/// organization's (GitHub's amount follows it). None: not counted by minutes (a trial by days, credit in dollars):
/// such a vendor stops by itself, and is moved past when its jobs wait.
pub fn minutes_left(v: &Vendor, plan: &str, used: f64) -> Option<f64> {
    match v.free {
        Free::Monthly(n) => Some(n as f64 - used),
        Free::Plan => Some(github_free_minutes(plan) as f64 - used),
        Free::Trial { minutes, .. } if minutes > 0 => Some(minutes as f64 - used),
        Free::Trial { .. } | Free::Credit { .. } => None,
    }
}

/// What a vendor's jobs this month cost past its free amount, in dollars, from their minutes by its rule (`used`) and
/// their price (`usd`, each job's whole minutes times its machine's price): minutes past a free count at their
/// average price; past a credit, what it did not cover; a trial's, all of it (its end is the vendor's to know).
pub fn past_free_usd(v: &Vendor, plan: &str, used: f64, usd: f64) -> f64 {
    match (minutes_left(v, plan, used), v.free) {
        // (Past a free count, it used more than none: its average price is there to take.)
        (Some(left), _) => if left >= 0.0 { 0.0 } else { usd * (-left / used) },
        (None, Free::Credit { usd: credit, .. }) => (usd - credit as f64).max(0.0),
        (None, _) => usd,
    }
}

/// Whether a vendor may be given a job now, or what decides it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Room {
    /// Decided: yes or no, whatever the CI spent there.
    Decided(bool),
    /// While what the CI's jobs there cost past the free amount and what its running jobs could still cost stay
    /// under this budget (USD a month).
    Budget(f64),
}

/// Whether a vendor may be given a job now: never while its jobs stall; while its free minutes cover its running
/// jobs (`running`, in its minutes); free only, while it stops by itself at its free amount (a trial, a credit);
/// else by its `budget` (none: no limit). (What it cost is read only when the budget decides.)
pub fn room(v: &Vendor, plan: &str, used: f64, running: f64, stalled: bool, free_only: bool, budget: Option<f64>) -> Room {
    if stalled { return Room::Decided(false) }
    match minutes_left(v, plan, used) {
        Some(left) if left - running > 0.0 => Room::Decided(true),
        None if free_only => Room::Decided(true),
        _ if free_only => Room::Decided(false),
        _ => budget.map_or(Room::Decided(true), Room::Budget),
    }
}

/// Which vendor label each of SuperCI's labels stands for now: the first row of `order` (runner words, those taken
/// out left out) that runs its machine, if that row is a vendor's with room. A label whose first such row is
/// SuperCI's own (AWS, Modal, …), or none, gets no key: its job keeps its `superci/…` label and SuperCI runs it.
/// `labels`: each label noticed, with its machine (unset parts from the default); `bigger`: a vendor's next size up
/// may run a machine it has no size for.
pub fn decide(order: &[&str], labels: &[(String, Spec)], bigger: bool, room: &dyn Fn(&Vendor) -> bool) -> std::collections::BTreeMap<String, String> {
    labels.iter().filter_map(|(label, s)| {
        let first = order.iter().find_map(|w| match vendor(w) {
            Some(v) => v.machine(s, bigger).filter(|_| room(v)).map(|m| Some(m.label)),
            // (Machines SuperCI starts itself take what they can; their own limits are theirs to say.)
            None => Some(None),
        });
        first.flatten().map(|m| (label.clone(), m.to_string()))
    }).collect()
}

/// The `SUPERCI` variable's value: each label to the label its job runs on (`{"superci/cpu=8":"blacksmith-8vcpu-…"}`).
/// GitHub keeps a variable up to 48 KB: past that, the labels last in order are left to SuperCI.
pub fn map_value(map: &std::collections::BTreeMap<String, String>) -> String {
    let mut kept = serde_json::Map::new();
    for (label, to) in map {
        kept.insert(label.clone(), to.clone().into());
        if serde_json::Value::Object(kept.clone()).to_string().len() > MAP_MOST { kept.remove(label); break }
    }
    serde_json::Value::Object(kept).to_string()
}

/// The most a variable's value may be at GitHub (48 KB).
pub const MAP_MOST: usize = 48 * 1024;

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(label: &str) -> Spec { Spec::parse(label, "superci").unwrap().unwrap() }

    #[test]
    fn nested_virtualization_is_only_githubs_x64_linux_machines() {
        let github = super::vendor("github").unwrap();
        let m = github.machine(&spec("superci/nested-virt=true"), false).unwrap();
        assert_eq!((m.os, m.arch), ("linux", "x64"));
        assert!(github.machine(&spec("superci/nested-virt=true/arch=arm64"), false).is_none());
        assert!(github.machine(&spec("superci/arch=arm64"), false).is_some());
        // (Nor GitHub's other systems: a Windows or macOS runner has none.)
        for os in ["windows", "macos"] {
            assert!(github.machine(&spec(&format!("superci/os={os}")), false).is_some(), "{os}");
            assert!(github.machine(&spec(&format!("superci/os={os}/nested-virt=true")), false).is_none(), "{os}");
        }
        for v in super::VENDORS.iter().filter(|v| v.word != "github") { assert!(v.machine(&spec("superci/nested-virt=true"), false).is_none(), "{}", v.word) }
    }

    #[test]
    fn a_machine_is_the_vendors_of_the_same_kind_and_size() {
        let bs = vendor("blacksmith").unwrap();
        assert_eq!(bs.machine(&spec("superci/cpu=4"), false).map(|m| m.label), Some("blacksmith-4vcpu-ubuntu-2404"));
        assert_eq!(bs.machine(&spec("superci/cpu=2/arch=arm64"), false).map(|m| m.label), Some("blacksmith-2vcpu-ubuntu-2404-arm"));
        // No CPUs named: the smallest of the kind.
        assert_eq!(bs.machine(&spec("superci"), false).map(|m| m.label), Some("blacksmith-2vcpu-ubuntu-2404"));
        // No 6-CPU machine: none, or the next size up when a bigger one is allowed.
        assert_eq!(bs.machine(&spec("superci/cpu=6"), false), None);
        assert_eq!(bs.machine(&spec("superci/cpu=6"), true).map(|m| m.label), Some("blacksmith-8vcpu-ubuntu-2404"));
        // Memory named: at least that much (Arm has 3 GB a CPU there).
        assert_eq!(bs.machine(&spec("superci/cpu=2/ram=8/arch=arm64"), false), None);
        assert_eq!(bs.machine(&spec("superci/cpu=2/ram=8/arch=arm64"), true).map(|m| m.label), Some("blacksmith-4vcpu-ubuntu-2404-arm"));
        // Another Ubuntu or system: not here.
        assert_eq!(bs.machine(&spec("superci/image=ubuntu26"), false), None);
        assert_eq!(bs.machine(&spec("superci/image=ubuntu24"), false).map(|m| m.cpu), Some(2));
        assert_eq!(bs.machine(&spec("superci/os=windows"), true), None);
        let gh = vendor("github").unwrap();
        assert_eq!(gh.machine(&spec("superci/os=macos"), true).map(|m| m.label), Some("macos-15"));
        assert_eq!(gh.machine(&spec("superci/os=windows"), false).map(|m| m.label), Some("windows-2025"));
        // GitHub's Ubuntu: `ubuntu-latest`'s 26.04 when none is named, 24.04 when that is (and on Arm, 24.04 by default).
        assert_eq!([gh.machine(&spec("superci"), false), gh.machine(&spec("superci/image=ubuntu24"), false), gh.machine(&spec("superci/arch=arm64"), false), gh.machine(&spec("superci/arch=arm64/image=ubuntu26"), false)].map(|m| m.map(|m| m.label)), [Some("ubuntu-26.04"), Some("ubuntu-24.04"), Some("ubuntu-24.04-arm"), Some("ubuntu-26.04-arm")]);
        let arm = spec("superci/cpu=4/ram=16/arch=arm64/image=ubuntu26");
        assert_eq!(gh.carrier_machine(&arm, true).map(|m| (m.label, m.cpu, m.ram_gb)), Some(("ubuntu-26.04-arm", 4, 16)));
        assert_eq!(gh.carrier_machine(&arm, false), None);
        assert!(gh.carrier_machine(&spec("superci/ram=17"), true).is_none());
        assert!(gh.carrier_machine(&spec("superci/region=us-east-1"), true).is_none());
        assert!(gh.carrier_machine(&spec("superci/cpu=8"), true).is_none());
        assert_eq!(gh.carrier_machine(&spec("superci/cpu=2"), true).unwrap().cpu, 4);
        assert_eq!(gh.carrier_machine(&spec("superci"), false).unwrap().ram_gb, 8);
        assert_eq!(gh.carrier_machine(&spec("superci/os=macos"), true).unwrap().cpu, 3);
        assert_eq!(bs.carrier_machine(&spec("superci/cpu=4"), true), bs.carrier_machine(&spec("superci/cpu=4"), false));
        // Namespace's default profiles are 22.04: only for a machine that names no Ubuntu.
        let ns = vendor("namespace").unwrap();
        assert_eq!((ns.machine(&spec("superci/cpu=4"), false).map(|m| m.label), ns.machine(&spec("superci/cpu=4/image=ubuntu24"), false)), (Some("namespace-profile-default"), None));
    }

    #[test]
    fn what_only_superci_clouds_have_stays_there() {
        for label in ["superci/provider=aws", "superci/region=us-east-1", "superci/family=c8a", "superci/gpu=any", "superci/image=acme", "superci/disk-speed=500", "superci/disk-iops=6000", "superci/scratch=ramdisk", "superci/docker-cache=false"] {
            let s = spec(label);
            assert!(pinned(&s).is_some(), "{label}");
            assert_eq!(vendor("blacksmith").unwrap().machine(&s, true), None, "{label}");
        }
        assert_eq!(pinned(&spec("superci/cpu=8/spot=false")), None);
    }

    #[test]
    fn free_minutes_are_counted_as_each_vendor_counts_them() {
        let (bs, arm) = of_label("blacksmith-2vcpu-ubuntu-2404-arm").unwrap();
        assert_eq!((bs.word, bs.minutes(arm, 61)), ("blacksmith", 1.25));
        let (_, big) = of_label("blacksmith-8vcpu-ubuntu-2404").unwrap();
        assert_eq!((bs.minutes(big, 60), bs.minutes(big, 0)), (4.0, 0.0));
        let (gh, mac) = of_label("macos-15").unwrap();
        assert_eq!(gh.minutes(mac, 90), 20.0);
        assert_eq!(of_label("ubuntu-latest"), None);
        assert_eq!([github_free_minutes("free"), github_free_minutes("team"), github_free_minutes("pro"), github_free_minutes("enterprise"), github_free_minutes("other")], [2000, 3000, 3000, 50_000, 0]);
    }

    #[test]
    fn each_label_goes_to_the_first_row_that_runs_it_with_room() {
        let labels: Vec<(String, Spec)> = ["superci", "superci/cpu=8", "superci/cpu=6", "superci/os=macos", "superci/gpu=any"].iter().map(|l| (l.to_string(), spec(l))).collect();
        let all = |_: &Vendor| true;
        let map = decide(&["blacksmith", "github", "aws"], &labels, false, &all);
        assert_eq!(map.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), [("superci", "blacksmith-2vcpu-ubuntu-2404"), ("superci/cpu=8", "blacksmith-8vcpu-ubuntu-2404"), ("superci/os=macos", "macos-15")]);
        // A bigger machine allowed: 6 CPUs on 8. A vendor out of room: the next row; SuperCI's own first: no key.
        assert_eq!(decide(&["blacksmith"], &labels, true, &all).get("superci/cpu=6").map(String::as_str), Some("blacksmith-8vcpu-ubuntu-2404"));
        let no_blacksmith = |v: &Vendor| v.word != "blacksmith";
        assert_eq!(decide(&["blacksmith", "groundbox", "aws"], &labels, false, &no_blacksmith).get("superci").map(String::as_str), Some("groundbox-2vcpu-ubuntu-2404"));
        assert!(decide(&["aws", "blacksmith"], &labels, false, &all).is_empty());
        assert!(decide(&[], &labels, false, &all).is_empty());
    }

    #[test]
    fn what_a_vendor_cost_past_its_free_amount_and_whether_it_may_take_a_job() {
        let (bs, ns, celesto, monk) = (vendor("blacksmith").unwrap(), vendor("namespace").unwrap(), vendor("celesto").unwrap(), vendor("monkci").unwrap());
        // Minutes past the free count at their average price; within it, nothing; past a credit, what it left; a
        // trial's, all of it.
        assert_eq!([past_free_usd(bs, "free", 2000.0, 8.0), past_free_usd(bs, "free", 4000.0, 16.0), past_free_usd(celesto, "free", 0.0, 7.5), past_free_usd(celesto, "free", 0.0, 3.0), past_free_usd(ns, "free", 0.0, 2.0)],
            [0.0, 4.0, 2.5, 0.0, 2.0]);
        assert_eq!(past_free_usd(monk, "free", 6000.0, 24.0), 4.0);
        let has = |r: Room, past: f64, running_usd: f64| match r { Room::Decided(d) => d, Room::Budget(b) => past + running_usd < b };
        // Never while its jobs stall; while its free minutes cover what runs, whatever its spend.
        assert!(!has(room(bs, "free", 0.0, 0.0, true, false, None), 0.0, 0.0));
        assert!(has(room(bs, "free", 2000.0, 60.0, false, true, Some(1.0)), 99.0, 9.0));
        // Free only: one that stops by itself may; one counted by minutes, past them, may not.
        assert!(has(room(ns, "free", 0.0, 0.0, false, true, None), 0.0, 0.0));
        assert!(!has(room(bs, "free", 2990.0, 60.0, false, true, None), 0.0, 0.0));
        // Past them: while what it cost and what runs stay under the budget; no budget, always.
        assert!(has(room(bs, "free", 3100.0, 60.0, false, false, Some(10.0)), 2.0, 0.24));
        assert!(!has(room(bs, "free", 3100.0, 60.0, false, false, Some(10.0)), 9.9, 0.24));
        assert!(has(room(ns, "free", 0.0, 0.0, false, false, None), 500.0, 1.0));
        // One that stops by itself, given an amount: held to it as any other (not free only), at it as past it.
        assert!(has(room(ns, "free", 0.0, 0.0, false, false, Some(10.0)), 2.0, 1.0));
        assert!(!has(room(ns, "free", 0.0, 0.0, false, false, Some(10.0)), 9.5, 1.0));
        assert!(!has(room(ns, "free", 0.0, 0.0, false, false, Some(10.0)), 9.0, 1.0));
    }

    #[test]
    fn minutes_left_by_each_vendors_rule() {
        assert_eq!(minutes_left(vendor("blacksmith").unwrap(), "free", 2999.5), Some(0.5));
        assert_eq!(minutes_left(vendor("github").unwrap(), "team", 100.0), Some(2900.0));
        assert_eq!(minutes_left(vendor("monkci").unwrap(), "free", 1.0), Some(4999.0));
        assert_eq!((minutes_left(vendor("namespace").unwrap(), "free", 9.0), minutes_left(vendor("avrea").unwrap(), "free", 9.0)), (None, None));
    }

    #[test]
    fn the_map_is_json_within_githubs_size() {
        let mut map = std::collections::BTreeMap::new();
        assert_eq!(map_value(&map), "{}");
        map.insert("superci/cpu=8".to_string(), "blacksmith-8vcpu-ubuntu-2404".to_string());
        assert_eq!(map_value(&map), r#"{"superci/cpu=8":"blacksmith-8vcpu-ubuntu-2404"}"#);
        for i in 0..2000 { map.insert(format!("superci/cpu=8/disk={i}"), "blacksmith-8vcpu-ubuntu-2404".to_string()); }
        let v = map_value(&map);
        assert!(v.len() <= MAP_MOST && v.len() > MAP_MOST - 100 && serde_json::from_str::<serde_json::Value>(&v).is_ok());
    }

    #[test]
    fn every_vendor_is_whole() {
        assert_eq!(vendor("nobody"), None);
        let words: Vec<&str> = VENDORS.iter().map(|v| v.word).collect();
        assert_eq!(words, ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto", "avrea"]);
        for v in VENDORS {
            assert!(!v.machines.is_empty() && v.longest_min > 0, "{}", v.word);
            // Every label is one vendor's, and each machine is said in a way `machine` can match.
            for m in v.machines {
                assert_eq!(of_label(m.label).map(|(w, _)| w.word), Some(v.word));
                assert!(["linux", "windows", "macos"].contains(&m.os) && ["x64", "arm64"].contains(&m.arch) && m.factor > 0.0);
                assert_eq!(m.os == "linux", !m.ubuntu.is_empty(), "{}", m.label);
            }
            assert_eq!(v.app.is_none(), v.word == "github");
        }
        // Only Avrea refuses carried jobs; only GitHub's free amount depends on the plan.
        assert_eq!(VENDORS.iter().filter(|v| v.carrier).map(|v| v.word).collect::<Vec<_>>(), ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto"]);
        assert_eq!(VENDORS.iter().filter(|v| v.free == Free::Plan).count(), 1);
        assert!(matches!(vendor("monkci").unwrap().free, Free::Trial { minutes: 5000, days: 14 }) && vendor("avrea").unwrap().free == Free::Credit { usd: 12, monthly: true });
        assert_eq!(VENDORS.iter().filter(|v| v.cap == Cap::Counted).map(|v| v.word).collect::<Vec<_>>(), ["blacksmith"]);
        assert_eq!(VENDORS.iter().map(|v| v.free_words()).collect::<Vec<_>>(), ["the plan's included minutes", "3000 minutes a month", "a 30-day trial", "3000 minutes a month", "5000 minutes over a 14-day trial", "$5 once", "$12 a month"]);
    }
}
