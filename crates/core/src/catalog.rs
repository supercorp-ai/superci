//! The provider catalog: every provider SuperCI knows (runner services reached by a label, the clouds it starts
//! machines on, the code hosts' own runners), what they offer, and their prices, billing rules, free amounts and
//! limits over time. The one source is `providers/<id>/provider.json`; Core's build script checks those files and
//! writes them here as statics (`providers_file`), so nothing is read or parsed while the program runs.
//!
//! Everything that can change is dated rows. The row for a time is the one in effect then that names the most of what
//! is asked about (an offering over its OS, a region over none), the latest begun among equals; for a time before any
//! row, the first. Money is nano-dollars, exactly.

/// Billionths: nano-dollars, or a count in billionths (an included amount).
pub type Nano = u64;

/// Dollars (or the count) of an amount in billionths.
pub fn usd(n: Nano) -> f64 { n as f64 / 1e9 }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind { RunnerService, Cloud, CodeHost }

/// How using more than the free amount is kept from costing anything: the provider stops by itself (no card, a trial
/// that ends), a budget the team sets at the provider stops it (GitHub's "stop usage"), or SuperCI counts and stops
/// sending jobs while what is left could still be used by the jobs running.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cap { StopsItself, Budget, Counted }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Meter { Machine, Unit, Cpu, Core, MemoryGb, MemoryGib, DiskGb, Gpu, Ipv4, DataSentGb }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Per { Each, Second, Minute, Hour, Month }

impl Per {
    /// Its length in milliseconds (none for `Each`; a month as 730 hours, as AWS counts one).
    pub fn ms(self) -> Option<u64> { match self { Per::Each => None, Per::Second => Some(1000), Per::Minute => Some(60_000), Per::Hour => Some(3_600_000), Per::Month => Some(730 * 3_600_000) } }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Repos { Public, Private }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Scope { Job, Machine }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Basis { Stated, Assumed, Measured }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Resets { Month, BillingCycle, Never }

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Holder { Organization, Account }

/// A free amount: none, minutes, minutes by the organization's plan, credit, a trial (minutes over some days), or
/// usage included (meter, what of it, how much in billionths).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Free { None, Minutes(u32), Plan(&'static [(&'static str, u32)]), PlanCredit(&'static [(&'static str, Nano)]), Credit { usd: Nano }, Trial { minutes: u32, days: u32 }, Included(&'static [(Meter, Per, Nano)]) }

impl Free {
    /// Its credit in dollars, when it is one (none: 0).
    pub fn credit_usd(self) -> f64 { if let Free::Credit { usd: n } = self { usd(n) } else { 0.0 } }
}

/// What a row is for; all it names must hold for what is asked.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Where {
    pub offering: Option<&'static str>, pub os: Option<&'static str>, pub arch: Option<&'static str>, pub cpu: Option<u32>,
    pub region: Option<&'static str>, pub plan: Option<&'static str>, pub repos: Option<Repos>, pub gpu: Option<&'static str>, pub product: Option<&'static str>,
    pub capacity: Option<&'static str>, pub accounts_from_ms: Option<u64>, pub accounts_before_ms: Option<u64>,
}

/// What a price, rule or amount is asked for: a machine (at a size, for one with sizes to choose from), a region, the
/// organization's plan, public or private repositories, a GPU, a product, when the account was made. What is not
/// known is left out: a row that names it then does not hold.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ctx<'a> {
    pub machine: Option<&'a Machine>, pub cpu: Option<u32>, pub region: Option<&'a str>, pub plan: Option<&'a str>, pub repos: Option<Repos>,
    pub gpu: Option<&'a str>, pub product: Option<&'a str>, pub capacity: Option<&'a str>, pub account_from_ms: Option<u64>,
}

