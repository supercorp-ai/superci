//! The provider catalog: every price, free amount and billing rule SuperCI counts with, and where each was read, in one
//! place. The runner services' machines are in `vendors` (their labels decide routing too); the rest is here, and
//! `json` gives all of it as `providers/catalog.json`, which the benchmarks and the site read (a test keeps that file
//! the same as this). Money is said as decimal strings there, each as written here.

use crate::vendors::{self, Free, VENDORS};
use serde_json::{Value, json};

/// How a provider rounds a job's time before it bills it: up to whole increments, at least the minimum, the first
/// `grace_ms` past an increment not counted (Namespace: 70 seconds is a minute). `stated`: the provider's own page says
/// so; when it does not, SuperCI counts whole minutes, the most any of them bills.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Billing { pub increment_ms: u64, pub minimum_ms: u64, pub grace_ms: u64, pub stated: bool }

/// Where a part of the catalog was read, and when; `effective_from`: when the provider says it took effect, if it does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Source { pub what: &'static str, pub url: &'static str, pub read_on: &'static str, pub effective_from: Option<&'static str> }

/// A provider's billing rule and sources, by its word.
#[derive(Debug, PartialEq)]
pub struct Terms { pub word: &'static str, pub billing: Billing, pub sources: &'static [Source] }

const MINUTES: Billing = Billing { increment_ms: 60_000, minimum_ms: 0, grace_ms: 0, stated: true };
const UNSTATED: Billing = Billing { stated: false, ..MINUTES };
const SECONDS: Billing = Billing { increment_ms: 1000, minimum_ms: 0, grace_ms: 0, stated: true };

