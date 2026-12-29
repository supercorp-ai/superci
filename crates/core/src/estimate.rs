//! What a job would take on each row that may run it: when it would start, how long it would run, what it would cost,
//! whether it fits, how often it failed there, and how sure that is, with a line saying why. Shown only: placement
//! does not read it (yet).
//!
//! The evidence, most specific first (each fills in where the one before has too little):
//! 1. this job's own runs on that row;
//! 2. its runs on another row, times how much faster or slower that row is: learned from jobs this CI ran on both,
//!    or else from the benchmarks (built into the release), or else from the two machines' CPUs;
//! 3. nothing: no time, only the row's price.
//!
//! Nothing here leaves the control plane: a CI's runs make only its own estimates. Reading is cheap: one summary per
//! job and row, kept up to date as each job ends (`learn`); routing never reads the jobs' history itself.

use crate::io::{get_json, Result, Store};
use serde::{Deserialize, Serialize};

/// How long a summary is kept without a new run (as a job's records are).
pub const KEPT_MS: u64 = crate::history::KEPT_MS;
/// How many runs a summary remembers at full weight: past it, the newest count for more (a job changes).
pub const WINDOW: u32 = 20;
/// How many jobs seen on both of two rows make their ratio trusted over the benchmarks.
pub const PAIR_TRUSTED: u32 = 3;
/// How many runs of its own a time carried from another row weighs as much as: by a ratio from jobs seen on both,
/// by the benchmarks, by CPUs.
const PRIOR_RUNS: [f64; 3] = [2.0, 1.0, 0.5];
/// How many runs of its own a row needs for its estimate to be them alone.
pub const OWN_ENOUGH: u32 = 5;
/// Memory kept beyond a job's highest recent peak (MB).
pub const MEMORY_MARGIN_MB: u64 = 1024;

/// Where a job ran: its row (the order's word: `aws`, `aws-on-demand`, `blacksmith`, a computers' runner) and its
/// machine's CPUs. Written `row/cpu`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Place { pub row: String, pub cpu: u32 }

impl Place {
    pub fn key(&self) -> String { format!("{}/{}", self.row, self.cpu) }
    pub fn of_key(k: &str) -> Option<Place> { let (row, cpu) = k.rsplit_once('/')?; Some(Place { row: row.into(), cpu: cpu.parse().ok()? }) }
}

/// A job's runs on one row (successful ones timed, by the log of their seconds; failed ones counted), the newest
/// weighted more past `WINDOW`.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// Successful runs, and the mean and variance of their log seconds.
    pub n: u32, pub mean: f64, pub var: f64,
    pub failed: u32,
    /// Its machine's wait, from GitHub making the job to its runner beginning it (ms, a moving mean).
    pub wait_ms: f64,
    pub last_ms: u64,
}

impl Summary {
    /// One more run: its time (successful runs) and its wait.
    pub fn add(&mut self, ok: bool, ms: u64, wait_ms: u64, at_ms: u64) {
        let runs = self.n + self.failed + 1;
        self.wait_ms += (wait_ms as f64 - self.wait_ms) / runs.min(WINDOW) as f64;
        self.last_ms = at_ms;
        if !ok { self.failed += 1; return }
        let x = (ms.max(1000) as f64 / 1000.0).ln();
        self.n += 1;
        let w = 1.0 / self.n.min(WINDOW) as f64;
        let d = x - self.mean;
        self.mean += w * d;
        self.var = if self.n == 1 { 0.0 } else { (1.0 - w) * (self.var + w * d * d) };
    }
    pub fn seconds(&self) -> f64 { self.mean.exp() }
}

/// How two rows' times compare, from jobs seen on both: the mean and variance of log(time on `a` / time on `b`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Pair { pub n: u32, pub mean: f64, pub var: f64 }

impl Pair {
    fn add(&mut self, x: f64) {
        self.n += 1;
        let w = 1.0 / self.n.min(WINDOW) as f64;
        let d = x - self.mean;
        self.mean += w * d;
        self.var = if self.n == 1 { 0.0 } else { (1.0 - w) * (self.var + w * d * d) };
    }
}

/// A job's key: as its records are kept (`history::prefix`), without the kind.
/// A part of a key, its separators escaped.
pub fn key_part(s: &str) -> String { s.replace('%', "%25").replace('/', "%2F").replace(':', "%3A") }

pub fn job_key(repo: &str, workflow: &str, name: &str) -> String { crate::history::prefix(repo, workflow, name).trim_start_matches("history:").to_string() }
fn summary_key(job: &str, p: &Place) -> String { format!("estimate:{job}{}", p.key()) }
/// Two rows' pair, its rows in order (the ratio is the first's time over the second's).
fn pair_key(a: &Place, b: &Place) -> String { format!("estimatepair:{}|{}", a.key(), b.key()) }

/// A job that ended, learned from: its summary on its row, and the ratio of its row to each other row it has run on.
pub async fn learn(store: &dyn Store, job: &str, at: &Place, ok: bool, ms: u64, wait_ms: u64, now: u64) -> Result<()> {
    let key = summary_key(job, at);
    let mut s = get_json::<Summary>(store, &key).await?.unwrap_or_default();
    s.add(ok, ms, wait_ms, now);
    store.put_until(&key, crate::io::json(&s), now + KEPT_MS).await?;
    if !ok { return Ok(()) }
    for (other, o) in summaries(store, job).await?.into_iter().filter(|(other, o)| other != at && o.n > 0) {
        let (a, b, x) = if *at < other { (at, &other, s.mean - o.mean) } else { (&other, at, o.mean - s.mean) };
        let pk = pair_key(a, b);
        let mut p = get_json::<Pair>(store, &pk).await?.unwrap_or_default();
        p.add(x);
        store.put_until(&pk, crate::io::json(&p), now + KEPT_MS).await?;
    }
    Ok(())
}

/// A job's summaries, by row (a handful: the rows it has run on).
pub async fn summaries(store: &dyn Store, job: &str) -> Result<Vec<(Place, Summary)>> {
    let prefix = format!("estimate:{job}");
    Ok(store.list(&prefix).await?.into_iter().filter_map(|(k, v)| Some((Place::of_key(&k[prefix.len()..])?, serde_json::from_str(&v).ok()?))).collect())
}

/// The ratio of row `a`'s times to row `b`'s, from this CI's jobs seen on both (log; with its count and variance).
pub async fn pair(store: &dyn Store, a: &Place, b: &Place) -> Result<Option<Pair>> {
    let (x, y, flip) = if a < b { (a, b, false) } else { (b, a, true) };
    Ok(get_json::<Pair>(store, &pair_key(x, y)).await?.map(|p| if flip { Pair { mean: -p.mean, ..p } } else { p }))
}

/// What a row charges for a job's time.
#[derive(Clone, Copy, Debug)]
pub enum Cost {
    /// Nothing (a computer of your own; GitHub's runners in a public repository).
    Free,
    /// By the hour, rounded up to `increment_ms`, at least `minimum_ms`.
    PerHour { usd: f64, increment_ms: u64, minimum_ms: u64 },
    /// As a runner service bills its machine.
    Service(&'static crate::vendors::Vendor, &'static crate::vendors::Machine),
    /// No price is listed for it.
    Unknown,
}

impl Cost {
    pub fn usd(&self, ms: u64, at_ms: u64) -> Option<f64> {
        Some(match *self {
            Cost::Unknown => return None,
            Cost::Free => 0.0,
            Cost::PerHour { usd, increment_ms, minimum_ms } => { let inc = increment_ms.max(1); usd * (ms.max(minimum_ms).div_ceil(inc) * inc) as f64 / 3_600_000.0 }
            Cost::Service(v, m) => v.usd(m, ms, at_ms),
        })
    }
    pub fn per_minute(&self, at_ms: u64) -> Option<f64> {
        Some(match *self { Cost::Unknown => return None, Cost::Free => 0.0, Cost::PerHour { usd, .. } => usd / 60.0, Cost::Service(v, m) => v.usd_min(m, at_ms) })
    }
}