impl<'a> Ctx<'a> {
    pub fn machine(m: &'a Machine) -> Self { Ctx { machine: Some(m), ..Ctx::default() } }
    pub fn region(region: &'a str) -> Self { Ctx { region: Some(region), ..Ctx::default() } }
    pub fn product(product: &'a str) -> Self { Ctx { product: Some(product), ..Ctx::default() } }
    pub fn gpu(gpu: &'a str) -> Self { Ctx { gpu: Some(gpu), ..Ctx::default() } }
}

impl Where {
    /// How much of what is asked this row names (an offering most), or none when something it names does not hold.
    pub fn fit(&self, c: &Ctx) -> Option<u32> {
        let m = c.machine;
        let mut n = 0;
        let mut one = |named: bool, holds: bool, weight: u32| { if named { if holds { n += weight; true } else { false } } else { true } };
        let cpu = c.cpu.or(m.filter(|m| m.sizes == Sizes::One).map(|m| m.cpu));
        let ok = one(self.offering.is_some(), m.is_some_and(|m| Some(m.id) == self.offering), 16)
            && one(self.os.is_some(), m.is_some_and(|m| Some(m.os) == self.os), 1)
            && one(self.arch.is_some(), m.is_some_and(|m| Some(m.arch) == self.arch), 1)
            && one(self.cpu.is_some(), cpu.is_some() && cpu == self.cpu, 1)
            && one(self.region.is_some(), c.region.is_some() && c.region == self.region, 1)
            && one(self.plan.is_some(), c.plan.is_some() && c.plan == self.plan, 1)
            && one(self.repos.is_some(), c.repos.is_some() && c.repos == self.repos, 1)
            && one(self.gpu.is_some(), c.gpu.or(m.and_then(|m| m.gpu)).is_some_and(|g| Some(g) == self.gpu), 1)
            && one(self.product.is_some(), c.product.is_some() && c.product == self.product, 1)
            && one(self.capacity.is_some(), c.capacity.is_some() && c.capacity == self.capacity, 1)
            && one(self.accounts_from_ms.is_some(), c.account_from_ms.zip(self.accounts_from_ms).is_some_and(|(a, f)| a >= f), 1)
            && one(self.accounts_before_ms.is_some(), c.account_from_ms.zip(self.accounts_before_ms).is_some_and(|(a, b)| a < b), 1);
        ok.then_some(n)
    }
}

/// A row that holds over days, for some of what can be asked.
pub trait Dated {
    fn at(&self) -> &Where;
    fn span(&self) -> (u64, Option<u64>);
}

macro_rules! dated { ($($t:ty),*) => { $(impl Dated for $t { fn at(&self) -> &Where { &self.at } fn span(&self) -> (u64, Option<u64>) { (self.from_ms, self.until_ms) } })* } }

/// The row for what is asked at a time: of those in effect then, the one naming most (the latest begun among
/// equals); before any is in effect, the first to be.
pub fn pick<'r, T: Dated>(rows: impl IntoIterator<Item = &'r T>, c: &Ctx, at_ms: u64) -> Option<&'r T> {
    let (mut now, mut first): (Option<(u32, u64, &T)>, Option<(u32, u64, &T)>) = (None, None);
    for r in rows {
        let Some(n) = r.at().fit(c) else { continue };
        let (from, until) = r.span();
        if from <= at_ms && until.is_none_or(|u| at_ms < u) {
            if now.is_none_or(|(bn, bf, _)| (n, from) > (bn, bf)) { now = Some((n, from, r)) }
        } else if from > at_ms && first.is_none_or(|(bn, bf, _)| n > bn || (n == bn && from < bf)) {
            first = Some((n, from, r))
        }
    }
    now.or(first).map(|x| x.2)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source { pub id: &'static str, pub url: &'static str, pub read_on: &'static str, pub quote: Option<&'static str> }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Region { pub id: &'static str, pub name: &'static str, pub country: Option<&'static str> }

/// A provider's plan (`providers/<word>/provider.json`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanRow { pub id: &'static str, pub name: &'static str, pub default: bool, pub from_ms: u64, pub until_ms: Option<u64> }

/// A plan's own fee, a month (a yearly one's twelfth, `yearly`), in billionths of a dollar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanFee { pub plan: Option<&'static str>, pub usd_per_month: Nano, pub yearly: bool, pub at: Where, pub from_ms: u64, pub until_ms: Option<u64>, pub source: &'static str }

/// What a machine has, as its provider says (none: not said).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capabilities {
    pub nested_virt: Option<bool>, pub docker: Option<bool>, pub sudo: Option<bool>, pub ipv6: Option<bool>, pub fixed_outbound_address: Option<bool>,
    pub macos: Option<&'static str>, pub xcode: &'static [&'static str],
}

/// One size, or sizes to choose from: CPUs, and GB of memory a CPU (between two).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sizes { One, Choose { cpu: &'static [u32], ram_gb_per_cpu: (f64, f64) } }

/// One of a provider's offerings: by its label (with `{cpu}` and `{ram_gb}` in it for sizes to choose from; empty
/// where its owners name it), what it is, how many of the provider's units a minute of it uses (GitHub: a Windows
/// minute is two free minutes; GitLab: compute minutes), what it has, the machine the same label is in a public
/// repository (GitHub's Linux labels), and when it was offered. `cpu` and `ram_gb`: its size, or its smallest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Machine {
    pub id: &'static str, pub label: &'static str, pub aliases: &'static [&'static str], pub os: &'static str, pub arch: &'static str, pub ubuntu: &'static str,
    pub cpu: u32, pub ram_gb: u32, pub sizes: Sizes, pub disk_gb: Option<u32>, pub gpu: Option<&'static str>,
    pub factor: f64, pub factor_per_cpu: bool, pub caps: Capabilities, pub public: Option<(u32, u32)>,
    /// Reached only by naming its label, never picked for a size asked.
    pub by_label_only: bool, pub from_ms: u64, pub until_ms: Option<u64>,
    /// Its processor's model, and threads per physical core, where known (see `providers_file::Processor`).
    pub model: Option<&'static str>, pub threads_per_core: Option<u32>,
}

/// What one unit of a CPU meter is (see `providers_file::CpuUnit`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuUnit { pub meter: Meter, pub cpus: f64, pub min_cpus: Option<u32>, pub vcpus: Option<f64>, pub threads_per_core: Option<u32>, pub at: Where, pub from_ms: u64, pub until_ms: Option<u64>, pub source: &'static str }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Price { pub at: Where, pub meter: Meter, pub per: Per, pub amount: Nano, pub currency: &'static str, pub live: Option<&'static str>, pub from_ms: u64, pub until_ms: Option<u64>, pub source: &'static str }

/// How a provider rounds time before it bills it: up to whole increments, at least the minimum, the first `grace_ms`
/// past an increment not counted (Namespace: 70 seconds is a minute); for a job or a machine; whether boot, waiting
/// and cancelled jobs are billed (none: not said); whether the provider says so, SuperCI assumes it (whole minutes,
/// the most any bills), or a bill showed it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Billing {
    pub at: Where, pub meter: Option<Meter>, pub increment_ms: u64, pub minimum_ms: u64, pub grace_ms: u64, pub scope: Scope,
    pub boot_billed: Option<bool>, pub waiting_billed: Option<bool>, pub cancelled_billed: Option<bool>, pub basis: Basis, pub from_ms: u64, pub until_ms: Option<u64>, pub source: &'static str,
}

/// A free amount from a day on: how much of a credit is left when a card there is charged for more (0: not before it is
/// gone), how it resets, whose it is, the offerings it is for (none named: all).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreeRow { pub free: Free, pub reload_under: Nano, pub resets: Resets, pub per: Holder, pub offerings: &'static [&'static str], pub at: Where, pub from_ms: u64, pub until_ms: Option<u64>, pub source: &'static str }

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits { pub longest_job_minutes: Option<u32>, pub concurrent_jobs: Option<u32>, pub concurrent_cpus: Option<u32>, pub at: Where, pub from_ms: u64, pub until_ms: Option<u64>, pub source: &'static str }

/// What a unit of a currency was in nano-dollars, over days.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate { pub usd: Nano, pub from_ms: u64, pub until_ms: Option<u64> }

dated!(Price, Billing, FreeRow, Limits, CpuUnit);

#[derive(Debug, PartialEq)]
pub struct Provider {
    /// SuperCI's word for it (its id), as in the order list.
    pub word: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub website: &'static str,
    pub notes: Option<&'static str>,
    /// Its GitHub App's slug (`github.com/apps/<slug>`), as the provider's own page links it. None: GitHub's own.
    pub app: Option<&'static str>,
    /// Its other Apps that take jobs too: any one of them installed is enough.
    pub other_apps: &'static [&'static str],
    /// Whether a job of a run from a computer can be carried there.
    pub carrier: bool,
    pub cap: Cap,
    /// Its logo (its type and bytes), from its folder (every provider has one): with the `logos` feature alone.
    pub logo: Option<(&'static str, &'static [u8])>,
    pub regions: &'static [Region],
    pub plans: &'static [PlanRow],
    pub fees: &'static [PlanFee],
    pub sources: &'static [Source],
    pub machines: &'static [Machine],
    pub prices: &'static [Price],
    pub billing: &'static [Billing],
    pub free: &'static [FreeRow],
    pub limits: &'static [Limits],
    /// What a unit of each CPU meter is, for a cloud priced by them.
    pub cpu_units: &'static [CpuUnit],
    /// Its machine families' processors, where known (see `providers_file::Family`).
    pub families: &'static [Family],
}

/// A machine family's processor (see `providers_file::Family`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Family { pub family: &'static str, pub threads_per_core: u32, pub model: Option<&'static str>, pub source: &'static str }

/// A benchmark profile: a provider's machine by its label, and how it ran the standard workloads (superci-benchmarks):
/// its speed against the baseline (GitHub's runner: 1), the spread of its times (standard deviation of log time), its
/// median wait for a machine, and its recent failures.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speed { pub provider: &'static str, pub label: &'static str, pub cpu: u32, pub ram_gb: u32, pub arch: &'static str, pub speed: f64, pub workloads: u32, pub spread: Option<f64>, pub samples: u32, pub queue_ms: Option<u64>, pub failed: u32, pub attempts: u32, pub cpu_models: &'static [&'static str], pub threads_per_core: Option<u32> }
/// Which benchmarks the speeds are: when the latest round ran, its baseline, and the benchmarks' commit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Benchmarks { pub at: &'static str, pub baseline: &'static str, pub commit: &'static str, pub recent: u32 }

/// A provider SuperCI cannot use yet (`"status": "coming"` in its file): listed with what SuperCI will do there, never
/// sent a job or priced.
#[derive(Debug)]
pub struct Coming {
    pub word: &'static str,
    pub name: &'static str,
    pub kind: Kind,
    pub website: &'static str,
    pub logo: Option<(&'static str, &'static [u8])>,
    /// What SuperCI will do there: run jobs on its machines, keep a control plane there, or a code host's runners.
    pub runners: Option<&'static str>,
    pub control_plane: Option<&'static str>,
    pub code_host: Option<&'static str>,
}

include!(concat!(env!("OUT_DIR"), "/providers.rs"));

/// Any provider's logo, coming ones' too.
pub fn logo(word: &str) -> Option<(&'static str, &'static [u8])> { provider(word).and_then(|p| p.logo).or_else(|| COMING.iter().find(|c| c.word == word).and_then(|c| c.logo)) }

/// A provider's benchmarked machine nearest a size: the same architecture, its CPUs nearest (fewer before more).
pub fn speed_of(provider: &str, arch: &str, cpu: u32) -> Option<&'static Speed> {
    SPEEDS.iter().filter(|s| s.provider == provider && s.arch == arch).min_by_key(|s| (s.cpu.abs_diff(cpu), s.cpu > cpu))
}
/// How many times faster one machine is than another by the benchmarks, and how sure that is (the variance of its log).
/// A machine benchmarked at another size is taken to its own: half of a job's time grows with its CPUs (two services
/// measured at two and four come to that), and less surely the further it is taken.
pub fn faster(here: (&str, &str, u32), there: (&str, &str, u32)) -> Option<(f64, f64)> {
    let (h, t) = (speed_of(here.0, here.1, here.2)?, speed_of(there.0, there.1, there.2)?);
    let size = (here.2 as f64 / h.cpu as f64).ln() - (there.2 as f64 / t.cpu as f64).ln();
    let spread = |s: &Speed| s.spread.unwrap_or(0.15).powi(2);
    Some((h.speed / t.speed * (size / 2.0).exp(), spread(h) + spread(t) + (0.2 * size).powi(2)))
}