const fn read(what: &'static str, url: &'static str, read_on: &'static str) -> Source { Source { what, url, read_on, effective_from: None } }

/// Every provider's terms: the runner services' (`vendors::VENDORS`), then the clouds SuperCI starts machines on and
/// GitLab.com's runners (what a GitLab job would cost there).
pub const TERMS: &[Terms] = &[
    Terms { word: "github", billing: MINUTES, sources: &[
        Source { what: "prices and billing", url: "https://docs.github.com/en/billing/reference/actions-runner-pricing", read_on: "2026-12-05", effective_from: Some("2026-01-01") },
        read("sizes", "https://docs.github.com/en/actions/reference/runners/github-hosted-runners", "2026-12-03"),
    ] },
    Terms { word: "blacksmith", billing: UNSTATED, sources: &[read("prices", "https://www.blacksmith.sh/pricing", "2026-12-05"), read("free minutes", "https://docs.blacksmith.sh/blacksmith-runners/overview", "2026-12-05")] },
    Terms { word: "namespace", billing: Billing { increment_ms: 60_000, minimum_ms: 60_000, grace_ms: 15_000, stated: true }, sources: &[read("prices and billing", "https://namespace.so/pricing", "2026-12-05")] },
    Terms { word: "groundbox", billing: SECONDS, sources: &[read("prices and billing", "https://groundbox.dev/docs/ci/labels", "2026-12-05")] },
    Terms { word: "monkci", billing: UNSTATED, sources: &[read("prices", "https://monkci.com/pricing", "2026-12-05")] },
    Terms { word: "celesto", billing: UNSTATED, sources: &[read("prices", "https://celesto.ai/ci", "2026-12-05")] },
    Terms { word: "avrea", billing: SECONDS, sources: &[read("prices and billing", "https://avrea.com/pricing", "2026-12-05")] },
    Terms { word: "aws", billing: Billing { increment_ms: 1000, minimum_ms: 60_000, grace_ms: 0, stated: true }, sources: &[
        read("on-demand prices and billing", "https://aws.amazon.com/ec2/pricing/on-demand/", "2026-10-12"),
        read("disk", "https://aws.amazon.com/ebs/pricing/", "2026-10-12"),
        read("public IPv4 addresses", "https://aws.amazon.com/vpc/pricing/", "2026-10-12"),
    ] },
    Terms { word: "cloudflare", billing: Billing { increment_ms: 10, minimum_ms: 0, grace_ms: 0, stated: true }, sources: &[read("prices and billing", "https://developers.cloudflare.com/containers/pricing/", "2026-10-12")] },
    Terms { word: "modal", billing: SECONDS, sources: &[read("prices and billing", "https://modal.com/pricing", "2026-10-12"), read("GPU prices", "https://modal.com/pricing", "2026-12-01")] },
    Terms { word: "gitlab", billing: UNSTATED, sources: &[read("compute minutes", "https://docs.gitlab.com/ci/pipelines/compute_minutes/", "2026-10-12")] },
];

/// A provider's terms by its word.
pub fn terms(word: &str) -> Option<&'static Terms> { TERMS.iter().find(|t| t.word == word) }

/// GitHub's hosted runners' prices per minute by CPUs (a table of (most CPUs, price); its last row is for any number
/// more): Linux x64 and arm64, and Windows; its macOS runner's and its 4-CPU GPU runner's.
pub const GITHUB_X64_USD_PER_MINUTE: [(u32, f64); 7] = [(2, 0.006), (4, 0.012), (8, 0.022), (16, 0.042), (32, 0.082), (64, 0.162), (u32::MAX, 0.252)];
pub const GITHUB_ARM64_USD_PER_MINUTE: [(u32, f64); 6] = [(2, 0.005), (4, 0.008), (8, 0.014), (16, 0.026), (32, 0.050), (u32::MAX, 0.098)];
pub const GITHUB_WINDOWS_USD_PER_MINUTE: [(u32, f64); 6] = [(2, 0.010), (4, 0.022), (8, 0.042), (16, 0.082), (32, 0.162), (u32::MAX, 0.322)];
pub const GITHUB_MACOS_USD_PER_MINUTE: f64 = 0.062;
pub const GITHUB_GPU_USD_PER_MINUTE: f64 = 0.052;

/// GitLab.com's compute minutes counted for each minute of its hosted runners, by CPUs, and what one bought beyond a
/// plan's costs ($10 for 1,000).
pub const GITLAB_MINUTES_PER_MINUTE: [(u32, f64); 6] = [(2, 1.0), (4, 2.0), (8, 3.0), (16, 6.0), (32, 12.0), (u32::MAX, 24.0)];
pub const GITLAB_USD_PER_COMPUTE_MINUTE: f64 = 0.01;

/// AWS: an on-demand machine's price per hour estimated from its size (fitted to us-east-1 list prices of the c7a, m7a
/// and r7a families: about $0.042 a CPU and $0.0045 a GB of memory; spot prices are read from AWS itself), and a
/// public IPv4 address's, per hour.
pub const AWS_ON_DEMAND_USD_PER_CPU_HOUR: f64 = 0.0423;
pub const AWS_ON_DEMAND_USD_PER_GB_HOUR: f64 = 0.0045;
pub const AWS_PUBLIC_IPV4_USD_PER_HOUR: f64 = 0.005;
/// AWS: data sent to the internet, a GB (the first 10 TB a month, after the account's free 100 GB).
pub const AWS_DATA_OUT_USD_PER_GB: f64 = 0.09;

/// Cloudflare Containers, a second: a vCPU while it is used, a GiB of memory and a GB of disk as provisioned; a GB sent;
/// and what Workers Paid includes each month (vCPU-minutes, GiB-hours, GB-hours of disk, GB sent).
pub const CLOUDFLARE_USD_PER_CPU_SECOND: f64 = 0.000020;
pub const CLOUDFLARE_USD_PER_GIB_SECOND: f64 = 0.0000025;
pub const CLOUDFLARE_USD_PER_DISK_GB_SECOND: f64 = 0.00000007;
pub const CLOUDFLARE_USD_PER_GB_SENT: f64 = 0.025;
pub const CLOUDFLARE_INCLUDED: Included = Included { cpu_minutes: 375.0, gib_hours: 25.0, disk_gb_hours: 200.0, gb_sent: 1000.0 };

/// What a month of Workers Paid includes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Included { pub cpu_minutes: f64, pub gib_hours: f64, pub disk_gb_hours: f64, pub gb_sent: f64 }

/// Modal, a second: a physical core (two vCPUs) and a GiB of memory, as a sandbox and as a Function (preemptible); each
/// GPU (A100: the 40 GB one); and its Starter plan's monthly credits.
pub const MODAL_SANDBOX_USD_PER_CORE_SECOND: f64 = 0.00003942;
pub const MODAL_SANDBOX_USD_PER_GIB_SECOND: f64 = 0.00000667;
pub const MODAL_FUNCTION_USD_PER_CORE_SECOND: f64 = 0.0000131;
pub const MODAL_FUNCTION_USD_PER_GIB_SECOND: f64 = 0.00000222;
pub const MODAL_GPU_USD_PER_SECOND: [(&str, f64); 8] = [("t4", 0.000150), ("l4", 0.000206), ("a10g", 0.000275), ("l40s", 0.000553), ("a100", 0.000608),
    ("h100", 0.001192), ("h200", 0.001386), ("b200", 0.002081)];
pub const MODAL_CREDITS_USD: f64 = 30.0;

/// A price as the catalog says it: the decimal as written here ("0.00002").
fn usd(x: f64) -> Value { x.to_string().into() }

/// A price table by CPUs: each row's most CPUs (none: any more) and its price.
fn by_cpu(table: &[(u32, f64)], key: &str) -> Value {
    table.iter().map(|(most, x)| {
        let mut row = json!({ "most_cpu": (*most != u32::MAX).then_some(*most) });
        row[key] = if key == "usd_per_minute" { usd(*x) } else { json!(x) };
        row
    }).collect()
}

fn billing(b: &Billing) -> Value { json!({ "increment_ms": b.increment_ms, "minimum_ms": b.minimum_ms, "grace_ms": b.grace_ms, "stated": b.stated }) }

fn sources(s: &[Source]) -> Value { s.iter().map(|s| json!({ "what": s.what, "url": s.url, "read_on": s.read_on, "effective_from": s.effective_from })).collect() }

/// A runner service's free amount.
fn allowance(free: Free) -> Value {
    match free {
        Free::Monthly(minutes) => json!({ "monthly_minutes": minutes }),
        Free::Plan => {
            let by_plan: serde_json::Map<String, Value> = ["free", "pro", "team", "enterprise"].iter().map(|p| (p.to_string(), vendors::github_free_minutes(p).into())).collect();
            json!({ "monthly_minutes_by_plan": by_plan })
        }
        Free::Trial { minutes, days } => json!({ "trial_days": days, "trial_minutes": minutes }),
        Free::Credit { usd, monthly } => json!({ "credit_usd": usd, "monthly": monthly }),
    }
}

/// The catalog, as `providers/catalog.json` says it (schema 2).
pub fn json() -> Value {
    let mut providers = serde_json::Map::new();
    for v in VENDORS {
        let mut machines = vec![];
        for m in v.machines {
            let github = v.word == "github";
            let machine = json!({ "label": m.label, "os": m.os, "arch": m.arch, "cpu": m.cpu, "ram_gb": m.ram_gb, "image": (!m.ubuntu.is_empty()).then_some(m.ubuntu),
                "scope": if github { "private" } else { "any" }, "usd_per_minute": usd(m.usd_min), "allowance_units_per_minute": m.factor });
            machines.push(machine.clone());
            // (GitHub's same Linux label is a bigger machine in a public repository, and free there.)
            if let Some(public) = (github && m.os == "linux").then(|| v.carrier_machine(&crate::spec::Spec { arch: Some(m.arch.into()), image: Some(m.ubuntu.into()), ..Default::default() }, true)).flatten() {
                let mut machine = machine.clone();
                (machine["cpu"], machine["ram_gb"], machine["scope"], machine["usd_per_minute"], machine["allowance_units_per_minute"]) = (public.cpu.into(), public.ram_gb.into(), "public".into(), "0".into(), 0.into());
                machines.push(machine);
            }
        }
        providers.insert(v.word.into(), json!({ "name": v.name, "kind": "runner-service", "allowance": allowance(v.free), "machines": machines }));
    }
    providers["github"]["sizes"] = json!({ "linux-x64": by_cpu(&GITHUB_X64_USD_PER_MINUTE, "usd_per_minute"), "linux-arm64": by_cpu(&GITHUB_ARM64_USD_PER_MINUTE, "usd_per_minute"),
        "windows-x64": by_cpu(&GITHUB_WINDOWS_USD_PER_MINUTE, "usd_per_minute"), "gpu": [{ "most_cpu": 4, "usd_per_minute": usd(GITHUB_GPU_USD_PER_MINUTE) }] });
    providers.insert("aws".into(), json!({ "name": "AWS", "kind": "cloud", "rates": {
        "on_demand_estimate_usd_per_cpu_hour": usd(AWS_ON_DEMAND_USD_PER_CPU_HOUR), "on_demand_estimate_usd_per_gb_hour": usd(AWS_ON_DEMAND_USD_PER_GB_HOUR),
        "public_ipv4_usd_per_hour": usd(AWS_PUBLIC_IPV4_USD_PER_HOUR), "data_out_usd_per_gb": usd(AWS_DATA_OUT_USD_PER_GB), "spot": "read from AWS" } }));
    providers.insert("cloudflare".into(), json!({ "name": "Cloudflare", "kind": "cloud", "rates": {
        "usd_per_cpu_second": usd(CLOUDFLARE_USD_PER_CPU_SECOND), "usd_per_gib_second": usd(CLOUDFLARE_USD_PER_GIB_SECOND),
        "usd_per_disk_gb_second": usd(CLOUDFLARE_USD_PER_DISK_GB_SECOND), "usd_per_gb_sent": usd(CLOUDFLARE_USD_PER_GB_SENT) },
        "allowance": { "monthly_cpu_minutes": CLOUDFLARE_INCLUDED.cpu_minutes, "monthly_gib_hours": CLOUDFLARE_INCLUDED.gib_hours,
            "monthly_disk_gb_hours": CLOUDFLARE_INCLUDED.disk_gb_hours, "monthly_gb_sent": CLOUDFLARE_INCLUDED.gb_sent } }));
    providers.insert("modal".into(), json!({ "name": "Modal", "kind": "cloud", "rates": {
        "sandbox_usd_per_core_second": usd(MODAL_SANDBOX_USD_PER_CORE_SECOND), "sandbox_usd_per_gib_second": usd(MODAL_SANDBOX_USD_PER_GIB_SECOND),
        "function_usd_per_core_second": usd(MODAL_FUNCTION_USD_PER_CORE_SECOND), "function_usd_per_gib_second": usd(MODAL_FUNCTION_USD_PER_GIB_SECOND),
        "gpu_usd_per_second": MODAL_GPU_USD_PER_SECOND.iter().map(|(g, x)| (g.to_string(), usd(*x))).collect::<serde_json::Map<_, _>>() },
        "allowance": { "credit_usd": usd(MODAL_CREDITS_USD), "monthly": true } }));
    providers.insert("gitlab".into(), json!({ "name": "GitLab.com", "kind": "code-host", "rates": {
        "usd_per_compute_minute": usd(GITLAB_USD_PER_COMPUTE_MINUTE), "compute_minutes_per_minute": by_cpu(&GITLAB_MINUTES_PER_MINUTE, "compute_minutes_per_minute") } }));
    for t in TERMS { (providers[t.word]["billing"], providers[t.word]["sources"]) = (billing(&t.billing), sources(t.sources)) }
    json!({ "schema": 2, "providers": providers })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `providers/catalog.json` is this catalog: rewritten from it each time this runs, so a change here is committed
    /// with the file.
    #[test]
    fn the_committed_catalog_is_this_one() {
        let text = format!("{}\n", serde_json::to_string_pretty(&json()).unwrap());
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../providers/catalog.json"), &text).unwrap();
        assert_eq!(text, include_str!("../../../providers/catalog.json"), "providers/catalog.json was rewritten from the catalog: commit it");
    }

    #[test]
    fn every_provider_has_its_terms_and_said_prices() {
        let all = json();
        let words: Vec<&str> = TERMS.iter().map(|t| t.word).collect();
        assert_eq!(words, ["github", "blacksmith", "namespace", "groundbox", "monkci", "celesto", "avrea", "aws", "cloudflare", "modal", "gitlab"]);
        for v in VENDORS { assert!(terms(v.word).is_some(), "{}", v.word) }
        assert_eq!(terms("nobody"), None);
        for (word, p) in all["providers"].as_object().unwrap() {
            assert!(p["billing"]["increment_ms"].as_u64().is_some_and(|i| i > 0) && p["sources"][0]["url"].as_str().is_some_and(|u| u.starts_with("https://")), "{word}");
        }
        // Prices as written: no float's long tail.
        assert_eq!((usd(CLOUDFLARE_USD_PER_DISK_GB_SECOND), usd(0.000333), usd(GITHUB_X64_USD_PER_MINUTE[0].1)), (json!("0.00000007"), json!("0.000333"), json!("0.006")));
        // GitHub's Linux labels twice: private at its price, public bigger and free; its other systems once.
        let github = all["providers"]["github"]["machines"].as_array().unwrap();
        let of = |label: &str| github.iter().filter(|m| m["label"] == label).map(|m| (m["scope"].as_str().unwrap(), m["cpu"].as_u64().unwrap(), m["usd_per_minute"].as_str().unwrap())).collect::<Vec<_>>();
        assert_eq!(of("ubuntu-24.04"), [("private", 2, "0.006"), ("public", 4, "0")]);
        assert_eq!(of("macos-15"), [("private", 3, "0.062")]);
        assert_eq!(all["providers"]["github"]["sizes"]["linux-x64"][6], json!({ "most_cpu": null, "usd_per_minute": "0.252" }));
        assert_eq!(all["providers"]["namespace"]["billing"], json!({ "increment_ms": 60000, "minimum_ms": 60000, "grace_ms": 15000, "stated": true }));
        assert_eq!([&all["providers"]["blacksmith"]["allowance"], &all["providers"]["monkci"]["allowance"], &all["providers"]["avrea"]["allowance"]],
            [&json!({ "monthly_minutes": 3000 }), &json!({ "trial_days": 14, "trial_minutes": 5000 }), &json!({ "credit_usd": 12, "monthly": true })]);
    }
}
