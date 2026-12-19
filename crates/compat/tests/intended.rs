//! Each entry of `intended.json` (a difference from the last release an existing user would notice) says why, and how
//! an existing user is moved (`users`):
//! - `none: …`: nothing they do or pay changes (said why);
//! - `approval: <gate>`: updating a control plane stops and says the change, and goes on only when they approve it (the
//!   dashboard's button, `--confirm` in a terminal); the gate must be there, and named in the changelog's newest part;
//! - `migration: …`: what is kept is moved to the new form when the control plane is updated (said what), and read in
//!   the new form by both versions (tests/planes.rs reads each version's store with the other).

use serde_json::Value;
use std::collections::BTreeMap;

/// Each gate an entry may name: the file it is in, and what it is there.
const GATES: &[(&str, &str, &str)] = &[("modal-cores", "crates/cli/src/dashboard.rs", "fn modal_cores_ask(")];

#[test]
fn each_difference_says_why_and_how_existing_users_are_moved() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let intended: BTreeMap<String, Value> = serde_json::from_str(include_str!("../intended.json")).expect("intended.json");
    let changelog = std::fs::read_to_string(format!("{root}/CHANGELOG.md")).unwrap();
    // (The newest part: up to the second version heading.)
    let newest: String = changelog.split("\n## ").take(2).collect::<Vec<_>>().join("\n## ");
    let mut problems = vec![];
    for (key, i) in &intended {
        if !i["why"].as_str().is_some_and(|w| !w.trim().is_empty()) { problems.push(format!("{key}: no why")) }
        let users = i["users"].as_str().unwrap_or_default();
        let said = |p: &str| users.strip_prefix(p).map(str::trim).filter(|s| !s.is_empty());
        if let Some(gate) = said("approval:") {
            match GATES.iter().find(|(g, ..)| *g == gate) {
                None => problems.push(format!("{key}: no gate {gate} (known: {})", GATES.iter().map(|g| g.0).collect::<Vec<_>>().join(", "))),
                Some((_, file, there)) => {
                    if !std::fs::read_to_string(format!("{root}/{file}")).unwrap_or_default().contains(there) { problems.push(format!("{key}: the gate {gate} is not in {file} ({there})")) }
                }
            }
            if !newest.to_lowercase().contains("approv") { problems.push(format!("{key}: the changelog's newest part says nothing of approving the change")) }
        } else if said("none:").is_none() && said("migration:").is_none() {
            problems.push(format!("{key}: users is {users:?}: none: …, approval: <gate> or migration: …"))
        }
    }
    assert!(problems.is_empty(), "intended.json:\n{}", problems.join("\n"));
}
