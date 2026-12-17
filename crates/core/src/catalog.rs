//! The provider catalog: every provider SuperCI knows (runner services reached by a label, the clouds it starts
//! machines on, GitLab.com's runners), with their machines, and their prices, billing rules and free amounts over
//! time. The one source is `providers/<word>.json`; Core's build script checks those files and writes them here as
//! statics (`providers_file`), so nothing is read or parsed while the program runs.
//!
//! A provider's terms are a history: the entry in effect at a time is the last that began by then (the first for
//! anything before it). A job is costed at the terms in effect when it ran. Money is nano-dollars, exactly.

/// Billionths: nano-dollars, or a count in billionths (GitLab's compute minutes a minute, an included amount).
pub type Nano = u64;

/// Dollars (or the count) of an amount in billionths.
pub fn usd(n: Nano) -> f64 { n as f64 / 1e9 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind { RunnerService, Cloud, CodeHost }

/// How using more than the free amount is kept from costing anything: the vendor stops by itself (no card, a trial
/// that ends), a budget the team sets at the vendor stops it (GitHub's "stop usage"), or SuperCI counts and stops
/// sending jobs while what is left could still be used by the jobs running.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cap { StopsItself, Budget, Counted }

/// How a provider's free amount comes: none, minutes each month (GitHub's by the organization's plan), minutes once
/// for some days, or credit (each month or once).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Free { None, Monthly(u32), Plan(&'static [(&'static str, u32)]), Trial { minutes: u32, days: u32 }, Credit { usd: Nano, monthly: bool } }

/// How a provider rounds a job's time before it bills it: up to whole increments, at least the minimum, the first
/// `grace_ms` past an increment not counted (Namespace: 70 seconds is a minute). `stated`: the provider's own page says
/// so; when it does not, whole minutes are assumed, the most any of them bills.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Billing { pub increment_ms: u64, pub minimum_ms: u64, pub grace_ms: u64, pub stated: bool }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source { pub what: &'static str, pub url: &'static str }

/// A provider's terms from a day on, whole (what earlier entries said, carried over).
#[derive(Debug, PartialEq)]
pub struct Terms {
    /// The day they began (`effective_from` when the provider says it, else the day they were read), and its time.
    pub starts: &'static str, pub starts_ms: u64,
    pub effective_from: Option<&'static str>, pub read_on: &'static str, pub sources: &'static [Source], pub notes: Option<&'static str>,
    pub billing: Billing, pub free: Free,
    /// Each machine's price a minute, by label; other prices by name; prices by CPUs (most CPUs, price; the last row
    /// for any more).
    pub prices: &'static [(&'static str, Nano)], pub rates: &'static [(&'static str, Nano)], pub tables: &'static [(&'static str, &'static [(u32, Nano)])],
}

/// One of a provider's machines, by its label: what it is, how much of the free amount a minute of it uses (GitHub: a
/// Windows minute is two; Blacksmith: a 4-CPU minute is two), whether it has nested virtualization, the machine the
/// same label is in a public repository (GitHub's Linux labels), and when it was there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Machine {
    pub label: &'static str, pub os: &'static str, pub arch: &'static str, pub cpu: u32, pub ram_gb: u32, pub ubuntu: &'static str,
    pub factor: f64, pub nested_virt: bool, pub public: Option<(u32, u32)>, pub from_ms: u64, pub until_ms: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub struct Provider {
    /// SuperCI's word for it, as in the order list.
    pub word: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    /// Its GitHub App (slug, owner), taken from the vendor's own page: a look-alike exists for some. None: GitHub's.
    pub app: Option<(&'static str, &'static str)>,
    /// Whether a job of a run from a computer can be carried there.
    pub carrier: bool,
    /// The longest a job may run there, in minutes, on its free tier.
    pub longest_min: u32,
    pub cap: Cap,
    pub machines: &'static [Machine],
    pub terms: &'static [Terms],
}

include!(concat!(env!("OUT_DIR"), "/providers.rs"));

/// A provider by its word.
pub fn provider(word: &str) -> Option<&'static Provider> { RUNNER_SERVICES.iter().chain(OTHERS.iter()).find(|p| p.word == word) }

/// The terms in effect at a time of one of the providers the program names itself (aws, cloudflare, modal, gitlab,
/// github): always there, as the build checks.
pub fn terms(word: &str, at_ms: u64) -> &'static Terms { provider(word).map_or(&RUNNER_SERVICES[0].terms[0], |p| p.at(at_ms)) }

