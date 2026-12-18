//! Provider files (`providers/<id>/provider.json`, with the provider's logo beside it, and `providers/currencies.json`):
//! read, checked and written out as Rust by Core's build script (which takes this file in with `#[path]`), and by the
//! tests. Uses serde and serde_json alone: the build script has nothing else.
//!
//! Everything about a provider that can change is dated rows, each written once: a price, a billing rule, a free
//! amount, a limit holds from its `from` day until its `until` (or a later row's). A mistake is put right in place;
//! git keeps what was there.

use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

/// The runner services listed first, in this order (as the dashboard has always shown them); others after, by id.
pub const LISTED: [&str; 7] = ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto", "avrea"];

pub const KINDS: [&str; 3] = ["runner-service", "cloud", "code-host"];
pub const SPEND_CAPS: [&str; 3] = ["provider-stops", "provider-budget", "superci-counts"];
pub const OSES: [&str; 3] = ["linux", "windows", "macos"];
pub const ARCHES: [&str; 2] = ["x64", "arm64"];
pub const IMAGES: [&str; 3] = ["ubuntu22", "ubuntu24", "ubuntu26"];
/// What a price is counted by: a machine's time; the provider's own unit (GitLab's compute minutes, by each machine's
/// `units_per_minute`); vCPUs, physical cores (Modal's: one CPU a job sees, two vCPUs as Modal bills them; see `CpuUnit`), memory (GB or GiB), disk, GPUs or public IPv4 addresses over time; data sent.
pub const METERS: [&str; 10] = ["machine", "unit", "cpu", "core", "memory_gb", "memory_gib", "disk_gb", "gpu", "ipv4", "data_sent_gb"];
/// Each what of a meter a price is for: once (a GB sent), or a second, minute, hour or month of it.
pub const PERS: [&str; 5] = ["each", "second", "minute", "hour", "month"];
pub const FREE_KINDS: [&str; 7] = ["none", "minutes", "plan_minutes", "plan_credit", "credit", "trial", "included"];
pub const RESETS: [&str; 3] = ["month", "billing-cycle", "never"];
pub const HOLDERS: [&str; 2] = ["organization", "account"];
pub const BASES: [&str; 3] = ["stated", "assumed", "measured"];
pub const SCOPES: [&str; 2] = ["job", "machine"];
pub const CAPACITIES: [&str; 2] = ["spot", "on-demand"];
pub const REPOS: [&str; 2] = ["public", "private"];

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct File {
    /// The schema editors check it with (`../schema.json`).
    #[serde(default, rename = "$schema")] pub schema: Option<String>,
    pub id: String,
    pub name: String,
    #[serde(rename = "type")] pub kind: String,
    pub website: String,
    #[serde(default)] pub notes: Option<String>,
    /// `coming`: not one SuperCI can use yet. It is listed (the dashboard's "Soon" rows, the site's upcoming
    /// providers), with what SuperCI will do there (`coming`), and its facts are kept here as for any other; SuperCI
    /// never sends it a job, prices one, or counts it (it is not built into the program's tables).
    #[serde(default)] pub status: Option<String>,
    #[serde(default)] pub coming: Option<Coming>,
    /// Its GitHub App's slug (`github.com/apps/<slug>`), as the provider's own page links it: SuperCI checks it is
    /// installed before sending jobs, and links it.
    #[serde(default)] pub github_app: Option<String>,
    /// Whether a job of a run from a computer can be carried there (a runner service).
    #[serde(default)] pub runs_from_a_computer: bool,
    /// What keeps use past the free amount from costing: the provider stops, a budget set there, or SuperCI counting.
    #[serde(default)] pub spend_cap: Option<String>,
    #[serde(default)] pub regions: Vec<Region>,
    /// Where each row was read, by an id rows name.
    #[serde(default)] pub sources: BTreeMap<String, Source>,
    #[serde(default)] pub offerings: Vec<Offering>,
    #[serde(default)] pub prices: Vec<Price>,
    #[serde(default)] pub billing: Vec<Billing>,
    #[serde(default)] pub free: Vec<Free>,
    #[serde(default)] pub limits: Vec<Limits>,
    /// What a unit of a CPU meter is, for a cloud priced by them (see `CpuUnit`).
    #[serde(default)] pub cpu_units: Vec<CpuUnit>,
    /// What a cloud's machine families' processors are, for those it picks among by name (AWS's `c7i`, `m8a`).
    #[serde(default)] pub families: Vec<Family>,
}

/// What SuperCI will do at a provider that is coming, each a short line (the dashboard's): its runners (jobs on its
/// machines), a control plane there, or the CI's own runners for a code host.
#[derive(Deserialize, Debug, Default, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Coming {
    #[serde(default)] pub runners: Option<String>,
    #[serde(default)] pub control_plane: Option<String>,
    #[serde(default)] pub code_host: Option<String>,
}

impl File {
    /// Not one SuperCI can use yet (see `status`).
    pub fn is_coming(&self) -> bool { self.status.as_deref() == Some("coming") }
}

/// What one unit of a CPU meter (Modal's `core`, Cloudflare's `cpu`) is: the CPUs a job sees for it (SuperCI's `cpu`,
/// as `nproc` says, the same everywhere), at least `min_cpus` whatever is asked; what the provider calls it in vCPUs;
/// the threads a physical core gives a job. Read from the provider, or measured (a source that is a job's run).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct CpuUnit {
    pub meter: String,
    pub cpus: f64,
    #[serde(default)] pub min_cpus: Option<u32>,
    #[serde(default)] pub vcpus: Option<f64>,
    #[serde(default)] pub threads_per_core: Option<u32>,
    #[serde(default, rename = "where")] pub at: Where,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

/// A machine family's processor, where known: threads per physical core (1: each CPU a whole core; 2: pairs of
/// hyperthreads), and its model.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Family {
    pub family: String,
    pub threads_per_core: u32,
    #[serde(default)] pub model: Option<String>,
    pub source: String,
}

/// What a machine's processor is, where known: its model, and threads per physical core (1: each CPU a whole core;
/// 2: pairs of hyperthreads).
#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Processor {
    #[serde(default)] pub model: Option<String>,
    #[serde(default)] pub threads_per_core: Option<u32>,
    /// Where it was read or measured, when not the offering's own source.
    #[serde(default)] pub source: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Region { pub id: String, pub name: String, #[serde(default)] pub country: Option<String> }

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Source { pub url: String, pub read_on: String, #[serde(default)] pub quote: Option<String> }

/// A number of CPUs: one, a few to choose from, or a range by a step.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
pub enum Amount { One(u32), Choices { choices: Vec<u32> }, Range { min: u32, max: u32, step: u32 } }

/// GB of memory a CPU: one ratio, or any between two.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
pub enum PerCpu { One(f64), Between { min: f64, max: f64 } }

/// How many of the provider's units (free minutes, compute minutes) a minute uses: a number, or so many a CPU.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
pub enum Units { One(f64), PerCpu { per_cpu: f64 } }

#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    #[serde(default)] pub nested_virt: Option<bool>,
    #[serde(default)] pub docker: Option<bool>,
    #[serde(default)] pub sudo: Option<bool>,
    #[serde(default)] pub ipv6: Option<bool>,
    #[serde(default)] pub fixed_outbound_address: Option<bool>,
    #[serde(default)] pub macos: Option<String>,
    #[serde(default)] pub xcode: Vec<String>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Size { pub cpu: u32, pub ram_gb: u32 }

/// A machine it offers: one size by its label, or sizes to choose from (a label with `{cpu}` and `{ram_gb}` in it, or
/// none: GitHub's larger runners are named by their owners).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Offering {
    pub id: String,
    #[serde(default)] pub label: Option<String>,
    #[serde(default)] pub aliases: Vec<String>,
    pub os: String,
    pub arch: String,
    #[serde(default)] pub image: Option<String>,
    pub cpu: Amount,
    #[serde(default)] pub ram_gb: Option<u32>,
    #[serde(default)] pub ram_gb_per_cpu: Option<PerCpu>,
    #[serde(default)] pub disk_gb: Option<u32>,
    #[serde(default)] pub gpu: Option<String>,
    #[serde(default)] pub units_per_minute: Option<Units>,
    #[serde(default)] pub capabilities: Capabilities,
    /// Its processor, where known.
    #[serde(default)] pub processor: Processor,
    /// The machine the same label is in a public repository, when bigger (GitHub's Linux labels).
    #[serde(default)] pub in_public_repos: Option<Size>,
    /// A job goes there only by naming its label: SuperCI never picks it for a size asked (machines newly listed
    /// start so, until routing chooses among them).
    #[serde(default)] pub by_label_only: bool,
    /// Where it was read (one of the file's sources).
    #[serde(default)] pub source: Option<String>,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    #[serde(default)] pub notes: Option<String>,
}

/// What a row is for: an offering (or the offerings of an OS, arch, size), a region, a plan, public or private
/// repositories, a GPU, a product (Modal's sandboxes or functions), accounts made from or before a day. All it names
/// must hold; a row naming more wins over one naming less.
#[derive(Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Where {
    #[serde(default)] pub offering: Option<String>,
    #[serde(default)] pub os: Option<String>,
    #[serde(default)] pub arch: Option<String>,
    #[serde(default)] pub cpu: Option<u32>,
    #[serde(default)] pub region: Option<String>,
    #[serde(default)] pub plan: Option<String>,
    #[serde(default)] pub repos: Option<String>,
    #[serde(default)] pub gpu: Option<String>,
    #[serde(default)] pub product: Option<String>,
    /// Spot or on-demand capacity (a cloud's machines).
    #[serde(default)] pub capacity: Option<String>,
    #[serde(default)] pub accounts_from: Option<String>,
    #[serde(default)] pub accounts_before: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Price {
    #[serde(default, rename = "where")] pub at: Where,
    pub meter: String,
    pub per: String,
    /// The price, a decimal in its currency (USD unless it says).
    #[serde(default)] pub amount: Option<String>,
    #[serde(default)] pub currency: Option<String>,
    /// Instead of an amount: read when needed from the provider (`aws-spot`, `aws-pricing`).
    #[serde(default)] pub live: Option<String>,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