/// A row that may run the job, with the machine it would have there.
#[derive(Clone, Debug)]
pub struct Row {
    pub place: Place,
    /// How people know it ("Blacksmith", "AWS spot", "MacBook Pro").
    pub name: String,
    /// The provider the benchmarks know it by (`github`, `blacksmith`, …), if any.
    pub provider: Option<String>,
    pub arch: String,
    pub ram_gb: u32,
    pub cost: Cost,
    /// What its price is worth to Auto, as a share (see `vendors::paced`): less while free minutes last at the month's pace.
    pub worth: f64,
    /// How many minutes on its machine a runner service's free amount still covers (see `vendors::free_minutes`).
    pub free_min: f64,
}

/// How sure an estimate is.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Sure { None, Low, Some, High }

/// What a job would take on a row.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Estimate {
    pub row: String, pub name: String, pub cpu: u32,
    /// How long it would run (ms): the likeliest, and a range around it (one standard deviation).
    #[serde(skip_serializing_if = "Option::is_none")] pub run_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub low_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub high_ms: Option<u64>,
    /// How long its machine would take to begin it (ms).
    #[serde(skip_serializing_if = "Option::is_none")] pub start_ms: Option<u64>,
    /// What it would cost for that time, and the row's price a minute.
    #[serde(skip_serializing_if = "Option::is_none")] pub usd: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")] pub usd_per_minute: Option<f64>,
    /// Whether what is left of its runner service's free amount covers it: then none of that price is charged.
    #[serde(skip_serializing_if = "std::ops::Not::not")] pub free: bool,
    /// Whether its recent memory peak (and a margin) fits the row's machine, and what that needs (GB).
    #[serde(skip_serializing_if = "Option::is_none")] pub fits: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")] pub needs_gb: Option<f64>,
    /// Its runs here that failed, of all its runs here.
    #[serde(skip_serializing_if = "Option::is_none")] pub failed: Option<(u32, u32)>,
    pub sure: Sure,
    pub why: String,
    /// Its row's `worth`: the share of its price that Auto counts (said where it is not all of it).
    #[serde(skip_serializing_if = "whole")] pub worth: f64,
    /// What taking a computer's room costs the run's next jobs, waiting for it (dollars, see `busy_minutes`): Auto's.
    #[serde(skip)] pub busy_usd: f64,
}

fn whole(worth: &f64) -> bool { *worth == 1.0 }

/// What the estimate of one row is built from (read by `seen`): the job's summaries, the pairs between the rows it
/// ran on and each row, each row's wait, and the job's recent memory peak (`history::memory_peak`).
pub struct Seen { pub job: Vec<(Place, Summary)>, pub pairs: Vec<(Place, Place, Pair)>, pub waits: Vec<(Place, f64)>, pub peak_mb: Option<u64> }

/// Reads what estimates for these rows need (each row's wait: the job's own there).
pub async fn seen(store: &dyn Store, job: &str, rows: &[Row], peak_mb: Option<u64>) -> Result<Seen> {
    let mine = summaries(store, job).await?;
    let mut pairs = vec![];
    for (p, s) in &mine {
        if s.n == 0 { continue }
        for r in rows { if r.place != *p { if let Some(x) = pair(store, &r.place, p).await? { pairs.push((r.place.clone(), p.clone(), x)) } } }
    }
    // (A summary is kept only once a run ended: each has one.)
    let waits = mine.iter().map(|(p, s)| (p.clone(), s.wait_ms)).collect();
    Ok(Seen { job: mine, pairs, waits, peak_mb })
}

/// A place the job ran on that is no row of its queue now (GitHub's runners, before it moved): as a row, when it is a
/// runner service's with a Linux machine of its CPUs in `arch`.
fn elsewhere(p: &Place, arch: &str) -> Option<Row> {
    let v = crate::vendors::vendor(&p.row)?;
    let m = v.machines.iter().find(|m| m.cpu == p.cpu && m.arch == arch && m.os == "linux")?;
    Some(Row { place: p.clone(), name: v.name.into(), provider: Some(v.word.into()), arch: arch.into(), ram_gb: m.ram_gb, cost: Cost::Unknown, worth: 1.0, free_min: 0.0 })
}

fn round_ms(s: f64) -> u64 { (s * 1000.0).round() as u64 }
fn times(x: f64) -> String { if x >= 1.0 { format!("{x:.1}× faster") } else { format!("{:.1}× slower", 1.0 / x) } }
fn runs(n: u32) -> String { if n == 1 { "1 run".into() } else { format!("{n} runs") } }

/// The estimates for a job on each row, first to last as the rows are.
pub fn estimate(rows: &[Row], seen: &Seen, at_ms: u64) -> Vec<Estimate> {
    rows.iter().map(|r| one(r, rows, seen, seen.peak_mb, at_ms)).collect()
}