/// A provider's price for a meter in dollars for each `per` asked (from the row's own; `Each` as it is), at a time.
pub fn usd_per(word: &str, meter: Meter, c: &Ctx, per: Per, at_ms: u64) -> f64 {
    let Some(p) = named(word).price(meter, c, at_ms) else { return 0.0 };
    let each = usd(to_usd(p.amount, p.currency, at_ms));
    match (p.per.ms(), per.ms()) { (Some(have), Some(want)) => each * want as f64 / have as f64, _ => each }
}

/// A provider by its word.
/// A month's bill for an account, estimated: what its machines cost so far this month, what they would come to by its
/// end at the pace so far, and its plan's own fee for the month (when its plan is said and the plan has one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MonthBill { pub spent_usd: f64, pub machines_usd: f64, pub fee: Option<(&'static str, f64)>, pub usd: f64 }

/// The days of the month `now_ms` is in (UTC), and how many of them have gone by (to the millisecond).
pub fn month_days(now_ms: u64) -> (f64, f64) {
    let start = crate::plane::month_start_ms(now_ms);
    let next = crate::plane::month_start_ms(start + 32 * 86_400_000);
    ((next - start) as f64 / 86_400_000.0, (now_ms - start) as f64 / 86_400_000.0)
}

/// What an account of a provider (`word`) on a plan (none: not said) would pay this month, its machines having cost
/// `spent_usd` so far. The pace is the month's so far: in its first day, a day's spend a day.
pub fn month_bill(word: &str, plan: Option<&str>, spent_usd: f64, now_ms: u64) -> MonthBill {
    let (days, gone) = month_days(now_ms);
    let machines_usd = spent_usd * days / gone.max(1.0);
    let fee = plan.and_then(|plan| fee_of(provider(word)?, plan, now_ms));
    MonthBill { spent_usd, machines_usd, fee, usd: machines_usd + fee.map_or(0.0, |f| f.1) }
}

/// A plan's fee a month at a time, with its name: paid by the month or the year, the month's own fee, else a twelfth of
/// the year's. None: no such plan, or no fee of its own then.
fn fee_of(p: &'static Provider, plan: &str, now_ms: u64) -> Option<(&'static str, f64)> {
    let name = p.plans.iter().find(|x| x.id == plan)?.name;
    let now: Vec<&PlanFee> = p.fees.iter().filter(|f| f.plan == Some(plan) && f.from_ms <= now_ms && f.until_ms.is_none_or(|u| now_ms < u)).collect();
    let f = now.iter().find(|f| !f.yearly).or(now.first())?;
    Some((name, f.usd_per_month as f64 / 1e9))
}

/// A provider's plan, by its id.
pub fn plan(word: &str, plan: &str) -> Option<&'static PlanRow> { provider(word)?.plans.iter().find(|p| p.id == plan) }

/// (A provider with a row for its CI and one for its sandboxes is one provider: `gaara-sandboxes` is Gaara.)
pub fn provider(word: &str) -> Option<&'static Provider> {
    let word = word.strip_suffix("-sandboxes").unwrap_or(word);
    RUNNER_SERVICES.iter().chain(OTHERS.iter()).find(|p| p.word == word)
}

/// One of the providers the program names itself (aws, cloudflare, modal, gitlab, github): always there, as the build
/// checks.
pub fn named(word: &str) -> &'static Provider { provider(word).unwrap_or(&RUNNER_SERVICES[0]) }

/// An amount in a currency, in nano-dollars at a time (USD as it is; a currency without a rate then: nothing).
pub fn to_usd(amount: Nano, currency: &str, at_ms: u64) -> Nano { to_usd_by(amount, currency, &CURRENCIES, at_ms) }

/// The same, by rates given.
fn to_usd_by(amount: Nano, currency: &str, currencies: &[(&str, &[Rate])], at_ms: u64) -> Nano {
    if currency == "USD" { return amount }
    let rates = currencies.iter().find(|(c, _)| *c == currency).map_or(&[][..], |(_, r)| *r);
    let rate = rates.iter().filter(|r| r.from_ms <= at_ms && r.until_ms.is_none_or(|u| at_ms < u)).max_by_key(|r| r.from_ms).or(rates.first());
    rate.map_or(0, |r| (amount as u128 * r.usd as u128 / 1_000_000_000) as Nano)
}