/// How time is rounded before it is billed: up to whole increments, at least the minimum, the first `grace_seconds`
/// past an increment not counted; per job or per machine; whether boot, waiting and cancelled jobs are billed.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Billing {
    #[serde(default, rename = "where")] pub at: Where,
    #[serde(default)] pub meter: Option<String>,
    pub increment_seconds: f64,
    #[serde(default)] pub minimum_seconds: f64,
    #[serde(default)] pub grace_seconds: f64,
    #[serde(default)] pub scope: Option<String>,
    #[serde(default)] pub boot_billed: Option<bool>,
    #[serde(default)] pub waiting_billed: Option<bool>,
    #[serde(default)] pub cancelled_billed: Option<bool>,
    /// The provider says so (`stated`), SuperCI assumes it (whole minutes, the most any bills), or a bill showed it.
    pub basis: String,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Included { pub meter: String, pub per: String, pub amount: String }

/// A free amount: none, minutes, minutes by plan, credit, a trial, or usage included (Cloudflare's CPU, memory, disk).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Free {
    pub kind: String,
    #[serde(default)] pub minutes: Option<u32>,
    #[serde(default)] pub minutes_by_plan: Option<BTreeMap<String, u32>>,
    /// Dollars of usage by plan (GitHub's included usage).
    #[serde(default)] pub credit_usd_by_plan: Option<BTreeMap<String, String>>,
    #[serde(default)] pub credit_usd: Option<String>,
    #[serde(default)] pub trial_days: Option<u32>,
    #[serde(default)] pub included: Vec<Included>,
    #[serde(default)] pub resets: Option<String>,
    #[serde(default)] pub per: Option<String>,
    /// The offerings it is for (none named: all).
    #[serde(default)] pub offerings: Vec<String>,
    #[serde(default, rename = "where")] pub at: Where,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default)] pub longest_job_minutes: Option<u32>,
    #[serde(default)] pub concurrent_jobs: Option<u32>,
    #[serde(default)] pub concurrent_cpus: Option<u32>,
    #[serde(default, rename = "where")] pub at: Where,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

