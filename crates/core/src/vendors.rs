//! Label rows: providers of GitHub Actions machines reached by a label of their own (GitHub's standard machines,
//! Blacksmith, Namespace, …), next to the API rows SuperCI starts machines on itself (AWS, Modal, Cloudflare). A job
//! reaches one through its `runs-on` line and the `SUPERCI` map variable; SuperCI only decides which label each of
//! its own labels stands for, from each vendor's machines, free minutes and how its free amount is kept to.
//!
//! Sizes are as measured from a job on each label (`nproc`, memory seen, 2026-12-03) or, for sizes not run, from the
//! vendor's own page; the minute rules are the vendors' own (Blacksmith's checked against its usage page).

use crate::spec::Spec;

/// One of a vendor's machines, by its label: what it is, and how many of the vendor's free minutes a minute of it
/// uses (GitHub: a Windows minute is two; Blacksmith: a 4-CPU minute is two).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Machine { pub label: &'static str, pub os: &'static str, pub arch: &'static str, pub cpu: u32, pub ram_gb: u32, pub ubuntu: &'static str, pub factor: f64 }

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
    /// Whether a job of a run from a computer can be carried there (Avrea binds each machine to the job GitHub gave
    /// it, by design).
    pub carrier: bool,
    pub machines: &'static [Machine],
}

const fn m(label: &'static str, os: &'static str, arch: &'static str, cpu: u32, ram_gb: u32, ubuntu: &'static str, factor: f64) -> Machine { Machine { label, os, arch, cpu, ram_gb, ubuntu, factor } }

