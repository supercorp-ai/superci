//! This build beside the last release (`released`, its core from crates.io): what each makes of the same labels and
//! workflows. Where a job runs and on what — the label's machine, each provider's size for it, AWS's instance types and
//! disk speed, a runner service's machine, GitHub's label for it, a workflow's jobs and its rewritten lines — must be
//! the same, unless `intended.json` says what changed and why. An unlisted difference fails, and so does a listed one
//! that is no longer there (or no longer the same), so the file stays the list of what an existing user would notice.
//! An entry's key may be a pattern (`*` for any run of characters), and its `was` or `now` `"*"` for any value: one
//! entry for a provider added, whose every machine was none.
//! Prices and estimates are not compared: they may be fixed freely.

use serde_json::{json, Value};
use std::collections::BTreeMap;

/// The day both are asked as of (some answers follow the date, as Ubuntu 26.04's switch).
const AT_MS: u64 = 1_797_638_400_000; // 2026-12-19

/// Labels as workflows write them: the plain one, each key alone and together, sizes small to large, refusals.
fn labels() -> Vec<String> {
    let mut l: Vec<String> = ["superci", "SuperCI", "superci/queue=release", "superci/spot=false", "superci/arch=arm64", "superci/os=windows", "superci/os=macos",
        "superci/image=ubuntu24", "superci/image=ubuntu26", "superci/image=ghcr.io/acme/ci:1", "superci/gpu=l4", "superci/gpu=t4/cpu=8", "superci/family=c8a",
        "superci/family=m7g/cpu=16", "superci/scratch=ramdisk", "superci/scratch=localdisk", "superci/disk=100", "superci/disk=100/disk-speed=500/disk-iops=6000",
        "superci/nested-virt=true", "superci/docker-cache=true", "superci/provider=aws", "superci/provider=cloudflare", "superci/provider=modal",
        "superci/region=eu-west-1", "superci/cpu=4/ram=32/arch=arm64", "superci/cpu=2/ram=12", "superci/cpu=1/ram=8", "superci/ram=64",
        "superci/cores=8", "superci/cpu=0", "superci/cpu=many", "superci/os=beos", "superci/arch=riscv", "superci/disk=99999", "other"]
        .iter().map(|s| s.to_string()).collect();
    l.extend([1, 2, 3, 4, 6, 8, 12, 16, 32, 48, 64, 96, 128, 192, 256].map(|c| format!("superci/cpu={c}")));
    l.extend([2, 4, 8, 16, 64].map(|c| format!("superci/cpu={c}/spot=false")));
    l.extend([2, 4, 8, 16].map(|c| format!("superci/cpu={c}/arch=arm64")));
    l.extend([2, 4, 8].map(|c| format!("superci/cpu={c}/os=windows")));
    l
}

/// GitHub's and runner services' own labels, as `runs-on` names them.
const GITHUB_LABELS: &[&str] = &["ubuntu-latest", "ubuntu-24.04", "ubuntu-26.04", "ubuntu-22.04", "ubuntu-24.04-arm", "ubuntu-latest-4-cores",
    "ubuntu-latest-16-cores", "windows-latest", "windows-2025", "macos-latest", "macos-15", "self-hosted", "superci", "superci/cpu=8"];

/// Workflows: jobs with plain, sized, matrix and expression labels, GitHub's own, and ones that start VMs.
const WORKFLOWS: &[&str] = &[
    "on: push\njobs:\n  test:\n    runs-on: superci\n    steps:\n      - run: cargo test\n",
    "on: push\njobs:\n  a:\n    runs-on: superci/cpu=8\n    steps:\n      - run: make\n  b:\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\n",
    "on: push\njobs:\n  m:\n    strategy:\n      matrix:\n        cpu: [2, 4]\n    runs-on: superci/cpu=${{ matrix.cpu }}\n    steps:\n      - run: make\n",
    "on: push\njobs:\n  vm:\n    runs-on: superci\n    steps:\n      - run: sudo kvm-ok\n      - run: docker run --privileged qemu\n",
    "on: push\njobs:\n  l:\n    runs-on: [self-hosted, superci]\n    steps:\n      - run: echo\n",
];

