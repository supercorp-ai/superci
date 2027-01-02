//! Label rows: providers of GitHub Actions machines reached by a label of their own (GitHub's standard machines,
//! Blacksmith, Namespace, …), next to the API rows SuperCI starts machines on itself (AWS, Modal, Cloudflare). A job
//! reaches one through its `runs-on` line and the `SUPERCI` map variable; SuperCI only decides which label each of
//! its own labels stands for, from each vendor's machines, free minutes and how its free amount is kept to.
//!
//! Sizes are as measured from a job on each label (`nproc`, memory seen, 2026-12-03) or, for sizes not run, from the
//! vendor's own page; the minute rules are the vendors' own (Blacksmith's checked against its usage page).

use crate::catalog::{self, Ctx, Meter, Provider, Resets};
use crate::spec::Spec;
pub use crate::catalog::{Cap, Free, Machine};

/// A runner service: a provider of GitHub Actions machines reached by a label.
pub type Vendor = Provider;

/// The vendors SuperCI routes to, in no order (the team's order list decides), from `providers/*.json`.
pub static VENDORS: &[Vendor] = &catalog::RUNNER_SERVICES;

/// A vendor by its word.
pub fn vendor(word: &str) -> Option<&'static Vendor> { VENDORS.iter().find(|v| v.word == word) }

/// The vendor and machine a job's label is (from GitHub's `workflow_job`: to count what it used).
pub fn of_label(label: &str) -> Option<(&'static Vendor, &'static Machine)> {
    VENDORS.iter().find_map(|v| v.labeled().find(|m| m.label == label || m.aliases.contains(&label)).map(|m| (v, m)))
}

/// GitHub's included minutes a month by the organization's plan (as `GET /orgs/{org}` names it), at a time.
pub fn github_free_minutes(plan: &str, at_ms: u64) -> u32 { let gh = catalog::named("github"); plan_minutes(gh, gh.free(&Ctx::default(), at_ms), plan, at_ms) }

/// A free amount's minutes for a plan: by the plan where it goes by plan, else none. Dollars by plan (GitHub's) are
/// counted in minutes of its standard 2-CPU Linux machine, the minute its machines' units are measured in.
fn plan_minutes(v: &'static Vendor, free: Free, plan: &str, at_ms: u64) -> u32 {
    match free {
        Free::Plan(plans) => plans.iter().find(|(p, _)| *p == plan).map_or(0, |(_, n)| *n),
        Free::PlanCredit(plans) => {
            let minute = v.sized_usd("linux", "x64", 2, at_ms);
            plans.iter().find(|(p, _)| *p == plan).map_or(0, |(_, usd)| if minute == 0 { 0 } else { (*usd / minute) as u32 })
        }
        _ => 0,
    }
}

/// Whether a Mac of a service's has the Xcode a job names by its number (`image=xcode-26.3`): GitHub's `macos-26` has
/// several. One newer than any it is known to have may be there by now: it is not held to be missing.
fn has_xcode(s: &Spec, m: &Machine) -> bool {
    let Some(crate::job_image::Ready { os: "macos", version, xcode: crate::job_image::Xcode::Exact(v), .. }) = s.ready_image() else { return false };
    let of = |x: &str| x.split('.').next() == Some(version);
    m.caps.xcode.iter().any(|x| of(x)) && (m.caps.xcode.contains(&v.as_str()) || m.caps.xcode.iter().all(|x| crate::ours::newer(&v, x).is_gt()))
}

/// Which Xcode a job starts with on a service's Mac, where that is another than the one it names by its number.
pub fn other_xcode(s: &Spec, m: &Machine) -> Option<&'static str> {
    if !has_xcode(s, m) { return None }
    m.caps.xcode.first().copied().filter(|x| s.ready_image().is_some_and(|r| r.xcode != crate::job_image::Xcode::Exact(x.to_string())))
}

/// Why a machine can only run on SuperCI's own clouds, if it can: what it names is theirs alone (one of them, a region,
/// machine family, GPU, an image of the control plane's own, disk speed, scratch space, Docker's image cache).
pub fn pinned(s: &Spec) -> Option<&'static str> {
    if s.cloud.as_deref().is_some_and(|c| vendor(c).is_none()) { return Some("it names a provider") }
    if s.region.is_some() { return Some("it names a region") }
    if !s.families.is_empty() { return Some("it names machine families") }
    if s.gpu.is_some() { return Some("it asks for a GPU") }
    if s.own_image().is_some() { return Some(if s.folder { "its image is made from a repository's folder" } else { "it runs an image of the control plane's own" }) }
    if s.disk_mibs.is_some() || s.disk_iops.is_some() { return Some("it sets its disk's speed") }
    if s.scratch.is_some() { return Some("it asks for scratch space") }
    if s.docker_cache.is_some() { return Some("it sets Docker's image cache") }
    None
}

impl Vendor {
    /// The machine of this vendor's for a machine as asked (its unset parts taken from the default already): the same
    /// system, architecture and Ubuntu (when it names one), at least the memory it names, and its CPUs, or with
    /// `bigger` the fewest above them. No size named: what GitHub's `ubuntu-latest` is, 2 CPUs or the fewest above (1 only
    /// where that is all it has), on its Ubuntu where the service has it. None: no such machine here, or it is pinned to SuperCI's own clouds.
    pub fn machine(&'static self, s: &Spec, bigger: bool, at_ms: u64) -> Option<&'static Machine> { self.among(self.picked(), s, bigger, at_ms) }

    /// Why a job of this machine does not go there: it has none such, or one that only its own label brings a job to (a
    /// larger plan's, a beta's), which is not chosen for anybody.
    pub fn has_none(&'static self, s: &Spec, at_ms: u64) -> String {
        match self.among(self.labeled().filter(|m| m.by_label_only), s, false, at_ms) {
            Some(m) => format!("{} runs that only for a job that says `runs-on: {}` itself", self.name, m.label),
            None => format!("{} has no machine for {}", self.name, s.describe()),
        }
    }

    /// The machine for a job as asked among these of its machines (see `machine`).
    fn among(&'static self, of: impl Iterator<Item = &'static Machine>, s: &Spec, bigger: bool, at_ms: u64) -> Option<&'static Machine> {
        if pinned(s).is_some() || s.cloud.as_deref().is_some_and(|c| c != self.word) { return None }
        // (Nested virtualisation, as each machine says: GitHub's x64 Linux runners have it.)
        let nested = |m: &&Machine| !s.nested_virt || m.nested_virt();
        // (A machine no longer offered is not chosen.)
        let offered = |m: &&Machine| m.until_ms.is_none_or(|u| u > at_ms);
        let fits = |m: &&Machine| m.os == s.os() && m.arch == s.arch() && s.machine_image().is_none_or(|u| u == m.ubuntu || has_xcode(s, m)) && s.ram_gb.is_none_or(|r| m.ram_gb >= r) && nested(m) && offered(m);
        let size = |m: &&Machine| s.cpu.is_none_or(|c| m.cpu == c || (bigger && m.cpu > c));
        let mut found: Vec<&'static Machine> = of.filter(fits).filter(size).collect();
        // (No size named: as GitHub's own. On Arm, whose `-arm` labels each name an Ubuntu, the service's first.)
        let plain = s.cpu.is_none() && s.ram_gb.is_none();
        found.sort_by_key(|m| (plain && m.cpu < 2, m.cpu, plain && m.arch == "x64" && m.ubuntu != crate::spec::UBUNTUS[0]));
        found.first().copied()
    }