fn one(r: &Row, rows: &[Row], seen: &Seen, peak_mb: Option<u64>, at_ms: u64) -> Estimate {
    let own = seen.job.iter().find(|(p, _)| *p == r.place).map(|(_, s)| s).filter(|s| s.n > 0);
    let name_of = |p: &Place| rows.iter().find(|x| x.place == *p).map(|x| x.name.clone()).or_else(|| crate::vendors::vendor(&p.row).map(|v| v.name.to_string())).unwrap_or_default();
    // (From each other row this job ran on: its time there, carried here by what is known of the two rows.)
    let carried = seen.job.iter().filter(|(p, s)| *p != r.place && s.n > 0).filter_map(|(p, s)| {
        let there = rows.iter().find(|x| x.place == *p).cloned().or_else(|| elsewhere(p, &r.arch));
        let there = there.as_ref();
        let pair = seen.pairs.iter().find(|(a, b, x)| *a == r.place && b == p && x.n >= PAIR_TRUSTED).map(|t| &t.2);
        if let Some(x) = pair {
            // (Log time here = log time there + log(here/there).)
            return Some((3, x.n, s.mean + x.mean, x.var + s.var, format!("from {} on {}; here {} from {} jobs on both", runs(s.n), name_of(p), times((-x.mean).exp()), x.n)));
        }
        let known = |row: &Row| row.provider.clone().map(|pv| (pv, row.arch.clone(), row.place.cpu));
        if let Some((ratio, spread)) = known(r).zip(there.and_then(known)).and_then(|(h, t)| crate::catalog::faster((&h.0, &h.1, h.2), (&t.0, &t.1, t.2))) {
            return Some((2, s.n, s.mean - ratio.ln(), s.var + spread, format!("from {} on {}; here {} in the benchmarks", runs(s.n), name_of(p), times(ratio))));
        }
        // (By CPUs alone, as half of a job's time is taken to grow with them: the same architecture only.)
        if there.is_some_and(|t| t.arch == r.arch) {
            let ratio = (r.place.cpu as f64 / p.cpu as f64).sqrt();
            return Some((1, s.n, s.mean - ratio.ln(), s.var + 0.35f64.powi(2), if r.place.cpu == p.cpu { format!("from {} on {}, at the same CPUs", runs(s.n), name_of(p)) } else { format!("from {} on {}, by CPUs ({} here, {} there)", runs(s.n), name_of(p), r.place.cpu, p.cpu) }));
        }
        None
    }).max_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let spread_of = |s: &Summary| if s.n >= 3 { s.var } else { 0.15f64.powi(2) };
    let (mean, var, sure, why) = match (own, &carried) {
        (Some(s), Some((level, _, m, v, w))) if s.n < OWN_ENOUGH => {
            let (a, b) = (s.n as f64, PRIOR_RUNS[3 - *level as usize]);
            // (Fewer than its own enough: never sure from its own runs alone.)
            let sure = if s.n >= 2 || *level >= 2 { Sure::Some } else { Sure::Low };
            ((a * s.mean + b * m) / (a + b), (a * spread_of(s) + b * v) / (a + b), sure, format!("{} here; {w}", runs(s.n)))
        }
        (Some(s), _) => {
            let sure = if s.n >= 5 && s.var.sqrt() <= 0.25 { Sure::High } else if s.n >= 2 { Sure::Some } else { Sure::Low };
            (s.mean, spread_of(s), sure, format!("{} here", runs(s.n)))
        }
        (None, Some((level, _, m, v, w))) => (*m, *v, if *level == 3 { Sure::Some } else { Sure::Low }, w.clone()),
        (None, None) => (f64::NAN, f64::NAN, Sure::None, if seen.job.iter().any(|(_, s)| s.n > 0) { "nothing says how its other rows compare with this one".into() } else { "no runs of this job yet".into() }),
    };
    let timed = mean.is_finite();
    let run_ms = timed.then(|| round_ms(mean.exp()));
    let sd = var.max(0.0).sqrt();
    let start_ms = seen.waits.iter().find(|(p, _)| *p == r.place).map(|(_, w)| w.round() as u64)
        .or_else(|| r.provider.as_deref().and_then(|pv| crate::catalog::speed_of(pv, &r.arch, r.place.cpu)).and_then(|s| s.queue_ms));
    let needs_gb = peak_mb.map(|p| (p + MEMORY_MARGIN_MB) as f64 / 1024.0);
    let failed = seen.job.iter().find(|(p, _)| *p == r.place).map(|(_, s)| (s.failed, s.n + s.failed));
    // (Its time as the service bills it, or a minute where none is known.)
    let free = matches!(r.cost, Cost::Service(v, m) if v.billed_minutes(m, run_ms.unwrap_or(60_000), at_ms) <= r.free_min);
    Estimate {
        row: r.place.row.clone(), name: r.name.clone(), cpu: r.place.cpu,
        run_ms, low_ms: timed.then(|| round_ms((mean - sd).exp())), high_ms: timed.then(|| round_ms((mean + sd).exp())),
        start_ms, usd: run_ms.and_then(|ms| r.cost.usd(ms, at_ms)), usd_per_minute: r.cost.per_minute(at_ms), free,
        fits: needs_gb.map(|g| g <= r.ram_gb as f64), needs_gb, failed, sure, why, worth: r.worth, busy_usd: 0.0,
    }
}

/// How Auto's estimates of a job have held lately (`estimatemiss:<job>`): those checked, and the share that missed by
/// more than half (a moving mean over the last `MISS_WINDOW`).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Misses { pub n: u32, pub share: f64 }

const MISS_WINDOW: u32 = 10;

/// Checked enough, and missing more often than not: Auto follows the order for the job until its estimates hold again.
pub const MISSES_CHECKED: u32 = 4;

impl Misses {
    pub fn add(&mut self, predicted_ms: u64, took_ms: u64) {
        let missed = (took_ms as f64 - predicted_ms as f64).abs() > 0.5 * predicted_ms as f64;
        self.n = self.n.saturating_add(1);
        self.share += (if missed { 1.0 } else { 0.0 } - self.share) / self.n.min(MISS_WINDOW) as f64;
    }
    pub fn untrusted(&self) -> bool { self.n >= MISSES_CHECKED && self.share > 0.5 }
}

fn misses_key(job: &str) -> String { format!("estimatemiss:{job}") }

/// Auto's estimate of a job checked against its time where it ran (kept 30 days from then).
pub async fn check(store: &dyn Store, job: &str, predicted_ms: u64, took_ms: u64, now: u64) -> Result<()> {
    let mut m = get_json::<Misses>(store, &misses_key(job)).await?.unwrap_or_default();
    m.add(predicted_ms, took_ms);
    store.put_until(&misses_key(job), crate::io::json(&m), now + KEPT_MS).await
}

/// How Auto's estimates of a job have held lately.
pub async fn misses(store: &dyn Store, job: &str) -> Result<Misses> { Ok(get_json::<Misses>(store, &misses_key(job)).await?.unwrap_or_default()) }

/// What Auto would have done with a queue's jobs this month, where it is not on (`autowould:<YYYY-MM>`, by queue):
/// the jobs weighed, those it would have run elsewhere, and what they would have cost and taken less (dollars, minutes;
/// below nothing: more).
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Would { pub jobs: u32, pub moved: u32, pub usd: f64, pub minutes: f64 }

/// Where a job that ran on `row` would have gone with Auto, and what that changes (see `Would`): None when its row's
/// estimate, or any other's, is not known.
pub fn would(row: &str, estimates: &[Estimate], minute_usd: f64) -> Option<(bool, f64, f64)> {
    let here = estimates.iter().find(|e| e.row == row)?;
    let sum = in_all(here, minute_usd, 0)?;
    // (The first of the least; its own where none is less.)
    let best = estimates.iter().filter_map(|e| Some((e, in_all(e, minute_usd, 0)?))).fold((here, sum), |a, x| if x.1 < a.1 { x } else { a });
    if best.1 >= sum { return Some((false, 0.0, 0.0)) }
    let ends = |e: &Estimate| (e.start_ms.unwrap_or(0) + e.run_ms.unwrap_or(0)) as f64 / 60_000.0;
    // (Its money as Auto counts it: free minutes the month's pace leaves, as good as free.)
    let usd = |e: &Estimate| e.usd.unwrap_or(0.0) * e.worth;
    Some((true, usd(here) - usd(best.0), ends(here) - ends(best.0)))
}

/// Auto's price of a minute of waiting when its queue sets none (dollars): leaning cheaper.
pub const MINUTE_USD: f64 = 0.05;

/// The 80th percentile of a log-normal time against its median, in standard deviations.
const P80: f64 = 0.8416;

/// What a row would come to in all for Auto (dollars): its machine's cost, and the minutes until the job would end there
/// (to start, then its 80th-percentile time) at `minute_usd` each, the share of its runs there that failed run again.
/// Only the minutes past `pace_ms` count: its run waits that long for its other jobs anyway (the critical path's way:
/// a job with slack gains nothing from a faster machine). None when its price or its time there is not known, or the
/// job's memory would not fit.
/// A computer's room is not free when the job's run needs it next: what its taking costs them (`busy_usd`) is added.
pub fn in_all(e: &Estimate, minute_usd: f64, pace_ms: u64) -> Option<f64> {
    let usd = e.usd?;
    if e.fits == Some(false) { return None }
    let failed = e.failed.map_or(0.0, |(f, n)| f as f64 / n.max(1) as f64);
    let late = (ends_ms(e)? - pace_ms as f64).max(0.0);
    Some((usd * e.worth + minute_usd * late / 60_000.0 + e.busy_usd) * (1.0 + failed))
}

/// How long from now until the job would end on its row (ms): to start, then its 80th-percentile time.
pub fn ends_ms(e: &Estimate) -> Option<f64> {
    let run = e.run_ms? as f64;
    let p80 = e.high_ms.map_or(run, |h| run * (h as f64 / run.max(1.0)).powf(P80));
    Some(e.start_ms.unwrap_or(0) as f64 + p80)
}

