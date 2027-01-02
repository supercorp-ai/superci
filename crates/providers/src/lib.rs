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
/// GitHub's macOS images by the names jobs ask for them by, for a machine that is one of them.
pub const MAC_IMAGES: [&str; 2] = ["macos-26", "xcode-27"];
/// What a price is counted by: a machine's time; the provider's own unit (GitLab's compute minutes, by each machine's
/// `units_per_minute`); vCPUs, physical cores (Modal's: one CPU a job sees, two vCPUs as Modal bills them; see `CpuUnit`), memory (GB or GiB), disk, GPUs or public IPv4 addresses over time; data sent.
pub const METERS: [&str; 10] = ["machine", "unit", "cpu", "core", "memory_gb", "memory_gib", "disk_gb", "gpu", "ipv4", "data_sent_gb"];
/// Meters the tables take as another of theirs: data sent in GiB as GB (a GiB is 1.073741824 GB).
pub const AS_METERS: [(&str, &str, f64); 1] = [("data_sent_gib", "data_sent_gb", 1.073741824)];

/// The meter the tables keep a row's under, and how many of its units one of the row's is.
pub fn table_meter(m: &str) -> Option<(&'static str, f64)> {
    METERS.iter().find(|x| **x == m).map(|x| (*x, 1.0)).or_else(|| AS_METERS.iter().find(|(x, ..)| *x == m).map(|(_, to, f)| (*to, *f)))
}
/// Meters the registry keeps that SuperCI does not price jobs by (yet): requests, starts (a machine or runner launched),
/// jobs, builds, tests, operations (a cache's reads and writes), stored files over time (artifacts, caches, packages)
/// and data received. Rows with them are kept for what they say (the site's compare pages, a CI's whole bill), never
/// built into the program's tables.
pub const MORE_METERS: [&str; 13] = ["request", "start", "job", "build", "test", "operation", "item", "object", "storage_gb", "storage_gib", "data_sent_gib", "data_received_gb", "data_received_gib"];
/// Pers the registry keeps that the program's tables do not: a day or a week of something (GB-days of a cache).
pub const MORE_PERS: [&str; 2] = ["day", "week"];
/// Each what of a meter a price is for: once (a GB sent), or a second, minute, hour or month of it.
pub const PERS: [&str; 5] = ["each", "second", "minute", "hour", "month"];
pub const FREE_KINDS: [&str; 7] = ["none", "minutes", "plan_minutes", "plan_credit", "credit", "trial", "included"];
pub const RESETS: [&str; 3] = ["month", "billing-cycle", "never"];
/// Resets the registry keeps that the program's tables do not (a free amount each day, or each year).
pub const MORE_RESETS: [&str; 3] = ["day", "week", "year"];
pub const HOLDERS: [&str; 2] = ["organization", "account"];
/// Whose a free amount is, beyond an organization's or an account's: each repository's, project's, group's,
/// workspace's or user's (kept, not built in).
pub const MORE_HOLDERS: [&str; 6] = ["repository", "project", "group", "workspace", "user", "machine"];
pub const BASES: [&str; 3] = ["stated", "assumed", "measured"];
pub const SCOPES: [&str; 2] = ["job", "machine"];
/// Time added up over the month and rounded once (Depot's), beyond a job's or a machine's (kept, not built in).
pub const MORE_SCOPES: [&str; 1] = ["month"];
/// How time is rounded to whole increments: up (the program's), down (Azure's VMs) or to the nearest.
pub const ROUNDINGS: [&str; 3] = ["up", "down", "nearest"];
/// A fixed charge, not by use: a plan's fee, a seat, a licence, an add-on (SSO, audit logs), a slot (a job at once,
/// an agent), a resource kept (a static IP, a bucket past the free count) or a minimum (paid when use comes to less).
pub const FEES: [&str; 7] = ["plan", "seat", "licence", "addon", "slot", "resource", "minimum"];
pub const FEE_PERS: [&str; 2] = ["month", "year"];
pub const BILLED: [&str; 2] = ["monthly", "yearly"];
/// What a seat, slot or licence is counted by.
pub const COUNTED: [&str; 10] = ["account", "member", "active-user", "committer", "triggering-user", "purchased", "peak-concurrent", "agent", "repository", "object"];
/// What a tiered fee's tiers are counted in.
pub const TIERED_BY: [&str; 6] = ["launches-per-month", "jobs-per-month", "minutes-per-month", "seats", "lines-of-code", "repositories"];
/// Graduated tiers: each part of the use at its own tier's price (AWS's data sent). Volume: all of it at the price of
/// the tier the whole falls in.
pub const TIER_MODES: [&str; 2] = ["graduated", "volume"];
/// Use within a plan's included amount, or beyond it (Namespace prices the two apart).
pub const USAGES: [&str; 2] = ["included", "beyond"];
/// The provider's own machines, or the customer's (a platform fee for self-hosted runners).
pub const RUNNERS: [&str; 2] = ["hosted", "self-hosted"];
pub const STORAGES: [&str; 10] = ["artifact", "cache", "package", "lfs", "image", "snapshot", "volume", "repository", "object", "database"];
pub const STATES: [&str; 2] = ["running", "stopped"];
/// What a meter counts: what was used (CPU time), what was set aside (memory, whether used or not) or idle time.
pub const PRICE_BASES: [&str; 3] = ["used", "provisioned", "idle"];
pub const TAXES: [&str; 2] = ["excluded", "included"];
pub const PROGRAMS: [&str; 5] = ["open-source", "nonprofit", "education", "startup", "personal"];
pub const REQUIRES: [&str; 7] = ["card", "card-validation", "application", "linked-subscription", "backlink", "credit-balance", CODE];
/// A free amount an account has once its promotion code is entered: whether it was, no one else can see, so it is kept,
/// not built in (a runner kept free only would be charged in an account without it).
pub const CODE: &str = "promotion-code";
pub const ACCOUNTS: [&str; 2] = ["personal", "organization"];
/// What a multiplier multiplies: a price, or how many of the provider's units a minute uses.
pub const MULTIPLIES: [&str; 2] = ["price", "units"];
/// What a cap is for: each machine, each seat, the account.
pub const CAP_PERS: [&str; 3] = ["machine", "seat", "account"];
/// What tiers are counted in: amounts (unless it says), or times the plan's included amount (Boat's starts).
pub const TIERS_OF: [&str; 2] = ["amount", "included"];
pub const SPEND_PERIODS: [&str; 3] = ["day", "week", "month"];
/// What happens past a limit or a free amount: jobs wait, are refused, are billed, the account pauses, or a notice
/// comes first.
pub const ON_EXCEED: [&str; 5] = ["queue", "refuse", "bill", "pause", "notice"];
pub const PACK_UNITS: [&str; 4] = ["minutes", "credits", "usd", "storage_gb"];
pub const DISCOUNTS: [&str; 12] = ["commitment", "sustained", "volume", "yearly", "startup", "open-source", "nonprofit", "education", "personal", "promotion", "referral", "introductory"];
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
    /// The slugs of its other GitHub Apps that take jobs too (an older one many still have): any of them installed is
    /// enough. `github_app` is the one linked.
    #[serde(default)] pub other_github_apps: Vec<String>,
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
    /// The plans it sells, by the ids rows name (`where.plan`, `minutes_by_plan`).
    #[serde(default)] pub plans: Vec<Plan>,
    /// Fixed charges, not by use: plans' fees, seats, licences, add-ons, slots, resources, minimums.
    #[serde(default)] pub fees: Vec<Fee>,
    /// Minutes, credits or dollars bought ahead (packs and top-ups).
    #[serde(default)] pub packs: Vec<Pack>,
    /// Discounts: commitments, sustained use, volume, yearly payment, programmes (startups, open source), promotions.
    #[serde(default)] pub discounts: Vec<Discount>,
    /// Multipliers on prices or units: Modal's regions and non-preemptible capacity, GitLab's open-source projects,
    /// a class of jobs that may wait (Groundbox's and Blacksmith's flex).
    #[serde(default)] pub multipliers: Vec<Multiplier>,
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
    /// The Xcodes on it by version, the one its jobs start with first.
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
    /// Use within a plan's included amount, or beyond it.
    #[serde(default)] pub usage: Option<String>,
    /// The provider's machines (`hosted`) or the customer's own (`self-hosted`).
    #[serde(default)] pub runner: Option<String>,
    /// What is stored: artifacts, caches, packages, LFS, images, snapshots, volumes, repositories.
    #[serde(default)] pub storage: Option<String>,
    /// A machine running, or stopped (and still billed for its disk, its address).
    #[serde(default)] pub state: Option<String>,
    /// Projects in a programme: open source, nonprofits, education, startups, personal use.
    #[serde(default)] pub program: Option<String>,
    /// A kind of operation (R2's class A or B, a read or a write, a retrieval), a word of the provider's.
    #[serde(default)] pub operation: Option<String>,
    /// A class of the same machines (premium, max, flex: jobs that may wait, non-preemptible), a word of the provider's.
    #[serde(default)] pub class: Option<String>,
    /// A size by the provider's name for it (nano: half a CPU; a builder with a bigger disk).
    #[serde(default)] pub size: Option<String>,
    /// While on a trial.
    #[serde(default)] pub trial: Option<bool>,
    /// A person's account or an organization's.
    #[serde(default)] pub account: Option<String>,
    /// With an add-on (a fee's name) bought.
    #[serde(default)] pub addon: Option<String>,
    /// Once at least this much was topped up (Checklane's concurrency), in dollars.
    #[serde(default)] pub topped_up_usd: Option<String>,
    /// Once at least this many teams were referred (Checklane's free minutes).
    #[serde(default)] pub referrals: Option<u32>,
}

