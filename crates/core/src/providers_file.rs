//! Provider files (`providers/<word>.json`): read, checked and written out as Rust by Core's build script (which takes
//! this file in with `#[path]`), and by the tests. A provider's terms are a history: each entry says what changed from
//! a date on, and entries are only ever added (`appended_only`). Uses serde and serde_json alone: the build script
//! has nothing else.

use serde::Deserialize;
use std::collections::BTreeMap;

/// The runner services listed first, in this order (as the dashboard has always shown them); others after, by word.
pub const LISTED: [&str; 7] = ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto", "avrea"];

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct File {
    /// The schema editors check it with (`./schema.json`).
    #[serde(default, rename = "$schema")] pub schema: Option<String>,
    pub word: String,
    pub name: String,
    pub kind: String,
    #[serde(default)] pub notes: Option<String>,
    #[serde(default)] pub app: Option<App>,
    #[serde(default)] pub carrier: bool,
    #[serde(default)] pub longest_job_minutes: Option<u32>,
    #[serde(default)] pub cap: Option<String>,
    #[serde(default)] pub machines: Vec<Machine>,
    pub terms: Vec<Terms>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct App { pub slug: String, pub owner: String }

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Machine {
    pub label: String, pub os: String, pub arch: String, pub cpu: u32, pub ram_gb: u32,
    #[serde(default)] pub image: Option<String>,
    pub free_units_per_minute: f64,
    #[serde(default)] pub nested_virt: bool,
    /// The machine the same label is in a public repository, when another (GitHub's Linux labels).
    #[serde(default)] pub public: Option<Size>,
    pub from: String,
    #[serde(default)] pub until: Option<String>,
    #[serde(default)] pub notes: Option<String>,
}

#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Size { pub cpu: u32, pub ram_gb: u32 }

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Terms {
    #[serde(default)] pub effective_from: Option<String>,
    pub read_on: String,
    pub sources: Vec<Source>,
    #[serde(default)] pub notes: Option<String>,
    #[serde(default)] pub billing: Option<Billing>,
    #[serde(default)] pub free: Option<Free>,
    /// Each machine's price a minute, by label.
    #[serde(default)] pub prices: BTreeMap<String, String>,
    /// Other prices, by name (`usd_per_cpu_second`).
    #[serde(default)] pub rates: BTreeMap<String, String>,
    /// Prices by CPUs, by name: rows of (most CPUs, none for any more; amount).
    #[serde(default)] pub tables: BTreeMap<String, Vec<(Option<u32>, String)>>,
}

#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Source { pub what: String, pub url: String }

#[derive(Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Billing { pub increment_ms: u64, pub minimum_ms: u64, pub grace_ms: u64, pub stated: bool }

/// A free amount: minutes each month, by the organization's plan, a trial, or credit.
#[derive(Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Free {
    None,
    MonthlyMinutes(u32),
    MinutesByPlan(BTreeMap<String, u32>),
    Trial { days: u32, minutes: u32 },
    Credit { usd: String, monthly: bool },
}

/// One entry of a provider's history with everything before it carried over: its terms in full.
#[derive(Debug, Clone, PartialEq)]
pub struct Whole {
    pub starts: String, pub effective_from: Option<String>, pub read_on: String, pub sources: Vec<Source>, pub notes: Option<String>,
    pub billing: Billing, pub free: Free, pub prices: BTreeMap<String, u64>, pub rates: BTreeMap<String, u64>, pub tables: BTreeMap<String, Vec<(u32, u64)>>,
}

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