/// The minutes a job's taking a computer's room makes its run's next jobs wait (the shadow price of a busy computer,
/// as congestion pricing has it): each expected to be queued `coming` ms from now (soonest first) before the job would
/// end there (`ends_ms`), for which `takes` finds no room left, waits until then. Room for them all: none.
pub fn busy_minutes(ends_ms: f64, coming: &[f64], mut takes: impl FnMut() -> bool) -> f64 {
    coming.iter().filter(|a| **a < ends_ms).map(|a| if takes() { 0.0 } else { (ends_ms - a.max(0.0)) / 60_000.0 }).sum()
}

/// What a job's run still waits for besides it: the longest its other jobs have left (ms), and which (none: the time
/// the job has before its run would end later than it usually does).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pace { pub ms: u64, pub job: String }

/// A workflow's runs as they usually go (`estimateshape:<repo>/<workflow>/`), learned as its jobs end: each job by its
/// name, when it is queued after its run begins and how long it takes from then to its end (ms, moving means over the
/// last 20). Which jobs a run waits for, `needs` and all, without reading the workflow.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Shape { pub jobs: std::collections::BTreeMap<String, Part> }

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Part { pub offset_ms: f64, pub took_ms: f64, pub n: u32, pub last_ms: u64 }

impl Shape {
    /// One more of its jobs ended; those not seen in 30 days left out.
    pub fn add(&mut self, name: &str, offset_ms: u64, took_ms: u64, at_ms: u64) {
        self.jobs.retain(|_, p| p.last_ms + KEPT_MS > at_ms);
        let p = self.jobs.entry(name.to_string()).or_default();
        p.n = p.n.saturating_add(1);
        let w = p.n.min(WINDOW) as f64;
        (p.offset_ms, p.took_ms, p.last_ms) = (p.offset_ms + (offset_ms as f64 - p.offset_ms) / w, p.took_ms + (took_ms as f64 - p.took_ms) / w, at_ms);
    }
    /// How long a job of it may take from being queued before its run would end later than its other jobs make it,
    /// and the one that ends last of them: the critical path's slack. Jobs queued as it usually ends (or later) are
    /// taken to come after it, `needs` or not: their part is added to its own, never counted as slack. None: not in it.
    pub fn budget(&self, name: &str) -> Option<Pace> {
        let me = self.jobs.get(name)?;
        let ends = me.offset_ms + me.took_ms;
        let after = |p: &Part| p.offset_ms >= me.offset_ms + 0.9 * me.took_ms;
        let tail = self.jobs.iter().filter(|(n, p)| *n != name && after(p)).map(|(_, p)| p.offset_ms + p.took_ms - ends).fold(0.0, f64::max);
        let Some((last, end)) = self.jobs.iter().filter(|(n, p)| *n != name && !after(p)).map(|(n, p)| (n, p.offset_ms + p.took_ms)).max_by(|a, b| a.1.total_cmp(&b.1)) else {
            return Some(Pace::default())
        };
        Some(Pace { ms: (end - me.offset_ms - tail).max(0.0) as u64, job: last.clone() })
    }
}

fn shape_key(repo: &str, workflow: &str) -> String { format!("estimateshape:{}/{}/", key_part(repo), key_part(workflow)) }

/// A workflow's runs as they usually go.
pub async fn shape(store: &dyn Store, repo: &str, workflow: &str) -> Result<Shape> { Ok(get_json::<Shape>(store, &shape_key(repo, workflow)).await?.unwrap_or_default()) }

/// A job of a run that ended, learned into its workflow's shape: queued `offset_ms` after its run began, `took_ms`
/// from then to its end.
pub async fn shape_add(store: &dyn Store, repo: &str, workflow: &str, name: &str, offset_ms: u64, took_ms: u64, now: u64) -> Result<()> {
    let mut s = shape(store, repo, workflow).await?;
    s.add(name, offset_ms, took_ms, now);
    store.put_until(&shape_key(repo, workflow), crate::io::json(&s), now + KEPT_MS).await
}

/// Auto's order of `rows` (row words, in the queue's order): those whose sum is known, least first, then the rest as
/// they were. With fewer than two known, the order as it is (nothing to weigh). And why, said in a line.
pub fn ranked(rows: &[String], estimates: &[Estimate], minute_usd: f64, pace: &Pace) -> (Vec<usize>, Option<String>) {
    let of = |row: &String| estimates.iter().find(|e| &e.row == row);
    let sums: Vec<Option<f64>> = rows.iter().map(|r| of(r).and_then(|e| in_all(e, minute_usd, pace.ms))).collect();
    let mut known: Vec<usize> = (0..rows.len()).filter(|i| sums[*i].is_some()).collect();
    if known.len() < 2 { return ((0..rows.len()).collect(), None) }
    known.sort_by(|a, b| sums[*a].partial_cmp(&sums[*b]).unwrap_or(std::cmp::Ordering::Equal));
    let order: Vec<usize> = known.iter().copied().chain((0..rows.len()).filter(|i| sums[*i].is_none())).collect();
    let said = |i: usize| {
        let e = of(&rows[i]).expect("known");
        let usd = e.usd.unwrap_or(0.0);
        let busy = if e.busy_usd > 0.0 { format!(", busy: {} of its run's waiting", money(e.busy_usd)) } else { String::new() };
        format!("{} · {} CPU ({}, {}{busy})", e.name, e.cpu, minutes(e.start_ms.unwrap_or(0) + e.run_ms.unwrap_or(0)), if usd == 0.0 || e.free { "free".into() } else { money(usd) })
    };
    let (first, next) = (known[0], known[1]);
    let more = sums[next].unwrap_or(0.0) - sums[first].unwrap_or(0.0);
    let waits = if pace.ms > 0 { format!("; its run waits {} for {} anyway", minutes(pace.ms), pace.job) } else { String::new() };
    let why = format!("Auto: {} before {}, {} more in all at {} a minute{waits}", said(first), said(next), money(more), money(minute_usd));
    (order, Some(why))
}

/// What Auto took each row's time to be (ms), for those it weighed: checked as the job ends where it ran.
pub fn predicted(rows: &[String], estimates: &[Estimate]) -> std::collections::BTreeMap<String, u64> {
    estimates.iter().filter(|e| rows.contains(&e.row)).filter_map(|e| Some((e.row.clone(), e.run_ms?))).collect()
}

fn money(usd: f64) -> String { if usd >= 0.01 || usd == 0.0 { format!("${usd:.2}") } else { format!("${usd:.3}") } }
fn minutes(ms: u64) -> String { let s = (ms + 500) / 1000; if s < 60 { format!("{s} s") } else { format!("{}m {:02}s", s / 60, s % 60) } }

#[cfg(test)]
mod tests {
    use super::*;

    fn row(word: &str, cpu: u32, provider: Option<&str>, cost: Cost) -> Row {
        Row { place: Place { row: word.into(), cpu }, name: word.to_uppercase(), provider: provider.map(String::from), arch: "x64".into(), ram_gb: cpu * 4, cost, worth: 1.0, free_min: 0.0 }
    }
    fn ran(secs: &[u64]) -> Summary { let mut s = Summary::default(); for (i, x) in secs.iter().enumerate() { s.add(true, x * 1000, 5000, i as u64) } s }