/// `providers/currencies.json`: what a unit of each currency is in US dollars, from a day on.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Currencies {
    #[serde(default, rename = "$schema")] pub schema: Option<String>,
    pub currencies: BTreeMap<String, Vec<Rate>>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rate { pub usd: String, pub from: String, #[serde(default)] pub until: Option<String>, pub source: String }

/// A provider's folder as found: its name, its provider.json, and its logo's file name (`logo.svg` or `logo.png`).
#[derive(Debug, Clone, PartialEq)]
pub struct Folder { pub name: String, pub json: String, pub logo: Option<String> }

/// A decimal amount in billionths ("0.0035" → 3,500,000): money in nano-dollars, exactly.
pub fn nano(s: &str) -> Result<u64, String> {
    let bad = || format!("{s:?} is not a decimal amount (digits, at most nine after the point)");
    let (whole, part) = s.split_once('.').unwrap_or((s, ""));
    let digits = |d: &str| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || (s.contains('.') && !digits(part)) || part.len() > 9 { return Err(bad()) }
    let whole: u64 = whole.parse().map_err(|_| bad())?;
    // (Nine digits or fewer: always a number.)
    let part: u64 = format!("{part:0<9}").parse().unwrap_or(0);
    whole.checked_mul(1_000_000_000).and_then(|w| w.checked_add(part)).ok_or_else(bad)
}

/// A day ("2026-12-18") as milliseconds since 1970 (its start, UTC).
pub fn day_ms(day: &str) -> Result<u64, String> {
    let bad = || format!("{day:?} is not a day (YYYY-MM-DD)");
    let p: Vec<&str> = day.split('-').collect();
    if p.len() != 3 || p[0].len() != 4 || p[1].len() != 2 || p[2].len() != 2 { return Err(bad()) }
    let n = |s: &str| s.parse::<i64>().map_err(|_| bad());
    let (y, m, d) = (n(p[0])?, n(p[1])?, n(p[2])?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1970 { return Err(bad()) }
    // (Days from 1970-01-01: Howard Hinnant's days_from_civil.)
    let y = if m <= 2 { y - 1 } else { y };
    let era = y / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Ok(((era * 146_097 + doe - 719_468) * 86_400_000) as u64)
}

/// Seconds as whole milliseconds (Cloudflare bills by 10 ms).
pub fn seconds_ms(s: f64) -> u64 { (s * 1000.0).round() as u64 }

fn one_of(what: &str, x: &str, of: &[&str]) -> Result<(), String> {
    if of.contains(&x) { Ok(()) } else { Err(format!("{what} {x:?} is none of {}", of.join(", "))) }
}

/// The CPUs an offering may have, fewest first.
pub fn cpus(a: &Amount) -> Vec<u32> {
    match a {
        Amount::One(n) => vec![*n],
        Amount::Choices { choices } => choices.clone(),
        Amount::Range { min, max, step } => (*min..=*max).step_by((*step).max(1) as usize).collect(),
    }
}

/// The days a row holds, checked: from a day, until a later one.
fn days(from: &str, until: &Option<String>) -> Result<(u64, Option<u64>), String> {
    let from_ms = day_ms(from)?;
    let until_ms = until.as_deref().map(day_ms).transpose()?;
    if until_ms.is_some_and(|u| u <= from_ms) { return Err(format!("until {} is not after from {from}", until.as_deref().unwrap_or_default())) }
    Ok((from_ms, until_ms))
}

/// A provider file read and checked against its own rules (`check_all` checks them together). `currencies`: the codes
/// a price may be in besides USD.
pub fn read(folder: &Folder, currencies: &BTreeSet<String>) -> Result<File, String> {
    let name = &folder.name;
    let f: File = serde_json::from_str(&folder.json).map_err(|e| format!("{name}: {e}"))?;
    let at = |what: String| format!("{name}: {what}");
    if &f.id != name { return Err(at(format!("its id is {:?}: its folder is named by it", f.id))) }
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.');
    if !word(&f.id) { return Err(at("an id is lowercase letters, digits, . and -".into())) }
    one_of("type", &f.kind, &KINDS).map_err(at)?;
    if !f.website.starts_with("https://") { return Err(at("its website is an https address".into())) }
    if let Some(c) = &f.spend_cap { one_of("spend_cap", c, &SPEND_CAPS).map_err(at)?; }
    if let Some(s) = &f.status { one_of("status", s, &["coming"]).map_err(at)?; }
    let coming = f.is_coming();
    match &f.coming {
        _ if !coming && f.coming.is_some() => return Err(at("coming says what SuperCI will do at a provider whose status is coming".into())),
        Some(c) if [&c.runners, &c.control_plane, &c.code_host].iter().any(|x| x.as_deref().is_some_and(|x| x.is_empty() || x.len() > 80)) => return Err(at("each of coming's lines is short (1 to 80 letters)".into())),
        Some(Coming { runners: None, control_plane: None, code_host: None }) | None if coming => return Err(at("a provider that is coming says what SuperCI will do there (coming: runners, control_plane or code_host)".into())),
        _ => {}
    }
    let service = f.kind == "runner-service";
    if service && !coming && (f.spend_cap.is_none() || f.offerings.is_empty() || (f.github_app.is_none() && f.id != "github")) {
        return Err(at("a runner service says its github_app, spend_cap and offerings".into()))
    }
    if f.github_app.as_deref().is_some_and(|a| !word(a)) { return Err(at("github_app is the App's slug, as in github.com/apps/<slug>".into())) }
    if f.sources.is_empty() && !(coming && f.offerings.is_empty() && f.prices.is_empty() && f.billing.is_empty()) { return Err(at("it names its sources".into())) }
    for (id, s) in &f.sources {
        if !word(id) || !s.url.starts_with("https://") { return Err(at(format!("source {id:?}: an id of lowercase letters, digits and -, and an https address"))) }
        day_ms(&s.read_on).map_err(|e| at(format!("source {id}: {e}")))?;
    }
    let mut used = BTreeSet::new();
    let mut source = |s: &str| -> Result<(), String> { if f.sources.contains_key(s) { used.insert(s.to_string()); Ok(()) } else { Err(format!("source {s:?} is none of its sources")) } };
    let regions: BTreeSet<&str> = f.regions.iter().map(|r| r.id.as_str()).collect();
    if regions.len() != f.regions.len() { return Err(at("a region is named twice".into())) }
    // Offerings.
    let mut ids = BTreeSet::new();
    for o in &f.offerings {
        let on = |e: String| at(format!("offering {}: {e}", o.id));
        if !word(&o.id) || !ids.insert(o.id.clone()) { return Err(on("an id of its own, of lowercase letters, digits, . and -".into())) }
        one_of("os", &o.os, &OSES).map_err(on)?;
        one_of("arch", &o.arch, &ARCHES).map_err(on)?;
        // (GitHub's runner image, by its Ubuntu: a runner service's Linux machines have it.)
        match (&o.image, o.os == "linux") {
            (Some(i), true) => one_of("image", i, &IMAGES).map_err(on)?,
            (None, true) if !service => {}
            (None, false) => {}
            _ => return Err(on("an image for a runner service's Linux machines, none for others".into())),
        }
        if let Some(s) = &o.source { source(s).map_err(on)?; }
        let fixed = matches!(o.cpu, Amount::One(_));
        let ok = match &o.cpu {
            Amount::One(n) => *n > 0,
            Amount::Choices { choices } => !choices.is_empty() && choices[0] > 0 && choices.windows(2).all(|w| w[0] < w[1]),
            Amount::Range { min, max, step } => *min > 0 && min <= max && *step > 0,
        };
        if !ok { return Err(on("cpu is a number, choices (fewest first) or a range (min, max, step)".into())) }
        let ram_ok = match (fixed, o.ram_gb, o.ram_gb_per_cpu) {
            (true, Some(gb), None) => gb > 0,
            (false, None, Some(PerCpu::One(r))) => r > 0.0,
            (false, None, Some(PerCpu::Between { min, max })) => min > 0.0 && min <= max,
            _ => false,
        };
        if !ram_ok { return Err(on("one size has ram_gb; sizes to choose from have ram_gb_per_cpu".into())) }
        match (&o.label, fixed) {
            (Some(l), true) if !l.is_empty() && !l.contains('{') => {}
            (Some(l), false) if l.contains("{cpu}") => {}
            (None, _) if !service || f.id == "github" => {}
            _ => return Err(on("one size has a plain label; sizes to choose from one with {cpu} in it (or none, where their owners name them)".into())),
        }
        if o.in_public_repos.is_some() && !fixed { return Err(on("in_public_repos is for one size".into())) }
        if matches!(o.units_per_minute, Some(Units::One(u)) | Some(Units::PerCpu { per_cpu: u }) if u < 0.0) { return Err(on("units_per_minute is not less than none".into())) }
        days(&o.from, &o.until).map_err(on)?;
    }
    let labels: Vec<&String> = f.offerings.iter().flat_map(|o| o.label.iter().chain(o.aliases.iter())).collect();
    if labels.iter().collect::<BTreeSet<_>>().len() != labels.len() { return Err(at("a label or alias is named twice".into())) }
    let check_where = |w: &Where| -> Result<(), String> {
        if let Some(o) = &w.offering { if !ids.contains(o) { return Err(format!("where: offering {o:?} is none of its offerings")) } }
        if let Some(x) = &w.os { one_of("where: os", x, &OSES)? }
        if let Some(x) = &w.arch { one_of("where: arch", x, &ARCHES)? }
        if let Some(x) = &w.repos { one_of("where: repos", x, &REPOS)? }
        if let Some(x) = &w.capacity { one_of("where: capacity", x, &CAPACITIES)? }
        if let Some(r) = &w.region { if !regions.contains(r.as_str()) { return Err(format!("where: region {r:?} is none of its regions")) } }
        for d in [&w.accounts_from, &w.accounts_before].into_iter().flatten() { day_ms(d)?; }
        Ok(())
    };
    // Prices.
    let mut seen = BTreeSet::new();
    for p in &f.prices {
        let on = |e: String| at(format!("a {} price from {}: {e}", p.meter, p.from));
        one_of("meter", &p.meter, &METERS).map_err(on)?;
        one_of("per", &p.per, &PERS).map_err(on)?;
        check_where(&p.at).map_err(on)?;
        source(&p.source).map_err(on)?;
        let (from, _) = days(&p.from, &p.until).map_err(on)?;
        match (&p.amount, &p.live) {
            // (Live with an amount: the amount when it cannot be read.)
            (Some(a), _) => { nano(a).map_err(on)?; }
            (None, Some(_)) => {}
            (None, None) => return Err(on("an amount, or live: where it is read when needed".into())),
        }
        if let Some(c) = &p.currency { if c != "USD" && !currencies.contains(c) { return Err(on(format!("currency {c} has no rate in currencies.json"))) } }
        if !seen.insert((format!("{:?}", p.at), p.meter.clone(), p.per.clone(), from)) { return Err(on("another row for the same from the same day".into())) }
    }
    // Every offering, at each of its sizes, has a price: its machine's, or the provider's unit's.
    for o in &f.offerings {
        for cpu in cpus(&o.cpu) {
            let fits = |w: &Where| w.offering.as_ref().is_none_or(|x| x == &o.id) && w.os.as_ref().is_none_or(|x| x == &o.os) && w.arch.as_ref().is_none_or(|x| x == &o.arch) && w.cpu.is_none_or(|x| x == cpu);
            if !f.prices.iter().any(|p| (p.meter == "machine" || p.meter == "unit") && fits(&p.at)) { return Err(at(format!("offering {} has no price at {cpu} CPUs", o.id))) }
        }
    }
    // Billing: a rule for all, at least.
    if !f.billing.iter().any(|b| b.meter.is_none() && b.at == Where::default()) && !(coming && f.prices.is_empty()) { return Err(at("a billing row for all its meters, with no where".into())) }
    for b in &f.billing {
        let on = |e: String| at(format!("billing from {}: {e}", b.from));
        if let Some(m) = &b.meter { one_of("meter", m, &METERS).map_err(on)?; }
        if let Some(s) = &b.scope { one_of("scope", s, &SCOPES).map_err(on)?; }
        one_of("basis", &b.basis, &BASES).map_err(on)?;
        if seconds_ms(b.increment_seconds) == 0 || b.minimum_seconds < 0.0 || b.grace_seconds < 0.0 { return Err(on("an increment of at least a millisecond; minimum and grace not below none".into())) }
        check_where(&b.at).map_err(on)?;
        source(&b.source).map_err(on)?;
        days(&b.from, &b.until).map_err(on)?;
    }
    for x in &f.free {
        let on = |e: String| at(format!("free from {}: {e}", x.from));
        one_of("kind", &x.kind, &FREE_KINDS).map_err(on)?;
        let whole = match x.kind.as_str() {
            "minutes" => x.minutes.is_some(),
            "plan_minutes" => x.minutes_by_plan.as_ref().is_some_and(|p| !p.is_empty()),
            "plan_credit" => match &x.credit_usd_by_plan { Some(p) if !p.is_empty() => { for v in p.values() { nano(v).map_err(on)?; } true } _ => false },
            "credit" => x.credit_usd.as_deref().map(nano).transpose().map_err(on)?.is_some(),
            "trial" => x.trial_days.is_some(),
            "included" => !x.included.is_empty(),
            _ => true,
        };
        if !whole { return Err(on(format!("a {} amount says how much", x.kind))) }
        for i in &x.included { one_of("meter", &i.meter, &METERS).map_err(on)?; one_of("per", &i.per, &PERS).map_err(on)?; nano(&i.amount).map_err(on)?; }
        if let Some(r) = &x.resets { one_of("resets", r, &RESETS).map_err(on)?; }
        if let Some(p) = &x.per { one_of("per", p, &HOLDERS).map_err(on)?; }
        if let Some(o) = x.offerings.iter().find(|o| !ids.contains(*o)) { return Err(on(format!("offering {o:?} is none of its offerings"))) }
        check_where(&x.at).map_err(on)?;
        source(&x.source).map_err(on)?;
        days(&x.from, &x.until).map_err(on)?;
    }
    for l in &f.limits {
        let on = |e: String| at(format!("limits from {}: {e}", l.from));
        check_where(&l.at).map_err(on)?;
        source(&l.source).map_err(on)?;
        days(&l.from, &l.until).map_err(on)?;
    }
    for u in &f.cpu_units {
        let on = |e: String| at(format!("cpu_units from {}: {e}", u.from));
        if !["cpu", "core"].contains(&u.meter.as_str()) { return Err(on("meter is cpu or core".into())) }
        let pos = |x: f64| x > 0.0 && x.is_finite();
        if !pos(u.cpus) || u.vcpus.is_some_and(|v| !pos(v)) || u.min_cpus == Some(0) || u.threads_per_core == Some(0) { return Err(on("cpus, vcpus, min_cpus and threads_per_core are above 0".into())) }
        check_where(&u.at).map_err(on)?;
        source(&u.source).map_err(on)?;
        days(&u.from, &u.until).map_err(on)?;
    }
    let mut seen = std::collections::BTreeSet::new();
    for x in &f.families {
        let on = |e: String| at(format!("family {}: {e}", x.family));
        if x.family.is_empty() || !x.family.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) { return Err(on("a family is lowercase letters and digits".into())) }
        if !seen.insert(&x.family) { return Err(on("named twice".into())) }
        if x.threads_per_core == 0 { return Err(on("threads_per_core is above 0".into())) }
        source(&x.source).map_err(on)?;
    }
    for o in &f.offerings {
        if o.processor.threads_per_core == Some(0) { return Err(at(format!("offering {}: threads_per_core is above 0", o.id))) }
        if let Some(s) = &o.processor.source { source(s).map_err(|e| at(format!("offering {}: {e}", o.id)))?; }
    }
    if service && !coming && !f.limits.iter().any(|l| l.longest_job_minutes.is_some()) { return Err(at("a runner service says its longest_job_minutes in limits".into())) }
    if let Some(s) = f.sources.keys().find(|s| !used.contains(*s)) { return Err(at(format!("source {s:?} is named by no row"))) }
    match folder.logo.as_deref() { Some("logo.svg") | Some("logo.png") => {} l => return Err(at(format!("{}: its logo is logo.svg or logo.png beside it", l.unwrap_or("no logo")))) }
    Ok(f)
}

/// The currencies file read and checked.
pub fn read_currencies(text: &str) -> Result<Currencies, String> {
    let c: Currencies = serde_json::from_str(text).map_err(|e| format!("currencies.json: {e}"))?;
    for (code, rates) in &c.currencies {
        let on = |e: String| format!("currencies.json: {code}: {e}");
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase()) || code == "USD" || rates.is_empty() { return Err(on("a three-letter code, not USD, with its rates".into())) }
        for r in rates { nano(&r.usd).map_err(on)?; days(&r.from, &r.until).map_err(on)?; if !r.source.starts_with("https://") { return Err(on("an https source".into())) } }
    }
    Ok(c)
}

/// Every provider read: each by its rules, then together (no label twice), in the order they are listed.
pub fn check_all(folders: &[Folder], currencies: &str) -> Result<(Vec<(File, Option<String>)>, Currencies), String> {
    let c = read_currencies(currencies)?;
    let codes: BTreeSet<String> = c.currencies.keys().cloned().collect();
    let mut all = folders.iter().map(|f| read(f, &codes).map(|x| (x, f.logo.clone()))).collect::<Result<Vec<_>, _>>()?;
    let mut labels = BTreeSet::new();
    for (f, _) in &all {
        if let Some(l) = f.offerings.iter().flat_map(|o| o.label.iter().chain(o.aliases.iter())).find(|l| !labels.insert((*l).clone())) { return Err(format!("{}: label {l} is another provider's too", f.id)) }
    }
    for w in LISTED { if !all.iter().any(|(f, _)| f.id == w) { return Err(format!("providers/{w}/provider.json is missing")) } }
    all.sort_by_key(|(f, _)| (LISTED.iter().position(|w| *w == f.id).unwrap_or(LISTED.len()), f.id.clone()));
    Ok((all, c))
}