/// A provider file read and checked: its own rules only (`check_all` checks them together).
pub fn read(name: &str, text: &str) -> Result<(File, Vec<Whole>), String> {
    let f: File = serde_json::from_str(text).map_err(|e| format!("{name}: {e}"))?;
    let at = |what: String| format!("{name}: {what}");
    if format!("{}.json", f.word) != name { return Err(at(format!("its word is {:?}: the file is named by it", f.word))) }
    if f.word.is_empty() || !f.word.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') { return Err(at("a word is lowercase letters, digits and -".into())) }
    let service = f.kind == "runner-service";
    if !["runner-service", "cloud", "code-host"].contains(&f.kind.as_str()) { return Err(at(format!("kind {:?} is not runner-service, cloud or code-host", f.kind))) }
    if service && (f.longest_job_minutes.is_none() || f.cap.is_none() || f.machines.is_empty() || (f.app.is_none() && f.word != "github")) {
        return Err(at("a runner service says its app, longest_job_minutes, cap and machines".into()))
    }
    if f.cap.as_deref().is_some_and(|c| !["stops-itself", "budget", "counted"].contains(&c)) { return Err(at("cap is stops-itself, budget or counted".into())) }
    for m in &f.machines {
        let ok = ["linux", "windows", "macos"].contains(&m.os.as_str()) && ["x64", "arm64"].contains(&m.arch.as_str()) && (m.os == "linux") == m.image.is_some()
            && m.cpu > 0 && m.ram_gb > 0 && m.free_units_per_minute >= 0.0;
        if !ok { return Err(at(format!("machine {} is not whole (os, arch, an image for Linux only, its size)", m.label))) }
        day_ms(&m.from).map_err(at)?;
        if let Some(u) = &m.until { day_ms(u).map_err(at)?; }
    }
    let Some(first) = f.terms.first() else { return Err(at("it has no terms".into())) };
    let (Some(billing), Some(free)) = (first.billing, first.free.clone()) else { return Err(at("its first terms say billing and free".into())) };
    let mut now = Whole { starts: String::new(), effective_from: None, read_on: String::new(), sources: vec![], notes: None, billing, free, prices: BTreeMap::new(), rates: BTreeMap::new(), tables: BTreeMap::new() };
    let mut wholes: Vec<Whole> = vec![];
    for t in &f.terms {
        let starts = t.effective_from.clone().unwrap_or_else(|| t.read_on.clone());
        day_ms(&t.read_on).map_err(at)?;
        if wholes.last().is_some_and(|w| day_ms(&starts) < day_ms(&w.starts)) { return Err(at(format!("terms from {starts} come after later ones"))) }
        if t.sources.is_empty() || t.sources.iter().any(|s| !s.url.starts_with("https://")) { return Err(at(format!("terms from {starts} name their sources (https)"))) }
        if t.billing.is_some_and(|b| b.increment_ms == 0) { return Err(at("billing's increment is more than nothing".into())) }
        (now.starts, now.effective_from, now.read_on, now.sources, now.notes) = (starts.clone(), t.effective_from.clone(), t.read_on.clone(), t.sources.clone(), t.notes.clone());
        if let Some(b) = t.billing { now.billing = b }
        if let Some(fr) = &t.free { now.free = fr.clone() }
        if let Free::Credit { usd, .. } = &now.free { nano(usd).map_err(at)?; }
        for (label, x) in &t.prices {
            if !f.machines.iter().any(|m| &m.label == label) { return Err(at(format!("a price for {label}, which is none of its machines"))) }
            now.prices.insert(label.clone(), nano(x).map_err(at)?);
        }
        for (k, x) in &t.rates { now.rates.insert(k.clone(), nano(x).map_err(at)?); }
        for (k, rows) in &t.tables {
            let mut table = vec![];
            for (most, x) in rows { table.push((most.unwrap_or(u32::MAX), nano(x).map_err(at)?)) }
            if table.is_empty() || table.windows(2).any(|w| w[0].0 >= w[1].0) || table.last().is_some_and(|l| l.0 != u32::MAX) {
                return Err(at(format!("table {k}: rows by CPUs, fewest first, the last for any more (null)")))
            }
            now.tables.insert(k.clone(), table);
        }
        if let Some(m) = f.machines.iter().find(|m| !now.prices.contains_key(&m.label)) { return Err(at(format!("terms from {starts} leave {} without a price", m.label))) }
        wholes.push(now.clone());
    }
    Ok((f, wholes))
}