impl Machine {
    /// Whether it is offered at a time.
    pub fn offered(&self, at_ms: u64) -> bool { self.until_ms.is_none_or(|u| at_ms < u) }
    /// Whether jobs on it can start VMs of their own.
    pub fn nested_virt(&self) -> bool { self.caps.nested_virt == Some(true) }
    /// How many of its provider's units a minute of it uses, at a size.
    pub fn units_per_minute(&self, cpu: u32) -> f64 { if self.factor_per_cpu { self.factor * cpu as f64 } else { self.factor } }
    /// The smallest of its sizes with at least so many CPUs and GB (its own, for one size), if any.
    pub fn size_for(&self, cpu: u32, ram_gb: u32) -> Option<(u32, u32)> {
        match self.sizes {
            Sizes::One => (self.cpu >= cpu && self.ram_gb >= ram_gb).then_some((self.cpu, self.ram_gb)),
            Sizes::Choose { cpu: cpus, ram_gb_per_cpu: (lo, hi) } => cpus.iter().copied().filter(|c| *c >= cpu && (*c as f64 * hi) >= ram_gb as f64)
                .map(|c| (c, ((c as f64 * lo).ceil() as u32).max(ram_gb))).next(),
        }
    }
    /// Its label at a size (its own for one size; empty where its owners name it).
    pub fn label_for(&self, cpu: u32, ram_gb: u32) -> String { self.label.replace("{cpu}", &cpu.to_string()).replace("{ram_gb}", &ram_gb.to_string()) }
}

impl Provider {
    /// The slugs of its GitHub Apps, the one linked first.
    pub fn apps(&self) -> impl Iterator<Item = &'static str> { self.app.into_iter().chain(self.other_apps.iter().copied()) }