impl Where {
    /// Whether it names only what the program's tables know (a row naming more is kept, not built in: the program,
    /// not knowing it, would take the row as holding).
    pub fn built_in(&self) -> bool {
        self.usage.is_none() && self.runner.is_none() && self.storage.is_none() && self.state.is_none() && self.program.is_none() && self.operation.is_none() && self.class.is_none()
            && self.size.is_none() && self.trial.is_none() && self.account.is_none() && self.addon.is_none() && self.topped_up_usd.is_none() && self.referrals.is_none()
    }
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
    /// How many of the meter's what the amount is for (1,000,000 requests); one unless it says.
    #[serde(default)] pub quantity: Option<u64>,
    /// Instead of an amount: prices by how much is used in a month, cheapest last (AWS's data sent).
    #[serde(default)] pub tiers: Vec<Tier>,
    /// How tiers apply: `graduated` (each part at its tier's price; unless it says) or `volume`.
    #[serde(default)] pub tiered: Option<String>,
    /// The most a machine costs in a calendar month (Hetzner's, DigitalOcean's), in the row's currency.
    #[serde(default)] pub cap_per_month: Option<String>,
    /// The most hours of a machine billed in a calendar month (Vultr's 672).
    #[serde(default)] pub cap_hours_per_month: Option<u32>,
    /// What the meter counts: what was used, what was set aside, or idle time.
    #[serde(default)] pub basis: Option<String>,
    /// Whether the amount includes tax (VAT); not said: excluded.
    #[serde(default)] pub tax: Option<String>,
    /// What is counted, for an `item` or `object` meter (a code review, a snapshot).
    #[serde(default)] pub name: Option<String>,
    /// Use is billed in whole blocks of this much (100 GB of storage, 1,000 minutes, 0.1 GB of traffic).
    #[serde(default)] pub block: Option<f64>,
    /// What is stored is billed for at least this many days (R2's Infrequent Access: 30).
    #[serde(default)] pub minimum_days: Option<u32>,
    /// Added to the price the row would otherwise have (a Windows licence on top of the vCPU price).
    #[serde(default)] pub surcharge: bool,
    /// What tiers' `up_to` counts: amounts (unless it says), or times the plan's included amount.
    #[serde(default)] pub tiers_of: Option<String>,
    /// What cap_per_month is for: each machine (unless it says), each seat, the account.
    #[serde(default)] pub cap_per: Option<String>,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

/// A multiplier: on a price, or on how many units a minute uses, where it says; at most `up_to` where the provider
/// gives a range (Modal's regions: 1.15 to 1.75).
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Multiplier {
    pub of: String,
    pub factor: f64,
    #[serde(default)] pub up_to: Option<f64>,
    #[serde(default, rename = "where")] pub at: Where,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

impl Price {
    /// Whether the program's tables take it: a meter it prices jobs by, and only what they know in its where.
    pub fn built_in(&self) -> bool { table_meter(&self.meter).is_some() && PERS.contains(&self.per.as_str()) && self.at.built_in() && !self.surcharge && self.currency.as_deref() != Some("credit") }
    /// Its amount as the program's tables keep it, in billionths for one of its meter's what: a tiered price at its
    /// first tier's (what a job adds to a month's start), a price for many divided by how many.
    pub fn nano_each(&self) -> Result<u64, String> {
        let a = nano(self.amount.as_deref().or(self.tiers.first().map(|t| t.amount.as_str())).unwrap_or("0"))?;
        let q = self.quantity.unwrap_or(1);
        if a % q != 0 { return Err(format!("{} for {q} is finer than a billionth for one: say it for fewer", self.amount.as_deref().unwrap_or_default())) }
        // (A price for a GiB as one for a GB: to the nearest billionth of a dollar.)
        let f = table_meter(&self.meter).map_or(1.0, |(_, f)| f);
        Ok(if f == 1.0 { a / q } else { ((a / q) as f64 / f).round() as u64 })
    }
}

impl Fee {
    /// Whether the program's tables take it: a plan's own fee in dollars, by the month or the year, one amount, on
    /// nothing the tables cannot tell (seats, addons and resources are counted by what is had: not built in).
    pub fn built_in(&self) -> bool {
        self.fee == "plan" && self.currency.as_deref().is_none_or(|c| c == "USD") && ["month", "year"].contains(&self.per.as_str()) && self.amount.is_some()
            && self.tiers.is_empty() && self.at.built_in() && self.min.is_none() && self.included.is_none()
    }
    /// Its amount a month, in billionths of a dollar (a year's, a twelfth).
    pub fn usd_per_month(&self) -> u64 { nano(self.amount.as_deref().unwrap_or("0")).unwrap_or(0) / if self.per == "year" { 12 } else { 1 } }
}

impl Billing {
    /// Whether the program's tables take it (they round up, a job or a machine at a time).
    pub fn built_in(&self) -> bool {
        self.meter.as_deref().is_none_or(|m| METERS.contains(&m)) && self.at.built_in() && self.scope.as_deref().is_none_or(|s| SCOPES.contains(&s)) && self.rounding.as_deref().is_none_or(|r| r == "up")
    }
}

impl Free {
    /// Whether the program's tables take it.
    pub fn built_in(&self) -> bool {
        self.at.built_in() && !self.pooled && !self.per_seat && !self.requires.iter().any(|r| r == CODE) && self.resets.as_deref().is_none_or(|r| RESETS.contains(&r)) && self.per.as_deref().is_none_or(|p| HOLDERS.contains(&p))
            && self.included.iter().all(|i| table_meter(&i.meter).is_some() && PERS.contains(&i.per.as_str()) && i.quantity.is_none()) && self.credit.is_none()
    }
}

/// One tier of a tiered price or fee: its amount up to `up_to` (of the meter in a month, or of what the fee is tiered
/// by); the last has none.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tier { #[serde(default)] pub up_to: Option<f64>, pub amount: String }

/// A plan a provider sells: the id rows name it by, its name, whether it is the one an account has unless it says.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub id: String,
    pub name: String,
    #[serde(default)] pub default: bool,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

/// A fixed charge: a plan's fee, a seat, a licence, an add-on, a slot, a resource or a minimum; its amount (or its
/// tiers, by what `tiered_by` counts) each month or year, billed monthly or yearly; for seats and slots, what each is
/// counted by, how many the plan includes, and the fewest and most.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Fee {
    pub fee: String,
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub amount: Option<String>,
    #[serde(default)] pub tiers: Vec<Tier>,
    #[serde(default)] pub tiered_by: Option<String>,
    #[serde(default)] pub currency: Option<String>,
    pub per: String,
    #[serde(default)] pub billed: Option<String>,
    #[serde(default)] pub counted: Option<String>,
    #[serde(default)] pub included: Option<u32>,
    #[serde(default)] pub min: Option<u32>,
    #[serde(default)] pub max: Option<u32>,
    #[serde(default)] pub tax: Option<String>,
    #[serde(default, rename = "where")] pub at: Where,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

/// Bought ahead: a pack (`size` of a unit for an `amount`) or a top-up (dollars, from `min_amount` to `max_amount`);
/// how long it lasts, whether it rolls over, can be refunded, or is bought again by itself.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pack {
    pub unit: String,
    #[serde(default)] pub size: Option<f64>,
    #[serde(default)] pub amount: Option<String>,
    #[serde(default)] pub min_amount: Option<String>,
    #[serde(default)] pub max_amount: Option<String>,
    #[serde(default)] pub currency: Option<String>,
    #[serde(default)] pub expires_days: Option<u32>,
    #[serde(default)] pub rollover: Option<bool>,
    #[serde(default)] pub refundable: Option<bool>,
    #[serde(default)] pub auto_refill: Option<bool>,
    #[serde(default, rename = "where")] pub at: Where,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

/// A discount: its kind, how much (at most, in percent), for how long a commitment, who may have it.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Discount {
    pub kind: String,
    #[serde(default)] pub percent: Option<f64>,
    #[serde(default)] pub term_months: Option<u32>,
    #[serde(default)] pub eligibility: Option<String>,
    #[serde(default, rename = "where")] pub at: Where,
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
    /// How time is rounded to increments: up (unless it says), down or to the nearest.
    #[serde(default)] pub rounding: Option<String>,
    /// The least a job or machine is billed, in money (DigitalOcean's $0.01), in the prices' currency.
    #[serde(default)] pub minimum_charge: Option<String>,
    /// Setting a machine up is billed, but no more than this (FlameWill's two minutes).
    #[serde(default)] pub boot_billed_up_to_seconds: Option<f64>,
    /// Whether a stopped machine is billed (until it is deleted).
    #[serde(default)] pub stopped_billed: Option<bool>,
    /// Whether a job that fails through the provider's fault is billed.
    #[serde(default)] pub provider_failures_billed: Option<bool>,
    /// The least a machine is billed for, whatever it was asked for (Modal's 0.125 cores, 128 MiB).
    #[serde(default)] pub minimum_cpus: Option<f64>,
    #[serde(default)] pub minimum_memory_gib: Option<f64>,
    /// The provider says so (`stated`), SuperCI assumes it (whole minutes, the most any bills), or a bill showed it.
    pub basis: String,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Included {
    pub meter: String,
    pub per: String,
    pub amount: String,
    /// How many each of the amount is (25,000 of a million rows read: an amount too big to write as one).
    #[serde(default)] pub quantity: Option<u64>,
}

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
    /// With less than this left of the credit, a card on file is charged for more, unless that is turned off there.
    #[serde(default)] pub reload_under_usd: Option<String>,
    /// Credit in another currency (Scaleway's euros): the amount and its currency, kept, not built in.
    #[serde(default)] pub credit: Option<String>,
    #[serde(default)] pub currency: Option<String>,
    #[serde(default)] pub trial_days: Option<u32>,
    #[serde(default)] pub included: Vec<Included>,
    #[serde(default)] pub resets: Option<String>,
    #[serde(default)] pub per: Option<String>,
    /// The offerings it is for (none named: all).
    #[serde(default)] pub offerings: Vec<String>,
    /// For how many days from when the account is made (a trial's credit).
    #[serde(default)] pub valid_days: Option<u32>,
    /// What it needs first: a card, an application, a linked subscription, a link back, a promotion code.
    #[serde(default)] pub requires: Vec<String>,
    /// What happens past it: jobs wait, are refused, are billed, the account pauses.
    #[serde(default)] pub on_exceed: Option<String>,
    /// Shared with the provider's other services and regions (AWS's 100 GB of data sent): kept, not built in.
    #[serde(default)] pub pooled: bool,
    /// Each seat brings this much more.
    #[serde(default)] pub per_seat: bool,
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
    #[serde(default)] pub concurrent_memory_gb: Option<f64>,
    #[serde(default)] pub concurrent_memory_gib: Option<f64>,
    #[serde(default)] pub concurrent_disk_gb: Option<f64>,
    #[serde(default)] pub concurrent_gpus: Option<u32>,
    /// The biggest machine a job may have.
    #[serde(default)] pub largest_cpus: Option<u32>,
    #[serde(default)] pub largest_memory_gb: Option<f64>,
    #[serde(default)] pub largest_memory_gib: Option<f64>,
    #[serde(default)] pub largest_disk_gb: Option<f64>,
    /// Spending: a limit (hard, or not: what runs goes on) and an alert, in dollars a day, week or month, checked every
    /// so many minutes; for one meter where it says (Bitbucket's, each its own).
    #[serde(default)] pub spend_limit_usd: Option<String>,
    #[serde(default)] pub spend_alert_usd: Option<String>,
    #[serde(default)] pub spend_period: Option<String>,
    #[serde(default)] pub spend_hard: Option<bool>,
    #[serde(default)] pub spend_checked_minutes: Option<u32>,
    #[serde(default)] pub meter: Option<String>,
    /// Limits the provider names that have no field: deployments a day, replicas, a volume's size.
    #[serde(default)] pub named: Vec<Named>,
    /// Each seat raises the limits by this much.
    #[serde(default)] pub per_seat: bool,
    /// Each seat raises the plan's limits by this share of them (Boat's 20%), never past `per_seat_up_to_plan`'s.
    #[serde(default)] pub per_seat_percent: Option<f64>,
    #[serde(default)] pub per_seat_up_to_plan: Option<String>,
    /// How many repositories or seats the plan allows.
    #[serde(default)] pub repositories: Option<u32>,
    #[serde(default)] pub seats: Option<u32>,
    /// How many machines may start in a minute, an hour, a day.
    #[serde(default)] pub starts_per_minute: Option<u32>,
    #[serde(default)] pub starts_per_hour: Option<u32>,
    #[serde(default)] pub starts_per_day: Option<u32>,
    /// What happens past it.
    #[serde(default)] pub on_exceed: Option<String>,
    #[serde(default, rename = "where")] pub at: Where,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    pub source: String,
    #[serde(default)] pub notes: Option<String>,
}

impl Limits {
    /// Whether the program's tables take the row: not a spend limit, one meter's, or one that grows with seats.
    pub fn built_in(&self) -> bool { self.at.built_in() && !self.per_seat && self.per_seat_percent.is_none() && self.meter.is_none() && self.spend_limit_usd.is_none() && self.spend_alert_usd.is_none() }
}

/// A limit by the provider's name for it: at most so many, per a minute, hour, day or month if it says.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Named { pub what: String, pub at_most: f64, #[serde(default)] pub per: Option<String> }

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
    if !f.other_github_apps.is_empty() && f.github_app.is_none() || f.other_github_apps.iter().any(|a| !word(a) || f.github_app.as_ref() == Some(a)) {
        return Err(at("other_github_apps are the slugs of its Apps besides github_app".into()))
    }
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
            (Some(i), false) if o.os == "macos" => one_of("image", i, &MAC_IMAGES).map_err(on)?,
            _ => return Err(on("an image for a runner service's Linux machines, or its macOS by GitHub's name, none for others".into())),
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
    // Plans: each once, by an id rows name.
    let mut plans = BTreeSet::new();
    for x in &f.plans {
        let on = |e: String| at(format!("plan {}: {e}", x.id));
        if !word(&x.id) || !plans.insert(x.id.clone()) || x.name.is_empty() { return Err(on("an id of its own, of lowercase letters, digits, . and -, and a name".into())) }
        source(&x.source).map_err(on)?;
        days(&x.from, &x.until).map_err(on)?;
    }
    if f.plans.iter().filter(|x| x.default).count() > 1 { return Err(at("one plan at most is the default".into())) }
    let plan = |p: &str| if plans.contains(p) { Ok(()) } else { Err(format!("plan {p:?} is none of its plans")) };
    let money = |what: &str, a: &str| nano(a).map(|_| ()).map_err(|e| format!("{what}: {e}"));
    let currency = |c: &Option<String>| match c { Some(c) if c != "USD" && c != "credit" && !currencies.contains(c) => Err(format!("currency {c} has no rate in currencies.json")), _ => Ok(()) };
    let tiers = |ts: &[Tier]| -> Result<(), String> {
        let bad = || "tiers: each an amount, each but the last up to more than the one before, the last up to none".to_string();
        // (Its callers' rows have tiers: each looked at.)
        ts.iter().enumerate().try_for_each(|(i, x)| {
            nano(&x.amount)?;
            let last = i + 1 == ts.len();
            match (x.up_to, last) {
                (None, true) => Ok(()),
                (Some(u), false) if u > 0.0 && (i == 0 || ts[i - 1].up_to.is_some_and(|b| b < u)) => Ok(()),
                _ => Err(bad()),
            }
        })?;
        if ts.len() < 2 { return Err("tiers: two at least (one price is an amount)".into()) }
        Ok(())
    };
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
        if let Some(x) = &w.plan { plan(x)? }
        if let Some(x) = &w.usage { one_of("where: usage", x, &USAGES)? }
        if let Some(x) = &w.runner { one_of("where: runner", x, &RUNNERS)? }
        if let Some(x) = &w.storage { one_of("where: storage", x, &STORAGES)? }
        if let Some(x) = &w.state { one_of("where: state", x, &STATES)? }
        if let Some(x) = &w.program { one_of("where: program", x, &PROGRAMS)? }
        if let Some(x) = &w.account { one_of("where: account", x, &ACCOUNTS)? }
        if let Some(x) = &w.topped_up_usd { money("where: topped_up_usd", x)? }
        for (k, x) in [("operation", &w.operation), ("class", &w.class), ("size", &w.size)] {
            if x.as_deref().is_some_and(|x| x.is_empty() || x.len() > 40) { return Err(format!("where: {k} is a short word (1 to 40 letters)")) }
        }
        if let Some(a) = &w.addon { if !f.fees.iter().any(|x| x.fee == "addon" && x.name.as_deref() == Some(a)) { return Err(format!("where: addon {a:?} is none of its add-on fees' names")) } }
        Ok(())
    };
    let meter = |m: &str| if METERS.contains(&m) || MORE_METERS.contains(&m) { Ok(()) } else { Err(format!("meter {m:?} is none of {}, {}", METERS.join(", "), MORE_METERS.join(", "))) };
    // Prices.
    let mut seen = BTreeSet::new();
    for p in &f.prices {
        let on = |e: String| at(format!("a {} price from {}: {e}", p.meter, p.from));
        meter(&p.meter).map_err(on)?;
        if !MORE_PERS.contains(&p.per.as_str()) { one_of("per", &p.per, &PERS).map_err(on)?; }
        check_where(&p.at).map_err(on)?;
        if ["item", "object"].contains(&p.meter.as_str()) != p.name.is_some() { return Err(on("an item or object price names what it counts (and only those)".into())) }
        if p.block.is_some_and(|b| b <= 0.0) { return Err(on("block is above 0".into())) }
        if p.minimum_days == Some(0) { return Err(on("minimum_days is above 0".into())) }
        if let Some(x) = &p.tiers_of { one_of("tiers_of", x, &TIERS_OF).map_err(on)?; if p.tiers.is_empty() { return Err(on("tiers_of says what tiers count: it has none".into())) } }
        if let Some(x) = &p.cap_per { one_of("cap_per", x, &CAP_PERS).map_err(on)?; if p.cap_per_month.is_none() { return Err(on("cap_per says what cap_per_month is for: it has none".into())) } }
        source(&p.source).map_err(on)?;
        let (from, _) = days(&p.from, &p.until).map_err(on)?;
        match (&p.amount, &p.live, p.tiers.is_empty()) {
            // (Live with an amount: the amount when it cannot be read.)
            (Some(a), _, true) => { nano(a).map_err(on)?; }
            (None, Some(_), true) => {}
            (None, None, false) => tiers(&p.tiers).map_err(on)?,
            _ => return Err(on("an amount, tiers, or live: where it is read when needed (one of them)".into())),
        }
        if p.tiered.is_some() && p.tiers.is_empty() { return Err(on("tiered says how tiers apply: it has none".into())) }
        if let Some(x) = &p.tiered { one_of("tiered", x, &TIER_MODES).map_err(on)?; }
        if p.quantity == Some(0) { return Err(on("quantity is above 0".into())) }
        if let Some(c) = &p.cap_per_month { money("cap_per_month", c).map_err(on)?; }
        if p.cap_hours_per_month == Some(0) { return Err(on("cap_hours_per_month is above 0".into())) }
        if let Some(x) = &p.basis { one_of("basis", x, &PRICE_BASES).map_err(on)?; }
        if let Some(x) = &p.tax { one_of("tax", x, &TAXES).map_err(on)?; }
        currency(&p.currency).map_err(on)?;
        if !coming && p.built_in() { p.nano_each().map_err(on)?; }
        if !seen.insert((format!("{:?}", p.at), p.meter.clone(), p.per.clone(), from)) { return Err(on("another row for the same from the same day".into())) }
    }
    // Every offering, at each of its sizes, has a price: its machine's, or the provider's unit's.
    for o in &f.offerings {
        let fits = |w: &Where, cpu: u32| w.offering.as_ref().is_none_or(|x| x == &o.id) && w.os.as_ref().is_none_or(|x| x == &o.os) && w.arch.as_ref().is_none_or(|x| x == &o.arch) && w.cpu.is_none_or(|x| x == cpu);
        // (Its sizes are checked above: one at least.)
        if let Some(cpu) = cpus(&o.cpu).into_iter().find(|cpu| !f.prices.iter().any(|p| (p.meter == "machine" || p.meter == "unit") && fits(&p.at, *cpu))) { return Err(at(format!("offering {} has no price at {cpu} CPUs", o.id))) }
    }
    // Billing: a rule for all, at least (one the program's tables can take, for a provider SuperCI uses). One
    // that has no machines and prices none (Gitea, whose jobs run on machines elsewhere) has nothing to bill.
    if !f.billing.iter().any(|b| b.meter.is_none() && b.at == Where::default() && (coming || b.built_in())) && !((coming || f.offerings.is_empty()) && f.prices.is_empty()) { return Err(at("a billing row for all its meters, with no where".into())) }
    for b in &f.billing {
        let on = |e: String| at(format!("billing from {}: {e}", b.from));
        if let Some(m) = &b.meter { meter(m).map_err(on)?; }
        if let Some(s) = &b.scope { if !MORE_SCOPES.contains(&s.as_str()) { one_of("scope", s, &SCOPES).map_err(on)?; } }
        if let Some(r) = &b.rounding { one_of("rounding", r, &ROUNDINGS).map_err(on)?; }
        if let Some(c) = &b.minimum_charge { money("minimum_charge", c).map_err(on)?; }
        if b.boot_billed_up_to_seconds.is_some_and(|s| !(s > 0.0)) { return Err(on("boot_billed_up_to_seconds is above 0".into())) }
        if [b.minimum_cpus, b.minimum_memory_gib].into_iter().flatten().any(|x| x <= 0.0) { return Err(on("minimum_cpus and minimum_memory_gib are above 0".into())) }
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
            "plan_credit" => match &x.credit_usd_by_plan { Some(p) if !p.is_empty() => { p.iter().try_for_each(|(k, v)| { nano(v)?; plan(k) }).map_err(on)?; true } _ => false },
            "credit" => match (&x.credit_usd, &x.credit, &x.currency) {
                (Some(u), None, None) => nano(u).map(|_| true).map_err(on)?,
                (None, Some(a), Some(_)) => { nano(a).map_err(on)?; currency(&x.currency).map_err(on)?; true }
                _ => false,
            },
            "trial" => x.trial_days.is_some(),
            "included" => !x.included.is_empty(),
            _ => true,
        };
        if !whole { return Err(on(format!("a {} amount says how much", x.kind))) }
        if x.kind != "credit" && (x.credit.is_some() || x.currency.is_some()) { return Err(on("credit and currency are a credit's".into())) }
        if let Some(r) = &x.reload_under_usd {
            if nano(r).map_err(on)? >= x.credit_usd.as_deref().map_or(0, |u| nano(u).unwrap_or(0)) { return Err(on("reload_under_usd is less than its credit_usd".into())) }
        }
        for k in x.minutes_by_plan.iter().flat_map(|p| p.keys()) { plan(k).map_err(on)?; }
        for i in &x.included { meter(&i.meter).map_err(on)?; if !MORE_PERS.contains(&i.per.as_str()) { one_of("per", &i.per, &PERS).map_err(on)?; } nano(&i.amount).map_err(on)?; if i.quantity == Some(0) { return Err(on("quantity is above 0".into())) } }
        if let Some(r) = &x.resets { if !MORE_RESETS.contains(&r.as_str()) { one_of("resets", r, &RESETS).map_err(on)?; } }
        if let Some(p) = &x.per { if !MORE_HOLDERS.contains(&p.as_str()) { one_of("per", p, &HOLDERS).map_err(on)?; } }
        for r in &x.requires { one_of("requires", r, &REQUIRES).map_err(on)?; }
        if let Some(e) = &x.on_exceed { one_of("on_exceed", e, &ON_EXCEED).map_err(on)?; }
        if x.valid_days == Some(0) { return Err(on("valid_days is above 0".into())) }
        if let Some(o) = x.offerings.iter().find(|o| !ids.contains(*o)) { return Err(on(format!("offering {o:?} is none of its offerings"))) }
        check_where(&x.at).map_err(on)?;
        source(&x.source).map_err(on)?;
        days(&x.from, &x.until).map_err(on)?;
    }
    for l in &f.limits {
        let on = |e: String| at(format!("limits from {}: {e}", l.from));
        if let Some(e) = &l.on_exceed { one_of("on_exceed", e, &ON_EXCEED).map_err(on)?; }
        for (k, v) in [("spend_limit_usd", &l.spend_limit_usd), ("spend_alert_usd", &l.spend_alert_usd)] { if let Some(v) = v { money(k, v).map_err(on)?; } }
        if let Some(x) = &l.spend_period { one_of("spend_period", x, &SPEND_PERIODS).map_err(on)?; }
        let spends = l.spend_limit_usd.is_some() || l.spend_alert_usd.is_some();
        if (l.spend_period.is_some() || l.spend_hard.is_some() || l.spend_checked_minutes.is_some()) && !spends { return Err(on("spend_period, spend_hard and spend_checked_minutes are for a spend limit or alert".into())) }
        if let Some(m) = &l.meter { meter(m).map_err(on)?; }
        if l.per_seat_percent.is_some_and(|p| !(p > 0.0 && p <= 100.0)) { return Err(on("per_seat_percent is above 0, at most 100".into())) }
        if let Some(x) = &l.per_seat_up_to_plan { plan(x).map_err(on)?; if l.per_seat_percent.is_none() { return Err(on("per_seat_up_to_plan is for per_seat_percent".into())) } }
        let gb = [l.concurrent_memory_gb, l.concurrent_memory_gib, l.concurrent_disk_gb, l.largest_memory_gb, l.largest_memory_gib, l.largest_disk_gb];
        if gb.into_iter().flatten().any(|x| x <= 0.0) { return Err(on("memory and disk limits are above 0".into())) }
        for n in &l.named {
            if n.what.is_empty() || n.what.len() > 60 { return Err(on("a named limit says what it is (1 to 60 letters)".into())) }
            if n.at_most < 0.0 { return Err(on(format!("{}: at_most is a number, not below none", n.what))) }
            if let Some(p) = &n.per { one_of("per", p, &["minute", "hour", "day", "week", "month"]).map_err(on)?; }
        }
        check_where(&l.at).map_err(on)?;
        source(&l.source).map_err(on)?;
        days(&l.from, &l.until).map_err(on)?;
    }
    for x in &f.fees {
        let on = |e: String| at(format!("a {} fee from {}: {e}", x.fee, x.from));
        one_of("fee", &x.fee, &FEES).map_err(on)?;
        one_of("per", &x.per, &FEE_PERS).map_err(on)?;
        match (&x.amount, x.tiers.is_empty(), &x.tiered_by) {
            (Some(a), true, None) => nano(a).map(|_| ()).map_err(on)?,
            (None, false, Some(by)) => { tiers(&x.tiers).map_err(on)?; one_of("tiered_by", by, &TIERED_BY).map_err(on)?; }
            _ => return Err(on("an amount, or tiers with what they are tiered_by".into())),
        }
        if let Some(b) = &x.billed { one_of("billed", b, &BILLED).map_err(on)?; }
        if let Some(c) = &x.counted { one_of("counted", c, &COUNTED).map_err(on)?; }
        if ["seat", "slot"].contains(&x.fee.as_str()) && x.counted.is_none() { return Err(on("a seat or slot says what it is counted by".into())) }
        if x.name.as_deref().is_some_and(|n| n.is_empty() || n.len() > 60) { return Err(on("a name is short (1 to 60 letters)".into())) }
        if ["addon", "resource"].contains(&x.fee.as_str()) && x.name.is_none() { return Err(on("an add-on or resource is named".into())) }
        if let (Some(a), Some(b)) = (x.min, x.max) { if a > b { return Err(on("min is not above max".into())) } }
        if let Some(t) = &x.tax { one_of("tax", t, &TAXES).map_err(on)?; }
        currency(&x.currency).map_err(on)?;
        check_where(&x.at).map_err(on)?;
        source(&x.source).map_err(on)?;
        days(&x.from, &x.until).map_err(on)?;
    }
    for x in &f.packs {
        let on = |e: String| at(format!("a {} pack from {}: {e}", x.unit, x.from));
        one_of("unit", &x.unit, &PACK_UNITS).map_err(on)?;
        match (x.size, &x.amount, &x.min_amount, &x.max_amount) {
            (Some(s), Some(a), None, None) if s > 0.0 => nano(a).map(|_| ()).map_err(on)?,
            (None, None, Some(lo), hi) if x.unit == "usd" => { let lo = nano(lo).map_err(on)?; if let Some(h) = hi { if nano(h).map_err(on)? < lo { return Err(on("max_amount is not below min_amount".into())) } } }
            _ => return Err(on("a pack has a size and an amount; a top-up (usd) a min_amount, and a max_amount if it has one".into())),
        }
        if x.expires_days == Some(0) { return Err(on("expires_days is above 0".into())) }
        currency(&x.currency).map_err(on)?;
        check_where(&x.at).map_err(on)?;
        source(&x.source).map_err(on)?;
        days(&x.from, &x.until).map_err(on)?;
    }
    for x in &f.discounts {
        let on = |e: String| at(format!("a {} discount from {}: {e}", x.kind, x.from));
        one_of("kind", &x.kind, &DISCOUNTS).map_err(on)?;
        if x.percent.is_some_and(|p| !(p > 0.0 && p <= 100.0)) { return Err(on("percent is above 0, at most 100".into())) }
        if x.term_months == Some(0) { return Err(on("term_months is above 0".into())) }
        check_where(&x.at).map_err(on)?;
        source(&x.source).map_err(on)?;
        days(&x.from, &x.until).map_err(on)?;
    }
    for x in &f.multipliers {
        let on = |e: String| at(format!("a multiplier from {}: {e}", x.from));
        one_of("of", &x.of, &MULTIPLIES).map_err(on)?;
        if x.factor <= 0.0 || x.up_to.is_some_and(|u| u <= x.factor) { return Err(on("factor is above 0; up_to, if it says, above factor".into())) }
        if x.at == Where::default() { return Err(on("a multiplier says where it applies".into())) }
        check_where(&x.at).map_err(on)?;
        source(&x.source).map_err(on)?;
        days(&x.from, &x.until).map_err(on)?;
    }
    for u in &f.cpu_units {
        let on = |e: String| at(format!("cpu_units from {}: {e}", u.from));
        if !["cpu", "core"].contains(&u.meter.as_str()) { return Err(on("meter is cpu or core".into())) }
        let pos = |x: f64| x > 0.0;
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
        rates.iter().try_for_each(|r| { nano(&r.usd)?; days(&r.from, &r.until)?; if r.source.starts_with("https://") { Ok(()) } else { Err("an https source".to_string()) } }).map_err(on)?;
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
        let prices: Vec<&Price> = f.prices.iter().filter(|p| p.built_in()).collect();
        let billing: Vec<&Billing> = f.billing.iter().filter(|b| b.built_in()).collect();
        let free: Vec<&Free> = f.free.iter().filter(|x| x.built_in()).collect();
        let limits: Vec<&Limits> = f.limits.iter().filter(|l| l.built_in()).collect();
        let prices = list(&prices, |p| format!("Price {{ at: {}, meter: Meter::{}, per: Per::{}, amount: {}, currency: {}, live: {}, from_ms: {}, until_ms: {}, source: {} }}",
            where_rust(&p.at), camel(table_meter(&p.meter).map_or(&p.meter, |(m, _)| m)), camel(&p.per), p.nano_each().unwrap_or(0), s(p.currency.as_deref().unwrap_or("USD")), opt(&p.live),
            day_ms(&p.from).unwrap_or(0), day(&p.until), s(&p.source)));
        let billing = list(&billing, |b| format!("Billing {{ at: {}, meter: {}, increment_ms: {}, minimum_ms: {}, grace_ms: {}, scope: Scope::{}, boot_billed: {}, waiting_billed: {}, cancelled_billed: {}, basis: Basis::{}, from_ms: {}, until_ms: {}, source: {} }}",
            where_rust(&b.at), opt_n(b.meter.as_deref().map(|m| format!("Meter::{}", camel(m)))), seconds_ms(b.increment_seconds), seconds_ms(b.minimum_seconds), seconds_ms(b.grace_seconds),
            camel(b.scope.as_deref().unwrap_or("job")), opt_n(b.boot_billed), opt_n(b.waiting_billed), opt_n(b.cancelled_billed), camel(&b.basis), day_ms(&b.from).unwrap_or(0), day(&b.until), s(&b.source)));
        let free = list(&free, |x| {
            let amount = match x.kind.as_str() {
                "minutes" => format!("Free::Minutes({})", x.minutes.unwrap_or(0)),
                "plan_minutes" => format!("Free::Plan(&[{}])", x.minutes_by_plan.as_ref().map_or(String::new(), |p| p.iter().map(|(k, v)| format!("({k:?}, {v})")).collect::<Vec<_>>().join(", "))),
                "plan_credit" => format!("Free::PlanCredit(&[{}])", x.credit_usd_by_plan.as_ref().map_or(String::new(), |p| p.iter().map(|(k, v)| format!("({k:?}, {})", nano(v).unwrap_or(0))).collect::<Vec<_>>().join(", "))),
                "credit" => format!("Free::Credit {{ usd: {} }}", x.credit_usd.as_deref().map_or(0, |u| nano(u).unwrap_or(0))),
                "trial" => format!("Free::Trial {{ minutes: {}, days: {} }}", x.minutes.unwrap_or(0), x.trial_days.unwrap_or(0)),
                "included" => format!("Free::Included(&[{}])", list(&x.included, |i| { let (m, f) = table_meter(&i.meter).unwrap_or((&i.meter, 1.0));
                    format!("(Meter::{}, Per::{}, {})", camel(m), camel(&i.per), (nano(&i.amount).unwrap_or(0) as f64 * f).round() as u64) })),
                _ => "Free::None".into(),
            };
            format!("FreeRow {{ free: {amount}, reload_under: {}, resets: Resets::{}, per: Holder::{}, offerings: &[{}], at: {}, from_ms: {}, until_ms: {}, source: {} }}",
                x.reload_under_usd.as_deref().map_or(0, |u| nano(u).unwrap_or(0)),
                camel(x.resets.as_deref().unwrap_or(if x.kind == "trial" || x.kind == "credit" { "never" } else { "month" })), camel(x.per.as_deref().unwrap_or("organization")),
                list(&x.offerings, |o| s(o)), where_rust(&x.at), day_ms(&x.from).unwrap_or(0), day(&x.until), s(&x.source))
        });
        let limits = list(&limits, |l| format!("Limits {{ longest_job_minutes: {}, concurrent_jobs: {}, concurrent_cpus: {}, at: {}, from_ms: {}, until_ms: {}, source: {} }}",
            opt_n(l.longest_job_minutes), opt_n(l.concurrent_jobs), opt_n(l.concurrent_cpus), where_rust(&l.at), day_ms(&l.from).unwrap_or(0), day(&l.until), s(&l.source)));
        let cpu_units = list(&f.cpu_units, |u| format!("CpuUnit {{ meter: Meter::{}, cpus: {:?}, min_cpus: {}, vcpus: {}, threads_per_core: {}, at: {}, from_ms: {}, until_ms: {}, source: {} }}",
            camel(&u.meter), u.cpus, opt_n(u.min_cpus), u.vcpus.map_or("None".into(), |v| format!("Some({v:?})")), opt_n(u.threads_per_core), where_rust(&u.at), day_ms(&u.from).unwrap_or(0), day(&u.until), s(&u.source)));
        let families = list(&f.families, |x| format!("Family {{ family: {}, threads_per_core: {}, model: {}, source: {} }}", s(&x.family), x.threads_per_core, opt(&x.model), s(&x.source)));
        let sources = f.sources.iter().map(|(id, x)| format!("Source {{ id: {}, url: {}, read_on: {}, quote: {} }}", s(id), s(&x.url), s(&x.read_on), opt(&x.quote))).collect::<Vec<_>>().join(", ");
        let regions = list(&f.regions, |r| format!("Region {{ id: {}, name: {}, country: {} }}", s(&r.id), s(&r.name), opt(&r.country)));
        let plans = list(&f.plans, |x| format!("PlanRow {{ id: {}, name: {}, default: {}, from_ms: {}, until_ms: {} }}", s(&x.id), s(&x.name), x.default, day_ms(&x.from).unwrap_or(0), day(&x.until)));
        let fees: Vec<&Fee> = f.fees.iter().filter(|x| x.built_in()).collect();
        let fees = list(&fees, |x| format!("PlanFee {{ plan: {}, usd_per_month: {}, yearly: {}, at: {}, from_ms: {}, until_ms: {}, source: {} }}",
            opt(&x.at.plan), x.usd_per_month(), x.per == "year", where_rust(&x.at), day_ms(&x.from).unwrap_or(0), day(&x.until), s(&x.source)));
        let logo = logo_rust(&f.id, logo);
        let cap = match f.spend_cap.as_deref() { Some("provider-budget") => "Cap::Budget", Some("superci-counts") => "Cap::Counted", _ => "Cap::StopsItself" };
        format!("Provider {{ word: {}, name: {}, kind: Kind::{}, website: {}, notes: {}, app: {}, other_apps: &[{}], carrier: {}, cap: {cap}, logo: {logo},\n        regions: &[{regions}],\n        plans: &[{plans}],\n        fees: &[{fees}],\n        sources: &[{sources}],\n        machines: &[{offerings}],\n        prices: &[{prices}],\n        billing: &[{billing}],\n        free: &[{free}],\n        limits: &[{limits}],\n        cpu_units: &[{cpu_units}],\n        families: &[{families}] }}",
            s(&f.id), s(&f.name), camel(&f.kind), s(&f.website), opt(&f.notes), opt(&f.github_app), list(&f.other_github_apps, |a| s(a)), f.runs_from_a_computer)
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
        if speed <= 0.0 { return Err(format!("benchmarks.json: {}'s speed is above 0", p.profile)) }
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
            "plans": [{ "id": "free", "name": "Free", "default": true, "from": "2026-12-01", "source": "pricing" }],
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

    /// Everything a provider charges, as the registry keeps it: plans, fixed fees (a plan's, seats, a licence tiered by
    /// launches, add-ons, slots, a resource, a minimum), packs and top-ups, discounts, and prices, billing, free amounts and
    /// limits with what the program's tables do not know (kept, never built in).
    fn charged() -> Value {
        let mut f = service();
        let r = |x: Value| { let mut x = x; x["from"] = json!("2026-12-01"); x["source"] = json!("pricing"); x };
        f["plans"].as_array_mut().unwrap().push(json!({ "id": "pro", "name": "Pro", "from": "2026-12-01", "source": "pricing", "notes": "n" }));
        f["fees"] = json!([
            r(json!({ "fee": "plan", "amount": "20", "per": "month", "billed": "monthly", "where": { "plan": "pro" } })),
            r(json!({ "fee": "plan", "amount": "200", "per": "year", "billed": "yearly", "where": { "plan": "pro" }, "notes": "two months free" })),
            r(json!({ "fee": "seat", "amount": "5", "per": "month", "counted": "member", "included": 1, "min": 1, "max": 50, "where": { "plan": "pro" } })),
            r(json!({ "fee": "licence", "tiers": [{ "up_to": 50000, "amount": "300" }, { "amount": "900" }], "tiered_by": "launches-per-month", "currency": "EUR", "per": "year", "tax": "excluded" })),
            r(json!({ "fee": "addon", "name": "SAML SSO", "amount": "250", "per": "month" })),
            r(json!({ "fee": "slot", "amount": "15", "per": "month", "counted": "peak-concurrent", "where": { "runner": "self-hosted" } })),
            r(json!({ "fee": "resource", "name": "Static IP", "amount": "100", "per": "month" })),
            r(json!({ "fee": "minimum", "amount": "5", "per": "month" }))]);
        f["packs"] = json!([r(json!({ "unit": "minutes", "size": 1000, "amount": "10", "expires_days": 365, "rollover": true })),
            r(json!({ "unit": "usd", "min_amount": "5", "max_amount": "10000", "refundable": true, "auto_refill": true }))]);
        f["discounts"] = json!([r(json!({ "kind": "commitment", "percent": 30, "term_months": 12 })), r(json!({ "kind": "startup", "eligibility": "under 100 staff", "where": { "program": "startup" } }))]);
        let prices = f["prices"].as_array_mut().unwrap();
        for x in [json!({ "meter": "request", "per": "each", "amount": "0.30", "quantity": 1000000 }),
            json!({ "meter": "data_sent_gb", "per": "each", "tiers": [{ "up_to": 10240, "amount": "0.09" }, { "up_to": 51200, "amount": "0.085" }, { "amount": "0.05" }], "tiered": "graduated", "where": { "os": "linux" } }),
            json!({ "where": { "offering": "acme-2", "usage": "beyond", "plan": "pro" }, "meter": "machine", "per": "minute", "amount": "0.006" }),
            json!({ "where": { "storage": "cache", "state": "stopped" }, "meter": "storage_gb", "per": "month", "amount": "0.07", "basis": "provisioned" }),
            json!({ "where": { "region": "eu" }, "meter": "machine", "per": "hour", "amount": "0.0096", "currency": "EUR", "cap_per_month": "5.99", "cap_hours_per_month": 672, "tax": "excluded" }),
            json!({ "meter": "ipv4", "per": "hour", "amount": "0.005", "quantity": 1 })] { prices.push(r(x)); }
        f["billing"].as_array_mut().unwrap().push(r(json!({ "where": { "runner": "hosted" }, "increment_seconds": 60, "rounding": "down", "scope": "month", "minimum_charge": "0.01", "boot_billed_up_to_seconds": 120, "stopped_billed": true, "basis": "stated" })));
        f["free"].as_array_mut().unwrap().push(r(json!({ "kind": "credit", "credit_usd": "300", "reload_under_usd": "5", "valid_days": 90, "requires": ["card"], "on_exceed": "refuse", "resets": "never", "per": "account" })));
        f["free"].as_array_mut().unwrap().push(r(json!({ "kind": "included", "included": [{ "meter": "storage_gb", "per": "month", "amount": "10" }], "resets": "day", "per": "repository", "where": { "plan": "pro" } })));
        f["limits"].as_array_mut().unwrap().push(r(json!({ "where": { "plan": "pro" }, "concurrent_memory_gb": 500, "largest_cpus": 16, "largest_memory_gb": 64, "repositories": 10, "seats": 3,
            "starts_per_minute": 12, "starts_per_hour": 60, "starts_per_day": 200, "on_exceed": "queue" })));
        f
    }

    fn nuanced() -> Value {
        let mut f = charged();
        let r = |x: Value| { let mut x = x; x["from"] = json!("2026-12-01"); x["source"] = json!("pricing"); x };
        let prices = f["prices"].as_array_mut().unwrap();
        for x in [json!({ "meter": "item", "name": "code review", "per": "each", "amount": "1" }),
            json!({ "meter": "object", "name": "snapshot", "per": "day", "amount": "0.0448" }),
            json!({ "meter": "storage_gib", "per": "day", "amount": "0.0048", "block": 100, "where": { "storage": "cache" } }),
            json!({ "meter": "storage_gb", "per": "month", "amount": "0.01", "minimum_days": 30, "where": { "storage": "object", "operation": "class-a" } }),
            json!({ "meter": "cpu", "per": "hour", "amount": "0.04", "surcharge": true, "where": { "os": "windows" } }),
            json!({ "meter": "start", "per": "each", "tiers": [{ "up_to": 1.5, "amount": "0.03" }, { "up_to": 2, "amount": "0.05" }, { "amount": "0.07" }], "tiers_of": "included", "cap_per_month": "80", "cap_per": "seat" }),
            json!({ "meter": "machine", "per": "hour", "amount": "0.00405", "where": { "size": "nano", "class": "flex", "trial": false, "account": "organization", "addon": "SAML SSO" } }),
            json!({ "meter": "unit", "per": "each", "amount": "15", "currency": "credit", "where": { "product": "deploys" } })] { prices.push(r(x)); }
        f["billing"].as_array_mut().unwrap().push(r(json!({ "where": { "class": "sandbox" }, "provider_failures_billed": false, "minimum_cpus": 0.125, "minimum_memory_gib": 0.125, "increment_seconds": 1, "basis": "stated" })));
        f["free"].as_array_mut().unwrap().push(r(json!({ "kind": "included", "included": [{ "meter": "data_sent_gb", "per": "each", "amount": "100" }], "pooled": true, "resets": "week", "requires": ["credit-balance"] })));
        f["free"].as_array_mut().unwrap().push(r(json!({ "kind": "minutes", "minutes": 4000, "per_seat": true, "where": { "referrals": 3 } })));
        f["free"].as_array_mut().unwrap().push(r(json!({ "kind": "credit", "credit": "1000", "currency": "EUR", "valid_days": 365, "where": { "program": "startup" } })));
        f["free"].as_array_mut().unwrap().push(r(json!({ "kind": "included", "included": [{ "meter": "data_sent_gb", "per": "month", "amount": "20000" }], "per": "machine", "resets": "month", "where": { "class": "cx" } })));
        f["limits"].as_array_mut().unwrap().push(r(json!({ "where": { "topped_up_usd": "500" }, "concurrent_cpus": 128, "concurrent_gpus": 10, "concurrent_memory_gib": 61440, "concurrent_disk_gb": 300000,
            "largest_memory_gib": 12, "largest_disk_gb": 20, "per_seat": true, "named": [{ "what": "deployments", "at_most": 100, "per": "day" }, { "what": "replicas", "at_most": 6 }] })));
        f["limits"].as_array_mut().unwrap().push(r(json!({ "spend_limit_usd": "1000", "spend_alert_usd": "250", "spend_period": "month", "spend_hard": false, "spend_checked_minutes": 5, "meter": "machine", "on_exceed": "refuse" })));
        f["multipliers"] = json!([r(json!({ "of": "price", "factor": 1.15, "up_to": 1.75, "where": { "region": "eu" } })), r(json!({ "of": "price", "factor": 3, "where": { "class": "non-preemptible" } })),
            r(json!({ "of": "units", "factor": 0.5, "where": { "program": "open-source" } }))]);
        f["discounts"].as_array_mut().unwrap().push(r(json!({ "kind": "personal", "percent": 100, "eligibility": "personal projects" })));
        f
    }

    /// A row the tables take, changed in one thing they cannot tell, is kept out of them: each thing alone.
    #[test]
    fn a_row_naming_what_the_tables_cannot_tell_is_kept_out_of_them() {
        let file = read(&Folder { name: "acme".into(), ..folder(&charged()) }, &eur()).unwrap();
        let named = |k: &str| serde_json::from_value::<Where>(json!({ k: "x" })).unwrap();
        assert!(Where::default().built_in());
        for k in ["state", "size", "account", "addon"] { assert!(!named(k).built_in(), "{k}") }
        let price = file.prices.iter().find(|p| p.built_in()).unwrap().clone();
        assert!(Price { amount: Some("x".into()), ..price.clone() }.nano_each().is_err());
        // (A GiB price for two: each one's, in GB.)
        assert_eq!(Price { meter: "data_sent_gib".into(), amount: Some("0.08".into()), quantity: Some(2), ..price.clone() }.nano_each(), Ok(37_252_903));
        // (A CPU's hour for two: each one's, as said.)
        assert_eq!(Price { meter: "cpu".into(), amount: Some("0.014".into()), quantity: Some(2), ..price.clone() }.nano_each(), Ok(7_000_000));
        assert!(!Price { per: "day".into(), ..price }.built_in());
        let fee = file.fees.iter().find(|f| f.built_in()).unwrap().clone();
        let tier: Tier = serde_json::from_value(json!({ "amount": "1" })).unwrap();
        assert!(Fee { currency: Some("USD".into()), ..fee.clone() }.built_in());
        for f in [Fee { currency: Some("EUR".into()), ..fee.clone() }, Fee { per: "week".into(), ..fee.clone() }, Fee { amount: None, ..fee.clone() }, Fee { tiers: vec![tier], ..fee.clone() },
            Fee { at: named("state"), ..fee.clone() }, Fee { min: Some(1), ..fee.clone() }, Fee { included: Some(1), ..fee.clone() }] { assert!(!f.built_in(), "{f:?}") }
        let billing = file.billing.iter().find(|b| b.built_in()).unwrap().clone();
        assert!(!Billing { meter: Some("vibes".into()), ..billing.clone() }.built_in() && !Billing { scope: Some("galaxy".into()), ..billing }.built_in());
        let item = |per: &str, quantity: Option<u64>| Included { meter: "machine".into(), per: per.into(), amount: "1".into(), quantity };
        let free = Free { included: vec![item("minute", None)], ..file.free.iter().find(|x| x.built_in()).unwrap().clone() };
        assert!(free.built_in());
        for x in [Free { per_seat: true, ..free.clone() }, Free { per: Some("project".into()), ..free.clone() }, Free { credit: Some("5".into()), ..free.clone() },
            Free { requires: vec![CODE.into()], ..free.clone() }, Free { included: vec![item("day", None)], ..free.clone() }, Free { included: vec![item("minute", Some(1000))], ..free.clone() }] { assert!(!x.built_in(), "{x:?}") }
        let limits = file.limits.iter().find(|l| l.built_in()).unwrap().clone();
        for l in [Limits { per_seat: true, ..limits.clone() }, Limits { spend_limit_usd: Some("5".into()), ..limits.clone() }, Limits { spend_alert_usd: Some("5".into()), ..limits.clone() }] { assert!(!l.built_in(), "{l:?}") }
    }

    #[test]
    fn nuances_are_kept_and_never_reach_the_tables() {
        // (Numbers JSON cannot say, infinities, never reach a check: refused as it is read.)
        assert!(serde_json::from_str::<f64>("1e999").is_err());
        let f = nuanced();
        assert_eq!(said(&f), "");
        let file = read(&Folder { name: "acme".into(), ..folder(&f) }, &eur()).unwrap();
        let currencies = Currencies { schema: None, currencies: BTreeMap::from([("EUR".into(), vec![Rate { usd: "1.05".into(), from: "2026-01-01".into(), until: None, source: "https://ecb.example".into() }])]) };
        let (base, rust) = (super::rust(&[(read(&Folder { name: "acme".into(), ..folder(&charged()) }, &eur()).unwrap(), None)], &currencies), super::rust(&[(file.clone(), None)], &currencies));
        // Not one of the new rows changes what the program knows.
        assert_eq!(base, rust);
        // Data sent priced and included in GiB: the tables' GB, to the nearest billionth of a dollar; an amount for many
        // (25,000 of a million) and a share of the limits a seat adds are kept, not built in.
        let mut g = nuanced();
        g["prices"].as_array_mut().unwrap().push(json!({ "meter": "data_sent_gib", "per": "each", "amount": "0.04", "where": { "os": "windows" }, "from": "2026-12-01", "source": "pricing" }));
        g["free"].as_array_mut().unwrap().push(json!({ "kind": "included", "included": [{ "meter": "data_sent_gib", "per": "each", "amount": "1024" }], "where": { "os": "windows" }, "from": "2026-12-01", "source": "pricing" }));
        g["free"].as_array_mut().unwrap().push(json!({ "kind": "included", "included": [{ "meter": "operation", "per": "each", "amount": "25000", "quantity": 1000000 }], "where": { "os": "linux" }, "from": "2026-12-01", "source": "pricing" }));
        g["limits"].as_array_mut().unwrap().push(json!({ "where": { "plan": "free" }, "per_seat_percent": 20, "per_seat_up_to_plan": "pro", "from": "2026-12-01", "source": "pricing" }));
        assert_eq!(said(&g), "");
        let gf = read(&Folder { name: "acme".into(), ..folder(&g) }, &eur()).unwrap();
        let gr = super::rust(&[(gf.clone(), None)], &currencies);
        assert!(gr.contains("meter: Meter::DataSentGb, per: Per::Each, amount: 37252903,") && gr.contains("Free::Included(&[(Meter::DataSentGb, Per::Each, 1099511627776)])"), "{gr}");
        assert_eq!((super::table_meter("data_sent_gib"), super::table_meter("storage_gib"), gf.free.iter().filter(|x| x.built_in()).count(), gf.limits.iter().filter(|l| l.built_in()).count()),
            (Some(("data_sent_gb", 1.073741824)), None, 3, file.limits.iter().filter(|l| l.built_in()).count()));
        assert_eq!((file.multipliers.len(), file.prices.iter().filter(|p| p.built_in()).count(), file.free.iter().filter(|x| x.built_in()).count()), (3, 6, 2));
        let cases: Vec<(Box<dyn Fn(&mut Value)>, &str)> = vec![
            (Box::new(|f| { f["prices"][9].as_object_mut().unwrap().remove("name"); }), "names what it counts"),
            (Box::new(|f| f["prices"][0]["name"] = json!("x")), "names what it counts"),
            (Box::new(|f| f["prices"][10]["per"] = json!("fortnight")), "per"),
            (Box::new(|f| f["prices"][11]["block"] = json!(0)), "block is above 0"),
            (Box::new(|f| f["prices"][12]["minimum_days"] = json!(0)), "minimum_days is above 0"),
            (Box::new(|f| f["prices"][14]["tiers_of"] = json!("seats")), "tiers_of"),
            (Box::new(|f| f["prices"][9]["tiers_of"] = json!("included")), "it has none"),
            (Box::new(|f| f["prices"][14]["cap_per"] = json!("galaxy")), "cap_per"),
            (Box::new(|f| { f["prices"][14].as_object_mut().unwrap().remove("cap_per_month"); }), "it has none"),
            (Box::new(|f| f["prices"][15]["where"]["account"] = json!("family")), "where: account"),
            (Box::new(|f| f["prices"][15]["where"]["addon"] = json!("Gold")), "none of its add-on fees' names"),
            (Box::new(|f| f["prices"][15]["where"]["size"] = json!("")), "a short word"),
            (Box::new(|f| f["prices"][15]["where"]["class"] = json!("x".repeat(41))), "a short word"),
            (Box::new(|f| f["prices"][15]["where"]["topped_up_usd"] = json!("lots")), "topped_up_usd"),
            (Box::new(|f| f["prices"][16]["currency"] = json!("beans")), "has no rate"),
            (Box::new(|f| f["billing"][3]["minimum_cpus"] = json!(0)), "minimum_cpus and minimum_memory_gib are above 0"),
            (Box::new(|f| f["free"][4]["requires"] = json!(["luck"])), "requires"),
            (Box::new(|f| f["free"][5]["currency"] = json!("beans")), "has no rate"),
            (Box::new(|f| { f["free"][5].as_object_mut().unwrap().remove("currency"); }), "says how much"),
            (Box::new(|f| f["free"][5]["credit_usd"] = json!("5")), "says how much"),
            (Box::new(|f| f["free"][4]["currency"] = json!("EUR")), "are a credit's"),
            (Box::new(|f| f["free"][5]["reload_under_usd"] = json!("5")), "less than its credit_usd"),
            (Box::new(|f| f["free"][5]["reload_under_usd"] = json!("some")), "not a decimal"),
            (Box::new(|f| f["free"][3]["included"][0]["per"] = json!("fortnight")), "per"),
            (Box::new(|f| f["limits"][2]["largest_disk_gb"] = json!(0)), "memory and disk limits are above 0"),
            (Box::new(|f| f["limits"][2]["named"][0]["what"] = json!("")), "says what it is"),
            (Box::new(|f| f["limits"][2]["named"][0]["at_most"] = json!(-1)), "at_most is a number"),
            (Box::new(|f| f["limits"][2]["named"][0]["per"] = json!("year")), "per"),
            (Box::new(|f| f["limits"][3]["spend_limit_usd"] = json!("x")), "spend_limit_usd"),
            (Box::new(|f| f["limits"][3]["spend_period"] = json!("year")), "spend_period"),
            (Box::new(|f| { let l = f["limits"][3].as_object_mut().unwrap(); l.remove("spend_limit_usd"); l.remove("spend_alert_usd"); }), "are for a spend limit or alert"),
            (Box::new(|f| f["limits"][3]["meter"] = json!("vibes")), "meter"),
            (Box::new(|f| f["multipliers"][0]["of"] = json!("tax")), "of"),
            (Box::new(|f| f["multipliers"][0]["factor"] = json!(0)), "factor is above 0"),
            (Box::new(|f| f["multipliers"][0]["up_to"] = json!(1)), "above factor"),
            (Box::new(|f| { f["multipliers"][1].as_object_mut().unwrap().remove("where"); }), "says where it applies"),
            (Box::new(|f| f["multipliers"][1]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["multipliers"][1]["until"] = json!("2026-01-01")), "is not after"),
            (Box::new(|f| f["free"][3]["included"][0]["quantity"] = json!(0)), "quantity is above 0"),
            (Box::new(|f| f["limits"][2]["per_seat_percent"] = json!(0)), "per_seat_percent is above 0"),
            (Box::new(|f| f["limits"][2]["per_seat_up_to_plan"] = json!("gold")), "none of its plans"),
            (Box::new(|f| f["limits"][3]["per_seat_up_to_plan"] = json!("pro")), "is for per_seat_percent"),
            (Box::new(|f| f["prices"][0]["until"] = json!("then")), "not a day"),
            (Box::new(|f| f["offerings"][0]["id"] = json!("")), "an id of its own"),
            (Box::new(|f| f["plans"][1]["id"] = json!("")), "an id of its own"),
            (Box::new(|f| f["prices"][0]["currency"] = json!("USD")), ""),
            (Box::new(|f| f["prices"].as_array_mut().unwrap().push(json!({ "meter": "start", "per": "each", "tiers": [{ "up_to": 0, "amount": "1" }, { "amount": "2" }], "from": "2026-12-01", "source": "pricing" }))), "tiers: each an amount"),
            (Box::new(|f| f["free"][4]["credit"] = json!("5")), "are a credit's"),
            (Box::new(|f| f["free"][5]["credit"] = json!("x")), "not a decimal"),
            (Box::new(|f| { f["limits"][3].as_object_mut().unwrap().remove("spend_limit_usd"); }), ""),
            (Box::new(|f| f["limits"][1]["spend_hard"] = json!(true)), "are for a spend limit or alert"),
            (Box::new(|f| f["limits"][1]["spend_checked_minutes"] = json!(5)), "are for a spend limit or alert"),
            (Box::new(|f| f["limits"][2]["per_seat_percent"] = json!(101)), "at most 100"),
            (Box::new(|f| f["limits"][2]["named"][0]["what"] = json!("x".repeat(61))), "says what it is"),
            (Box::new(|f| f["fees"][6]["name"] = json!("x".repeat(61))), "a name is short"),
            (Box::new(|f| f["packs"][1]["unit"] = json!("minutes")), "a pack has a size"),
            (Box::new(|f| f["discounts"][0]["percent"] = json!(0)), "percent is above 0"),
            (Box::new(|f| f["multipliers"][1]["where"]["os"] = json!("bsd")), "os"),
            (Box::new(|f| f["families"] = json!([{ "family": "", "threads_per_core": 2, "source": "pricing" }])), "lowercase letters and digits"),
            // (At each bound: as many as allowed, the same as the one before, the same as factor.)
            (Box::new(|f| f["offerings"][1]["cpu"] = json!({ "choices": [2, 2] })), "cpu is a number"),
            (Box::new(|f| f["prices"].as_array_mut().unwrap().push(json!({ "meter": "start", "per": "each", "tiers": [{ "up_to": 1, "amount": "1" }, { "up_to": 1, "amount": "2" }, { "amount": "3" }], "from": "2026-12-01", "source": "pricing" }))), "tiers: each an amount"),
            (Box::new(|f| f["fees"][2]["max"] = json!(1)), ""),
            (Box::new(|f| f["multipliers"][0]["up_to"] = json!(1.15)), "above factor"),
            // (At most as long as allowed, and a top-up's most at its least: fine.)
            (Box::new(|f| f["limits"][2]["named"][0]["what"] = json!("x".repeat(60))), ""),
            (Box::new(|f| f["fees"][6]["name"] = json!("x".repeat(60))), ""),
            (Box::new(|f| f["packs"][1]["max_amount"] = json!("5")), ""),
            (Box::new(|f| f["packs"][1]["max_amount"] = json!("4.99")), "max_amount is not below"),
            (Box::new(|f| f["multipliers"][1]["where"]["class"] = json!("x".repeat(40))), ""),
            (Box::new(|f| f["multipliers"][1]["where"]["class"] = json!("x".repeat(41))), "where: class"),
        ];
        for (i, (change, says)) in cases.iter().enumerate() {
            let mut f = nuanced();
            change(&mut f);
            let e = said(&f);
            assert!(if says.is_empty() { e.is_empty() } else { e.contains(says) }, "case {i}: {e:?} does not say {says:?}");
        }
    }

    #[test]
    fn fees_plans_packs_and_discounts_are_kept_and_the_tables_take_only_what_they_know() {
        let f = charged();
        assert_eq!(said(&f), "");
        let file = read(&Folder { name: "acme".into(), ..folder(&f) }, &eur()).unwrap();
        let currencies = Currencies { schema: None, currencies: BTreeMap::from([("EUR".into(), vec![Rate { usd: "1.05".into(), from: "2026-01-01".into(), until: None, source: "https://ecb.example".into() }])]) };
        let rust = rust(&[(file.clone(), None)], &currencies);
        // A price for a million, as one's; a tiered one at its first tier; rows naming what the tables do not know left out.
        assert!(rust.contains("meter: Meter::DataSentGb, per: Per::Each, amount: 90000000,") && rust.contains("meter: Meter::Ipv4, per: Per::Hour, amount: 5000000,"), "{rust}");
        assert!(!rust.contains("Meter::Request") && !rust.contains("Meter::StorageGb") && !rust.contains("amount: 6000000,") && !rust.contains("increment_ms: 60000, minimum_ms: 0, grace_ms: 0, scope: Scope::Month"));
        assert_eq!((file.fees.len(), file.packs.len(), file.discounts.len(), file.plans.len()), (8, 2, 2, 2));
        assert_eq!(file.prices.iter().filter(|p| p.built_in()).count(), 6);
        assert_eq!((file.free.iter().filter(|x| x.built_in()).count(), file.billing.iter().filter(|b| b.built_in()).count()), (2, 2));
        // Too fine for the tables: a price for many that is not a whole billionth for one (fine for a provider coming).
        let fine = |status: Option<&str>| { let mut f = charged(); f["prices"][3]["amount"] = json!("0.000000001"); f["prices"][3]["meter"] = json!("ipv4"); f["prices"][3]["per"] = json!("month");
            if let Some(s) = status { f["status"] = json!(s); f["coming"] = json!({ "runners": "Jobs." }); } said(&f) };
        assert!(fine(None).contains("finer than a billionth"));
        assert_eq!(fine(Some("coming")), "");
        let cases: Vec<(Box<dyn Fn(&mut Value)>, &str)> = vec![
            (Box::new(|f| f["plans"][1]["id"] = json!("free")), "an id of its own"),
            (Box::new(|f| f["plans"][1]["name"] = json!("")), "and a name"),
            (Box::new(|f| f["plans"][1]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["plans"][1]["until"] = json!("2026-01-01")), "is not after"),
            (Box::new(|f| f["plans"][1]["default"] = json!(true)), "one plan at most is the default"),
            (Box::new(|f| f["fees"][0]["where"]["plan"] = json!("gold")), "plan \"gold\" is none of its plans"),
            (Box::new(|f| f["free"] = json!([{ "kind": "plan_minutes", "minutes_by_plan": { "gold": 1 }, "from": "2026-12-01", "source": "pricing" }])), "none of its plans"),
            (Box::new(|f| f["free"] = json!([{ "kind": "plan_credit", "credit_usd_by_plan": { "gold": "1" }, "from": "2026-12-01", "source": "pricing" }])), "none of its plans"),
            (Box::new(|f| f["prices"][3]["where"]["usage"] = json!("over")), "where: usage"),
            (Box::new(|f| f["prices"][3]["where"]["runner"] = json!("own")), "where: runner"),
            (Box::new(|f| f["prices"][3]["where"]["storage"] = json!("disk")), "where: storage"),
            (Box::new(|f| f["prices"][3]["where"]["state"] = json!("asleep")), "where: state"),
            (Box::new(|f| f["prices"][3]["where"]["program"] = json!("friends")), "where: program"),
            (Box::new(|f| f["prices"][3]["meter"] = json!("pixel")), "meter \"pixel\" is none of"),
            (Box::new(|f| f["prices"][4]["amount"] = json!("1")), "(one of them)"),
            (Box::new(|f| f["prices"][4]["tiers"] = json!([{ "amount": "1" }])), "two at least"),
            (Box::new(|f| f["prices"][4]["tiers"][1]["up_to"] = json!(100)), "the one before"),
            (Box::new(|f| f["prices"][4]["tiers"][2]["up_to"] = json!(99999)), "the last up to none"),
            (Box::new(|f| f["prices"][4]["tiers"][0]["amount"] = json!("x")), "not a decimal"),
            (Box::new(|f| f["prices"][4]["tiered"] = json!("stacked")), "tiered"),
            (Box::new(|f| f["prices"][3]["tiered"] = json!("volume")), "it has none"),
            (Box::new(|f| f["prices"][3]["quantity"] = json!(0)), "quantity is above 0"),
            (Box::new(|f| f["prices"][7]["cap_per_month"] = json!("lots")), "cap_per_month"),
            (Box::new(|f| f["prices"][7]["cap_hours_per_month"] = json!(0)), "cap_hours_per_month is above 0"),
            (Box::new(|f| f["prices"][6]["basis"] = json!("felt")), "basis"),
            (Box::new(|f| f["prices"][7]["tax"] = json!("some")), "tax"),
            (Box::new(|f| f["prices"][7]["currency"] = json!("GBP")), "currency GBP has no rate"),
            (Box::new(|f| f["billing"][2]["rounding"] = json!("sideways")), "rounding"),
            (Box::new(|f| f["billing"][2]["scope"] = json!("week")), "scope"),
            (Box::new(|f| f["billing"][2]["meter"] = json!("pixel")), "is none of"),
            (Box::new(|f| f["billing"][2]["minimum_charge"] = json!("a cent")), "minimum_charge"),
            (Box::new(|f| f["billing"][2]["boot_billed_up_to_seconds"] = json!(0)), "boot_billed_up_to_seconds is above 0"),
            (Box::new(|f| f["billing"][0]["rounding"] = json!("down")), "a billing row for all its meters"),
            (Box::new(|f| f["free"][1]["requires"] = json!(["a smile"])), "requires"),
            (Box::new(|f| f["free"][1]["on_exceed"] = json!("explode")), "on_exceed"),
            (Box::new(|f| f["free"][1]["valid_days"] = json!(0)), "valid_days is above 0"),
            (Box::new(|f| f["free"][2]["resets"] = json!("hourly")), "resets"),
            (Box::new(|f| f["free"][2]["per"] = json!("galaxy")), "per"),
            (Box::new(|f| f["free"][2]["included"][0]["meter"] = json!("pixel")), "is none of"),
            (Box::new(|f| f["limits"][1]["on_exceed"] = json!("explode")), "on_exceed"),
            (Box::new(|f| f["fees"][0]["fee"] = json!("tip")), "fee \"tip\""),
            (Box::new(|f| f["fees"][0]["per"] = json!("week")), "per \"week\""),
            (Box::new(|f| f["fees"][0]["amount"] = json!("x")), "not a decimal"),
            (Box::new(|f| { f["fees"][0].as_object_mut().unwrap().remove("amount"); }), "an amount, or tiers"),
            (Box::new(|f| { f["fees"][3].as_object_mut().unwrap().remove("tiered_by"); }), "an amount, or tiers"),
            (Box::new(|f| f["fees"][3]["tiered_by"] = json!("moods")), "tiered_by"),
            (Box::new(|f| f["fees"][3]["tiers"] = json!([{ "up_to": 1, "amount": "1" }, { "up_to": 2, "amount": "2" }])), "the last up to none"),
            (Box::new(|f| f["fees"][0]["billed"] = json!("weekly")), "billed"),
            (Box::new(|f| f["fees"][2]["counted"] = json!("heads")), "counted"),
            (Box::new(|f| { f["fees"][2].as_object_mut().unwrap().remove("counted"); }), "says what it is counted by"),
            (Box::new(|f| f["fees"][4]["name"] = json!("")), "a name is short"),
            (Box::new(|f| { f["fees"][6].as_object_mut().unwrap().remove("name"); }), "is named"),
            (Box::new(|f| f["fees"][2]["min"] = json!(60)), "min is not above max"),
            (Box::new(|f| f["fees"][3]["tax"] = json!("some")), "tax"),
            (Box::new(|f| f["fees"][3]["currency"] = json!("GBP")), "currency GBP has no rate"),
            (Box::new(|f| f["fees"][0]["where"]["os"] = json!("plan9")), "where: os"),
            (Box::new(|f| f["fees"][0]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["fees"][0]["until"] = json!("2026-01-01")), "is not after"),
            (Box::new(|f| f["packs"][0]["unit"] = json!("hugs")), "unit"),
            (Box::new(|f| f["packs"][0]["size"] = json!(0)), "a pack has a size and an amount"),
            (Box::new(|f| f["packs"][0]["amount"] = json!("x")), "not a decimal"),
            (Box::new(|f| f["packs"][1]["min_amount"] = json!("x")), "not a decimal"),
            (Box::new(|f| f["packs"][1]["max_amount"] = json!("x")), "not a decimal"),
            (Box::new(|f| f["packs"][1]["max_amount"] = json!("1")), "max_amount is not below min_amount"),
            (Box::new(|f| f["packs"][0]["expires_days"] = json!(0)), "expires_days is above 0"),
            (Box::new(|f| f["packs"][0]["currency"] = json!("GBP")), "currency GBP has no rate"),
            (Box::new(|f| f["packs"][0]["where"]["os"] = json!("plan9")), "where: os"),
            (Box::new(|f| f["packs"][0]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["packs"][0]["until"] = json!("2026-01-01")), "is not after"),
            (Box::new(|f| f["discounts"][0]["kind"] = json!("friendly")), "kind"),
            (Box::new(|f| f["discounts"][0]["percent"] = json!(120)), "percent is above 0"),
            (Box::new(|f| f["discounts"][0]["term_months"] = json!(0)), "term_months is above 0"),
            (Box::new(|f| f["discounts"][0]["where"]["os"] = json!("plan9")), "where: os"),
            (Box::new(|f| f["discounts"][0]["source"] = json!("nowhere")), "is none of its sources"),
            (Box::new(|f| f["discounts"][0]["until"] = json!("2026-01-01")), "is not after"),
        ];
        for (i, (change, want)) in cases.iter().enumerate() { let mut f = charged(); change(&mut f); let got = said(&f); assert!(if want.is_empty() { got.is_empty() } else { got.contains(want) }, "case {i}: {got:?} wants {want:?}") }
    }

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
        for (c, why) in [(json!({}), "says what SuperCI will do there"), (Value::Null, "says what SuperCI will do there"), (json!({ "runners": "" }), "short"), (json!({ "runners": "x".repeat(81) }), "short"), (json!({ "runners": "x".repeat(80) }), "")] {
            let got = said(&soon(c.clone()));
            assert!(if why.is_empty() { got.is_empty() } else { got.contains(why) }, "{c}: {got}")
        }
        assert!(said(&json!({ "id": "acme", "name": "Acme", "type": "cloud", "website": "https://acme.example", "status": "soon", "coming": { "runners": "x" } })).contains("status"));
        assert!(spoiled(|f| f["coming"] = json!({ "runners": "x" })).contains("whose status is coming"));
        // Rows of any kind need their sources; prices, their billing row.
        for kind in ["offerings", "prices", "billing"] {
            let mut rows = soon(json!({ "runners": "Jobs." }));
            rows[kind] = service()[kind].clone();
            assert!(said(&rows).contains("it names its sources"), "{kind}: {}", said(&rows));
        }
        priced["prices"][0]["source"] = "pricing".into();
        priced["billing"] = json!([]);
        assert!(said(&priced).contains("a billing row for all its meters"), "{}", said(&priced));
        // (One SuperCI uses, too, where it has machines or a price: a code host with neither has nothing to bill.)
        let host = |rows: Value| { let mut f = json!({ "id": "acme", "name": "Acme", "type": "code-host", "website": "https://acme.example", "sources": service()["sources"], "plans": service()["plans"] }); f.as_object_mut().unwrap().extend(rows.as_object().unwrap().clone()); said(&f) };
        assert_eq!(host(json!({})), "");
        let priced = host(json!({ "prices": [service()["prices"][1]] }));
        assert!(priced.contains("a billing row for all its meters"), "{priced}");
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
        assert_eq!(spoiled(|f| { f["offerings"][0]["os"] = json!("macos"); f["offerings"][0]["image"] = json!("macos-26"); }), "");
        assert!(spoiled(|f| f["offerings"][0]["os"] = json!("windows")).contains("none for others"));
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
            (Box::new(|f| f["other_github_apps"] = json!(["Acme CI"])), "besides github_app"),
            (Box::new(|f| f["other_github_apps"] = json!(["acme-ci"])), "besides github_app"),
            (Box::new(|f| { f["type"] = json!("cloud"); f["other_github_apps"] = json!(["acme-ci-two"]); f.as_object_mut().unwrap().remove("github_app"); }), "besides github_app"),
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
            (Box::new(|f| { f["prices"][2].as_object_mut().unwrap().remove("live"); }), "an amount, tiers, or live"),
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
        for (i, (change, want)) in cases.iter().enumerate() { let got = spoiled(change); assert!(if want.is_empty() { got.is_empty() } else { got.contains(want) }, "case {i}: {got:?} wants {want:?}") }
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
        assert_eq!(read_currencies(r#"{ "currencies": {} }"#).map(|c| c.currencies.len()), Ok(0));
        // (No providers at all: those listed are missing.)
        assert!(check_all(&[], &ok.to_string()).err().is_some_and(|e| e.contains("is missing")));
        for bad in [json!({ "currencies": { "USD": [{ "usd": "1", "from": "2026-01-01", "source": "https://x" }] } }), json!({ "currencies": { "EU": [{ "usd": "1", "from": "2026-01-01", "source": "https://x" }] } }), json!({ "currencies": { "eur": [{ "usd": "1", "from": "2026-01-01", "source": "https://x" }] } }),
            json!({ "currencies": { "EUR": [] } }), json!({ "currencies": { "EUR": [{ "usd": "x", "from": "2026-01-01", "source": "https://x" }] } }),
            json!({ "currencies": { "EUR": [{ "usd": "1", "from": "then", "source": "https://x" }] } }), json!({ "currencies": { "EUR": [{ "usd": "1", "from": "2026-01-01", "source": "http://x" }] } }), json!({}),
            json!({ "currencies": { "EUR": [{ "usd": "1", "from": "2026-01-01", "until": "then", "source": "https://x" }] } })] {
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
        cloud["plans"].as_array_mut().unwrap().push(json!({ "id": "team", "name": "Team", "from": "2026-12-01", "source": "pricing" }));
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
        assert!(benchmarks_rust(&file(vec![], json!({})), &["acme"]).unwrap().contains("pub static SPEEDS: [Speed; 0]"));
        assert!(benchmarks_rust(&file(vec![profile(json!({ "failed": 4 }))], json!({})), &["acme"]).is_ok());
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