/// Every provider read: each by its rules, then together (no label or word twice), in the order they are listed.
pub fn check_all(files: &[(String, String)]) -> Result<Vec<(File, Vec<Whole>)>, String> {
    let mut all = files.iter().map(|(name, text)| read(name, text)).collect::<Result<Vec<_>, _>>()?;
    let mut labels = std::collections::BTreeSet::new();
    for (f, _) in &all {
        if let Some(m) = f.machines.iter().find(|m| !labels.insert(m.label.clone())) { return Err(format!("{}: label {} is another provider's too", f.word, m.label)) }
    }
    for w in LISTED { if !all.iter().any(|(f, _)| f.word == w) { return Err(format!("providers/{w}.json is missing")) } }
    all.sort_by_key(|(f, _)| (LISTED.iter().position(|w| *w == f.word).unwrap_or(LISTED.len()), f.word.clone()));
    Ok(all)
}

/// Whether `new` only adds to `old`'s history: its terms begin with `old`'s, as they were; its machines are `old`'s,
/// each as it was but for an end it may now have, then any new ones. (The rest may change: names, apps, notes.)
pub fn appended_only(old: &str, new: &str) -> Result<(), String> {
    let (old, new): (File, File) = (serde_json::from_str(old).map_err(|e| e.to_string())?, serde_json::from_str(new).map_err(|e| e.to_string())?);
    if new.terms.len() < old.terms.len() || new.terms[..old.terms.len()] != old.terms[..] {
        return Err(format!("{}: its terms were changed or taken away: add a new entry instead (its notes may say it corrects one)", new.word))
    }
    for (i, was) in old.machines.iter().enumerate() {
        let now = new.machines.get(i).map(|m| Machine { until: was.until.clone(), ..m.clone() });
        if now.as_ref() != Some(was) || (was.until.is_some() && new.machines[i].until != was.until) {
            return Err(format!("{}: machine {} was changed or taken away: give it an until, and add a new one", new.word, was.label))
        }
    }
    Ok(())
}