    /// GitHub assigns a different machine to the same Linux label in a public repo. Preserve the
    /// existing two-CPU request as well: that label already runs on the larger machine there.
    pub fn carrier_machine(&'static self, spec: &Spec, public: bool, at_ms: u64) -> Option<Machine> {
        if self.word != "github" || !public || spec.os() != "linux" { return self.machine(spec, false, at_ms).copied() }
        if !matches!(spec.cpu, None | Some(2 | 4)) || spec.ram_gb.is_some_and(|ram| ram > 16) { return None }
        let label = self.machine(&Spec { cpu: None, ram_gb: None, ..spec.clone() }, false, at_ms)?;
        let (cpu, ram_gb) = label.public.unwrap_or((label.cpu, label.ram_gb));
        Some(Machine { cpu, ram_gb, ..*label })
    }

    /// Its free amount in a few words ("3000 minutes a month", "a 30-day trial"), at a time.
    pub fn free_words(&'static self, at_ms: u64) -> String {
        let monthly = self.free_row(&Ctx::default(), at_ms).is_some_and(|r| r.resets != Resets::Never);
        match self.free(&Ctx::default(), at_ms) {
            Free::None | Free::Included(_) => "none".into(),
            Free::Minutes(n) if monthly => format!("{n} minutes a month"),
            Free::Minutes(n) => format!("{n} minutes once"),
            Free::Plan(_) => "the plan's included minutes".into(),
            Free::PlanCredit(_) => "the plan's included usage".into(),
            Free::Trial { minutes: 0, days } => format!("a {days}-day trial"),
            Free::Trial { minutes, days } => format!("{minutes} minutes over a {days}-day trial"),
            Free::Credit { usd } if monthly => format!("{} a month", crate::plane::dollars(catalog::usd(usd))),
            Free::Credit { usd } => format!("{} once", crate::plane::dollars(catalog::usd(usd))),
        }
    }