fn s(x: &str) -> String { format!("{x:?}") }
/// A provider's logo as Rust: its type and its file's bytes, built in.
fn logo_rust(id: &str, logo: &Option<String>) -> String {
    logo.as_deref().map_or("None".into(), |l| format!("Some(({}, include_bytes!(concat!(env!(\"SUPERCI_PROVIDERS_DIR\"), \"/{id}/{l}\"))))",
        s(if l.ends_with(".svg") { "image/svg+xml" } else { "image/png" })))
}
fn opt(x: &Option<String>) -> String { x.as_deref().map_or("None".into(), |x| format!("Some({x:?})")) }
fn opt_n<T: std::fmt::Display>(x: Option<T>) -> String { x.map_or("None".into(), |x| format!("Some({x})")) }
fn day(x: &Option<String>) -> String { opt_n(x.as_deref().map(|d| day_ms(d).unwrap_or(0))) }
fn camel(x: &str) -> String { x.split(['_', '-']).map(|w| { let mut c = w.chars(); c.next().map_or(String::new(), |f| f.to_ascii_uppercase().to_string() + c.as_str()) }).collect() }
fn list<T>(xs: &[T], f: impl Fn(&T) -> String) -> String { xs.iter().map(f).collect::<Vec<_>>().join(", ") }

fn where_rust(w: &Where) -> String {
    format!("Where {{ offering: {}, os: {}, arch: {}, cpu: {}, region: {}, plan: {}, repos: {}, gpu: {}, product: {}, capacity: {}, accounts_from_ms: {}, accounts_before_ms: {} }}",
        opt(&w.offering), opt(&w.os), opt(&w.arch), opt_n(w.cpu), opt(&w.region), opt(&w.plan), opt_n(w.repos.as_deref().map(|r| format!("Repos::{}", camel(r)))),
        opt(&w.gpu), opt(&w.product), opt(&w.capacity), day(&w.accounts_from), day(&w.accounts_before))
}

/// The providers as Rust: `RUNNER_SERVICES`, `OTHERS` and `CURRENCIES`, statics of `catalog`'s types. Logos are taken
/// in from `SUPERCI_PROVIDERS_DIR`, which the build script sets.
pub fn rust(all: &[(File, Option<String>)], currencies: &Currencies) -> String {
    let one = |(f, logo): &(File, Option<String>)| -> String {
        let offerings = list(&f.offerings, |o| {
            let sizes = cpus(&o.cpu);
            let (lo, hi) = match o.ram_gb_per_cpu { Some(PerCpu::One(r)) => (r, r), Some(PerCpu::Between { min, max }) => (min, max), None => (0.0, 0.0) };
            let ram = o.ram_gb.unwrap_or((sizes[0] as f64 * lo).ceil() as u32);
            let (units, per_cpu) = match o.units_per_minute { Some(Units::PerCpu { per_cpu }) => (per_cpu, true), Some(Units::One(u)) => (u, false), None => (1.0, false) };
            let c = &o.capabilities;
            format!("Machine {{ id: {}, label: {}, aliases: &[{}], os: {}, arch: {}, ubuntu: {}, cpu: {}, ram_gb: {ram}, sizes: {}, disk_gb: {}, gpu: {}, factor: {units:?}, factor_per_cpu: {per_cpu}, \
                caps: Capabilities {{ nested_virt: {}, docker: {}, sudo: {}, ipv6: {}, fixed_outbound_address: {}, macos: {}, xcode: &[{}] }}, public: {}, by_label_only: {}, from_ms: {}, until_ms: {}, model: {}, threads_per_core: {} }}",
                s(&o.id), s(o.label.as_deref().unwrap_or("")), list(&o.aliases, |a| s(a)), s(&o.os), s(&o.arch), s(o.image.as_deref().unwrap_or("")), sizes[0],
                if matches!(o.cpu, Amount::One(_)) { "Sizes::One".to_string() } else { format!("Sizes::Choose {{ cpu: &[{}], ram_gb_per_cpu: ({lo:?}, {hi:?}) }}", list(&sizes, |c| c.to_string())) },
                opt_n(o.disk_gb), opt(&o.gpu), opt_n(c.nested_virt), opt_n(c.docker), opt_n(c.sudo), opt_n(c.ipv6), opt_n(c.fixed_outbound_address), opt(&c.macos), list(&c.xcode, |x| s(x)),
                o.in_public_repos.map_or("None".into(), |p| format!("Some(({}, {}))", p.cpu, p.ram_gb)), o.by_label_only, day_ms(&o.from).unwrap_or(0), day(&o.until),
                opt(&o.processor.model), opt_n(o.processor.threads_per_core))
        });
        let prices = list(&f.prices, |p| format!("Price {{ at: {}, meter: Meter::{}, per: Per::{}, amount: {}, currency: {}, live: {}, from_ms: {}, until_ms: {}, source: {} }}",
            where_rust(&p.at), camel(&p.meter), camel(&p.per), p.amount.as_deref().map_or(0, |a| nano(a).unwrap_or(0)), s(p.currency.as_deref().unwrap_or("USD")), opt(&p.live),
            day_ms(&p.from).unwrap_or(0), day(&p.until), s(&p.source)));
        let billing = list(&f.billing, |b| format!("Billing {{ at: {}, meter: {}, increment_ms: {}, minimum_ms: {}, grace_ms: {}, scope: Scope::{}, boot_billed: {}, waiting_billed: {}, cancelled_billed: {}, basis: Basis::{}, from_ms: {}, until_ms: {}, source: {} }}",
            where_rust(&b.at), opt_n(b.meter.as_deref().map(|m| format!("Meter::{}", camel(m)))), seconds_ms(b.increment_seconds), seconds_ms(b.minimum_seconds), seconds_ms(b.grace_seconds),
            camel(b.scope.as_deref().unwrap_or("job")), opt_n(b.boot_billed), opt_n(b.waiting_billed), opt_n(b.cancelled_billed), camel(&b.basis), day_ms(&b.from).unwrap_or(0), day(&b.until), s(&b.source)));
        let free = list(&f.free, |x| {
            let amount = match x.kind.as_str() {
                "minutes" => format!("Free::Minutes({})", x.minutes.unwrap_or(0)),
                "plan_minutes" => format!("Free::Plan(&[{}])", x.minutes_by_plan.as_ref().map_or(String::new(), |p| p.iter().map(|(k, v)| format!("({k:?}, {v})")).collect::<Vec<_>>().join(", "))),
                "plan_credit" => format!("Free::PlanCredit(&[{}])", x.credit_usd_by_plan.as_ref().map_or(String::new(), |p| p.iter().map(|(k, v)| format!("({k:?}, {})", nano(v).unwrap_or(0))).collect::<Vec<_>>().join(", "))),
                "credit" => format!("Free::Credit {{ usd: {} }}", x.credit_usd.as_deref().map_or(0, |u| nano(u).unwrap_or(0))),
                "trial" => format!("Free::Trial {{ minutes: {}, days: {} }}", x.minutes.unwrap_or(0), x.trial_days.unwrap_or(0)),
                "included" => format!("Free::Included(&[{}])", list(&x.included, |i| format!("(Meter::{}, Per::{}, {})", camel(&i.meter), camel(&i.per), nano(&i.amount).unwrap_or(0)))),
                _ => "Free::None".into(),
            };
            format!("FreeRow {{ free: {amount}, resets: Resets::{}, per: Holder::{}, offerings: &[{}], at: {}, from_ms: {}, until_ms: {}, source: {} }}",
                camel(x.resets.as_deref().unwrap_or(if x.kind == "trial" || x.kind == "credit" { "never" } else { "month" })), camel(x.per.as_deref().unwrap_or("organization")),
                list(&x.offerings, |o| s(o)), where_rust(&x.at), day_ms(&x.from).unwrap_or(0), day(&x.until), s(&x.source))
        });
        let limits = list(&f.limits, |l| format!("Limits {{ longest_job_minutes: {}, concurrent_jobs: {}, concurrent_cpus: {}, at: {}, from_ms: {}, until_ms: {}, source: {} }}",
            opt_n(l.longest_job_minutes), opt_n(l.concurrent_jobs), opt_n(l.concurrent_cpus), where_rust(&l.at), day_ms(&l.from).unwrap_or(0), day(&l.until), s(&l.source)));
        let cpu_units = list(&f.cpu_units, |u| format!("CpuUnit {{ meter: Meter::{}, cpus: {:?}, min_cpus: {}, vcpus: {}, threads_per_core: {}, at: {}, from_ms: {}, until_ms: {}, source: {} }}",
            camel(&u.meter), u.cpus, opt_n(u.min_cpus), u.vcpus.map_or("None".into(), |v| format!("Some({v:?})")), opt_n(u.threads_per_core), where_rust(&u.at), day_ms(&u.from).unwrap_or(0), day(&u.until), s(&u.source)));
        let families = list(&f.families, |x| format!("Family {{ family: {}, threads_per_core: {}, model: {}, source: {} }}", s(&x.family), x.threads_per_core, opt(&x.model), s(&x.source)));
        let sources = f.sources.iter().map(|(id, x)| format!("Source {{ id: {}, url: {}, read_on: {}, quote: {} }}", s(id), s(&x.url), s(&x.read_on), opt(&x.quote))).collect::<Vec<_>>().join(", ");
        let regions = list(&f.regions, |r| format!("Region {{ id: {}, name: {}, country: {} }}", s(&r.id), s(&r.name), opt(&r.country)));
        let logo = logo_rust(&f.id, logo);
        let cap = match f.spend_cap.as_deref() { Some("provider-budget") => "Cap::Budget", Some("superci-counts") => "Cap::Counted", _ => "Cap::StopsItself" };
        format!("Provider {{ word: {}, name: {}, kind: Kind::{}, website: {}, notes: {}, app: {}, carrier: {}, cap: {cap}, logo: {logo},\n        regions: &[{regions}],\n        sources: &[{sources}],\n        machines: &[{offerings}],\n        prices: &[{prices}],\n        billing: &[{billing}],\n        free: &[{free}],\n        limits: &[{limits}],\n        cpu_units: &[{cpu_units}],\n        families: &[{families}] }}",
            s(&f.id), s(&f.name), camel(&f.kind), s(&f.website), opt(&f.notes), opt(&f.github_app), f.runs_from_a_computer)
    };
    let (coming, live): (Vec<_>, Vec<_>) = all.iter().partition(|p| p.0.is_coming());
    let (services, others): (Vec<_>, Vec<_>) = live.into_iter().partition(|p| p.0.kind == "runner-service");
    let soon = list(&coming, |(f, logo)| {
        let c = f.coming.clone().unwrap_or_default();
        format!("Coming {{ word: {}, name: {}, kind: Kind::{}, website: {}, logo: {}, runners: {}, control_plane: {}, code_host: {} }}", s(&f.id), s(&f.name), camel(&f.kind), s(&f.website),
            logo_rust(&f.id, logo), opt(&c.runners), opt(&c.control_plane), opt(&c.code_host))
    });
    let join = |ps: &[&(File, Option<String>)]| ps.iter().map(|p| one(p)).collect::<Vec<_>>().join(",\n    ");
    let rates = currencies.currencies.iter().map(|(code, rs)| format!("({code:?}, &[{}])", list(rs, |r| format!("Rate {{ usd: {}, from_ms: {}, until_ms: {} }}", nano(&r.usd).unwrap_or(0), day_ms(&r.from).unwrap_or(0), day(&r.until))))).collect::<Vec<_>>().join(", ");
    format!("// Written by Core's build script from providers/: change those.\npub static RUNNER_SERVICES: [Provider; {}] = [\n    {}\n];\npub static OTHERS: [Provider; {}] = [\n    {}\n];\npub static COMING: [Coming; {}] = [{soon}];\npub static CURRENCIES: [(&str, &[Rate]); {}] = [{rates}];\n",
        services.len(), join(&services), others.len(), join(&others), coming.len(), currencies.currencies.len())
}