/// The providers as Rust: `RUNNER_SERVICES` and `OTHERS`, statics of `catalog`'s types.
pub fn rust(all: &[(File, Vec<Whole>)]) -> String {
    let s = |x: &str| format!("{x:?}");
    let opt = |x: &Option<String>| x.as_deref().map_or("None".into(), |x| format!("Some({x:?})"));
    let one = |(f, wholes): &(File, Vec<Whole>)| -> String {
        let machines: Vec<String> = f.machines.iter().map(|m| format!(
            "Machine {{ label: {}, os: {}, arch: {}, cpu: {}, ram_gb: {}, ubuntu: {}, factor: {:?}, nested_virt: {}, public: {}, from_ms: {}, until_ms: {} }}",
            s(&m.label), s(&m.os), s(&m.arch), m.cpu, m.ram_gb, s(m.image.as_deref().unwrap_or("")), m.free_units_per_minute, m.nested_virt,
            m.public.map_or("None".into(), |p| format!("Some(({}, {}))", p.cpu, p.ram_gb)),
            day_ms(&m.from).unwrap_or(0), m.until.as_deref().map_or("None".into(), |u| format!("Some({})", day_ms(u).unwrap_or(0))))).collect();
        let terms: Vec<String> = wholes.iter().map(|w| {
            let free = match &w.free {
                Free::None => "Free::None".to_string(),
                Free::MonthlyMinutes(n) => format!("Free::Monthly({n})"),
                Free::MinutesByPlan(p) => format!("Free::Plan(&[{}])", p.iter().map(|(k, v)| format!("({k:?}, {v})")).collect::<Vec<_>>().join(", ")),
                Free::Trial { days, minutes } => format!("Free::Trial {{ minutes: {minutes}, days: {days} }}"),
                Free::Credit { usd, monthly } => format!("Free::Credit {{ usd: {}, monthly: {monthly} }}", nano(usd).unwrap_or(0)),
            };
            let pairs = |m: &BTreeMap<String, u64>| m.iter().map(|(k, v)| format!("({k:?}, {v})")).collect::<Vec<_>>().join(", ");
            let tables = w.tables.iter().map(|(k, rows)| format!("({k:?}, &[{}])", rows.iter().map(|(a, b)| format!("({a}, {b})")).collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join(", ");
            let sources = w.sources.iter().map(|x| format!("Source {{ what: {}, url: {} }}", s(&x.what), s(&x.url))).collect::<Vec<_>>().join(", ");
            let b = w.billing;
            format!("Terms {{ starts: {}, starts_ms: {}, effective_from: {}, read_on: {}, sources: &[{sources}], notes: {}, billing: Billing {{ increment_ms: {}, minimum_ms: {}, grace_ms: {}, stated: {} }}, free: {free}, prices: &[{}], rates: &[{}], tables: &[{tables}] }}",
                s(&w.starts), day_ms(&w.starts).unwrap_or(0), opt(&w.effective_from), s(&w.read_on), opt(&w.notes), b.increment_ms, b.minimum_ms, b.grace_ms, b.stated, pairs(&w.prices), pairs(&w.rates))
        }).collect();
        let cap = match f.cap.as_deref() { Some("budget") => "Cap::Budget", Some("counted") => "Cap::Counted", _ => "Cap::StopsItself" };
        let kind = match f.kind.as_str() { "runner-service" => "Kind::RunnerService", "cloud" => "Kind::Cloud", _ => "Kind::CodeHost" };
        format!("Provider {{ word: {}, name: {}, kind: {kind}, app: {}, carrier: {}, longest_min: {}, cap: {cap}, machines: &[{}], terms: &[{}] }}",
            s(&f.word), s(&f.name), f.app.as_ref().map_or("None".into(), |a| format!("Some(({:?}, {:?}))", a.slug, a.owner)), f.carrier, f.longest_job_minutes.unwrap_or(0),
            machines.join(",\n        "), terms.join(",\n        "))
    };
    let (services, others): (Vec<_>, Vec<_>) = all.iter().partition(|p| p.0.kind == "runner-service");
    let list = |ps: &[&(File, Vec<Whole>)]| ps.iter().map(|p| one(p)).collect::<Vec<_>>().join(",\n    ");
    format!("// Written by Core's build script from providers/*.json: change those.\npub static RUNNER_SERVICES: [Provider; {}] = [\n    {}\n];\npub static OTHERS: [Provider; {}] = [\n    {}\n];\n",
        services.len(), list(&services), others.len(), list(&others))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// A small runner service that is whole, to be spoiled one way at a time.
    fn service() -> Value {
        json!({ "word": "acme", "name": "Acme", "kind": "runner-service", "app": { "slug": "acme", "owner": "acme-ci" }, "carrier": true, "longest_job_minutes": 60, "cap": "counted",
            "machines": [{ "label": "acme-2", "os": "linux", "arch": "x64", "cpu": 2, "ram_gb": 8, "image": "ubuntu24", "free_units_per_minute": 1, "from": "2026-12-01" }],
            "terms": [{ "read_on": "2026-12-01", "sources": [{ "what": "prices", "url": "https://acme.example/pricing" }], "billing": { "increment_ms": 1000, "minimum_ms": 0, "grace_ms": 0, "stated": true },
                "free": { "monthly_minutes": 100 }, "prices": { "acme-2": "0.004" } }] })
    }

    fn said(f: &Value) -> String { read("acme.json", &f.to_string()).err().unwrap_or_default() }

    #[test]
    fn amounts_and_days_are_read_exactly() {
        assert_eq!([nano("0.0035"), nano("12"), nano("0.000000001"), nano("1.5")], [Ok(3_500_000), Ok(12_000_000_000), Ok(1), Ok(1_500_000_000)]);
        for bad in ["", ".5", "1.", "1.a", "a", "0.0000000001", "99999999999999999999", "20000000000", "18446744073.999999999"] { assert!(nano(bad).is_err(), "{bad}") }
        assert_eq!([day_ms("1970-01-01"), day_ms("2026-12-18"), day_ms("2026-02-28"), day_ms("2024-03-01")], [Ok(0), Ok(1_797_552_000_000), Ok(1_772_236_800_000), Ok(1_709_251_200_000)]);
        for bad in ["2026-12", "26-12-18", "2026-1-18", "2026-12-1", "20x6-12-18", "2026-1x-18", "2026-12-1x", "2026-13-01", "2026-00-01", "2026-12-32", "2026-12-00", "1969-12-31"] {
            assert!(day_ms(bad).is_err(), "{bad}")
        }
    }

    #[test]
    fn a_provider_file_says_all_it_must() {
        let (f, wholes) = read("acme.json", &service().to_string()).unwrap();
        assert_eq!((f.word.as_str(), wholes.len(), wholes[0].prices["acme-2"], wholes[0].starts.as_str()), ("acme", 1, 4_000_000, "2026-12-01"));
        let spoiled = |change: &dyn Fn(&mut Value)| { let mut f = service(); change(&mut f); said(&f) };
        assert!(spoiled(&|f| f["extra"] = json!(1)).contains("unknown field"));
        assert!(read("other.json", &service().to_string()).unwrap_err().contains("the file is named by it"));
        assert!(read(".json", &{ let mut f = service(); f["word"] = json!(""); f }.to_string()).unwrap_err().contains("lowercase"));
        assert!(read("Acme.json", &{ let mut f = service(); f["word"] = json!("Acme"); f }.to_string()).unwrap_err().contains("lowercase"));
        assert!(spoiled(&|f| f["kind"] = json!("shop")).contains("is not runner-service"));
        // A runner service says each of these; GitHub alone has no app; a cloud needs none of them.
        for key in ["longest_job_minutes", "cap", "app"] { assert!(spoiled(&|f| { f.as_object_mut().unwrap().remove(key); }).contains("a runner service says"), "{key}") }
        assert!(spoiled(&|f| f["machines"] = json!([])).contains("a runner service says"));
        let mut github = service();
        (github["word"], github["app"]) = (json!("github"), Value::Null);
        assert!(read("github.json", &github.to_string()).is_ok());
        assert!(spoiled(&|f| { f["kind"] = json!("cloud"); for k in ["longest_job_minutes", "cap", "app"] { f.as_object_mut().unwrap().remove(k); } }).is_empty());
        assert!(spoiled(&|f| f["cap"] = json!("sometimes")).contains("cap is"));
        for cap in ["stops-itself", "budget"] { assert!(spoiled(&|f| f["cap"] = json!(cap)).is_empty()) }
        // Each machine whole.
        let machine = |k: &str, v: Value| spoiled(&|f| f["machines"][0][k] = v.clone());
        for (k, v) in [("os", json!("bsd")), ("arch", json!("riscv")), ("cpu", json!(0)), ("ram_gb", json!(0)), ("free_units_per_minute", json!(-1)), ("image", Value::Null)] {
            assert!(machine(k, v).contains("is not whole"), "{k}")
        }
        assert!(spoiled(&|f| { f["machines"][0]["os"] = json!("windows"); }).contains("is not whole"));
        assert!(spoiled(&|f| { f["machines"][0]["os"] = json!("windows"); f["machines"][0].as_object_mut().unwrap().remove("image"); }).is_empty());
        assert!(machine("from", json!("soon")).contains("is not a day"));
        assert!(machine("until", json!("later")).contains("is not a day"));
        assert!(machine("until", json!("2027-01-01")).is_empty());
    }

    #[test]
    fn its_terms_are_a_history_whole_at_each_step() {
        let spoiled = |change: &dyn Fn(&mut Value)| { let mut f = service(); change(&mut f); said(&f) };
        assert!(spoiled(&|f| f["terms"] = json!([])).contains("no terms"));
        assert!(spoiled(&|f| { f["terms"][0].as_object_mut().unwrap().remove("billing"); }).contains("first terms say billing and free"));
        assert!(spoiled(&|f| { f["terms"][0].as_object_mut().unwrap().remove("free"); }).contains("first terms say billing and free"));
        assert!(spoiled(&|f| f["terms"][0]["read_on"] = json!("then")).contains("is not a day"));
        assert!(spoiled(&|f| f["terms"][0]["sources"] = json!([])).contains("name their sources"));
        assert!(spoiled(&|f| f["terms"][0]["sources"][0]["url"] = json!("http://acme.example")).contains("name their sources"));
        assert!(spoiled(&|f| f["terms"][0]["billing"]["increment_ms"] = json!(0)).contains("more than nothing"));
        assert!(spoiled(&|f| f["terms"][0]["free"] = json!({ "credit": { "usd": "five", "monthly": true } })).contains("not a decimal"));
        assert!(spoiled(&|f| f["terms"][0]["free"] = json!({ "credit": { "usd": "5", "monthly": true } })).is_empty());
        assert!(spoiled(&|f| f["terms"][0]["prices"]["acme-9"] = json!("1")).contains("none of its machines"));
        assert!(spoiled(&|f| f["terms"][0]["prices"]["acme-2"] = json!("cheap")).contains("not a decimal"));
        assert!(spoiled(&|f| f["terms"][0]["rates"] = json!({ "r": "x" })).contains("not a decimal"));
        assert!(spoiled(&|f| f["terms"][0]["tables"] = json!({ "t": [[2, "x"]] })).contains("not a decimal"));
        for rows in [json!([]), json!([[4, "1"], [2, "1"], [null, "1"]]), json!([[2, "1"]])] {
            assert!(spoiled(&|f| f["terms"][0]["tables"] = json!({ "t": rows.clone() })).contains("rows by CPUs"), "{rows}")
        }
        assert!(spoiled(&|f| f["terms"][0]["prices"] = json!({})).contains("without a price"));
        // A later entry says only what changed; one dated before the last is refused.
        let mut f = service();
        f["terms"].as_array_mut().unwrap().push(json!({ "effective_from": "2027-01-01", "read_on": "2026-12-20", "sources": [{ "what": "prices", "url": "https://acme.example/pricing" }],
            "notes": "Cheaper.", "billing": { "increment_ms": 60000, "minimum_ms": 60000, "grace_ms": 15000, "stated": false }, "free": "none",
            "prices": { "acme-2": "0.003" }, "rates": { "r": "1" }, "tables": { "t": [[2, "1"], [null, "2"]] } }));
        let (_, wholes) = read("acme.json", &f.to_string()).unwrap();
        assert_eq!((wholes[1].starts.as_str(), wholes[1].prices["acme-2"], wholes[1].billing.grace_ms, &wholes[1].free, wholes[1].tables["t"].clone()), ("2027-01-01", 3_000_000, 15_000, &Free::None, vec![(2, 1_000_000_000), (u32::MAX, 2_000_000_000)]));
        f["terms"][1]["effective_from"] = json!("2026-11-01");
        assert!(said(&f).contains("come after later ones"));
    }

    #[test]
    fn all_providers_together_and_as_rust() {
        let file = |f: &Value| (format!("{}.json", f["word"].as_str().unwrap()), f.to_string());
        let named = |word: &str| { let mut f = service(); f["word"] = json!(word); f["machines"][0]["label"] = json!(format!("{word}-2")); f["terms"][0]["prices"] = json!({ format!("{word}-2"): "0.004" }); f };
        let mut listed: Vec<(String, String)> = LISTED.iter().map(|w| file(&named(w))).collect();
        // (Read in any order: listed first as listed, then the rest by word.)
        listed.insert(0, file(&named("zeta")));
        listed.push(file(&named("acme")));
        let words: Vec<String> = check_all(&listed).unwrap().iter().map(|(f, _)| f.word.clone()).collect();
        assert_eq!(words[..7], LISTED.map(String::from)[..]);
        assert_eq!(words[7..], ["acme".to_string(), "zeta".into()]);
        assert!(check_all(&listed[1..listed.len() - 1].iter().filter(|(n, _)| n != "avrea.json").cloned().collect::<Vec<_>>()).unwrap_err().contains("providers/avrea.json is missing"));
        let mut twice = listed.clone();
        let mut other = named("other");
        other["machines"][0]["label"] = json!("acme-2");
        other["terms"][0]["prices"] = json!({ "acme-2": "1" });
        twice.push(file(&other));
        assert!(check_all(&twice).unwrap_err().contains("label acme-2 is another provider's too"));
        assert!(check_all(&[("x.json".into(), "{".into())]).is_err());
        // As Rust: each kind of thing a file can say.
        let mut cloud = named("cloudy");
        (cloud["kind"], cloud["app"], cloud["cap"]) = (json!("cloud"), Value::Null, json!("budget"));
        cloud["machines"][0]["until"] = json!("2027-01-01");
        cloud["machines"][0]["public"] = json!({ "cpu": 4, "ram_gb": 16 });
        cloud["terms"][0]["free"] = json!({ "trial": { "days": 30, "minutes": 0 } });
        cloud["terms"][0]["notes"] = json!("n");
        cloud["terms"][0]["effective_from"] = json!("2026-12-01");
        let mut host = named("hosty");
        (host["kind"], host["cap"]) = (json!("code-host"), json!("stops-itself"));
        host["machines"][0]["os"] = json!("macos");
        host["machines"][0].as_object_mut().unwrap().remove("image");
        host["terms"][0]["free"] = json!({ "minutes_by_plan": { "free": 1 } });
        let mut credit = named("crediting");
        credit["terms"][0]["free"] = json!({ "credit": { "usd": "5", "monthly": false } });
        listed.extend([file(&cloud), file(&host), file(&credit)]);
        let rust = rust(&check_all(&listed).unwrap());
        for part in ["pub static RUNNER_SERVICES: [Provider; 10]", "pub static OTHERS: [Provider; 2]", "Kind::Cloud", "Kind::CodeHost", "Cap::Budget", "Cap::Counted", "Cap::StopsItself",
            "public: Some((4, 16))", "until_ms: Some(1798761600000)", "Free::Trial { minutes: 0, days: 30 }", "Free::Plan(&[(\"free\", 1)])", "Free::Credit { usd: 5000000000, monthly: false }",
            "Free::Monthly(100)", "notes: Some(\"n\")", "effective_from: Some(\"2026-12-01\")", "ubuntu: \"\"", "app: Some((\"acme\", \"acme-ci\"))", "app: None"] {
            assert!(rust.contains(part), "{part}")
        }
        let mut none = named("nothing");
        none["terms"][0]["free"] = json!("none");
        assert!(rust_of(&none).contains("Free::None"));
    }

    fn rust_of(f: &Value) -> String { rust(&[read(&format!("{}.json", f["word"].as_str().unwrap()), &f.to_string()).unwrap()]) }

    #[test]
    fn a_change_only_adds_to_the_history() {
        let old = service();
        let ok = |change: &dyn Fn(&mut Value)| { let mut new = old.clone(); change(&mut new); appended_only(&old.to_string(), &new.to_string()) };
        assert_eq!(ok(&|_| {}), Ok(()));
        // Names, notes and new entries and machines may come; an end may be given once.
        assert_eq!(ok(&|f| { f["name"] = json!("Acme CI"); f["terms"].as_array_mut().unwrap().push(json!({ "read_on": "2027-01-01", "sources": [] })); let m = f["machines"][0].clone(); f["machines"].as_array_mut().unwrap().push(m); f["machines"][0]["until"] = json!("2027-01-01"); }), Ok(()));
        assert!(ok(&|f| f["terms"] = json!([])).unwrap_err().contains("its terms were changed"));
        assert!(ok(&|f| f["terms"][0]["prices"]["acme-2"] = json!("0.001")).unwrap_err().contains("its terms were changed"));
        assert!(ok(&|f| f["machines"][0]["cpu"] = json!(4)).unwrap_err().contains("machine acme-2 was changed"));
        assert!(ok(&|f| f["machines"] = json!([])).unwrap_err().contains("machine acme-2 was changed"));
        let mut ended = old.clone();
        ended["machines"][0]["until"] = json!("2027-01-01");
        let mut moved = ended.clone();
        moved["machines"][0]["until"] = json!("2027-02-01");
        assert!(appended_only(&ended.to_string(), &moved.to_string()).unwrap_err().contains("was changed"));
        assert!(appended_only(&ended.to_string(), &old.to_string()).unwrap_err().contains("was changed"));
        assert!(appended_only("{", &old.to_string()).is_err() && appended_only(&old.to_string(), "{").is_err());
    }
}