    /// The store, in memory.
    #[derive(Default)]
    struct Mem(std::cell::RefCell<std::collections::BTreeMap<String, String>>);
    #[async_trait::async_trait(?Send)]
    impl Store for Mem {
        async fn get(&self, k: &str) -> Result<Option<String>> { Ok(self.0.borrow().get(k).cloned()) }
        async fn put(&self, k: &str, v: String) -> Result<()> { self.0.borrow_mut().insert(k.into(), v); Ok(()) }
        async fn put_if_absent(&self, k: &str, v: String) -> Result<bool> { if self.0.borrow().contains_key(k) { return Ok(false) } self.0.borrow_mut().insert(k.into(), v); Ok(true) }
        async fn swap(&self, k: &str, was: Option<&str>, v: String) -> Result<bool> { crate::io::swap_in_two_steps(self, k, was, v).await }
        async fn delete(&self, k: &str) -> Result<()> { self.0.borrow_mut().remove(k); Ok(()) }
        async fn list(&self, p: &str) -> Result<Vec<(String, String)>> { Ok(self.0.borrow().iter().filter(|(k, _)| k.starts_with(p)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
    }

    /// A job's times are kept by row; once it has run well on two, what each took makes a pair of them (a failed run
    /// makes none). What is under its name and not a row's is passed over; with no rows asked, no pairs are read.
    #[test]
    fn a_runs_shape_averages_each_jobs_offset_and_time() {
        use futures::executor::block_on as run;
        let store = Mem::default();
        run(shape_add(&store, "acme/app", "ci.yml", "test", 10_000, 60_000, 1)).unwrap();
        run(shape_add(&store, "acme/app", "ci.yml", "test", 20_000, 80_000, 2)).unwrap();
        let p = &run(shape(&store, "acme/app", "ci.yml")).unwrap().jobs["test"];
        assert_eq!((p.n, p.offset_ms, p.took_ms, p.last_ms), (2, 15_000.0, 70_000.0, 2));
        // (build's run waits for what runs beside it, test, to its end; less deploy, queued past nine tenths of build's time,
        // which comes after it anyway.)
        let part = |offset_ms: f64, took_ms: f64| Part { offset_ms, took_ms, n: 1, last_ms: 0 };
        let s = Shape { jobs: [("build".to_string(), part(0.0, 100_000.0)), ("test".into(), part(50_000.0, 100_000.0)), ("deploy".into(), part(95_000.0, 10_000.0))].into() };
        assert_eq!(s.budget("build"), Some(Pace { ms: 145_000, job: "test".into() }));
        assert_eq!((s.budget("nope"), Shape { jobs: [("build".to_string(), part(0.0, 1.0))].into() }.budget("build")), (None, Some(Pace::default())));
    }

    #[test]
    fn what_a_job_took_is_learned_by_row_and_by_pairs_of_rows() {
        use futures::executor::block_on as run;
        let store = Mem::default();
        let (aws, bs) = (Place { row: "aws".into(), cpu: 4 }, Place { row: "blacksmith".into(), cpu: 4 });
        let job = job_key("acme/app", "ci.yml", "test");
        let pairs = |s: &Mem| s.0.borrow().keys().filter(|k| k.starts_with("estimatepair:")).count();
        run(learn(&store, &job, &aws, true, 60_000, 1000, 1)).unwrap();
        run(learn(&store, &job, &bs, false, 1, 0, 2)).unwrap();
        assert_eq!(pairs(&store), 0);
        run(learn(&store, &job, &bs, true, 30_000, 0, 3)).unwrap();
        let p = run(pair(&store, &aws, &bs)).unwrap().unwrap();
        assert!(p.n == 1 && pairs(&store) == 1, "{p:?}");
        // (AWS took twice Blacksmith's time: the ratio's log, either way round.)
        let back = run(pair(&store, &bs, &aws)).unwrap().unwrap();
        assert!((p.mean - 2f64.ln()).abs() < 1e-9 && (back.mean + 2f64.ln()).abs() < 1e-9 && back.n == 1, "{p:?} {back:?}");
        store.0.borrow_mut().insert(format!("estimate:{job}nocpu"), "{}".into());
        store.0.borrow_mut().insert(format!("estimate:{job}aws/8"), "not json".into());
        assert_eq!(run(summaries(&store, &job)).unwrap().len(), 2);
        // (A row where it only failed is no pair's: AWS's next run pairs with Blacksmith alone.)
        let mac = Place { row: "mac".into(), cpu: 8 };
        run(learn(&store, &job, &mac, false, 1, 0, 4)).unwrap();
        run(learn(&store, &job, &aws, true, 60_000, 1000, 5)).unwrap();
        assert!(pairs(&store) == 1 && run(pair(&store, &aws, &bs)).unwrap().unwrap().n == 2 && run(pair(&store, &aws, &mac)).unwrap().is_none());
        store.0.borrow_mut().remove(&summary_key(&job, &mac));
        let s = run(seen(&store, &job, &[], None)).unwrap();
        assert!(s.pairs.is_empty() && s.job.len() == 2 && s.waits.len() == 2);
        // A place no row of its queue now: a runner service's Linux machine of its CPUs in the arch asked; none where
        // it has none such, or is no runner service.
        let at = |row: &str, cpu: u32, arch: &str| elsewhere(&Place { row: row.into(), cpu }, arch).map(|r| (r.name, r.ram_gb));
        assert_eq!((at("github", 2, "arm64").map(|r| r.0), at("github", 3, "arm64"), at("github", 7, "x64"), at("nowhere", 2, "x64")), (Some("GitHub".into()), None, None, None));
        // (Its Linux one, never its Windows one of as many CPUs: Blacksmith's 2-CPU x64 has 8 GB on Linux, 7 on Windows.)
        assert_eq!(at("blacksmith", 2, "x64").map(|r| r.1), Some(8));
    }

    #[test]
    fn a_summary_keeps_the_log_mean_and_weighs_the_newest_past_its_window() {
        let s = ran(&[100, 100, 100]);
        assert_eq!(s.n, 3);
        // (Two rows' ratios: their mean and how far they spread.)
        let mut p = Pair::default();
        for x in [0.0, 1.0, 2.0] { p.add(x) }
        assert!((p.mean - 1.0).abs() < 1e-12 && (p.var - 2.0 / 3.0).abs() < 1e-12, "{p:?}");
        assert!((s.seconds() - 100.0).abs() < 1e-9 && s.var.abs() < 1e-12);
        // (Times doubling each run: their log's spread, as the pair's above in steps of log 2.)
        let d = ran(&[100, 200, 400]);
        assert!((d.seconds() - 200.0).abs() < 1e-9 && (d.var - 2.0 / 3.0 * 2f64.ln().powi(2)).abs() < 1e-12, "{d:?}");
        let mut s = ran(&[60; 40]);
        s.add(true, 120_000, 0, 99);
        // (Past the window a new run moves the mean by a twentieth.)
        assert!((s.mean - (60f64.ln() + (120f64.ln() - 60f64.ln()) / 20.0)).abs() < 1e-9);
        s.add(false, 1, 20_000, 100);
        assert_eq!((s.n, s.failed, s.last_ms), (41, 1, 100));
        // (Its wait, a moving mean over all its runs: 5 s each, then a twentieth of the way to each new one.)
        assert!((s.wait_ms - (5000.0 + (0.0 - 5000.0) / 20.0 + (20_000.0 - (5000.0 + (0.0 - 5000.0) / 20.0)) / 20.0)).abs() < 1e-9);
        assert_eq!(Place::of_key("aws-on-demand/8"), Some(Place { row: "aws-on-demand".into(), cpu: 8 }));
        assert_eq!(Place::of_key("aws/eight"), None);
        assert_eq!(Place::of_key("aws"), None);
    }

    #[test]
    fn each_layer_of_evidence_and_why() {
        let at = 1_766_000_000_000;
        let gh = row("github", 4, Some("github"), Cost::Free);
        let bs = row("blacksmith", 4, Some("blacksmith"), Cost::PerHour { usd: 0.48, increment_ms: 60_000, minimum_ms: 60_000 });
        let mac = row("mac", 8, None, Cost::Free);
        let mac2 = row("mac2", 2, None, Cost::Free);
        let arm = Row { arch: "arm64".into(), ..row("arm", 4, None, Cost::Free) };
        let rows = [gh.clone(), bs.clone(), mac.clone(), mac2.clone(), arm.clone()];
        // Nothing yet.
        let none = estimate(&rows, &Seen { job: vec![], pairs: vec![], waits: vec![], peak_mb: None }, at);
        assert!(none.iter().all(|e| e.run_ms.is_none() && e.sure == Sure::None && e.why == "no runs of this job yet"));
        assert_eq!(none[1].usd_per_minute, Some(0.008));
        // Six runs on GitHub, 100 s each: GitHub sure; Blacksmith by the benchmarks; the Mac by a pair seen on 4 jobs
        // (twice as fast); the small Mac by CPUs from the Mac; Arm by nothing.
        let gh_runs = ran(&[100; 6]);
        let mac_runs = ran(&[50]);
        let seen = Seen { job: vec![(gh.place.clone(), gh_runs.clone()), (mac.place.clone(), mac_runs)], pairs: vec![(mac.place.clone(), gh.place.clone(), Pair { n: 4, mean: (0.5f64).ln(), var: 0.01 })], waits: vec![(gh.place.clone(), 7000.0)], peak_mb: Some(3000) };
        let e = estimate(&rows, &seen, at);
        assert_eq!((e[0].run_ms, e[0].sure, e[0].why.as_str(), e[0].start_ms), (Some(100_000), Sure::High, "6 runs here", Some(7000)));
        assert_eq!((e[0].usd, e[0].fits, e[0].failed), (Some(0.0), Some(true), Some((0, 6))));
        assert!((e[0].needs_gb.unwrap() - 4024.0 / 1024.0).abs() < 1e-9);
        let speed = crate::catalog::speed_of("blacksmith", "x64", 4).unwrap().speed / crate::catalog::speed_of("github", "x64", 4).unwrap().speed;
        assert_eq!(e[1].run_ms, Some(round_ms(100.0 / speed)));
        assert_eq!(e[1].why, format!("from 6 runs on GITHUB; here {} in the benchmarks", times(speed)));
        assert_eq!((e[1].sure, e[1].start_ms), (Sure::Low, crate::catalog::speed_of("blacksmith", "x64", 4).unwrap().queue_ms));
        assert_eq!(e[1].usd, Some(0.48 * e[1].run_ms.unwrap().div_ceil(60_000) as f64 * 60_000.0 / 3_600_000.0));
        let unknown = estimate(&[row("x", 4, None, Cost::Unknown)], &seen, at);
        assert_eq!((unknown[0].usd, unknown[0].usd_per_minute), (None, None));
        // (One run on the Mac, and the pair: the two weighed 1 to 2.)
        assert_eq!(e[2].why, "1 run here; from 6 runs on GITHUB; here 2.0× faster from 4 jobs on both");
        assert_eq!((e[2].run_ms, e[2].sure), (Some(50_000), Sure::Some));
        // (The most runs, at the best evidence: GitHub's six by CPUs over the Mac's one.)
        assert_eq!(e[3].why, "from 6 runs on GITHUB, by CPUs (2 here, 4 there)");
        assert_eq!((e[3].run_ms, e[3].sure), (Some(round_ms(100.0 * 2f64.sqrt())), Sure::Low));
        assert_eq!((e[4].run_ms, e[4].why.as_str()), (None, "nothing says how its other rows compare with this one"));
        assert_eq!(e[4].fits, Some(true));
        // A peak too big for the small Mac's 8 GB.
        let e = estimate(&rows, &Seen { job: vec![(gh.place.clone(), gh_runs)], pairs: vec![], waits: vec![], peak_mb: Some(9000) }, at);
        assert_eq!((e[0].fits, e[3].fits), (Some(true), Some(false)));
    }

    #[test]
    fn each_estimates_spread_is_its_evidences() {
        let at = 1_766_000_000_000;
        let (gh, bs, mac, mac2) = (row("github", 4, Some("github"), Cost::Free), row("blacksmith", 4, Some("blacksmith"), Cost::Free), row("mac", 8, None, Cost::Free), row("mac2", 2, None, Cost::Free));
        let rows = [gh.clone(), bs.clone(), mac.clone(), mac2.clone()];
        // GitHub: 80, 100, 125 s (a log mean of 100 s); a pair says the Mac is twice as fast, seen on 4 jobs; one
        // failure on GitHub besides; the Mac's own run of 40 s weighed against the pair's carried 50 s.
        let mut gh_runs = ran(&[80, 100, 125]);
        gh_runs.add(false, 1, 5000, 9);
        let g = gh_runs.var;
        assert!((g - 2.0 / 3.0 * 1.25f64.ln().powi(2)).abs() < 1e-12);
        let pair = Pair { n: 4, mean: 0.5f64.ln(), var: 0.01 };
        let seen = |mac_runs: Option<Summary>| Seen { job: [(gh.place.clone(), gh_runs.clone())].into_iter().chain(mac_runs.map(|s| (mac.place.clone(), s))).collect(),
            pairs: vec![(mac.place.clone(), gh.place.clone(), pair.clone())], waits: vec![], peak_mb: None };
        let spread = |e: &Estimate, mean: f64, var: f64| (e.run_ms, e.low_ms, e.high_ms) == (Some(round_ms(mean.exp())), Some(round_ms((mean - var.sqrt()).exp())), Some(round_ms((mean + var.sqrt()).exp())));
        let e = estimate(&rows, &seen(None), at);
        // (Its own three runs: their spread; sure enough to say, not sure; one in four failed.)
        assert!(spread(&e[0], 100f64.ln(), g) && e[0].sure == Sure::Some && e[0].failed == Some((1, 4)), "{:?}", e[0]);
        // (The benchmarks: GitHub's spread and both machines' own.)
        let (here, there) = (crate::catalog::speed_of("blacksmith", "x64", 4).unwrap(), crate::catalog::speed_of("github", "x64", 4).unwrap());
        let bench = g + here.spread.unwrap_or(0.15).powi(2) + there.spread.unwrap_or(0.15).powi(2);
        assert!(spread(&e[1], 100f64.ln() - (here.speed / there.speed).ln(), bench), "{:?}", e[1]);
        // (The pair: its spread and GitHub's; sure enough, from a pair.)
        assert!(spread(&e[2], 50f64.ln(), g + 0.01) && e[2].sure == Sure::Some, "{:?}", e[2]);
        // (By CPUs: GitHub's spread and the guess's.)
        assert!(spread(&e[3], 100f64.ln() - 0.5f64.sqrt().ln(), g + 0.35f64.powi(2)) && e[3].sure == Sure::Low, "{:?}", e[3]);
        // (The Mac's own one run, 40 s, against the pair's 50 s at two runs' worth: a third of the way.)
        let e = estimate(&rows, &seen(Some(ran(&[40]))), at);
        let (m, v) = ((40f64.ln() + 2.0 * 50f64.ln()) / 3.0, (0.15f64.powi(2) + 2.0 * (g + 0.01)) / 3.0);
        assert!(spread(&e[2], m, v) && e[2].sure == Sure::Some && e[2].why.starts_with("1 run here; "), "{:?}", e[2]);
        // (Two own runs and the CPUs' guess: a run's worth of guess, sure enough from its own two.)
        let mac2_runs = ran(&[30, 30]);
        let e = estimate(&rows, &Seen { job: vec![(gh.place.clone(), gh_runs.clone()), (mac2.place.clone(), mac2_runs.clone())], pairs: vec![], waits: vec![], peak_mb: None }, at);
        let carried = 100f64.ln() - 0.5f64.sqrt().ln();
        let (m, v) = ((2.0 * 30f64.ln() + 0.5 * carried) / 2.5, (2.0 * 0.15f64.powi(2) + 0.5 * (g + 0.35f64.powi(2))) / 2.5);
        assert!(spread(&e[3], m, v) && e[3].sure == Sure::Some, "{:?}", e[3]);
        // (Where it only failed: none of its own there, the pair's word instead; and only failures anywhere: no runs yet.)
        let failed = { let mut s = Summary::default(); s.add(false, 1, 0, 1); s };
        let e = estimate(&rows, &seen(Some(failed.clone())), at);
        assert!(spread(&e[2], 50f64.ln(), g + 0.01) && e[2].why.starts_with("from 3 runs on ") && e[2].failed == Some((1, 1)), "{:?}", e[2]);
        // (Five of its own there: enough, the pair's word no longer weighed in.)
        let five = { let mut s = Summary::default(); for _ in 0..5 { s.add(true, 40_000, 0, 1) } s };
        let e = estimate(&rows, &seen(Some(five)), at);
        assert!(e[2].why == "5 runs here" && e[2].run_ms == Some(40_000) && e[2].sure == Sure::High, "{:?}", e[2]);
        let e = estimate(&rows, &Seen { job: vec![(mac.place.clone(), failed)], pairs: vec![], waits: vec![], peak_mb: None }, at);
        assert!(e.iter().all(|e| e.run_ms.is_none() && e.why == "no runs of this job yet"), "{e:?}");
        // (One own run and only the CPUs' guess: not sure.)
        let e = estimate(&rows, &Seen { job: vec![(gh.place.clone(), gh_runs.clone()), (mac2.place.clone(), ran(&[30]))], pairs: vec![], waits: vec![], peak_mb: None }, at);
        assert_eq!(e[3].sure, Sure::Low);
    }

    #[test]
    fn costs_by_each_rule() {
        let at = 1_766_000_000_000;
        assert_eq!(Cost::Free.usd(3_600_000, at), Some(0.0));
        let hour = Cost::PerHour { usd: 0.36, increment_ms: 1000, minimum_ms: 60_000 };
        assert!((hour.usd(30_000, at).unwrap() - 0.006).abs() < 1e-12, "at least a minute");
        assert!((hour.usd(90_500, at).unwrap() - 0.36 * 91.0 / 3600.0).abs() < 1e-12, "by the second");
        assert!((hour.per_minute(at).unwrap() - 0.006).abs() < 1e-12);
        let (v, m) = crate::vendors::of_label("blacksmith-4vcpu-ubuntu-2404").unwrap();
        let svc = Cost::Service(v, m);
        assert_eq!((svc.usd(61_000, at), svc.per_minute(at)), (Some(v.usd(m, 61_000, at)), Some(v.usd_min(m, at))));
    }

    /// A job that what is left of its runner service's free amount covers is free there, its price said all the same: its
    /// time as the service bills it (100 s, two minutes), a minute where none is known. Only a service has a free amount.
    #[test]
    fn a_job_is_free_where_what_is_left_of_the_free_amount_covers_it() {
        let at = 1_797_552_000_000;
        let (v, m) = crate::vendors::of_label("blacksmith-4vcpu-ubuntu-2404").unwrap();
        let on = |cost: Cost, free_min: f64| Row { free_min, ..row("blacksmith", 4, Some("blacksmith"), cost) };
        let ran = |runs: &[u64]| Seen { job: vec![(Place { row: "blacksmith".into(), cpu: 4 }, ran(runs))], pairs: vec![], waits: vec![], peak_mb: None };
        for (runs, left, free) in [(&[100u64][..], 2.0, true), (&[100], 1.9, false), (&[100], -3.0, false), (&[], 1.0, true), (&[], 0.9, false)] {
            let e = &estimate(&[on(Cost::Service(v, m), left)], &ran(runs), at)[0];
            assert_eq!((e.free, e.usd, e.usd_per_minute), (free, (!runs.is_empty()).then(|| v.usd(m, 100_000, at)), Some(v.usd_min(m, at))), "{runs:?} {left}");
            let said = serde_json::to_value(e).unwrap();
            assert_eq!((said.get("free"), said.get("worth")), (free.then(|| serde_json::json!(true)).as_ref(), None), "{said}");
        }
        assert!(!estimate(&[on(Cost::Free, 9.0)], &ran(&[100]), at)[0].free);
        // (Its price as Auto counts it is said where that is not all of it.)
        let half = estimate(&[Row { worth: 0.5, ..on(Cost::Service(v, m), 9.0) }], &ran(&[100]), at);
        assert_eq!(serde_json::to_value(&half[0]).unwrap()["worth"], 0.5);
    }

    /// Its run's next jobs, queued 1, 2 and 4 minutes from now, while the job would take 3 minutes on the computer: with
    /// room for one more after it, the second waits a minute; the one after it ends does not count.
    #[test]
    fn a_busy_computers_price_is_the_waiting_it_makes_for_its_runs_next_jobs() {
        let mut room = 1;
        let mut takes = || if room > 0 { room -= 1; true } else { false };
        assert_eq!(busy_minutes(180_000.0, &[60_000.0, 120_000.0, 240_000.0], &mut takes), 1.0);
        assert_eq!(busy_minutes(180_000.0, &[-30_000.0], || false), 3.0);
        assert_eq!(busy_minutes(180_000.0, &[], || false), 0.0);
    }

    #[test]
    fn auto_weighs_money_against_minutes_at_their_price() {
        let e = |row: &str, usd: Option<f64>, run: Option<u64>, high: Option<u64>, start: Option<u64>| Estimate {
            row: row.into(), name: row.to_uppercase(), cpu: 4, run_ms: run, low_ms: None, high_ms: high, start_ms: start, usd, usd_per_minute: None, free: false,
            fits: Some(true), needs_gb: None, failed: None, sure: Sure::Some, why: String::new(), worth: 1.0, busy_usd: 0.0 };
        // Free and slow, against 2 minutes sooner for 3 cents.
        let (slow, fast) = (e("github", Some(0.0), Some(300_000), None, Some(5_000)), e("blacksmith", Some(0.03), Some(180_000), None, Some(1_000)));
        assert!((in_all(&slow, 0.05, 0).unwrap() - 0.05 * 305.0 / 60.0).abs() < 1e-12);
        let rows = ["github".to_string(), "blacksmith".to_string(), "mac".to_string()];
        let (order, why) = ranked(&rows, &[slow.clone(), fast.clone()], 0.05, &Pace::default());
        assert_eq!(order, [1, 0, 2]);
        assert_eq!(why.as_deref(), Some("Auto: BLACKSMITH · 4 CPU (3m 01s, $0.03) before GITHUB · 4 CPU (5m 05s, free), $0.07 more in all at $0.05 a minute"));
        // (Within its free minutes: free, its price counted for nothing.)
        let covered = Estimate { free: true, worth: 0.0, ..fast.clone() };
        assert_eq!(ranked(&rows, &[slow.clone(), covered], 0.05, &Pace::default()).1.as_deref(), Some("Auto: BLACKSMITH · 4 CPU (3m 01s, free) before GITHUB · 4 CPU (5m 05s, free), $0.10 more in all at $0.05 a minute"));
        // (At a cent a minute, free wins; at nothing, the cheapest.)
        assert_eq!(ranked(&rows, &[slow.clone(), fast.clone()], 0.01, &Pace::default()).0, [0, 1, 2]);
        assert_eq!(ranked(&rows, &[slow.clone(), fast.clone()], 0.0, &Pace::default()).0, [0, 1, 2]);
        // The slow runs count: an 80th percentile past the median, and failures run again.
        let spread = e("x", Some(0.0), Some(60_000), Some(120_000), None);
        assert!((in_all(&spread, 1.0, 0).unwrap() - 2f64.powf(P80)).abs() < 1e-9);
        let failing = Estimate { failed: Some((1, 4)), ..e("x", Some(0.1), Some(60_000), None, None) };
        // A busy computer: free, but its room taken makes the run's next job wait; its price counts, and is said.
        // (Idle, it comes first; busy, after GitHub's slower free machine.)
        let mac = |busy: f64| Estimate { busy_usd: busy, ..e("mac", Some(0.0), Some(180_000), None, None) };
        assert!((in_all(&mac(0.25), 0.05, 0).unwrap() - (0.15 + 0.25)).abs() < 1e-12);
        assert_eq!(ranked(&rows, &[slow.clone(), fast.clone(), mac(0.0)], 0.05, &Pace::default()).0, [2, 1, 0]);
        assert_eq!(ranked(&rows, &[slow.clone(), fast.clone(), mac(0.25)], 0.05, &Pace::default()).0, [1, 0, 2]);
        let (order, why) = ranked(&rows, &[slow.clone(), fast.clone(), mac(0.01)], 0.05, &Pace::default());
        assert_eq!((order, why.as_deref()), (vec![2, 1, 0], Some("Auto: MAC · 4 CPU (3m 00s, free, busy: $0.01 of its run's waiting) before BLACKSMITH · 4 CPU (3m 01s, $0.03), $0.02 more in all at $0.05 a minute")));
        assert!((in_all(&failing, 0.0, 0).unwrap() - 0.125).abs() < 1e-12);
        // Unknown: no price, no time, or memory that would not fit; with fewer than two known, the order as it is.
        assert_eq!(in_all(&e("x", None, Some(1), None, None), 1.0, 0), None);
        assert_eq!(in_all(&e("x", Some(0.0), None, None, None), 1.0, 0), None);
        assert_eq!(in_all(&Estimate { fits: Some(false), ..slow.clone() }, 1.0, 0), None);
        assert_eq!(ranked(&rows, &[fast.clone()], 0.05, &Pace::default()), (vec![0, 1, 2], None));
        assert_eq!(ranked(&rows, &[], 0.05, &Pace::default()), (vec![0, 1, 2], None));
        // A workflow's shape: build and lint at once, test after build, and two shards of e2e beside them. The run's
        // end is e2e-1's: test has 2 minutes, build its own 2 and test's 5 less; e2e-2 a minute; lint (test queued past
        // its end, taken to follow it) none; e2e-1 none, ending it.
        let mut s = Shape::default();
        for _ in 0..3 {
            s.add("build", 0, 120_000, 1); s.add("lint", 0, 60_000, 1); s.add("test", 120_000, 300_000, 1);
            s.add("e2e-1", 0, 540_000, 1); s.add("e2e-2", 0, 480_000, 1);
        }
        assert_eq!(s.budget("test"), Some(Pace { ms: 420_000, job: "e2e-1".into() }));
        assert_eq!(s.budget("build"), Some(Pace { ms: 240_000, job: "e2e-1".into() }));
        assert_eq!(s.budget("e2e-2"), Some(Pace { ms: 540_000, job: "e2e-1".into() }));
        assert_eq!(s.budget("lint"), Some(Pace { ms: 180_000, job: "e2e-1".into() }));
        assert_eq!(s.budget("e2e-1"), Some(Pace { ms: 480_000, job: "e2e-2".into() }));
        assert_eq!((Shape { jobs: [("a".to_string(), Part { offset_ms: 0.0, took_ms: 1.0, n: 1, last_ms: 1 })].into() }.budget("a"), s.budget("nope")), (Some(Pace::default()), None));
        // (Past the window, a twentieth of the way; a job not seen in 30 days, gone.)
        let mut w = Shape::default();
        for _ in 0..30 { w.add("a", 0, 100, 1) }
        w.add("a", 0, 2100, 2);
        assert_eq!(w.jobs["a"].took_ms, 200.0);
        w.add("b", 0, 1, KEPT_MS + 1);
        assert_eq!(w.jobs.keys().collect::<Vec<_>>(), ["a", "b"]);
        w.add("b", 0, 1, KEPT_MS + 2);
        assert_eq!(w.jobs.keys().collect::<Vec<_>>(), ["b"]);
        // What Auto would have done with a job that ran on GitHub's row: Blacksmith, 2 minutes sooner for 3 cents more
        // (free minutes worth half: 1.5); with nothing known of another row, or of its own, nothing said.
        assert_eq!(would("github", &[slow.clone(), fast.clone()], 0.0), Some((false, 0.0, 0.0)));
        // (Another row costing all the same: it stays where it is.)
        assert_eq!(would("github", &[slow.clone(), Estimate { row: "twin".into(), ..slow.clone() }], 0.05), Some((false, 0.0, 0.0)));
        let (moved, usd, sooner) = would("github", &[slow.clone(), Estimate { worth: 0.5, ..fast.clone() }], 0.05).unwrap();
        assert!(moved && (usd + 0.015).abs() < 1e-12 && (sooner - (305.0 - 181.0) / 60.0).abs() < 1e-12);
        assert_eq!((would("nope", &[slow.clone()], 0.05), would("github", &[Estimate { usd: None, ..slow.clone() }], 0.05)), (None, None));
        // (A row whose own is not known is not weighed.)
        assert_eq!(would("github", &[slow.clone(), Estimate { usd: None, row: "unknown".into(), ..fast.clone() }], 0.05), Some((false, 0.0, 0.0)));
        assert_eq!(predicted(&["github".into(), "unknown".into()], &[slow.clone(), Estimate { run_ms: None, row: "unknown".into(), ..fast.clone() }]).len(), 1);
        // Its estimates checked: a miss is more than half off either way; past ten, each moves the share a tenth.
        let mut m = Misses::default();
        for (p, took) in [(100, 151), (100, 49), (100, 150), (100, 50)] { m.add(p, took) }
        assert_eq!((m.n, m.share, m.untrusted()), (4, 0.5, false));
        m.add(100, 200);
        assert!(m.untrusted() && (m.share - 0.6).abs() < 1e-12);
        for _ in 0..10 { m.add(100, 100) }
        let s = m.share;
        m.add(100, 0);
        assert!((m.share - (s + (1.0 - s) / 10.0)).abs() < 1e-12 && !Misses { n: 3, share: 1.0 }.untrusted());
        // Free minutes this month's pace leaves: its price worth a part of itself.
        assert!((in_all(&Estimate { worth: 0.5, ..fast.clone() }, 0.0, 0).unwrap() - 0.015).abs() < 1e-12);
        // Its run waits 6 minutes for another job anyway: either ends in time, so the free one.
        let pace = Pace { ms: 360_000, job: "test".into() };
        assert_eq!(in_all(&fast, 0.05, pace.ms), Some(0.03));
        let (order, why) = ranked(&rows, &[slow.clone(), fast.clone()], 0.05, &pace);
        assert_eq!((order, why.as_deref()), (vec![0, 1, 2], Some("Auto: GITHUB · 4 CPU (5m 05s, free) before BLACKSMITH · 4 CPU (3m 01s, $0.03), $0.03 more in all at $0.05 a minute; its run waits 6m 00s for test anyway")));
        // (Four minutes: the slow one a minute late, at 5 cents; the fast one in time, at 3.)
        assert_eq!(ranked(&rows, &[slow.clone(), fast.clone()], 0.05, &Pace { ms: 240_000, job: "test".into() }).0, [1, 0, 2]);
        assert_eq!((money(0.0), money(0.004), minutes(59_400), minutes(61_000)), ("$0.00".into(), "$0.004".into(), "59 s".into(), "1m 01s".into()));
        assert_eq!(minutes(59_600), "1m 00s");
    }
}