    /// The vendor's free minutes a job of `ms` that ended at a time used: its time as the vendor bills it, in minutes,
    /// times the machine's factor.
    pub fn minutes(&'static self, m: &Machine, ms: u64, at_ms: u64) -> f64 { self.billed_minutes(m, ms, at_ms) * m.units_per_minute(m.cpu) }

    /// A job's time on a machine as the vendor bills it, in minutes.
    pub fn billed_minutes(&'static self, m: &Machine, ms: u64, at_ms: u64) -> f64 { self.billing(Meter::Machine, &Ctx::machine(m), at_ms).billable_ms(ms) as f64 / 60_000.0 }

    /// What a job of `ms` on a machine that ended at a time cost at the vendor's price, as it bills it, in dollars.
    pub fn usd(&'static self, m: &Machine, ms: u64, at_ms: u64) -> f64 { catalog::usd(self.billing(Meter::Machine, &Ctx::machine(m), at_ms).billed(self.machine_usd(m, m.cpu, at_ms), ms)) }

    /// A machine's price a minute at a time, in dollars.
    pub fn usd_min(&'static self, m: &Machine, at_ms: u64) -> f64 { catalog::usd(self.machine_usd(m, m.cpu, at_ms)) }
}

/// A vendor's free minutes left this month (ever, where they are given once: see `given_once`), by its rule: `used` as
/// counted (its free amount's own unit), `plan` the organization's on GitHub (GitHub's amount follows it). None: not
/// counted by minutes (a trial by days, credit in dollars, nothing free): such a vendor stops by itself, and is moved
/// past when its jobs wait, or its credit is counted in dollars (see `counted_credit`).
pub fn minutes_left(v: &'static Vendor, plan: &str, used: f64, at_ms: u64) -> Option<f64> {
    match v.free(&Ctx::default(), at_ms) {
        Free::Minutes(n) => Some(n as f64 - used),
        // (Another service's plan is its own, not GitHub's: its default plan's amount; none known, not counted, as a
        // credit is (Depot's, Latchkey's: a plan bought there).)
        f @ (Free::Plan(_) | Free::PlanCredit(_)) => {
            let plan = if v.word == "github" { Some(plan) } else { v.plans.iter().find(|p| p.default).map(|p| p.id) };
            plan.map(|plan| plan_minutes(v, f, plan, at_ms) as f64 - used)
        }
        Free::Trial { minutes, .. } if minutes > 0 => Some(minutes as f64 - used),
        Free::None | Free::Trial { .. } | Free::Credit { .. } | Free::Included(_) => None,
    }
}

/// How many minutes on one of a vendor's machines what is left of its free amount covers: its free minutes as the machine
/// uses them, or its credit at the machine's price (`usd`: what the owner's jobs used of it). None where it gives the
/// machine nothing free, or what it gives is not counted (a trial by days).
pub fn free_minutes(v: &'static Vendor, m: &Machine, plan: &str, used: f64, usd: f64, at_ms: u64) -> f64 {
    match (v.free(&Ctx::machine(m), at_ms), minutes_left(v, plan, used, at_ms)) {
        (Free::None | Free::Included(_), _) => 0.0,
        (_, Some(left)) => left / m.units_per_minute(m.cpu),
        (Free::Credit { usd: credit }, None) => (catalog::usd(credit) - usd) / v.usd_min(m, at_ms),
        _ => 0.0,
    }
}

/// What using one of a vendor's free minutes now is worth, as a share of its paid price (0 to 1), paced through the
/// month as ad budgets are: nothing while this month's pace stays within them, all once it would use twice them, or
/// they are gone; a vendor counted by no minutes, all.
pub fn paced(v: &'static Vendor, plan: &str, used: f64, at_ms: u64) -> f64 {
    let Some(left) = minutes_left(v, plan, used, at_ms) else { return 1.0 };
    if left <= 0.0 { return 1.0 }
    let start = crate::plane::month_start_ms(at_ms);
    let end = crate::plane::month_start_ms(start + 32 * 86_400_000);
    // (The month's use at this pace, from a day in at least.)
    let gone = ((at_ms - start) as f64 / (end - start) as f64).max(1.0 / 30.0);
    (used / gone / (used + left) - 1.0).clamp(0.0, 1.0)
}

/// What a vendor's jobs this month cost past its free amount, in dollars, from their minutes by its rule (`used`) and
/// their price (`usd`, each job's whole minutes times its machine's price): minutes past a free count at their
/// average price; past a credit, what it did not cover; a trial's, all of it (its end is the vendor's to know).
pub fn past_free_usd(v: &'static Vendor, plan: &str, used: f64, usd: f64, at_ms: u64) -> f64 {
    match (minutes_left(v, plan, used, at_ms), v.free(&Ctx::default(), at_ms)) {
        // (Past a free count, it used more than none: its average price is there to take.)
        (Some(left), _) => if left >= 0.0 { 0.0 } else { usd * (-left / used) },
        (None, Free::Credit { usd: credit }) => (usd - catalog::usd(credit)).max(0.0),
        (None, _) => usd,
    }
}

/// Whether a vendor gives nothing for free and charges for what is used (a card on file, billed after use): a row kept
/// free only sends it no jobs. (One paid ahead stops by itself with the credit bought there.)
pub fn nothing_free(v: &'static Vendor, at_ms: u64) -> bool { v.cap == Cap::Counted && v.free_words(at_ms) == "none" }

/// The free credit of a vendor that goes on past it and charges, in dollars, as far as it goes before a card there is
/// charged (see `reload_under`): SuperCI keeps a free-only row within it by its own count. None: its free amount is
/// counted in minutes, or it stops by itself.
pub fn counted_credit(v: &'static Vendor, at_ms: u64) -> Option<f64> {
    let row = v.free_row(&Ctx::default(), at_ms).filter(|_| v.cap == Cap::Counted)?;
    if let Free::Credit { usd } = row.free { Some(catalog::usd(usd - row.reload_under)) } else { None }
}

/// With less than this left of a vendor's credit, in dollars, it charges a card on file for more, unless that is turned
/// off there (None: not before it is gone).
pub fn reload_under(v: &'static Vendor, at_ms: u64) -> Option<f64> { v.free_row(&Ctx::default(), at_ms).map(|r| catalog::usd(r.reload_under)).filter(|u| *u > 0.0) }

/// Said after what is left of a vendor's credit, where a card there is charged before it is gone.
pub fn until_charged(v: &'static Vendor, at_ms: u64) -> &'static str { if reload_under(v, at_ms).is_some() { ", before your card is charged" } else { "" } }

/// Whether only a limit set at the vendor keeps it from charging past its free amount: no count of SuperCI's does (a
/// plan it cannot see, prepaid credit bought again by itself).
pub fn limit_set_there(v: &'static Vendor, at_ms: u64) -> bool { v.cap == Cap::Budget && minutes_left(v, "free", 0.0, at_ms).is_none() }

/// What happens past a vendor's free amount where SuperCI counts none of it, in words: jobs use what was paid there (a
/// plan, or credit), else it stops.
pub fn past_it(v: &'static Vendor, at_ms: u64) -> &'static str {
    if limit_set_there(v, at_ms) { "past that it may charge: set a limit there" }
    else if v.free_words(at_ms) == "none" { "jobs use the plan or credit you pay for there" }
    else { "it stops by itself unless you pay there" }
}

/// Whether SuperCI can tell what went past a vendor's free amount (minutes it counts, a credit). Not where a trial by
/// days or a plan's minutes may still take it: only what its jobs come to at its prices is known there.
pub fn past_known(v: &'static Vendor, at_ms: u64) -> bool { minutes_left(v, "free", 0.0, at_ms).is_some() || matches!(v.free(&Ctx::default(), at_ms), Free::Credit { .. }) }

/// Whether what a vendor gives before it charges (minutes, a credit) is given once: what its jobs used in every month
/// before counts against it too.
pub fn given_once(v: &'static Vendor, at_ms: u64) -> bool {
    v.cap == Cap::Counted && v.free_row(&Ctx::default(), at_ms).is_some_and(|r| r.resets == Resets::Never && matches!(r.free, Free::Minutes(_) | Free::Credit { .. }))
}

/// Whether a vendor may be given a job now, or what decides it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Room {
    /// Decided: yes or no, whatever the CI spent there.
    Decided(bool),
    /// While what the CI's jobs there cost past the free amount and what its running jobs could still cost stay
    /// under this budget (USD a month).
    Budget(f64),
    /// While what the owner's jobs there cost and what its running jobs could still cost stay under this free credit
    /// (USD; see `counted_credit`).
    Credit(f64),
    /// Never while its row is free only: nothing is free there (see `nothing_free`).
    Nothing,
}

/// Whether a vendor may be given a job now: never while its jobs stall; while its free minutes cover its running
/// jobs (`running`, in its minutes); free only, while it stops by itself at its free amount (a trial, a credit), or
/// within its free credit where it would go on and charge (never, where nothing is free); else by its `budget` (none: no
/// limit). (What it cost past its free amount is read only when the budget decides.)
pub fn room(v: &'static Vendor, plan: &str, used: f64, running: f64, stalled: bool, free_only: bool, budget: Option<f64>, at_ms: u64) -> Room {
    if stalled { return Room::Decided(false) }
    match minutes_left(v, plan, used, at_ms) {
        Some(left) if left - running > 0.0 => Room::Decided(true),
        None if free_only => match counted_credit(v, at_ms) {
            Some(usd) => Room::Credit(usd),
            None if nothing_free(v, at_ms) => Room::Nothing,
            None => Room::Decided(true),
        },
        _ if free_only => Room::Decided(false),
        _ => budget.map_or(Room::Decided(true), Room::Budget),
    }
}

/// Which vendor label each of SuperCI's labels stands for now: the first row of `order` (runner words, those taken
/// out left out) that runs its machine, if that row is a vendor's with room. A label whose first such row is
/// SuperCI's own (AWS, Modal, …), or none, gets no key: its job keeps its `superci/…` label and SuperCI runs it.
/// `labels`: each label noticed, with its machine (unset parts from the default); `bigger`: a vendor's next size up
/// may run a machine it has no size for.
pub fn decide(order: &[&str], labels: &[(String, Spec)], bigger: bool, room: &dyn Fn(&Vendor) -> bool, at_ms: u64) -> std::collections::BTreeMap<String, String> {
    labels.iter().filter_map(|(label, s)| {
        let first = order.iter().find_map(|w| match vendor(w) {
            Some(v) => v.machine(s, bigger, at_ms).filter(|_| room(v)).map(|m| Some(m.label)),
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

    /// A time the tests ask about (2026-12-18).
    const T: u64 = 1_797_552_000_000;

    /// A machine no longer offered is not picked once its end has come; it is before.
    #[test]
    fn a_machine_no_longer_offered_is_not_picked() {
        let gh = super::vendor("github").unwrap();
        let ending: &'static [Machine] = Box::leak(gh.machines.iter().map(|m| Machine { until_ms: Some(T + 1), ..*m }).collect::<Vec<_>>().into_boxed_slice());
        let ending: &'static Vendor = Box::leak(Box::new(Vendor { machines: ending, ..*gh }));
        assert!(ending.machine(&spec("superci"), false, T).is_some() && ending.machine(&spec("superci"), false, T + 1).is_none());
    }

    /// What is free, by each kind: minutes by plan (GitLab's), dollars by plan counted in minutes (none where its
    /// standard machine costs nothing), and none where all it gives is use included in its prices (AWS's).
    #[test]
    fn free_amounts_are_said_and_counted_by_their_kind() {
        let (gl, gh, aws) = (catalog::named("gitlab"), catalog::named("github"), catalog::named("aws"));
        assert_eq!(gl.free_words(T), "the plan's included minutes");
        let premium = plan_minutes(gl, gl.free(&Ctx::default(), T), "premium", T);
        assert!(premium > 0 && plan_minutes(gl, gl.free(&Ctx::default(), T), "no-such-plan", T) == 0, "{premium}");
        assert_eq!(gh.free_words(T), "the plan's included usage");
        assert_eq!(aws.free_words(T), "none");
        assert_eq!(plan_minutes(aws, aws.free(&Ctx::default(), T), "free", T), 0);
        // (Dollars by plan where a minute costs nothing: no minutes.)
        assert_eq!(plan_minutes(aws, Free::PlanCredit(&[("free", 1_000_000_000)]), "free", T), 0);
        // (Minutes for Linux alone (Runloft's), no machine named: its usual machine's, said and counted.)
        let runloft = catalog::named("runloft");
        assert_eq!((runloft.free_words(T), minutes_left(runloft, "", 0.0, T)), ("3000 minutes a month".to_string(), Some(3000.0)));
        // (A service's plan its own, not the organization's on GitHub: its default plan's minutes (Homemade's Hobby);
        // with none, not counted (Depot's), so not taken for used up.)
        let (homemade, depot) = (vendor("homemade").unwrap(), vendor("depot").unwrap());
        assert_eq!((minutes_left(homemade, "free", 100.0, T), minutes_left(depot, "free", 0.0, T), minutes_left(depot, "team", 0.0, T)), (Some(1400.0), None, None));
        assert_eq!((room(depot, "free", 50.0, 1.0, false, true, None, T), room(depot, "free", 50.0, 1.0, true, true, None, T)), (Room::Decided(true), Room::Decided(false)));
    }

    /// Machines listed only by their label (newly listed sizes, systems, arches) are counted and priced when a job
    /// names them, but never picked for a size asked: the machines picked stay as they were.
    #[test]
    fn machines_listed_by_label_only_are_never_picked() {
        let (gb, gh, bs) = (super::vendor("groundbox").unwrap(), super::vendor("github").unwrap(), super::vendor("blacksmith").unwrap());
        assert!(gb.machine(&spec("superci/arch=arm64"), false, T).is_none() && gb.machine(&spec("superci/cpu=32"), false, T).is_none());
        assert_eq!(gb.machine(&spec("superci/cpu=16"), true, T).map(|m| m.label), Some("groundbox-16vcpu-ubuntu-2404"));
        assert_eq!(gh.machine(&spec("superci"), false, T).map(|m| m.cpu), Some(2));
        assert!(bs.machine(&spec("superci/os=macos"), false, T).is_none() && bs.machine(&spec("superci/os=windows"), false, T).is_none());
        let (v, m) = of_label("blacksmith-6vcpu-macos-15").unwrap();
        assert_eq!((v.word, m.label, m.by_label_only, v.usd_min(m, T)), ("blacksmith", "blacksmith-6vcpu-macos-latest", true, 0.08));
        assert_eq!(of_label("groundbox-arm").map(|(_, m)| m.cpu), Some(4));
        // A job that only such a machine fits is told its label; where none of them fits either, that there is none.
        let none = |word: &str, asked: &str| super::vendor(word).unwrap().has_none(&spec(asked), T);
        assert_eq!([none("groundbox", "superci/cpu=32"), none("blacksmith", "superci/os=macos"), none("groundbox", "superci/cpu=64")], [
            "Groundbox runs that only for a job that says `runs-on: groundbox-32vcpu-ubuntu-2404` itself",
            "Blacksmith runs that only for a job that says `runs-on: blacksmith-6vcpu-macos-latest` itself", "Groundbox has no machine for 64 CPU"]);
    }

    #[test]
    fn nested_virtualization_is_where_the_service_says_its_machines_have_it() {
        let github = super::vendor("github").unwrap();
        let m = github.machine(&spec("superci/nested-virt=true"), false, T).unwrap();
        assert_eq!((m.os, m.arch), ("linux", "x64"));
        assert!(github.machine(&spec("superci/nested-virt=true/arch=arm64"), false, T).is_none());
        assert!(github.machine(&spec("superci/arch=arm64"), false, T).is_some());
        // (Nor GitHub's other systems: a Windows or macOS runner has none.)
        for os in ["windows", "macos"] {
            assert!(github.machine(&spec(&format!("superci/os={os}")), false, T).is_some(), "{os}");
            assert!(github.machine(&spec(&format!("superci/os={os}/nested-virt=true")), false, T).is_none(), "{os}");
        }
        // Of the other services, only those whose pages say their machines have it. (Asked once the later ones' rows begin.)
        let at = T + 5 * 86_400_000;
        let have = |label: &str| super::VENDORS.iter().filter(|v| v.machine(&spec(label), false, at).is_some()).map(|v| v.word).collect::<Vec<_>>();
        assert_eq!(have("superci/nested-virt=true"), ["github", "boat"]);
        assert_eq!(have("superci/nested-virt=true/arch=arm64"), Vec::<&str>::new());
    }

    #[test]
    fn a_machine_is_the_vendors_of_the_same_kind_and_size() {
        let (bs, at) = (vendor("blacksmith").unwrap(), T + 60 * 86_400_000);
        assert_eq!(bs.machine(&spec("superci/cpu=4"), false, T).map(|m| m.label), Some("blacksmith-4vcpu-ubuntu-2404"));
        assert_eq!(bs.machine(&spec("superci/cpu=2/arch=arm64"), false, T).map(|m| m.label), Some("blacksmith-2vcpu-ubuntu-2404-arm"));
        // No CPUs named: 2, as GitHub's, or the fewest above; on GitHub's Ubuntu where the service has it, else its own.
        let given = |v: &str, label: &str| vendor(v).unwrap().machine(&spec(label), false, at).map(|m| (m.cpu, m.ubuntu));
        assert_eq!(["celesto", "homemade", "buildpulse", "runnersio", "ubicloud", "machinedev", "starsling"].map(|v| given(v, "superci").unwrap()),
            [(2, "ubuntu24"), (2, "ubuntu24"), (2, "ubuntu26"), (2, "ubuntu26"), (2, "ubuntu26"), (2, "ubuntu22"), (4, "ubuntu26")]);
        // (A size or an Ubuntu named, or Arm: as before.)
        assert_eq!([given("celesto", "superci/cpu=1"), given("buildpulse", "superci/cpu=2"), given("buildpulse", "superci/image=ubuntu24"), given("buildpulse", "superci/arch=arm64")], [Some((1, "ubuntu24")), Some((2, "ubuntu24")), Some((2, "ubuntu24")), Some((2, "ubuntu24"))]);
        assert_eq!(bs.machine(&spec("superci"), false, T).map(|m| m.label), Some("blacksmith-2vcpu-ubuntu-2404"));
        // Ubicloud's x64 jobs are billed as premium unless its account turns that off: counted so; its Arm has one price.
        let ubicloud = vendor("ubicloud").unwrap();
        assert_eq!(["superci/cpu=2", "superci/cpu=2/arch=arm64"].map(|l| ubicloud.usd_min(ubicloud.machine(&spec(l), false, at).unwrap(), at)), [0.002, 0.00125]);
        // No 6-CPU machine: none, or the next size up when a bigger one is allowed.
        assert_eq!(bs.machine(&spec("superci/cpu=6"), false, T), None);
        assert_eq!(bs.machine(&spec("superci/cpu=6"), true, T).map(|m| m.label), Some("blacksmith-8vcpu-ubuntu-2404"));
        // Memory named: at least that much (Arm has 3 GB a CPU there).
        assert_eq!(bs.machine(&spec("superci/cpu=2/ram=8/arch=arm64"), false, T), None);
        assert_eq!(bs.machine(&spec("superci/cpu=2/ram=8/arch=arm64"), true, T).map(|m| m.label), Some("blacksmith-4vcpu-ubuntu-2404-arm"));
        // Another Ubuntu or system: not here.
        assert_eq!(bs.machine(&spec("superci/image=ubuntu26"), false, T), None);
        assert_eq!(bs.machine(&spec("superci/image=ubuntu24"), false, T).map(|m| m.cpu), Some(2));
        assert_eq!(bs.machine(&spec("superci/os=windows"), true, T), None);
        let gh = vendor("github").unwrap();
        assert_eq!(gh.machine(&spec("superci/os=macos"), true, T).map(|m| m.label), Some("macos-15"));
        // One of its macOS images by name: that one, and none in its place.
        assert_eq!([gh.machine(&spec("superci/image=macos-26"), true, T).map(|m| m.label), gh.machine(&spec("superci/image=xcode-27"), true, T).map(|m| m.label), gh.machine(&spec("superci/image=macos-26-base"), true, T).map(|m| m.label)], [Some("macos-26"), Some("xcode-27"), None]);
        // One by its Xcode's number: the image that has it (one newer than all it is known to have may be there by now),
        // and which its jobs start with, when that is another.
        let by = |x: &str| gh.machine(&spec(&format!("superci/image=xcode-{x}")), true, T).map(|m| (m.label, other_xcode(&spec(&format!("superci/image=xcode-{x}")), m)));
        assert_eq!([by("26.3"), by("26.6"), by("26.4"), by("26.7"), by("27.3"), by("27.4")], [Some(("macos-26", Some("26.6"))), Some(("macos-26", None)), None, Some(("macos-26", Some("26.6"))), Some(("xcode-27", Some("27.1"))), Some(("xcode-27", Some("27.1")))]);
        assert_eq!(gh.machine(&spec("superci/os=windows"), false, T).map(|m| m.label), Some("windows-2025"));
        // GitHub's Ubuntu: `ubuntu-latest`'s 26.04 when none is named, 24.04 when that is (and on Arm, 24.04 by default).
        assert_eq!([gh.machine(&spec("superci"), false, T), gh.machine(&spec("superci/image=ubuntu24"), false, T), gh.machine(&spec("superci/arch=arm64"), false, T), gh.machine(&spec("superci/arch=arm64/image=ubuntu26"), false, T)].map(|m| m.map(|m| m.label)), [Some("ubuntu-26.04"), Some("ubuntu-24.04"), Some("ubuntu-24.04-arm"), Some("ubuntu-26.04-arm")]);
        let arm = spec("superci/cpu=4/ram=16/arch=arm64/image=ubuntu26");
        assert_eq!(gh.carrier_machine(&arm, true, T).map(|m| (m.label, m.cpu, m.ram_gb)), Some(("ubuntu-26.04-arm", 4, 16)));
        assert_eq!(gh.carrier_machine(&arm, false, T), None);
        assert!(gh.carrier_machine(&spec("superci/ram=17"), true, T).is_none());
        assert!(gh.carrier_machine(&spec("superci/region=us-east-1"), true, T).is_none());
        assert!(gh.carrier_machine(&spec("superci/cpu=8"), true, T).is_none());
        assert_eq!(gh.carrier_machine(&spec("superci/cpu=2"), true, T).unwrap().cpu, 4);
        assert_eq!(gh.carrier_machine(&spec("superci"), false, T).unwrap().ram_gb, 8);
        assert_eq!(gh.carrier_machine(&spec("superci/os=macos"), true, T).unwrap().cpu, 3);
        assert_eq!(bs.carrier_machine(&spec("superci/cpu=4"), true, T), bs.carrier_machine(&spec("superci/cpu=4"), false, T));
        // Namespace's default profiles are 22.04: only for a machine that names no Ubuntu.
        let ns = vendor("namespace").unwrap();
        assert_eq!((ns.machine(&spec("superci/cpu=4"), false, T).map(|m| m.label), ns.machine(&spec("superci/cpu=4/image=ubuntu24"), false, T)), (Some("namespace-profile-default"), None));
    }

    #[test]
    fn what_only_superci_clouds_have_stays_there() {
        for label in ["superci/provider=aws", "superci/region=us-east-1", "superci/family=c8a", "superci/gpu=any", "superci/image=acme", "superci/disk-speed=500", "superci/disk-iops=6000", "superci/scratch=ramdisk", "superci/docker-cache=false"] {
            let s = spec(label);
            assert!(pinned(&s).is_some(), "{label}");
            assert_eq!(vendor("blacksmith").unwrap().machine(&s, true, T), None, "{label}");
        }
        assert_eq!(pinned(&spec("superci/cpu=8/spot=false")), None);
        // One a runner service's own: its machine, and no other's.
        let s = spec("superci/provider=blacksmith/cpu=4");
        let on = |v: &str| vendor(v).unwrap().machine(&s, false, T).map(|m| m.cpu);
        assert_eq!((pinned(&s), on("blacksmith"), on("github")), (None, Some(4), None));
    }

    /// How long what is left of a free amount lasts on a machine: minutes as it uses them (twice as fast at twice the
    /// CPUs), a credit at its price; past it, less than nothing. Nothing on a machine it is not for, nor where what is
    /// free is not counted (a trial by days).
    #[test]
    fn a_free_amount_lasts_as_long_as_the_machine_takes_to_use_it() {
        let lasts = |word: &str, id: &str, used: f64, usd: f64| { let v = vendor(word).unwrap(); let m = v.machines.iter().find(|m| m.id == id).unwrap(); (free_minutes(v, m, "free", used, usd, T), v.usd_min(m, T)) };
        let bs = |label: &str, used: f64| { let (v, m) = of_label(label).unwrap(); free_minutes(v, m, "free", used, 7.0, T) };
        assert_eq!((bs("blacksmith-2vcpu-ubuntu-2404", 1000.0), bs("blacksmith-4vcpu-ubuntu-2404", 1000.0), bs("blacksmith-2vcpu-ubuntu-2404", 3001.0)), (2000.0, 1000.0, -1.0));
        assert_eq!((lasts("github", "ubuntu-24.04", 500.0, 3.0).0, lasts("github", "larger-linux-x64", 500.0, 3.0).0), (1500.0, 0.0));
        let (credit, usd_min) = lasts("ubicloud", "ubicloud-standard-2", 0.0, 0.5);
        assert!(usd_min > 0.0 && (credit - 2.0 / usd_min).abs() < 1e-9, "{credit}");
        assert!(lasts("ubicloud", "ubicloud-standard-2", 0.0, 3.0).0 < 0.0);
        let ns = vendor("namespace").unwrap();
        assert_eq!(free_minutes(ns, &ns.machines[0], "free", 0.0, 0.0, T), 0.0);
    }

    #[test]
    fn free_minutes_are_counted_as_each_vendor_counts_them() {
        let (bs, arm) = of_label("blacksmith-2vcpu-ubuntu-2404-arm").unwrap();
        assert_eq!((bs.word, bs.minutes(arm, 61_000, T)), ("blacksmith", 1.25));
        let (_, big) = of_label("blacksmith-8vcpu-ubuntu-2404").unwrap();
        assert_eq!((bs.minutes(big, 60_000, T), bs.minutes(big, 0, T)), (4.0, 0.0));
        let (gh, mac) = of_label("macos-15").unwrap();
        // (Two minutes, as GitHub rounds them, each 10.3333 of Linux's: its $0.062 a minute to Linux's $0.006.)
        assert!((gh.minutes(mac, 90_000, T) - 20.6666).abs() < 1e-9, "{}", gh.minutes(mac, 90_000, T));
        assert_eq!(of_label("ubuntu-latest"), None);
        assert_eq!([github_free_minutes("free", T), github_free_minutes("team", T), github_free_minutes("pro", T), github_free_minutes("enterprise", T), github_free_minutes("other", T)], [2000, 3000, 3000, 50_000, 0]);
    }

    #[test]
    fn each_label_goes_to_the_first_row_that_runs_it_with_room() {
        let labels: Vec<(String, Spec)> = ["superci", "superci/cpu=8", "superci/cpu=6", "superci/os=macos", "superci/gpu=any"].iter().map(|l| (l.to_string(), spec(l))).collect();
        let all = |_: &Vendor| true;
        let map = decide(&["blacksmith", "github", "aws"], &labels, false, &all, T);
        assert_eq!(map.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect::<Vec<_>>(), [("superci", "blacksmith-2vcpu-ubuntu-2404"), ("superci/cpu=8", "blacksmith-8vcpu-ubuntu-2404"), ("superci/os=macos", "macos-15")]);
        // A bigger machine allowed: 6 CPUs on 8. A vendor out of room: the next row; SuperCI's own first: no key.
        assert_eq!(decide(&["blacksmith"], &labels, true, &all, T).get("superci/cpu=6").map(String::as_str), Some("blacksmith-8vcpu-ubuntu-2404"));
        let no_blacksmith = |v: &Vendor| v.word != "blacksmith";
        assert_eq!(decide(&["blacksmith", "groundbox", "aws"], &labels, false, &no_blacksmith, T).get("superci").map(String::as_str), Some("groundbox-2vcpu-ubuntu-2404"));
        assert!(decide(&["aws", "blacksmith"], &labels, false, &all, T).is_empty());
        assert!(decide(&[], &labels, false, &all, T).is_empty());
    }

    #[test]
    fn what_a_vendor_cost_past_its_free_amount_and_whether_it_may_take_a_job() {
        let (bs, ns, celesto, monk) = (vendor("blacksmith").unwrap(), vendor("namespace").unwrap(), vendor("celesto").unwrap(), vendor("monkci").unwrap());
        // Minutes past the free count at their average price; within it, nothing; past a credit, what it left; a
        // trial's, all of it.
        assert_eq!([past_free_usd(bs, "free", 2000.0, 8.0, T), past_free_usd(bs, "free", 4000.0, 16.0, T), past_free_usd(celesto, "free", 0.0, 7.5, T), past_free_usd(celesto, "free", 0.0, 3.0, T), past_free_usd(ns, "free", 0.0, 2.0, T)],
            [0.0, 4.0, 2.5, 0.0, 2.0]);
        assert_eq!(past_free_usd(monk, "free", 6000.0, 24.0, T), 4.0);
        let has = |r: Room, past: f64, running_usd: f64| r == Room::Decided(true) || matches!(r, Room::Budget(b) if past + running_usd < b);
        // Never while its jobs stall; while its free minutes cover what runs, whatever its spend.
        assert!(!has(room(bs, "free", 0.0, 0.0, true, false, None, T), 0.0, 0.0));
        assert!(has(room(bs, "free", 2000.0, 60.0, false, true, Some(1.0), T), 99.0, 9.0));
        // Free only: one that stops by itself may; one counted by minutes, past them, may not.
        assert!(has(room(ns, "free", 0.0, 0.0, false, true, None, T), 0.0, 0.0));
        assert!(!has(room(bs, "free", 2990.0, 60.0, false, true, None, T), 0.0, 0.0));
        // Past them: while what it cost and what runs stay under the budget; no budget, always.
        assert!(has(room(bs, "free", 3100.0, 60.0, false, false, Some(10.0), T), 2.0, 0.24));
        assert!(!has(room(bs, "free", 3100.0, 60.0, false, false, Some(10.0), T), 9.9, 0.24));
        assert!(has(room(ns, "free", 0.0, 0.0, false, false, None, T), 500.0, 1.0));
        // One that stops by itself, given an amount: held to it as any other (not free only), at it as past it.
        assert!(has(room(ns, "free", 0.0, 0.0, false, false, Some(10.0), T), 2.0, 1.0));
        assert!(!has(room(ns, "free", 0.0, 0.0, false, false, Some(10.0), T), 9.5, 1.0));
        assert!(!has(room(ns, "free", 0.0, 0.0, false, false, Some(10.0), T), 9.0, 1.0));
        // One that goes on past its free amount and charges, free only: within its credit, as it is counted; where
        // nothing is free, never; a trial's end is the vendor's to know. One paid ahead stops by itself with what was
        // bought there.
        let of = |w: &str| (nothing_free(vendor(w).unwrap(), T), counted_credit(vendor(w).unwrap(), T), room(vendor(w).unwrap(), "free", 0.0, 0.0, false, true, None, T));
        // (WarpBuild's credit needs a code entered there, which SuperCI cannot see: not counted on.)
        assert_eq!(["ubicloud", "avrea", "xenobox", "warpbuild", "craci", "macci", "celesto"].map(of), [(false, Some(2.5), Room::Credit(2.5)), (false, Some(12.0), Room::Credit(12.0)), (true, None, Room::Nothing), (true, None, Room::Nothing),
            (false, None, Room::Decided(true)), (false, None, Room::Decided(true)), (false, None, Room::Decided(true))]);
        assert_eq!((room(vendor("xenobox").unwrap(), "free", 0.0, 0.0, false, false, Some(5.0), T), counted_credit(bs, T)), (Room::Budget(5.0), None));
        // Luxor and BlinkVM charge a card there for more once $5 is left: a free-only row's jobs stop before that.
        assert_eq!(["luxor", "blinkvm"].map(of), [(false, Some(95.0), Room::Credit(95.0)), (false, Some(5.0), Room::Credit(5.0))]);
        assert_eq!(["luxor", "blinkvm", "avrea", "blacksmith"].map(|w| reload_under(vendor(w).unwrap(), T)), [Some(5.0), Some(5.0), None, None]);
        assert_eq!(["compilerdev", "macci", "namespace", "celesto"].map(|w| past_it(vendor(w).unwrap(), T)), ["past that it may charge: set a limit there", "jobs use the plan or credit you pay for there", "it stops by itself unless you pay there", "it stops by itself unless you pay there"]);
        // Given once, StarSling's minutes and Luxor's credit: not anew each month as Blacksmith's and Ubicloud's; a
        // trial's end, and one that stops by itself, are the vendor's.
        assert_eq!(["starsling", "luxor", "blacksmith", "ubicloud", "craci", "latchkey"].map(|w| given_once(vendor(w).unwrap(), T)), [true, true, false, false, false, false]);
        // Depot (its plan not seen) and compiler.dev go by a limit set there; GitHub's plan is known, and counted.
        assert_eq!(["depot", "compilerdev", "github", "celesto"].map(|w| limit_set_there(vendor(w).unwrap(), T)), [true, true, false, false]);
        assert_eq!(["blacksmith", "ubicloud", "github", "namespace", "depot", "latchkey"].map(|w| past_known(vendor(w).unwrap(), T)), [true, true, true, false, false, false]);
        assert_eq!(["ubicloud", "luxor", "starsling", "blacksmith"].map(|w| vendor(w).unwrap().free_words(T)), ["$2.50 a month", "$100 once", "2000 minutes once", "3000 minutes a month"]);
    }

    #[test]
    fn minutes_left_by_each_vendors_rule() {
        // Paced through the month: Blacksmith's 3,000 free minutes, ten days into a 31-day month.
        let (bs, day) = (vendor("blacksmith").unwrap(), 86_400_000);
        let start = crate::plane::month_start_ms(T);
        let in_days = |d: f64| start + (d * day as f64) as u64;
        assert_eq!(paced(bs, "free", 500.0, in_days(10.0)), 0.0, "a pace of 1,550 a month: free");
        let at = in_days(10.0);
        let share = (at - start) as f64 / (crate::plane::month_start_ms(start + 32 * day) - start) as f64;
        assert!((paced(bs, "free", 1500.0, at) - (1500.0 / share / 3000.0 - 1.0).clamp(0.0, 1.0)).abs() < 1e-12);
        assert_eq!((paced(bs, "free", 2900.0, at), paced(bs, "free", 3000.0, at)), (1.0, 1.0), "past twice them, or gone: all");
        // (Its first hours weighed as a day; no minutes counted, all.)
        assert_eq!(paced(bs, "free", 50.0, start), 0.0);
        assert_eq!(paced(vendor("avrea").unwrap(), "free", 9.0, T), 1.0);
        assert_eq!(minutes_left(vendor("blacksmith").unwrap(), "free", 2999.5, T), Some(0.5));
        assert_eq!(minutes_left(vendor("github").unwrap(), "team", 100.0, T), Some(2900.0));
        assert_eq!(minutes_left(vendor("monkci").unwrap(), "free", 1.0, T), Some(4999.0));
        assert_eq!((minutes_left(vendor("namespace").unwrap(), "free", 9.0, T), minutes_left(vendor("avrea").unwrap(), "free", 9.0, T)), (None, None));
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
    fn gaara_is_given_the_sizes_every_paid_plan_of_its_has() {
        let (gaara, at) = (vendor("gaara").unwrap(), T + 20 * 86_400_000);
        let given = |label: &str| gaara.machine(&spec(label), false, at).map(|m| m.label);
        assert_eq!(["superci", "superci/cpu=2", "superci/cpu=4", "superci/cpu=8", "superci/arch=arm64"].map(given), [Some("gaara-2v"), Some("gaara-2v"), Some("gaara-4v"), None, None]);
        // (Larger ones need its Pro plan: by their own label alone. `gaara` is its 4 CPUs.)
        let named = |label: &str| of_label(label).map(|(v, m)| (v.word, m.label, m.cpu, m.ram_gb));
        assert_eq!([named("gaara-8v"), named("gaara"), named("gaara-16v")], [Some(("gaara", "gaara-8v", 8, 16)), Some(("gaara", "gaara-4v", 4, 8)), None]);
        // By the second: 90 seconds of 4 CPUs are a minute and a half.
        let m = gaara.machine(&spec("superci/cpu=4"), false, at).unwrap();
        assert!((gaara.billed_minutes(m, 90_000, at) - 1.5).abs() < 1e-9 && (gaara.usd(m, 90_000, at) - 0.00045).abs() < 1e-9);
        assert_eq!((gaara.free_words(at), gaara.longest_min(at), gaara.app), ("none".to_string(), 360, Some("gaara-ci")));
    }

    #[test]
    fn every_vendor_is_whole() {
        assert_eq!(vendor("nobody"), None);
        let words: Vec<&str> = VENDORS.iter().map(|v| v.word).collect();
        assert_eq!(words, ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto", "avrea", "bead", "berrybox", "blinkvm", "boat", "buildpulse", "checklane", "compilerdev", "coreload", "craci", "depot", "ffxf", "flamewill", "flockvm", "gaara", "getmac", "homemade", "instabox", "jog", "latchkey", "luxor", "macci", "machinedev", "promigence", "runloft", "runnersio", "sengi", "starsling", "tempus", "testmu", "ubicloud", "vitko", "warpbuild", "xenobox", "zipline"]);
        // (Each as its rows are once all of them begin: the later providers' rows start after T.)
        let at = T + 5 * 86_400_000;
        for v in VENDORS {
            assert!(v.labeled().count() > 0 && v.longest_min(at) > 0, "{}", v.word);
            // Every label is one vendor's, and each machine is said in a way `machine` can match.
            for m in v.labeled() {
                assert_eq!(of_label(m.label).map(|(w, _)| w.word), Some(v.word));
                assert!(["linux", "windows", "macos"].contains(&m.os) && ["x64", "arm64"].contains(&m.arch) && m.factor > 0.0 && v.usd_min(m, at) > 0.0, "{}", m.label);
                assert!(match m.os { "linux" => !m.ubuntu.is_empty(), "macos" => m.ubuntu.is_empty() || m.ubuntu == m.label, _ => m.ubuntu.is_empty() }, "{}", m.label);
            }
            assert_eq!(v.app.is_none(), v.word == "github");
        }
        // (The first seven, as they were before the registry's later rows: what each says of carried jobs, free amounts
        // and caps. The later ones are whole by the loop above, their figures checked by the registry's build.)
        let first: Vec<&'static Vendor> = VENDORS.iter().take(7).collect();
        // Only Avrea refuses carried jobs; only GitHub's free amount depends on the plan.
        assert_eq!(first.iter().filter(|v| v.carrier).map(|v| v.word).collect::<Vec<_>>(), ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto"]);
        let free = |v: &'static Vendor| v.free(&Ctx::default(), T);
        assert_eq!(first.iter().filter(|v| matches!(free(v), Free::Plan(_) | Free::PlanCredit(_))).count(), 1);
        assert_eq!((plan_minutes(vendor("github").unwrap(), Free::None, "free", T), plan_minutes(vendor("github").unwrap(), free(vendor("github").unwrap()), "team", T), github_free_minutes("pro", T)), (0, 3000, 3000));
        assert!(matches!(free(vendor("monkci").unwrap()), Free::Trial { minutes: 5000, days: 14 }) && free(vendor("avrea").unwrap()) == Free::Credit { usd: 12_000_000_000 });
        assert_eq!(first.iter().filter(|v| v.cap == Cap::Counted).map(|v| v.word).collect::<Vec<_>>(), ["blacksmith", "avrea"]);
        assert_eq!(first.iter().map(|v| v.free_words(T)).collect::<Vec<_>>(), ["the plan's included usage", "3000 minutes a month", "a 30-day trial", "3000 minutes a month", "5000 minutes over a 14-day trial", "$5 once", "$12 a month"]);
    }
}