impl Provider {
    /// Its terms in effect at a time: the last entry begun by then, or its first for anything before.
    pub fn at(&'static self, at_ms: u64) -> &'static Terms { &self.terms[self.terms.partition_point(|t| t.starts_ms <= at_ms).saturating_sub(1)] }
}

impl Terms {
    /// A machine's price a minute (none known: nothing).
    pub fn price(&self, label: &str) -> Nano { self.prices.iter().find(|(l, _)| *l == label).map_or(0, |(_, x)| *x) }
    /// A price by name (none known: nothing).
    pub fn rate(&self, name: &str) -> Nano { self.rates.iter().find(|(n, _)| *n == name).map_or(0, |(_, x)| *x) }
    /// A price from a table by CPUs: the first row for at least that many.
    pub fn by_cpu(&self, table: &str, cpu: u32) -> Nano {
        let rows = self.tables.iter().find(|(n, _)| *n == table).map_or(&[][..], |(_, rows)| *rows);
        rows.get(rows.partition_point(|(most, _)| *most < cpu)).map_or(0, |(_, x)| *x)
    }
}

impl Billing {
    /// A job's time as billed: nothing for none; else past the grace, up to whole increments, at least the minimum.
    pub fn billable_ms(&self, ms: u64) -> u64 {
        if ms == 0 { return 0 }
        ms.saturating_sub(self.grace_ms).div_ceil(self.increment_ms).saturating_mul(self.increment_ms).max(self.minimum_ms)
    }
    /// What a job of `ms` costs at a price a minute, rounded up to the nano-dollar.
    pub fn billed(&self, per_minute: Nano, ms: u64) -> Nano { (per_minute as u128 * self.billable_ms(ms) as u128).div_ceil(60_000) as Nano }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_is_built_in_from_its_file() {
        let words: Vec<&str> = RUNNER_SERVICES.iter().chain(OTHERS.iter()).map(|p| p.word).collect();
        assert_eq!(words, ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto", "avrea", "aws", "cloudflare", "gitlab", "modal"]);
        assert_eq!(provider("nobody"), None);
        // (The same as the files say, read again here.)
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../providers");
        let mut files: Vec<(String, String)> = std::fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| n.ends_with(".json") && n != "schema.json").map(|n| (n.clone(), std::fs::read_to_string(format!("{dir}/{n}")).unwrap())).collect();
        files.sort();
        assert_eq!(crate::providers_file::rust(&crate::providers_file::check_all(&files).unwrap()), include_str!(concat!(env!("OUT_DIR"), "/providers.rs")));
        let gh = provider("github").unwrap();
        assert_eq!((gh.kind, gh.app, provider("aws").unwrap().kind, provider("gitlab").unwrap().kind), (Kind::RunnerService, None, Kind::Cloud, Kind::CodeHost));
    }

    #[test]
    fn the_terms_in_effect_are_the_last_begun() {
        const B: Billing = Billing { increment_ms: 1, minimum_ms: 0, grace_ms: 0, stated: true };
        static P: Provider = Provider { word: "p", name: "P", kind: Kind::Cloud, app: None, carrier: false, longest_min: 0, cap: Cap::StopsItself, machines: &[], terms: &[
            Terms { starts: "a", starts_ms: 100, effective_from: None, read_on: "a", sources: &[], notes: None, billing: B, free: Free::None, prices: &[("x", 1)], rates: &[("r", 1)], tables: &[("t", &[(2, 5), (u32::MAX, 9)])] },
            Terms { starts: "b", starts_ms: 200, effective_from: None, read_on: "b", sources: &[], notes: None, billing: B, free: Free::None, prices: &[("x", 2)], rates: &[], tables: &[] },
            Terms { starts: "c", starts_ms: 300, effective_from: None, read_on: "c", sources: &[], notes: None, billing: B, free: Free::None, prices: &[("x", 3)], rates: &[], tables: &[] },
        ] };
        assert_eq!([0, 100, 199, 200, 299, 300, u64::MAX].map(|t| P.at(t).price("x")), [1, 1, 1, 2, 2, 3, 3]);
        let first = P.at(0);
        assert_eq!((first.price("y"), first.rate("r"), first.rate("s")), (0, 1, 0));
        assert_eq!((first.by_cpu("t", 1), first.by_cpu("t", 2), first.by_cpu("t", 3), first.by_cpu("u", 2)), (5, 5, 9, 0));
        assert_eq!(terms("nobody", 0), &RUNNER_SERVICES[0].terms[0]);
        assert_eq!(terms("aws", 0).billing.minimum_ms, 60_000);
    }

    #[test]
    fn a_job_is_billed_by_its_providers_rule() {
        let minutes = Billing { increment_ms: 60_000, minimum_ms: 0, grace_ms: 0, stated: true };
        assert_eq!([0, 1, 60_000, 60_001, 84_000].map(|ms| minutes.billable_ms(ms)), [0, 60_000, 60_000, 120_000, 120_000]);
        // Namespace: a minute at least, the first 15 seconds past one not counted.
        let ns = Billing { increment_ms: 60_000, minimum_ms: 60_000, grace_ms: 15_000, stated: true };
        assert_eq!([1000, 70_000, 75_000, 76_000, 150_000].map(|ms| ns.billable_ms(ms)), [60_000, 60_000, 60_000, 120_000, 180_000]);
        // AWS: by the second, a minute at least; Cloudflare: by 10 ms.
        let (aws, cf) = (terms("aws", 0).billing, terms("cloudflare", 0).billing);
        assert_eq!([aws.billable_ms(30_000), aws.billable_ms(61_001), cf.billable_ms(1001)], [60_000, 62_000, 1010]);
        // The Groundbox job in the handoff: 84 s at $0.007 a minute by the second is $0.0098; by whole minutes, $0.014.
        let second = Billing { increment_ms: 1000, ..minutes };
        assert_eq!((second.billed(7_000_000, 84_000), minutes.billed(7_000_000, 84_000)), (9_800_000, 14_000_000));
        assert_eq!((second.billed(1, 1000), usd(1_500_000_000)), (1, 1.5));
    }
}