/// Everything one core makes of the cases, by what was asked (the same keys for both). `$core` is the crate,
/// `$machine` how its runner services pick a machine for a label (asked of a date since 0.26.0).
macro_rules! observe {
    ($core:ident, $machine:expr) => {{
        use $core::{route_lines, spec, vendors};
        let mut seen: BTreeMap<String, Value> = BTreeMap::new();
        let mut words: Vec<&str> = vendors::VENDORS.iter().map(|v| v.word).collect();
        words.sort();
        seen.insert("runner services".into(), json!(words));
        for label in labels() {
            let parsed = spec::Spec::parse(&label, "superci");
            seen.insert(format!("{label} · parsed"), match &parsed {
                None => json!("not ours"),
                Some(Err(e)) => json!({ "refused": e }),
                Some(Ok(s)) => json!({ "pairs": s.pairs(), "describe": s.describe(), "ubuntu": s.ubuntu(AT_MS), "arch": s.arch(), "os": s.os(), "ram": s.ram() }),
            });
            let Some(Ok(s)) = parsed else { continue };
            for (cloud, capacity) in [("aws", spec::Capacity::aws()), ("cloudflare", spec::Capacity::cloudflare()), ("modal", spec::Capacity::modal())] {
                let fit = capacity.fit(&s);
                seen.insert(format!("{label} · {cloud} size"), match &fit { Ok(size) => json!(size), Err(e) => json!({ "refused": e }) });
                if cloud == "aws" {
                    if let Ok(size) = fit { seen.insert(format!("{label} · aws disk speed"), json!(spec::disk_speed(size.cpu, size.disk_gb, &s))); }
                }
            }
            seen.insert(format!("{label} · aws instance types"), json!(spec::aws_instance_types(&s)));
            seen.insert(format!("{label} · github label"), json!(route_lines::github_label(&s)));
            seen.insert(format!("{label} · pinned"), json!(vendors::pinned(&s)));
            for v in vendors::VENDORS.iter() {
                for bigger in [false, true] {
                    let m: Option<&str> = ($machine)(v, &s, bigger);
                    seen.insert(format!("{label} · {} machine{}", v.word, if bigger { ", bigger" } else { "" }), json!(m));
                }
            }
        }
        for label in GITHUB_LABELS { seen.insert(format!("{label} · from github"), json!(route_lines::from_github(label, "superci"))); }
        for (i, yaml) in WORKFLOWS.iter().enumerate() {
            seen.insert(format!("workflow {i} · jobs"), json!(route_lines::jobs(yaml, "superci")));
            seen.insert(format!("workflow {i} · rewritten"), json!(route_lines::update(yaml, "superci")));
        }
        seen
    }};
}

#[test]
fn where_jobs_run_and_on_what_is_as_the_last_release_did_but_what_is_meant() {
    let was = observe!(released, |v: &'static released::vendors::Vendor, s: &released::spec::Spec, bigger: bool| v.machine(s, bigger, AT_MS).map(|m| m.label));
    let now = observe!(superci_core, |v: &'static superci_core::vendors::Vendor, s: &superci_core::spec::Spec, bigger: bool| v.machine(s, bigger, AT_MS).map(|m| m.label));
    let intended: BTreeMap<String, Value> = serde_json::from_str(include_str!("../intended.json")).expect("intended.json");
    let mut problems = vec![];
    let keys: std::collections::BTreeSet<&String> = was.keys().chain(now.keys()).collect();
    let fits = |i: &Value, w: &Value, n: &Value| (i["was"] == "*" || i["was"] == *w) && (i["now"] == "*" || i["now"] == *n) && i["why"].as_str().is_some_and(|w| !w.trim().is_empty());
    let mut used = std::collections::BTreeSet::new();
    for key in keys {
        let (w, n) = (was.get(key).cloned().unwrap_or(Value::Null), now.get(key).cloned().unwrap_or(Value::Null));
        // (Said by its own key, else by a pattern that fits it.)
        let pattern = intended.iter().find(|(k, i)| k.contains('*') && glob(k, key) && fits(i, &w, &n)).map(|(k, _)| k);
        match (w == n, intended.get(key)) {
            (true, None) => {}
            (true, Some(_)) => problems.push(format!("{key}: listed in intended.json, but no longer differs")),
            (false, Some(i)) if fits(i, &w, &n) => {}
            (false, Some(_)) => problems.push(format!("{key}: differs otherwise than intended.json says: {}", json!({ "was": w, "now": n }))),
            (false, None) if pattern.is_some() => { used.extend(pattern) }
            (false, None) => problems.push(format!("{key}: {}", json!({ "was": w, "now": n }))),
        }
    }
    // (The CLI's own, `cli · …` and `cli state · …`, and the dashboard's are crates/cli/tests/released_surface.rs's.)
    for key in intended.keys().filter(|k| !k.starts_with("cli · ") && !k.starts_with("plane · ") && !k.starts_with("modal · ") && !k.starts_with("program · ") && !k.starts_with("cli reads · ") && !k.starts_with("cli state · ") && !k.starts_with("dashboard · ")) {
        if key.contains('*') { if !used.contains(key) { problems.push(format!("{key}: listed in intended.json, but no difference fits it")) } }
        else if !was.contains_key(key) && !now.contains_key(key) { problems.push(format!("{key}: listed in intended.json, but asked of neither")) }
    }
    assert!(problems.is_empty(), "{} differences from the last release that intended.json does not say are meant (each: was, now; list it with why, or fix it):\n{}", problems.len(), problems.join("\n"));
}

/// Whether `key` is matched by `pattern`, where `*` stands for any run of characters.
fn glob(pattern: &str, key: &str) -> bool {
    let (p, k): (Vec<char>, Vec<char>) = (pattern.chars().collect(), key.chars().collect());
    let (mut pi, mut ki, mut star, mut back) = (0, 0, None, 0);
    while ki < k.len() {
        if pi < p.len() && p[pi] == '*' { star = Some(pi); pi += 1; back = ki }
        else if pi < p.len() && p[pi] == k[ki] { pi += 1; ki += 1 }
        else if let Some(s) = star { pi = s + 1; back += 1; ki = back }
        else { return false }
    }
    p[pi..].iter().all(|c| *c == '*')
}