/// What the benchmarks measured (`providers/benchmarks.json`: superci-benchmarks' `data/routing.json` at a commit of
/// its, copied by `scripts/benchmarks-sync.sh`): each profile's speed on the standard workloads against GitHub's
/// runner, how much its times spread, its wait for a machine and its failures.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Benchmarks { pub schema: u32, pub at: String, pub baseline: String, pub recent: u32, pub commit: String, pub profiles: Vec<Profile> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub profile: String, pub provider: String, pub label: String, pub cores: u32, pub ram_gib: u32, pub arch: String,
    pub speed: Option<f64>, pub workloads: u32, pub spread: Option<f64>, pub samples: u32, pub queue_ms: Option<u64>, pub failed: u32, pub attempts: u32,
    /// The processors its recent runs had, and threads per physical core when they all said the same.
    #[serde(default)] pub cpu_models: Vec<String>, #[serde(default)] pub threads_per_core: Option<u32>,
}

/// The benchmarks' file checked (its providers among `ids`) and written as Rust statics.
pub fn benchmarks_rust(text: &str, ids: &[&str]) -> Result<String, String> {
    let b: Benchmarks = serde_json::from_str(text).map_err(|e| format!("benchmarks.json: {e}"))?;
    if b.schema != 1 { return Err(format!("benchmarks.json: schema {} (this SuperCI reads 1)", b.schema)) }
    if b.commit.len() != 40 || !b.commit.bytes().all(|c| c.is_ascii_hexdigit()) { return Err("benchmarks.json: commit is the benchmarks' 40-letter commit".into()) }
    let mut rows = vec![];
    for p in &b.profiles {
        if !ids.contains(&p.provider.as_str()) { return Err(format!("benchmarks.json: {} is no provider here", p.provider)) }
        one_of(&format!("benchmarks.json: {}'s arch", p.profile), &p.arch, &ARCHES)?;
        if p.samples > p.attempts || p.failed > p.attempts { return Err(format!("benchmarks.json: {} has more samples or failures than attempts", p.profile)) }
        let Some(speed) = p.speed else { continue };
        if !(speed > 0.0 && speed.is_finite()) { return Err(format!("benchmarks.json: {}'s speed is above 0", p.profile)) }
        rows.push(format!("Speed {{ provider: {}, label: {}, cpu: {}, ram_gb: {}, arch: {}, speed: {speed:?}, workloads: {}, spread: {}, samples: {}, queue_ms: {}, failed: {}, attempts: {}, cpu_models: &[{}], threads_per_core: {} }}",
            s(&p.provider), s(&p.label), p.cores, p.ram_gib, s(&p.arch), p.workloads, p.spread.map_or("None".into(), |x| format!("Some({x:?})")), p.samples, opt_n(p.queue_ms), p.failed, p.attempts, list(&p.cpu_models, |m| s(m)), opt_n(p.threads_per_core)));
    }
    Ok(format!("pub static SPEEDS: [Speed; {}] = [
    {}
];
pub static BENCHMARKS: Benchmarks = Benchmarks {{ at: {}, baseline: {}, commit: {}, recent: {} }};
",
        rows.len(), rows.join(",
    "), s(&b.at), s(&b.baseline), s(&b.commit), b.recent))
}

/// The folders in a providers directory (each with a provider.json), by name, and its currencies.json.
pub fn folders(dir: &std::path::Path) -> (Vec<Folder>, String) {
    let mut folders: Vec<Folder> = std::fs::read_dir(dir).map(|r| r.flatten().collect::<Vec<_>>()).unwrap_or_default().into_iter()
        .filter(|e| e.path().join("provider.json").is_file())
        .map(|e| {
            let p = e.path();
            let logo = ["logo.svg", "logo.png"].into_iter().find(|l| p.join(l).is_file()).map(String::from);
            Folder { name: e.file_name().to_string_lossy().to_string(), json: std::fs::read_to_string(p.join("provider.json")).unwrap_or_default(), logo }
        }).collect();
    folders.sort_by(|a, b| a.name.cmp(&b.name));
    (folders, std::fs::read_to_string(dir.join("currencies.json")).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// A small runner service that is whole, to be spoiled one way at a time.
    fn service() -> Value {
        json!({ "id": "acme", "name": "Acme", "type": "runner-service", "website": "https://acme.example", "github_app": "acme-ci", "runs_from_a_computer": true, "spend_cap": "superci-counts",
            "regions": [{ "id": "eu", "name": "Europe" }],
            "sources": { "pricing": { "url": "https://acme.example/pricing", "read_on": "2026-12-01" } },
            "offerings": [
                { "id": "acme-2", "label": "acme-2", "os": "linux", "arch": "x64", "image": "ubuntu24", "cpu": 2, "ram_gb": 8, "source": "pricing", "from": "2026-12-01" },
                { "id": "acme-any", "label": "acme-{cpu}x{ram_gb}", "os": "linux", "arch": "arm64", "image": "ubuntu24", "cpu": { "min": 2, "max": 8, "step": 2 }, "ram_gb_per_cpu": { "min": 2, "max": 4 },
                  "units_per_minute": { "per_cpu": 0.5 }, "capabilities": { "nested_virt": true, "xcode": ["16"] }, "from": "2026-12-01", "until": "2027-12-01" } ],
            "prices": [
                { "where": { "offering": "acme-2" }, "meter": "machine", "per": "minute", "amount": "0.004", "from": "2026-12-01", "source": "pricing" },
                { "where": { "os": "linux", "arch": "arm64" }, "meter": "machine", "per": "hour", "amount": "0.12", "currency": "EUR", "from": "2026-12-01", "source": "pricing" },
                { "where": { "region": "eu", "accounts_before": "2026-01-01", "repos": "public" }, "meter": "data_sent_gb", "per": "each", "live": "acme-api", "from": "2026-12-01", "source": "pricing" } ],
            "billing": [{ "increment_seconds": 1, "basis": "stated", "from": "2026-12-01", "source": "pricing" },
                { "meter": "machine", "increment_seconds": 60, "minimum_seconds": 60, "grace_seconds": 15, "scope": "machine", "boot_billed": true, "basis": "measured", "from": "2027-01-01", "until": "2027-02-01", "source": "pricing" }],
            "free": [{ "kind": "minutes", "minutes": 100, "offerings": ["acme-2"], "from": "2026-12-01", "source": "pricing" }],
            "limits": [{ "longest_job_minutes": 60, "concurrent_jobs": 4, "from": "2026-12-01", "source": "pricing" }] })
    }

    fn eur() -> BTreeSet<String> { BTreeSet::from(["EUR".to_string()]) }
    fn folder(f: &Value) -> Folder { Folder { name: f["id"].as_str().unwrap_or("x").into(), json: f.to_string(), logo: Some("logo.svg".into()) } }
    fn said(f: &Value) -> String { read(&Folder { name: "acme".into(), ..folder(f) }, &eur()).err().unwrap_or_default() }
    fn spoiled(change: impl Fn(&mut Value)) -> String { let mut f = service(); change(&mut f); said(&f) }

    #[test]
    fn a_provider_coming_says_what_superci_will_do_there_and_needs_no_rows() {
        let soon = |c: Value| json!({ "id": "acme", "name": "Acme", "type": "runner-service", "website": "https://acme.example", "status": "coming", "coming": c });
        // Bare: a name, a website, what SuperCI will do; no sources, billing, App or limits.
        assert_eq!(said(&soon(json!({ "runners": "Jobs sent to it by its labels." }))), "");
        // With rows, they are checked as anyone's.
        let mut priced = service(); priced["status"] = "coming".into(); priced["coming"] = json!({ "runners": "Jobs." }); priced.as_object_mut().unwrap().remove("github_app");
        assert_eq!(said(&priced), "");
        priced["prices"][0]["source"] = "nowhere".into();
        assert!(said(&priced).contains("none of its sources"), "{}", said(&priced));
        for (c, why) in [(json!({}), "says what SuperCI will do there"), (Value::Null, "says what SuperCI will do there"), (json!({ "runners": "" }), "short"), (json!({ "runners": "x".repeat(81) }), "short")] {
            assert!(said(&soon(c.clone())).contains(why), "{c}: {}", said(&soon(c.clone())))
        }
        assert!(said(&json!({ "id": "acme", "name": "Acme", "type": "cloud", "website": "https://acme.example", "status": "soon", "coming": { "runners": "x" } })).contains("status"));
        assert!(spoiled(|f| f["coming"] = json!({ "runners": "x" })).contains("whose status is coming"));
        // Built apart from the providers SuperCI uses: in COMING alone, with its logo.
        let all = vec![(serde_json::from_value::<File>(soon(json!({ "control_plane": "A function." }))).unwrap(), Some("logo.svg".to_string()))];
        let rust = rust(&all, &Currencies { schema: None, currencies: BTreeMap::new() });
        assert!(rust.contains("RUNNER_SERVICES: [Provider; 0]") && rust.contains("OTHERS: [Provider; 0]") && rust.contains(r#"COMING: [Coming; 1] = [Coming { word: "acme", name: "Acme", kind: Kind::RunnerService"#)
            && rust.contains(r#"runners: None, control_plane: Some("A function."), code_host: None }"#) && rust.contains("/acme/logo.svg"), "{rust}");
    }

    #[test]
    fn amounts_and_days_are_read_exactly() {
        assert_eq!([nano("0.0035"), nano("12"), nano("0.000000001"), nano("1.5")], [Ok(3_500_000), Ok(12_000_000_000), Ok(1), Ok(1_500_000_000)]);
        for bad in ["", ".5", "1.", "1.a", "a", "0.0000000001", "99999999999999999999", "20000000000", "18446744073.999999999"] { assert!(nano(bad).is_err(), "{bad}") }
        assert_eq!([day_ms("1970-01-01"), day_ms("2026-12-18"), day_ms("2026-02-28"), day_ms("2024-03-01")], [Ok(0), Ok(1_797_552_000_000), Ok(1_772_236_800_000), Ok(1_709_251_200_000)]);
        for bad in ["2026-12", "26-12-18", "2026-1-18", "2026-12-1", "20x6-12-18", "2026-1x-18", "2026-12-1x", "2026-13-01", "2026-00-01", "2026-12-32", "2026-12-00", "1969-12-31"] {
            assert!(day_ms(bad).is_err(), "{bad}")
        }
        assert_eq!((seconds_ms(0.01), seconds_ms(60.0)), (10, 60_000));
        assert_eq!([cpus(&Amount::One(3)), cpus(&Amount::Choices { choices: vec![2, 4] }), cpus(&Amount::Range { min: 2, max: 7, step: 2 })], [vec![3], vec![2, 4], vec![2, 4, 6]]);
        assert!(days("2026-12-02", &Some("2026-12-01".into())).unwrap_err().contains("is not after"));
    }

    #[test]
    fn a_whole_file_is_read() {
        let f = read(&folder(&service()), &eur()).unwrap();
        assert_eq!((f.id.as_str(), f.offerings.len(), f.prices.len()), ("acme", 2, 3));
        // A cloud needs no app, offerings or limits; GitHub no app; a code host's Linux machines no image.
        // A CPU unit and a processor, whole: built in.
        let mut whole = service();
        whole["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "min_cpus": 2, "vcpus": 2, "threads_per_core": 1, "where": { "product": "sandbox" }, "from": "2026-12-01", "source": "pricing", "notes": "measured" }]);
        whole["offerings"][0]["processor"] = json!({ "model": "AMD EPYC 9R45", "threads_per_core": 1, "source": "pricing" });
        whole["families"] = json!([{ "family": "m7i", "threads_per_core": 2, "model": "Intel Xeon", "source": "pricing" }]);
        let read_whole = read(&folder(&whole), &eur()).unwrap();
        let built = rust(&[(read_whole, None)], &Currencies { schema: None, currencies: BTreeMap::new() });
        assert!(built.contains("cpu_units: &[CpuUnit { meter: Meter::Core, cpus: 1.0, min_cpus: Some(2), vcpus: Some(2.0), threads_per_core: Some(1),") && built.contains("model: Some(\"AMD EPYC 9R45\"), threads_per_core: Some(1) }") && built.contains("families: &[Family { family: \"m7i\", threads_per_core: 2, model: Some(\"Intel Xeon\"), source: \"pricing\" }]"), "{built}");
        let cloud = spoiled(|f| { f["type"] = json!("cloud"); for k in ["github_app", "spend_cap", "limits"] { f.as_object_mut().unwrap().remove(k); } f["offerings"][0].as_object_mut().unwrap().remove("image"); });
        assert_eq!(cloud, "");
        let mut github = service();
        (github["id"], github["github_app"]) = (json!("github"), Value::Null);
        github["offerings"][0].as_object_mut().unwrap().remove("label");
        github["offerings"][1].as_object_mut().unwrap().remove("label");
        assert_eq!(read(&folder(&github), &eur()).err(), None);
        for cap in ["provider-stops", "provider-budget"] { assert_eq!(spoiled(|f| f["spend_cap"] = json!(cap)), "") }
        for (k, v) in [("cpu", json!({ "choices": [2, 4] })), ("ram_gb_per_cpu", json!(4))] { assert_eq!(spoiled(|f| f["offerings"][1][k] = v.clone()), "", "{k}") }
        assert_eq!(spoiled(|f| f["offerings"][0]["units_per_minute"] = json!(2)), "");
        assert!(spoiled(|f| f["offerings"][0]["os"] = json!("macos")).contains("image"));
        assert_eq!(spoiled(|f| { f["offerings"][0]["os"] = json!("macos"); f["offerings"][0].as_object_mut().unwrap().remove("image"); }), "");
        assert_eq!(spoiled(|f| f["offerings"][0]["in_public_repos"] = json!({ "cpu": 4, "ram_gb": 16 })), "");
        for kind in [json!({ "kind": "none" }), json!({ "kind": "plan_minutes", "minutes_by_plan": { "free": 1 } }), json!({ "kind": "credit", "credit_usd": "5", "resets": "never", "per": "account" }),
            json!({ "kind": "trial", "trial_days": 14, "minutes": 10 }), json!({ "kind": "plan_credit", "credit_usd_by_plan": { "free": "12" } }), json!({ "kind": "included", "included": [{ "meter": "cpu", "per": "minute", "amount": "375" }], "resets": "billing-cycle" })] {
            let mut x = kind.clone();
            (x["from"], x["source"]) = (json!("2026-12-01"), json!("pricing"));
            assert_eq!(spoiled(|f| f["free"] = json!([x.clone()])), "", "{kind}")
        }
        assert!(read(&Folder { logo: None, ..folder(&service()) }, &eur()).unwrap_err().contains("no logo"));
        assert_eq!(read(&Folder { logo: Some("logo.png".into()), ..folder(&service()) }, &eur()).map(|_| ()), Ok(()));
    }

    #[test]
    fn a_file_says_all_it_must() {
        let cases: Vec<(Box<dyn Fn(&mut Value)>, &str)> = vec![
            (Box::new(|f| f["extra"] = json!(1)), "unknown field"),
            (Box::new(|f| f["id"] = json!("other")), "its folder is named by it"),
            (Box::new(|f| f["type"] = json!("shop")), "type \"shop\" is none of"),
            (Box::new(|f| f["website"] = json!("http://acme.example")), "https address"),
            (Box::new(|f| f["spend_cap"] = json!("sometimes")), "spend_cap"),
            (Box::new(|f| { f.as_object_mut().unwrap().remove("spend_cap"); }), "says its github_app"),
            (Box::new(|f| f["offerings"] = json!([])), "says its github_app"),
            (Box::new(|f| { f.as_object_mut().unwrap().remove("github_app"); }), "says its github_app"),
            (Box::new(|f| f["github_app"] = json!("Acme CI")), "the App's slug"),
            (Box::new(|f| f["sources"] = json!({})), "names its sources"),
            (Box::new(|f| f["sources"]["pricing"]["url"] = json!("http://x")), "an https address"),
            (Box::new(|f| f["sources"]["Pricing"] = json!({ "url": "https://x", "read_on": "2026-12-01" })), "an https address"),
            (Box::new(|f| f["sources"]["pricing"]["read_on"] = json!("then")), "is not a day"),
            (Box::new(|f| f["sources"]["spare"] = json!({ "url": "https://x", "read_on": "2026-12-01" })), "is named by no row"),
            (Box::new(|f| { let r = f["regions"][0].clone(); f["regions"].as_array_mut().unwrap().push(r); }), "a region is named twice"),
            (Box::new(|f| f["offerings"][1]["id"] = json!("acme-2")), "an id of its own"),
            (Box::new(|f| f["offerings"][0]["os"] = json!("bsd")), "os \"bsd\""),
            (Box::new(|f| f["offerings"][0]["arch"] = json!("riscv")), "arch \"riscv\""),
            (Box::new(|f| f["offerings"][0]["image"] = json!("ubuntu18")), "image \"ubuntu18\""),
            (Box::new(|f| { f["offerings"][0].as_object_mut().unwrap().remove("image"); }), "an image for"),
            (Box::new(|f| f["offerings"][0]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["offerings"][0]["cpu"] = json!(0)), "cpu is a number"),
            (Box::new(|f| f["offerings"][1]["cpu"] = json!({ "choices": [] })), "cpu is a number"),
            (Box::new(|f| f["offerings"][1]["cpu"] = json!({ "choices": [0, 2] })), "cpu is a number"),
            (Box::new(|f| f["offerings"][1]["cpu"] = json!({ "choices": [4, 2] })), "cpu is a number"),
            (Box::new(|f| f["offerings"][1]["cpu"] = json!({ "min": 0, "max": 2, "step": 1 })), "cpu is a number"),
            (Box::new(|f| f["offerings"][1]["cpu"] = json!({ "min": 4, "max": 2, "step": 1 })), "cpu is a number"),
            (Box::new(|f| f["offerings"][1]["cpu"] = json!({ "min": 2, "max": 4, "step": 0 })), "cpu is a number"),
            (Box::new(|f| f["offerings"][0]["ram_gb"] = json!(0)), "ram_gb"),
            (Box::new(|f| f["offerings"][0]["ram_gb_per_cpu"] = json!(4)), "ram_gb"),
            (Box::new(|f| f["offerings"][1]["ram_gb_per_cpu"] = json!(0)), "ram_gb"),
            (Box::new(|f| f["offerings"][1]["ram_gb_per_cpu"] = json!({ "min": 4, "max": 2 })), "ram_gb"),
            (Box::new(|f| f["offerings"][1]["ram_gb_per_cpu"] = json!({ "min": 0, "max": 2 })), "ram_gb"),
            (Box::new(|f| f["offerings"][0]["label"] = json!("acme-{cpu}")), "a plain label"),
            (Box::new(|f| f["offerings"][0]["label"] = json!("")), "a plain label"),
            (Box::new(|f| f["offerings"][1]["label"] = json!("acme-any")), "a plain label"),
            (Box::new(|f| { f["offerings"][1].as_object_mut().unwrap().remove("label"); }), "a plain label"),
            (Box::new(|f| f["offerings"][1]["in_public_repos"] = json!({ "cpu": 4, "ram_gb": 16 })), "in_public_repos is for one size"),
            (Box::new(|f| f["offerings"][0]["units_per_minute"] = json!(-1)), "not less than none"),
            (Box::new(|f| f["offerings"][1]["units_per_minute"] = json!({ "per_cpu": -1 })), "not less than none"),
            (Box::new(|f| f["offerings"][0]["from"] = json!("soon")), "is not a day"),
            (Box::new(|f| f["offerings"][1]["until"] = json!("2026-01-01")), "is not after"),
            (Box::new(|f| f["offerings"][0]["aliases"] = json!(["acme-2"])), "named twice"),
            (Box::new(|f| f["prices"][0]["meter"] = json!("vibes")), "meter \"vibes\""),
            (Box::new(|f| f["prices"][0]["per"] = json!("fortnight")), "per \"fortnight\""),
            (Box::new(|f| f["prices"][0]["where"]["offering"] = json!("nope")), "is none of its offerings"),
            (Box::new(|f| f["prices"][1]["where"]["os"] = json!("bsd")), "where: os"),
            (Box::new(|f| f["prices"][1]["where"]["arch"] = json!("riscv")), "where: arch"),
            (Box::new(|f| f["prices"][2]["where"]["repos"] = json!("secret")), "where: repos"),
            (Box::new(|f| f["prices"][2]["where"]["region"] = json!("moon")), "is none of its regions"),
            (Box::new(|f| f["prices"][2]["where"]["accounts_before"] = json!("then")), "is not a day"),
            (Box::new(|f| f["prices"][0]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["prices"][0]["from"] = json!("then")), "is not a day"),
            (Box::new(|f| f["prices"][0]["amount"] = json!("cheap")), "not a decimal"),
            (Box::new(|f| f["prices"][2]["where"]["capacity"] = json!("reserved")), "where: capacity"),
            (Box::new(|f| { f["prices"][2].as_object_mut().unwrap().remove("live"); }), "an amount, or live"),
            (Box::new(|f| f["prices"][1]["currency"] = json!("GBP")), "currency GBP"),
            (Box::new(|f| { let p = f["prices"][0].clone(); f["prices"].as_array_mut().unwrap().push(p); }), "the same day"),
            (Box::new(|f| f["prices"][1]["where"]["cpu"] = json!(4)), "no price at 2 CPUs"),
            (Box::new(|f| f["billing"].as_array_mut().unwrap().remove(0).as_null().map_or((), |_| ())), "a billing row for all"),
            (Box::new(|f| f["billing"][1]["meter"] = json!("vibes")), "meter \"vibes\""),
            (Box::new(|f| f["billing"][1]["scope"] = json!("planet")), "scope \"planet\""),
            (Box::new(|f| f["billing"][0]["basis"] = json!("vibes")), "basis \"vibes\""),
            (Box::new(|f| f["billing"][0]["increment_seconds"] = json!(0)), "an increment"),
            (Box::new(|f| f["billing"][1]["minimum_seconds"] = json!(-1)), "an increment"),
            (Box::new(|f| f["billing"][1]["grace_seconds"] = json!(-1)), "an increment"),
            (Box::new(|f| f["billing"][1]["where"] = json!({ "os": "bsd" })), "where: os"),
            (Box::new(|f| f["billing"][1]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["billing"][1]["until"] = json!("2026-01-01")), "is not after"),
            (Box::new(|f| f["free"][0]["kind"] = json!("vibes")), "kind \"vibes\""),
            (Box::new(|f| f["free"][0]["kind"] = json!("plan_minutes")), "says how much"),
            (Box::new(|f| f["free"][0]["kind"] = json!("credit")), "says how much"),
            (Box::new(|f| f["free"][0]["kind"] = json!("plan_credit")), "says how much"),
            (Box::new(|f| { f["free"][0]["kind"] = json!("plan_credit"); f["free"][0]["credit_usd_by_plan"] = json!({}); }), "says how much"),
            (Box::new(|f| { f["free"][0]["kind"] = json!("plan_credit"); f["free"][0]["credit_usd_by_plan"] = json!({ "free": "x" }); }), "not a decimal"),
            (Box::new(|f| { f["free"][0]["kind"] = json!("credit"); f["free"][0]["credit_usd"] = json!("five"); }), "not a decimal"),
            (Box::new(|f| f["free"][0]["kind"] = json!("trial")), "says how much"),
            (Box::new(|f| f["free"][0]["kind"] = json!("included")), "says how much"),
            (Box::new(|f| { f["free"][0].as_object_mut().unwrap().remove("minutes"); }), "says how much"),
            (Box::new(|f| f["free"][0]["included"] = json!([{ "meter": "vibes", "per": "hour", "amount": "1" }])), "meter \"vibes\""),
            (Box::new(|f| f["free"][0]["included"] = json!([{ "meter": "cpu", "per": "fortnight", "amount": "1" }])), "per \"fortnight\""),
            (Box::new(|f| f["free"][0]["included"] = json!([{ "meter": "cpu", "per": "hour", "amount": "x" }])), "not a decimal"),
            (Box::new(|f| f["free"][0]["resets"] = json!("weekly")), "resets \"weekly\""),
            (Box::new(|f| f["free"][0]["per"] = json!("team")), "per \"team\""),
            (Box::new(|f| f["free"][0]["offerings"] = json!(["nope"])), "is none of its offerings"),
            (Box::new(|f| f["free"][0]["where"] = json!({ "arch": "riscv" })), "where: arch"),
            (Box::new(|f| f["free"][0]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["free"][0]["from"] = json!("then")), "is not a day"),
            (Box::new(|f| f["limits"][0]["where"] = json!({ "repos": "secret" })), "where: repos"),
            (Box::new(|f| f["limits"][0]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["limits"][0]["from"] = json!("then")), "is not a day"),
            (Box::new(|f| { f["limits"][0].as_object_mut().unwrap().remove("longest_job_minutes"); }), "longest_job_minutes"),
            // What a CPU unit is, and a machine's processor.
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "gpu", "cpus": 1, "from": "2026-12-01", "source": "pricing" }])), "meter is cpu or core"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 0, "from": "2026-12-01", "source": "pricing" }])), "above 0"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "vcpus": -2, "from": "2026-12-01", "source": "pricing" }])), "above 0"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "min_cpus": 0, "from": "2026-12-01", "source": "pricing" }])), "above 0"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "threads_per_core": 0, "from": "2026-12-01", "source": "pricing" }])), "above 0"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "where": { "repos": "secret" }, "from": "2026-12-01", "source": "pricing" }])), "where: repos"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "from": "2026-12-01", "source": "nowhere" }])), "is none of its sources"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "from": "later" }])), "source"),
            (Box::new(|f| f["cpu_units"] = json!([{ "meter": "core", "cpus": 1, "from": "later", "source": "pricing" }])), "is not a day"),
            (Box::new(|f| f["offerings"][0]["processor"] = json!({ "threads_per_core": 0 })), "threads_per_core is above 0"),
            (Box::new(|f| f["offerings"][0]["processor"] = json!({ "threads_per_core": 2, "source": "nowhere" })), "is none of its sources"),
            (Box::new(|f| f["offerings"][0]["processor"] = json!({ "cores": 2 })), "unknown field"),
            (Box::new(|f| f["families"] = json!([{ "family": "M7i", "threads_per_core": 2, "source": "pricing" }])), "lowercase letters and digits"),
            (Box::new(|f| f["families"] = json!([{ "family": "m7i", "threads_per_core": 2, "source": "pricing" }, { "family": "m7i", "threads_per_core": 2, "source": "pricing" }])), "named twice"),
            (Box::new(|f| f["families"] = json!([{ "family": "m7i", "threads_per_core": 0, "source": "pricing" }])), "threads_per_core is above 0"),
            (Box::new(|f| f["families"] = json!([{ "family": "m7i", "threads_per_core": 2, "source": "nowhere" }])), "is none of its sources"),
        ];
        for (i, (change, want)) in cases.iter().enumerate() { let got = spoiled(change); assert!(got.contains(want), "case {i}: {got:?} wants {want:?}") }
        assert!(read(&Folder { logo: Some("logo.gif".into()), ..folder(&service()) }, &eur()).unwrap_err().contains("logo.svg or logo.png beside it"));
        assert!(read(&Folder { name: "acme".into(), json: json!({ "id": "Acme" }).to_string(), logo: None }, &eur()).is_err());
        let mut upper = service();
        upper["id"] = json!("Acme");
        assert!(read(&Folder { name: "Acme".into(), ..folder(&upper) }, &eur()).unwrap_err().contains("lowercase"));
    }

    #[test]
    fn currencies_are_read() {
        let ok = json!({ "currencies": { "EUR": [{ "usd": "1.08", "from": "2026-01-01", "source": "https://ecb.example" }] } });
        assert_eq!(read_currencies(&ok.to_string()).map(|c| c.currencies.len()), Ok(1));
        for bad in [json!({ "currencies": { "USD": [] } }), json!({ "currencies": { "EU": [{ "usd": "1", "from": "2026-01-01", "source": "https://x" }] } }), json!({ "currencies": { "eur": [] } }),
            json!({ "currencies": { "EUR": [] } }), json!({ "currencies": { "EUR": [{ "usd": "x", "from": "2026-01-01", "source": "https://x" }] } }),
            json!({ "currencies": { "EUR": [{ "usd": "1", "from": "then", "source": "https://x" }] } }), json!({ "currencies": { "EUR": [{ "usd": "1", "from": "2026-01-01", "source": "http://x" }] } }), json!({})] {
            assert!(read_currencies(&bad.to_string()).is_err(), "{bad}")
        }
    }

    #[test]
    fn all_providers_together_and_as_rust() {
        let named = |id: &str| { let mut f = service(); f["id"] = json!(id); for (i, o) in ["", "-any"].iter().enumerate() { f["offerings"][i]["label"] = json!(format!("{id}{o}{}", if i == 1 { "-{cpu}" } else { "" })) } folder(&f) };
        let currencies = json!({ "currencies": { "EUR": [{ "usd": "1.08", "from": "2026-01-01", "until": "2027-01-01", "source": "https://ecb.example" }] } }).to_string();
        let mut listed: Vec<Folder> = LISTED.iter().map(|w| named(w)).collect();
        listed.insert(0, named("zeta"));
        listed.push(named("acme"));
        let (all, c) = check_all(&listed, &currencies).unwrap();
        let ids: Vec<&str> = all.iter().map(|(f, _)| f.id.as_str()).collect();
        assert_eq!(ids[..7], LISTED[..]);
        assert_eq!(ids[7..], ["acme", "zeta"]);
        assert!(check_all(&listed[1..listed.len() - 1].iter().filter(|f| f.name != "avrea").cloned().collect::<Vec<_>>(), &currencies).unwrap_err().contains("providers/avrea/provider.json is missing"));
        let mut twice = listed.clone();
        let mut other: Value = serde_json::from_str(&named("other").json).unwrap();
        other["offerings"][0]["label"] = json!("acme");
        twice.push(folder(&other));
        assert!(check_all(&twice, &currencies).unwrap_err().contains("label acme is another provider's too"));
        assert!(check_all(&listed, "{").is_err() && check_all(&[Folder { name: "x".into(), json: "{".into(), logo: None }], &currencies).is_err());
        // As Rust: each kind of thing a file can say.
        let mut cloud: Value = serde_json::from_str(&named("cloudy").json).unwrap();
        (cloud["type"], cloud["spend_cap"], cloud["notes"]) = (json!("cloud"), json!("provider-budget"), json!("n"));
        cloud["free"] = json!([{ "kind": "trial", "trial_days": 30, "from": "2026-12-01", "source": "pricing" }, { "kind": "plan_minutes", "minutes_by_plan": { "free": 1 }, "from": "2026-12-02", "source": "pricing" },
            { "kind": "credit", "credit_usd": "5", "from": "2026-12-03", "source": "pricing" }, { "kind": "included", "included": [{ "meter": "cpu", "per": "minute", "amount": "375" }], "from": "2026-12-04", "source": "pricing" },
            { "kind": "none", "from": "2026-12-05", "source": "pricing" }, { "kind": "plan_credit", "credit_usd_by_plan": { "team": "18" }, "from": "2026-12-06", "source": "pricing" }]);
        cloud["offerings"][1]["by_label_only"] = json!(true);
        cloud["offerings"][0]["in_public_repos"] = json!({ "cpu": 4, "ram_gb": 16 });
        cloud["offerings"][1]["ram_gb_per_cpu"] = json!(4);
        cloud["sources"]["pricing"]["quote"] = json!("q");
        let mut host: Value = serde_json::from_str(&named("hosty").json).unwrap();
        (host["type"], host["spend_cap"]) = (json!("code-host"), json!("provider-stops"));
        host["offerings"][0]["units_per_minute"] = json!(3);
        host["regions"][0]["country"] = json!("DE");
        let mut all = vec![listed, vec![folder(&cloud), folder(&host), Folder { logo: Some("logo.png".into()), ..named("pngs") }]].concat();
        all.sort_by(|a, b| a.name.cmp(&b.name));
        let (checked, c2) = check_all(&all, &currencies).unwrap();
        let rust = rust(&checked, &c2);
        for part in ["pub static RUNNER_SERVICES: [Provider; 10]", "pub static OTHERS: [Provider; 2]", "pub static CURRENCIES: [(&str, &[Rate]); 1]", "Kind::Cloud", "Kind::CodeHost", "Cap::Budget", "Cap::Counted", "Cap::StopsItself",
            "public: Some((4, 16))", "until_ms: Some(1827619200000)", "Free::Trial { minutes: 0, days: 30 }", "Free::Plan(&[(\"free\", 1)])", "Free::Credit { usd: 5000000000 }", "Free::Minutes(100)",
            "Free::Included(&[(Meter::Cpu, Per::Minute, 375000000000)])", "Free::None", "Free::PlanCredit(&[(\"team\", 18000000000)])", "by_label_only: true", "by_label_only: false", "Resets::Never", "Resets::Month", "Holder::Organization", "notes: Some(\"n\")", "quote: Some(\"q\")", "country: Some(\"DE\")",
            "Sizes::Choose { cpu: &[2, 4, 6, 8], ram_gb_per_cpu: (2.0, 4.0) }", "ram_gb_per_cpu: (4.0, 4.0)", "factor: 0.5, factor_per_cpu: true", "factor: 3.0, factor_per_cpu: false", "factor: 1.0, factor_per_cpu: false",
            "nested_virt: Some(true)", "xcode: &[\"16\"]", "currency: \"EUR\"", "live: Some(\"acme-api\")", "repos: Some(Repos::Public)", "accounts_before_ms: Some(1767225600000)", "region: Some(\"eu\")",
            "Scope::Machine", "Scope::Job", "Basis::Measured", "boot_billed: Some(true)", "meter: Some(Meter::Machine)", "grace_ms: 15000", "concurrent_jobs: Some(4)",
            "Rate { usd: 1080000000, from_ms: 1767225600000, until_ms: Some(1798761600000) }", "\"image/png\"", "\"image/svg+xml\"", "app: Some(\"acme-ci\")", "ubuntu: \"ubuntu24\""] {
            assert!(rust.contains(part), "{part}")
        }
        assert_eq!(c2, c);
    }

    #[test]
    fn folders_are_found() {
        let dir = std::env::temp_dir().join(format!("superci-providers-{}", std::process::id()));
        for (name, logo) in [("b", Some("logo.png")), ("a", Some("logo.svg")), ("c", None)] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("provider.json"), "{}").unwrap();
            if let Some(l) = logo { std::fs::write(dir.join(name).join(l), "x").unwrap() }
        }
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        std::fs::write(dir.join("currencies.json"), "{\"currencies\":{}}").unwrap();
        let (found, currencies) = folders(&dir);
        assert_eq!(found.iter().map(|f| (f.name.as_str(), f.logo.as_deref())).collect::<Vec<_>>(), [("a", Some("logo.svg")), ("b", Some("logo.png")), ("c", None)]);
        assert_eq!(currencies, "{\"currencies\":{}}");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(folders(&dir), (vec![], String::new()));
    }

    /// The benchmarks' file: read whole, each profile checked, those with no speed left out.
    #[test]
    fn the_benchmarks_speeds_are_checked_and_built_in() {
        let commit = "f".repeat(40);
        let profile = |p: Value| { let mut b = json!({ "profile": "acme", "provider": "acme", "label": "acme-4", "cores": 4, "ram_gib": 16, "arch": "x64", "speed": 1.5, "workloads": 4, "spread": 0.1, "samples": 4, "queue_ms": 5000, "failed": 0, "attempts": 4 }); for (k, v) in p.as_object().unwrap() { b[k] = v.clone() } b };
        let file = |profiles: Vec<Value>, fix: Value| { let mut f = json!({ "schema": 1, "at": "2026-12-15T21:26:22Z", "baseline": "github", "recent": 20, "commit": commit, "profiles": profiles }); for (k, v) in fix.as_object().unwrap() { f[k] = v.clone() } f.to_string() };
        let rust = benchmarks_rust(&file(vec![profile(json!({})), profile(json!({ "profile": "slow", "speed": null, "spread": null, "queue_ms": null }))], json!({})), &["acme"]).unwrap();
        assert!(rust.contains("pub static SPEEDS: [Speed; 1]") && rust.contains("speed: 1.5, workloads: 4, spread: Some(0.1), samples: 4, queue_ms: Some(5000)"), "{rust}");
        assert!(rust.contains(&format!("pub static BENCHMARKS: Benchmarks = Benchmarks {{ at: \"2026-12-15T21:26:22Z\", baseline: \"github\", commit: \"{commit}\", recent: 20 }}")), "{rust}");
        let no_spread = benchmarks_rust(&file(vec![profile(json!({ "spread": null }))], json!({})), &["acme"]).unwrap();
        let cpus = benchmarks_rust(&file(vec![profile(json!({ "cpu_models": ["AMD EPYC 9R45"], "threads_per_core": 1 }))], json!({})), &["acme"]).unwrap();
        assert!(cpus.contains("cpu_models: &[\"AMD EPYC 9R45\"], threads_per_core: Some(1) }") && rust.contains("cpu_models: &[], threads_per_core: None }"), "{cpus}");
        assert!(no_spread.contains("spread: None"), "{no_spread}");
        for (f, said) in [
            (String::from("{"), "benchmarks.json: EOF"),
            (file(vec![], json!({ "schema": 2 })), "benchmarks.json: schema 2 (this SuperCI reads 1)"),
            (file(vec![], json!({ "commit": "abc" })), "benchmarks.json: commit is the benchmarks' 40-letter commit"),
            (file(vec![], json!({ "commit": "g".repeat(40) })), "benchmarks.json: commit is the benchmarks' 40-letter commit"),
            (file(vec![profile(json!({ "provider": "nobody" }))], json!({})), "benchmarks.json: nobody is no provider here"),
            (file(vec![profile(json!({ "arch": "riscv" }))], json!({})), "benchmarks.json: acme's arch"),
            (file(vec![profile(json!({ "samples": 5 }))], json!({})), "benchmarks.json: acme has more samples or failures than attempts"),
            (file(vec![profile(json!({ "failed": 5 }))], json!({})), "benchmarks.json: acme has more samples or failures than attempts"),
            (file(vec![profile(json!({ "speed": 0.0 }))], json!({})), "benchmarks.json: acme's speed is above 0"),
            (file(vec![profile(json!({ "extra": 1 }))], json!({})), "benchmarks.json: unknown field `extra`"),
        ] { let e = benchmarks_rust(&f, &["acme"]).unwrap_err(); assert!(e.starts_with(said), "{e}") }
    }
}