    /// Its offerings with a label of their own and one size: those a job asks for by name.
    pub fn labeled(&'static self) -> impl Iterator<Item = &'static Machine> { self.machines.iter().filter(|m| !m.label.is_empty() && m.sizes == Sizes::One) }
    /// Its machines SuperCI picks for a size asked (those named by a label, less those reached only by naming it).
    pub fn picked(&'static self) -> impl Iterator<Item = &'static Machine> { self.labeled().filter(|m| !m.by_label_only) }
    /// An offering by its id.
    pub fn offering(&'static self, id: &str) -> Option<&'static Machine> { self.machines.iter().find(|m| m.id == id) }
    /// The price for a meter at a time.
    pub fn price(&'static self, meter: Meter, c: &Ctx, at_ms: u64) -> Option<&'static Price> { pick(self.prices.iter().filter(|p| p.meter == meter), c, at_ms) }
    /// That price in nano-dollars, for its `per` (none known: nothing).
    pub fn meter_usd(&'static self, meter: Meter, c: &Ctx, at_ms: u64) -> Nano { self.price(meter, c, at_ms).map_or(0, |p| to_usd(p.amount, p.currency, at_ms)) }
    /// A machine's price a minute at a size: its own, or its units' (GitLab's compute minutes).
    pub fn machine_usd(&'static self, m: &Machine, cpu: u32, at_ms: u64) -> Nano {
        let c = Ctx { machine: Some(m), cpu: Some(cpu), ..Ctx::default() };
        let per = |p: &Price| p.per.ms().map_or(p.amount, |ms| (p.amount as u128 * 60_000 / ms as u128) as Nano);
        match self.price(Meter::Machine, &c, at_ms) {
            Some(p) => to_usd(per(p), p.currency, at_ms),
            None => self.price(Meter::Unit, &c, at_ms).map_or(0, |p| (to_usd(p.amount, p.currency, at_ms) as f64 * m.units_per_minute(cpu)).round() as Nano),
        }
    }
    /// The price a minute of its machine of an OS and arch with sizes to choose from (GitHub's larger runners), of
    /// the fewest CPUs at least `cpu` (more than any: its biggest).
    pub fn sized_usd(&'static self, os: &str, arch: &str, cpu: u32, at_ms: u64) -> Nano {
        let Some((m, cpus)) = self.machines.iter().filter(|m| m.os == os && m.arch == arch).find_map(|m| match m.sizes { Sizes::Choose { cpu, .. } => Some((m, cpu)), Sizes::One => None }) else { return 0 };
        let size = cpus.iter().copied().find(|c| *c >= cpu).or(cpus.last().copied()).unwrap_or(m.cpu);
        self.machine_usd(m, size, at_ms)
    }
    /// The price a minute of its machine of the fewest CPUs at least `cpu` (more than any: its biggest), of those of
    /// one size (GitLab's).
    pub fn by_cpu_usd(&'static self, cpu: u32, at_ms: u64) -> Nano {
        let mut ms: Vec<&Machine> = self.machines.iter().filter(|m| m.sizes == Sizes::One && m.gpu.is_none() && m.os == "linux" && m.arch == "x64").collect();
        ms.sort_by_key(|m| m.cpu);
        ms.iter().find(|m| m.cpu >= cpu).or(ms.last()).map_or(0, |m| self.machine_usd(m, m.cpu, at_ms))
    }
    /// The billing rule for a meter at a time (its own, else the provider's for all).
    pub fn billing(&'static self, meter: Meter, c: &Ctx, at_ms: u64) -> &'static Billing {
        pick(self.billing.iter().filter(|b| b.meter == Some(meter)), c, at_ms).or_else(|| pick(self.billing.iter().filter(|b| b.meter.is_none()), c, at_ms)).unwrap_or(&ASSUMED)
    }
    /// The free amount at a time (for a machine: one it is for).
    pub fn free(&'static self, c: &Ctx, at_ms: u64) -> Free {
        let row = |c: &Ctx| { let for_it = |r: &&FreeRow| r.offerings.is_empty() || c.machine.is_none_or(|m| r.offerings.contains(&m.id)); pick(self.free.iter().filter(for_it), c, at_ms) };
        row(c).or_else(|| self.usual(c).and_then(|u| row(&u))).map_or(Free::None, |r| r.free)
    }
    /// The free amount's row at a time, for how it resets and whose it is.
    pub fn free_row(&'static self, c: &Ctx, at_ms: u64) -> Option<&'static FreeRow> { pick(self.free.iter(), c, at_ms).or_else(|| self.usual(c).and_then(|u| pick(self.free.iter(), &u, at_ms))) }
    /// The credit it gives each month on a plan (none named: whatever plan), in dollars; none: it gives no such.
    pub fn monthly_credit(&'static self, plan: Option<&str>, at_ms: u64) -> Option<f64> {
        let each_month = self.free.iter().filter(|r| r.resets != Resets::Never && r.free.credit_usd() > 0.0);
        pick(each_month, &Ctx { plan, ..Default::default() }, at_ms).map(|r| r.free.credit_usd())
    }
    /// With no machine named, its usual one (its smallest Linux x64 machine picked): a free amount for Linux alone is
    /// still its free amount.
    fn usual<'a>(&'static self, c: &Ctx<'a>) -> Option<Ctx<'a>> {
        if c.machine.is_some() { return None }
        let m = self.picked().filter(|m| m.os == "linux" && m.arch == "x64").min_by_key(|m| m.cpu)?;
        Some(Ctx { machine: Some(m), ..*c })
    }
    /// How many units of a CPU meter give a job `cpu` CPUs, as it sees them, at a time (none said: one a CPU).
    pub fn units_for(&'static self, meter: Meter, cpu: u32, c: &Ctx, at_ms: u64) -> f64 {
        let per = pick(self.cpu_units.iter().filter(|u| u.meter == meter), c, at_ms).map_or(1.0, |u| u.cpus);
        cpu as f64 / per
    }
    /// The longest a job may run there at a time, in minutes (none said: none).
    pub fn longest_min(&'static self, at_ms: u64) -> u32 { pick(self.limits.iter().filter(|l| l.longest_job_minutes.is_some()), &Ctx::default(), at_ms).and_then(|l| l.longest_job_minutes).unwrap_or(0) }
    /// Usage of a meter included each month (what of it, how much), when its free amount includes some.
    pub fn included(&'static self, meter: Meter, at_ms: u64) -> Option<(Per, Nano)> {
        match self.free(&Ctx::default(), at_ms) { Free::Included(xs) => xs.iter().find(|(m, ..)| *m == meter).map(|(_, p, n)| (*p, *n)), _ => None }
    }
}

/// Whole minutes, assumed where a provider says nothing (the build makes each say something).
static ASSUMED: Billing = Billing {
    at: Where { offering: None, os: None, arch: None, cpu: None, region: None, plan: None, repos: None, gpu: None, product: None, capacity: None, accounts_from_ms: None, accounts_before_ms: None },
    meter: None, increment_ms: 60_000, minimum_ms: 0, grace_ms: 0, scope: Scope::Job, boot_billed: None, waiting_billed: None, cancelled_billed: None, basis: Basis::Assumed, from_ms: 0, until_ms: None, source: "",
};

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

    const W: Where = Where { offering: None, os: None, arch: None, cpu: None, region: None, plan: None, repos: None, gpu: None, product: None, capacity: None, accounts_from_ms: None, accounts_before_ms: None };
    const CAPS: Capabilities = Capabilities { nested_virt: None, docker: None, sudo: None, ipv6: None, fixed_outbound_address: None, macos: None, xcode: &[] };
    const M: Machine = Machine { id: "m", label: "m-2", aliases: &["m-old"], os: "linux", arch: "x64", ubuntu: "ubuntu24", cpu: 2, ram_gb: 8, sizes: Sizes::One, disk_gb: None, gpu: None,
        factor: 1.0, factor_per_cpu: false, caps: CAPS, public: None, by_label_only: false, from_ms: 0, until_ms: Some(1000), model: None, threads_per_core: None };
    const ANY: Machine = Machine { id: "any", label: "any-{cpu}x{ram_gb}", sizes: Sizes::Choose { cpu: &[2, 4, 8], ram_gb_per_cpu: (2.0, 4.0) }, factor: 0.5, factor_per_cpu: true, gpu: Some("t4"), until_ms: None, ..M };
    const fn price(at: Where, amount: Nano, from_ms: u64, until_ms: Option<u64>) -> Price { Price { at, meter: Meter::Machine, per: Per::Minute, amount, currency: "USD", live: None, from_ms, until_ms, source: "s" } }

    #[test]
    fn every_provider_is_built_in_from_its_folder() {
        let words: Vec<&str> = RUNNER_SERVICES.iter().chain(OTHERS.iter()).map(|p| p.word).collect();
        assert_eq!(words, ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto", "avrea", "bead", "berrybox", "blinkvm", "boat", "buildpulse", "checklane", "compilerdev", "coreload", "craci", "depot", "ffxf", "flamewill", "flockvm", "gaara", "getmac", "homemade", "instabox", "jog", "latchkey", "luxor", "macci", "machinedev", "promigence", "runloft", "runnersio", "sengi", "starsling", "tempus", "testmu", "ubicloud", "vitko", "warpbuild", "xenobox", "zipline", "aws", "blaxel", "cloudflare", "daytona", "e2b", "freestyle", "gitea", "gitlab", "modal"]);
        assert_eq!((provider("nobody"), named("nobody").word), (None, "github"));
        // (The same as the files say, read again here.)
        let (folders, currencies) = crate::providers_file::folders(std::path::Path::new(env!("SUPERCI_PROVIDERS_DIR")));
        let (all, c) = crate::providers_file::check_all(&folders, &currencies).unwrap();
        let dir = std::path::Path::new(env!("SUPERCI_PROVIDERS_DIR"));
        let ids: Vec<&str> = all.iter().map(|(f, _)| f.id.as_str()).collect();
        let speeds = crate::providers_file::benchmarks_rust(&std::fs::read_to_string(dir.join("benchmarks.json")).unwrap(), &ids).unwrap();
        assert_eq!(crate::providers_file::rust(&all, &c) + &speeds, include_str!(concat!(env!("OUT_DIR"), "/providers.rs")));
        // Coming providers: listed with their logos and what SuperCI will do there, never among those it uses.
        // A month's bill: the pace so far, and the plan's own fee (by the month when it is paid either way).
        // (Days since the epoch: 2026-02-15, 2026-12-01, -02 and -21.)
        let day = |y: i32, m: u32, d: u32| match (y, m, d) { (2026, 2, 15) => 20_499, (2026, 12, 1) => 20_788, (2026, 12, 2) => 20_789, _ => 20_808u64 } * 86_400_000;
        assert_eq!(month_days(day(2026, 2, 15)), (28.0, 14.0));
        assert_eq!(month_days(day(2026, 12, 1) + 43_200_000), (31.0, 0.5));
        let b = month_bill("groundbox", Some("starter"), 20.0, day(2026, 12, 21));
        assert_eq!((b.machines_usd, b.fee, b.usd), (31.0, Some(("Starter", 20.0)), 51.0));
        assert_eq!(month_bill("groundbox", Some("team"), 0.0, day(2026, 12, 21)).fee.map(|f| (f.1 * 100.0).round()), Some(16667.0));
        assert_eq!((month_bill("aws", None, 2.0, day(2026, 12, 1) + 3_600_000).usd, month_bill("aws", Some("gold"), 0.0, day(2026, 12, 2)).fee), (62.0, None));
        assert_eq!((plan("cloudflare", "workers-paid").map(|p| p.name), plan("aws", "free")), (Some("Workers Paid"), None));
        // (No fee before its plan's fees begin, nor once they have ended; none for a provider there is not.)
        assert_eq!((month_bill("groundbox", Some("starter"), 0.0, day(2026, 2, 15)).fee, month_bill("nowhere", Some("starter"), 0.0, day(2026, 12, 21)).fee, plan("nowhere", "x")), (None, None, None));
        let gb = named("groundbox");
        let ended: &'static [PlanFee] = Box::leak(gb.fees.iter().map(|f| PlanFee { until_ms: Some(day(2026, 12, 20)), ..*f }).collect::<Vec<_>>().into_boxed_slice());
        let ended: &'static Provider = Box::leak(Box::new(Provider { fees: ended, ..*gb }));
        assert_eq!((fee_of(ended, "starter", day(2026, 12, 2) + 86_400_000 * 17), fee_of(ended, "starter", day(2026, 12, 21))), (Some(("Starter", 20.0)), None));
        assert_eq!((Free::Credit { usd: 30_000_000_000 }.credit_usd(), Free::Minutes(5).credit_usd()), (30.0, 0.0));
        // Before any row is in effect, the first to be, whatever order they are listed in.
        let row = |from_ms: u64| Limits { longest_job_minutes: Some(from_ms as u32), concurrent_jobs: None, concurrent_cpus: None, at: Where::default(), from_ms, until_ms: None, source: "" };
        assert_eq!(pick(&[row(300), row(200), row(250)], &Ctx::default(), 100).map(|r| r.from_ms), Some(200));
        // Machines of one size only for a price by CPUs (GitHub's larger runners, sized, left out); use included only
        // where the free amount is of included use.
        // (Its Linux x64 machines of one size alone: more CPUs than any, its biggest, not a Mac's.)
        assert_eq!((named("github").by_cpu_usd(2, day(2026, 12, 21)), named("github").by_cpu_usd(3, day(2026, 12, 21))), (6_000_000, 6_000_000));
        assert_eq!((named("blacksmith").included(Meter::Machine, day(2026, 12, 21)), named("aws").included(Meter::Gpu, day(2026, 12, 21))), (None, None));
        assert!(COMING.len() >= 20 && COMING.iter().all(|c| c.website.starts_with("https://") && (c.runners.is_some() || c.control_plane.is_some() || c.code_host.is_some())));
        assert!(COMING.iter().all(|c| provider(c.word).is_none() && crate::vendors::vendor(c.word).is_none()));
        assert_eq!(COMING.iter().find(|c| c.word == "googlecloud").map(|c| (c.name, c.kind)), Some(("Google Cloud", Kind::Cloud)));
        // The benchmarks: GitHub's runner the baseline; a provider's machine nearest a size, fewer CPUs first.
        assert_eq!((BENCHMARKS.baseline, BENCHMARKS.commit.len()), ("github", 40));
        assert_eq!(speed_of("github", "x64", 4).map(|s| (s.label, s.speed)), Some(("ubuntu-24.04", 1.0)));
        assert_eq!([speed_of("blacksmith", "x64", 3).map(|s| s.cpu), speed_of("blacksmith", "x64", 64).map(|s| s.cpu), speed_of("blacksmith", "x64", 1).map(|s| s.cpu)], [Some(2), Some(4), Some(2)]);
        // (SuperCI's own rows too: AWS spot and Modal at 4 CPUs, Modal slower than GitHub's runner.)
        assert_eq!((speed_of("blacksmith", "arm64", 4), speed_of("aws", "x64", 4).map(|s| s.cpu), speed_of("modal", "x64", 4).map(|s| (s.cpu, s.speed < 1.0, s.failed))), (None, Some(4), Some((4, true, 0))));
        // One machine against another: by the benchmarks alone at the sizes measured; at another, half of a job's time
        // grows with its CPUs, and it is less sure. None measured: not said.
        let (own, _) = faster(("blacksmith", "x64", 4), ("github", "x64", 4)).unwrap();
        assert!((own - speed_of("blacksmith", "x64", 4).unwrap().speed).abs() < 1e-9, "{own}");
        let (same, sure) = faster(("blacksmith", "x64", 4), ("blacksmith", "x64", 4)).unwrap();
        let (large, unsure) = faster(("blacksmith", "x64", 16), ("blacksmith", "x64", 4)).unwrap();
        assert!((same - 1.0).abs() < 1e-9 && (large - 2.0).abs() < 1e-9 && unsure > sure, "{large} {sure} {unsure}");
        assert_eq!((faster(("nobody", "x64", 4), ("github", "x64", 4)), faster(("github", "x64", 4), ("nobody", "x64", 4))), (None, None));
        // What a CPU is: on Modal, one core a CPU as a job sees them (measured); elsewhere one unit a CPU. AWS's m8a
        // machines, a whole core each.
        let now = 1_797_552_000_000;
        assert_eq!((named("modal").units_for(Meter::Core, 4, &Ctx::product("sandbox"), now), named("cloudflare").units_for(Meter::Cpu, 4, &Ctx::default(), now)), (4.0, 4.0));
        // (Two CPUs a unit: half as many units; a row for another meter is not this one's.)
        static UNITS: [CpuUnit; 2] = [CpuUnit { meter: Meter::Core, cpus: 2.0, min_cpus: None, vcpus: None, threads_per_core: None, at: W, from_ms: 0, until_ms: None, source: "" },
            CpuUnit { meter: Meter::Cpu, cpus: 4.0, min_cpus: None, vcpus: None, threads_per_core: None, at: W, from_ms: 0, until_ms: None, source: "" }];
        let halved: &'static Provider = Box::leak(Box::new(Provider { cpu_units: &UNITS, ..*named("modal") }));
        assert_eq!((halved.units_for(Meter::Core, 4, &Ctx::default(), now), halved.units_for(Meter::Cpu, 4, &Ctx::default(), now), halved.units_for(Meter::Gpu, 4, &Ctx::default(), now)), (2.0, 1.0, 4.0));
        let m8a = named("aws").machines.iter().find(|m| m.id == "m8a.xlarge").unwrap();
        assert_eq!((m8a.model, m8a.threads_per_core), (Some("AMD EPYC 9R45"), Some(1)));
        // The benchmarks say the processors a row's runs had: AWS's spot row, more than one family.
        assert!(speed_of("aws", "x64", 4).is_some_and(|s| s.cpu_models.len() > 1 && s.threads_per_core.is_none()));
        // Each has its logo, where they are built in, and names its sources.
        #[cfg(feature = "logos")]
        {
            assert!(RUNNER_SERVICES.iter().chain(OTHERS.iter()).all(|p| p.logo.is_some()) && COMING.iter().all(|c| logo(c.word).is_some()));
            assert_eq!(logo("aws").map(|l| l.0), Some("image/svg+xml"));
        }
        for p in RUNNER_SERVICES.iter().chain(OTHERS.iter()) { assert!(!p.sources.is_empty() && p.website.starts_with("https://"), "{}", p.word) }
        assert_eq!((named("aws").kind, named("gitlab").kind, named("github").app, named("aws").regions.len()), (Kind::Cloud, Kind::CodeHost, None, 13));
    }

    #[test]
    fn the_row_for_what_is_asked_names_most_and_began_last() {
        let rows = [
            price(W, 1, 100, None),
            price(Where { os: Some("linux"), ..W }, 2, 100, None),
            price(Where { offering: Some("m"), ..W }, 3, 100, Some(300)),
            price(W, 4, 200, None),
            price(Where { region: Some("eu"), accounts_before_ms: Some(50), ..W }, 5, 100, None),
        ];
        let m = Ctx::machine(&M);
        let at = |c: &Ctx, t| pick(rows.iter(), c, t).map(|p| p.amount);
        // Before any row, the first to be; then the one naming most; an ended one is passed; among equals the latest.
        assert_eq!([at(&m, 0), at(&m, 150), at(&m, 300), at(&Ctx::default(), 150), at(&Ctx::default(), 250)], [Some(3), Some(3), Some(2), Some(1), Some(4)]);
        let old = Ctx { region: Some("eu"), account_from_ms: Some(10), ..Ctx::default() };
        assert_eq!([at(&old, 150), at(&Ctx { account_from_ms: Some(60), ..old }, 150), at(&Ctx::region("eu"), 150)], [Some(5), Some(1), Some(1)]);
        assert_eq!(pick(rows[2..3].iter(), &Ctx::default(), 0), None);
        assert_eq!(pick(rows[2..3].iter(), &m, 400), None);
        // Each thing a row can name.
        let fits = |w: Where, c: &Ctx| w.fit(c);
        let full = Ctx { machine: Some(&ANY), cpu: Some(4), region: Some("eu"), plan: Some("team"), repos: Some(Repos::Public), gpu: None, product: Some("sandbox"), capacity: Some("spot"), account_from_ms: Some(100) };
        let all = Where { offering: Some("any"), os: Some("linux"), arch: Some("x64"), cpu: Some(4), region: Some("eu"), plan: Some("team"), repos: Some(Repos::Public), gpu: Some("t4"), product: Some("sandbox"), capacity: Some("spot"), accounts_from_ms: Some(100), accounts_before_ms: Some(101) };
        assert_eq!(fits(all, &full), Some(27));
        for w in [Where { offering: Some("m"), ..W }, Where { os: Some("macos"), ..W }, Where { arch: Some("arm64"), ..W }, Where { cpu: Some(8), ..W }, Where { region: Some("us"), ..W },
            Where { plan: Some("free"), ..W }, Where { repos: Some(Repos::Private), ..W }, Where { gpu: Some("h100"), ..W }, Where { product: Some("functions"), ..W }, Where { capacity: Some("on-demand"), ..W },
            Where { accounts_from_ms: Some(101), ..W }, Where { accounts_before_ms: Some(100), ..W }] {
            assert_eq!(fits(w, &full), None, "{w:?}");
            assert_eq!(fits(w, &Ctx::default()), None, "{w:?}");
        }
        assert_eq!((fits(Where { cpu: Some(2), ..W }, &m), fits(Where { cpu: Some(2), ..W }, &Ctx::machine(&ANY)), fits(Where { gpu: Some("a10g"), ..W }, &Ctx::gpu("a10g"))), (Some(1), None, Some(1)));
        assert_eq!((Ctx::product("p").product, Ctx::region("r").region), (Some("p"), Some("r")));
    }

    #[test]
    fn machines_and_their_sizes() {
        assert_eq!((M.offered(999), M.offered(1000), ANY.offered(u64::MAX), M.nested_virt(), Machine { caps: Capabilities { nested_virt: Some(true), ..CAPS }, ..M }.nested_virt()), (true, false, true, false, true));
        assert_eq!((M.units_per_minute(8), ANY.units_per_minute(8)), (1.0, 4.0));
        assert_eq!([M.size_for(1, 4), M.size_for(4, 4), M.size_for(2, 16)], [Some((2, 8)), None, None]);
        assert_eq!([ANY.size_for(3, 0), ANY.size_for(2, 12), ANY.size_for(16, 0), ANY.size_for(2, 40)], [Some((4, 8)), Some((4, 12)), None, None]);
        assert_eq!((ANY.label_for(4, 16), M.label_for(4, 16)), ("any-4x16".to_string(), "m-2".to_string()));
        assert_eq!([Per::Each.ms(), Per::Second.ms(), Per::Minute.ms(), Per::Hour.ms(), Per::Month.ms()], [None, Some(1000), Some(60_000), Some(3_600_000), Some(2_628_000_000)]);
        static RATES: [Rate; 2] = [Rate { usd: 1_100_000_000, from_ms: 0, until_ms: Some(100) }, Rate { usd: 1_200_000_000, from_ms: 100, until_ms: None }];
        let by: [(&str, &[Rate]); 1] = [("EUR", &RATES)];
        assert_eq!([to_usd_by(10, "USD", &by, 0), to_usd_by(1_000, "EUR", &by, 50), to_usd_by(1_000, "EUR", &by, 150), to_usd_by(1_000, "GBP", &by, 0), to_usd(7, "USD", 0), to_usd(7, "XXX", 0)], [10, 1_100, 1_200, 0, 7, 0]);
        static LATE: [Rate; 1] = [Rate { usd: 2_000_000_000, from_ms: 100, until_ms: None }];
        assert_eq!(to_usd_by(1_000, "EUR", &[("EUR", &LATE)], 0), 2_000);
        // (A rate that ended is not the one, at its end or after; the open one is.)
        static GAP: [Rate; 2] = [Rate { usd: 1_000_000_000, from_ms: 0, until_ms: None }, Rate { usd: 1_500_000_000, from_ms: 50, until_ms: Some(100) }];
        assert_eq!([to_usd_by(1_000, "EUR", &[("EUR", &GAP)], 60), to_usd_by(1_000, "EUR", &[("EUR", &GAP)], 100), to_usd_by(1_000, "EUR", &[("EUR", &GAP)], 150)], [1_500, 1_000, 1_000]);
    }

    #[test]
    fn providers_are_asked_for_prices_rules_and_amounts() {
        let gh = named("github");
        // A machine's own price; one by OS, arch and size; GPU; GitLab's by its units.
        let ubuntu = gh.labeled().find(|m| m.label == "ubuntu-24.04").unwrap();
        let mac = gh.labeled().find(|m| m.os == "macos").unwrap();
        assert_eq!((gh.machine_usd(ubuntu, 2, 0), gh.machine_usd(mac, 3, 0), gh.sized_usd("linux", "x64", 5, 0), gh.sized_usd("linux", "x64", 500, 0), gh.sized_usd("macos", "arm64", 2, 0)), (6_000_000, 62_000_000, 22_000_000, 252_000_000, 0));
        assert_eq!(gh.offering("gpu-linux-x64").map(|m| gh.machine_usd(m, 4, 0)), Some(52_000_000));
        let gl = named("gitlab");
        assert_eq!((gl.by_cpu_usd(1, 0), gl.by_cpu_usd(16, 0), gl.by_cpu_usd(1000, 0), named("aws").by_cpu_usd(2, 0)), (10_000_000, 60_000_000, 120_000_000, 0));
        // Prices for meters, by the hour or as they are; a region's own.
        assert_eq!((usd_per("aws", Meter::DiskGb, &Ctx::region("us-east-1"), Per::Month, 0), usd_per("aws", Meter::DiskGb, &Ctx::region("moon-1"), Per::Month, 0)), (0.08, 0.096));
        assert!((usd_per("cloudflare", Meter::Cpu, &Ctx::default(), Per::Hour, 0) - 0.072).abs() < 1e-12);
        assert_eq!((usd_per("aws", Meter::DataSentGb, &Ctx::default(), Per::Hour, 0), usd_per("aws", Meter::Gpu, &Ctx::default(), Per::Hour, 0), named("aws").meter_usd(Meter::Ipv4, &Ctx::default(), 0), named("aws").meter_usd(Meter::Gpu, &Ctx::default(), 0)), (0.09, 0.0, 5_000_000, 0));
        // Billing: a meter's own rule, else the provider's; free amounts; included usage; limits.
        assert_eq!((named("aws").billing(Meter::Cpu, &Ctx::default(), 0).minimum_ms, named("cloudflare").billing(Meter::Cpu, &Ctx::default(), 0).increment_ms), (60_000, 10));
        assert_eq!((gh.free(&Ctx::default(), 0), gh.free(&Ctx::machine(ubuntu), 0), gh.free(&Ctx { machine: gh.offering("gpu-linux-x64"), ..Ctx::default() }, 0)).2, Free::None);
        assert!(matches!(gh.free(&Ctx::machine(ubuntu), 0), Free::PlanCredit(_)));
        assert_eq!((named("cloudflare").included(Meter::Cpu, 0), named("cloudflare").included(Meter::Gpu, 0), named("aws").included(Meter::Cpu, 0)), (Some((Per::Minute, 375_000_000_000)), None, None));
        // AWS's 100 GB sent free each month, the account's (shared with all it sends).
        assert_eq!((named("modal").free_row(&Ctx::default(), 0).map(|r| r.resets), named("aws").free_row(&Ctx::default(), 0).map(|r| (r.resets, r.per)), named("aws").included(Meter::DataSentGb, 0)),
            (Some(Resets::Month), Some((Resets::Month, Holder::Account)), Some((Per::Each, 100_000_000_000))));
        assert_eq!((gh.longest_min(0), named("aws").longest_min(0)), (360, 0));
        // A credit each month, by the plan (none named, or one it has no other credit for: whatever plan's); a credit
        // given once is none, nor are minutes each month.
        let now = 1_798_600_000_000;
        assert_eq!([None, Some("starter"), Some("team")].map(|plan| named("modal").monthly_credit(plan, now)), [Some(30.0), Some(30.0), Some(100.0)]);
        assert_eq!(["avrea", "luxor", "blacksmith", "aws"].map(|w| named(w).monthly_credit(None, now)), [Some(12.0), None, None, None]);
        // A machine priced by none of its rows (none such is built: the build refuses it) costs nothing.
        static BARE: Provider = Provider { plans: &[], fees: &[], word: "bare", name: "Bare", kind: Kind::Cloud, website: "https://x", notes: None, app: None, other_apps: &[], carrier: false, cap: Cap::StopsItself, logo: None, regions: &[], sources: &[],
            machines: &[M], prices: &[], billing: &[], free: &[], limits: &[], cpu_units: &[], families: &[] };
        assert_eq!((BARE.machine_usd(&M, 2, 0), BARE.billing(Meter::Machine, &Ctx::default(), 0).basis, BARE.sized_usd("linux", "x64", 2, 0)), (0, Basis::Assumed, 0));
        static ODD: Provider = Provider { word: "odd", machines: &[Machine { sizes: Sizes::Choose { cpu: &[], ram_gb_per_cpu: (1.0, 1.0) }, ..M }],
            prices: &[Price { per: Per::Hour, ..price(W, 120, 0, None) }, Price { meter: Meter::Unit, per: Per::Each, ..price(W, 10, 0, None) }], ..BARE };
        assert_eq!((ODD.sized_usd("linux", "x64", 2, 0), ODD.machine_usd(&M, 2, 0)), (2, 2));
        static UNITS: Provider = Provider { word: "units", prices: &[Price { meter: Meter::Unit, per: Per::Each, ..price(W, 10, 0, None) }], ..BARE };
        assert_eq!(UNITS.machine_usd(&ANY, 4, 0), 20);
        static NOTHING: Provider = Provider { word: "nothing", machines: &[Machine { sizes: Sizes::One, ..ANY }], ..BARE };
        // (No machine named: a free amount for Linux x64 alone is still the provider's, whatever else it has; one with
        // no Linux x64 machine has none.)
        static MIXED: Provider = Provider { word: "mixed", machines: &[Machine { id: "mac", os: "macos", arch: "arm64", cpu: 1, ..M }, Machine { id: "arm", arch: "arm64", cpu: 1, ..M }, M],
            free: &[FreeRow { free: Free::Minutes(3000), reload_under: 0, resets: Resets::Month, per: Holder::Account, offerings: &[], at: Where { os: Some("linux"), arch: Some("x64"), ..W }, from_ms: 0, until_ms: None, source: "s" }], ..BARE };
        static MACS: Provider = Provider { word: "macs", machines: &[Machine { id: "mac", os: "macos", arch: "arm64", ..M }], ..MIXED };
        assert_eq!((MIXED.free(&Ctx::default(), 0), MIXED.free_row(&Ctx::default(), 0).map(|r| r.free)), (Free::Minutes(3000), Some(Free::Minutes(3000))));
        assert_eq!((MACS.free(&Ctx::default(), 0), MACS.free_row(&Ctx::default(), 0)), (Free::None, None));
        assert_eq!(NOTHING.sized_usd("linux", "x64", 2, 0), 0);
    }

    #[test]
    fn a_job_is_billed_by_its_providers_rule() {
        let minutes = Billing { increment_ms: 60_000, ..ASSUMED };
        assert_eq!([0, 1, 60_000, 60_001, 84_000].map(|ms| minutes.billable_ms(ms)), [0, 60_000, 60_000, 120_000, 120_000]);
        // Namespace: a minute at least, the first 15 seconds past one not counted.
        let ns = Billing { minimum_ms: 60_000, grace_ms: 15_000, ..minutes };
        assert_eq!([1000, 70_000, 75_000, 76_000, 150_000].map(|ms| ns.billable_ms(ms)), [60_000, 60_000, 60_000, 120_000, 180_000]);
        assert_eq!(named("namespace").billing(Meter::Machine, &Ctx::default(), 0).grace_ms, 15_000);
        // AWS: by the second, a minute at least; Cloudflare: by 10 ms.
        let (aws, cf) = (named("aws").billing(Meter::Machine, &Ctx::default(), 0), named("cloudflare").billing(Meter::Cpu, &Ctx::default(), 0));
        assert_eq!([aws.billable_ms(30_000), aws.billable_ms(61_001), cf.billable_ms(1001)], [60_000, 62_000, 1010]);
        // The Groundbox job in the handoff: 84 s at $0.007 a minute by the second is $0.0098; by whole minutes, $0.014.
        let second = Billing { increment_ms: 1000, ..minutes };
        assert_eq!((second.billed(7_000_000, 84_000), minutes.billed(7_000_000, 84_000)), (9_800_000, 14_000_000));
        assert_eq!((second.billed(1, 1000), usd(1_500_000_000)), (1, 1.5));
    }
}