/// The vendors SuperCI routes to, in no order (the team's order list decides).
pub const VENDORS: &[Vendor] = &[
    // Private repositories' standard machines (public ones get 4 CPUs and are free). Included minutes by plan; a
    // Windows minute counts two, macOS ten.
    Vendor { word: "github", name: "GitHub", app: None, free: Free::Plan, cap: Cap::Budget, longest_min: 6 * 60, carrier: true, machines: &[
        m("ubuntu-24.04", "linux", "x64", 2, 7, "ubuntu24", 1.0),
        m("ubuntu-24.04-arm", "linux", "arm64", 2, 8, "ubuntu24", 1.0),
        m("windows-2025", "windows", "x64", 2, 7, "", 2.0),
        m("macos-15", "macos", "arm64", 3, 7, "", 10.0),
    ] },
    // 2-CPU minutes: a minute counts CPUs / 2, an Arm one 0.625 of that. With a card it bills past the free amount.
    Vendor { word: "blacksmith", name: "Blacksmith", app: Some(("blacksmith-sh", "useblacksmith")), free: Free::Monthly(3000), cap: Cap::Counted, longest_min: 6 * 60, carrier: true, machines: &[
        m("blacksmith-2vcpu-ubuntu-2404", "linux", "x64", 2, 8, "ubuntu24", 1.0),
        m("blacksmith-4vcpu-ubuntu-2404", "linux", "x64", 4, 16, "ubuntu24", 2.0),
        m("blacksmith-8vcpu-ubuntu-2404", "linux", "x64", 8, 32, "ubuntu24", 4.0),
        m("blacksmith-16vcpu-ubuntu-2404", "linux", "x64", 16, 64, "ubuntu24", 8.0),
        m("blacksmith-32vcpu-ubuntu-2404", "linux", "x64", 32, 128, "ubuntu24", 16.0),
        m("blacksmith-2vcpu-ubuntu-2404-arm", "linux", "arm64", 2, 6, "ubuntu24", 0.625),
        m("blacksmith-4vcpu-ubuntu-2404-arm", "linux", "arm64", 4, 12, "ubuntu24", 1.25),
        m("blacksmith-8vcpu-ubuntu-2404-arm", "linux", "arm64", 8, 24, "ubuntu24", 2.5),
        m("blacksmith-16vcpu-ubuntu-2404-arm", "linux", "arm64", 16, 48, "ubuntu24", 5.0),
    ] },
    // A 30-day trial; its default profiles run Ubuntu 22.04 (a team's own profiles may differ).
    Vendor { word: "namespace", name: "Namespace", app: Some(("namespace-managed-runners", "namespacelabs")), free: Free::Trial { minutes: 0, days: 30 }, cap: Cap::StopsItself, longest_min: 6 * 60, carrier: true, machines: &[
        m("namespace-profile-default", "linux", "x64", 4, 16, "ubuntu22", 1.0),
        m("namespace-profile-default-arm64", "linux", "arm64", 4, 16, "ubuntu22", 1.0),
    ] },
    // 2-CPU minutes; jobs up to an hour on the free tier; no card, so it stops.
    Vendor { word: "groundbox", name: "Groundbox", app: Some(("groundbox-dev", "Ground-box")), free: Free::Monthly(3000), cap: Cap::StopsItself, longest_min: 60, carrier: true, machines: &[
        m("groundbox-2vcpu-ubuntu-2404", "linux", "x64", 2, 8, "ubuntu24", 1.0),
        m("groundbox-4vcpu-ubuntu-2404", "linux", "x64", 4, 16, "ubuntu24", 2.0),
        m("groundbox-8vcpu-ubuntu-2404", "linux", "x64", 8, 32, "ubuntu24", 4.0),
        m("groundbox-16vcpu-ubuntu-2404", "linux", "x64", 16, 64, "ubuntu24", 8.0),
    ] },
    // 5,000 minutes over a 14-day trial; builds stop when it ends.
    Vendor { word: "monkci", name: "Monk CI", app: Some(("monk-ci-runners", "MonkCi-Inc")), free: Free::Trial { minutes: 5000, days: 14 }, cap: Cap::StopsItself, longest_min: 6 * 60, carrier: true, machines: &[
        m("monkci-ubuntu-24.04-2", "linux", "x64", 2, 7, "ubuntu24", 1.0),
        m("monkci-ubuntu-24.04-8", "linux", "x64", 8, 32, "ubuntu24", 4.0),
    ] },
    // $5 for 30 days, no card; small machines for their names (standard: 2 CPUs, 4 GB). Starts take 1–2 minutes.
    Vendor { word: "celesto", name: "Celesto", app: Some(("celesto-ci", "CelestoAI")), free: Free::Credit { usd: 5, monthly: false }, cap: Cap::StopsItself, longest_min: 6 * 60, carrier: true, machines: &[
        m("celesto-micro", "linux", "x64", 1, 2, "ubuntu24", 1.0),
        m("celesto-small", "linux", "x64", 1, 4, "ubuntu24", 1.0),
        m("celesto-standard", "linux", "x64", 2, 4, "ubuntu24", 1.0),
    ] },
    // $12 a month; without a card, two hours a job. Refuses carried jobs.
    Vendor { word: "avrea", name: "Avrea", app: Some(("avrea-organizations", "avrea-com")), free: Free::Credit { usd: 12, monthly: true }, cap: Cap::StopsItself, longest_min: 2 * 60, carrier: false, machines: &[
        m("avrea-ubuntu-24.04-2-vcpu", "linux", "x64", 2, 8, "ubuntu24", 1.0),
        m("avrea-ubuntu-24.04-4-vcpu", "linux", "x64", 4, 16, "ubuntu24", 2.0),
        m("avrea-ubuntu-24.04-8-vcpu", "linux", "x64", 8, 32, "ubuntu24", 4.0),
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
    /// `bigger` the fewest above them. None: no such machine here, or it is pinned to SuperCI's own clouds.
    pub fn machine(&self, s: &Spec, bigger: bool) -> Option<&'static Machine> {
        if pinned(s).is_some() { return None }
        let cpu = s.cpu.unwrap_or(2);
        let fits = |m: &&Machine| m.os == s.os() && m.arch == s.arch() && s.image.as_deref().is_none_or(|u| u == m.ubuntu) && s.ram_gb.is_none_or(|r| m.ram_gb >= r);
        let mut found: Vec<&'static Machine> = self.machines.iter().filter(fits).filter(|m| m.cpu == cpu || (bigger && m.cpu > cpu)).collect();
        found.sort_by_key(|m| m.cpu);
        found.first().copied()
    }

    /// The vendor's free minutes a job used: whole minutes, rounded up, times the machine's factor.
    pub fn minutes(&self, m: &Machine, seconds: u64) -> f64 { seconds.div_ceil(60) as f64 * m.factor }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(label: &str) -> Spec { Spec::parse(label, "superci").unwrap().unwrap() }

    #[test]
    fn a_machine_is_the_vendors_of_the_same_kind_and_size() {
        let bs = vendor("blacksmith").unwrap();
        assert_eq!(bs.machine(&spec("superci/cpu=4"), false).map(|m| m.label), Some("blacksmith-4vcpu-ubuntu-2404"));
        assert_eq!(bs.machine(&spec("superci/cpu=2/arch=arm64"), false).map(|m| m.label), Some("blacksmith-2vcpu-ubuntu-2404-arm"));
        // No CPUs named: two, as SuperCI's default.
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
        assert_eq!(VENDORS.iter().filter(|v| !v.carrier).map(|v| v.word).collect::<Vec<_>>(), ["avrea"]);
        assert_eq!(VENDORS.iter().filter(|v| v.free == Free::Plan).count(), 1);
        assert!(matches!(vendor("monkci").unwrap().free, Free::Trial { minutes: 5000, days: 14 }) && vendor("avrea").unwrap().free == Free::Credit { usd: 12, monthly: true });
        assert_eq!(VENDORS.iter().filter(|v| v.cap == Cap::Counted).map(|v| v.word).collect::<Vec<_>>(), ["blacksmith"]);
    }
}
