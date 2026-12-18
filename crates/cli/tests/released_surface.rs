//! The last release's commands and flags, each still here: what a script or a person's habit calls keeps working.
//! The released program is `SUPERCI_RELEASED_CLI` (fetched from npm by `scripts/released-cli.sh`); its usage lines,
//! `superci help` and each resource's, are read beside this build's. A command or flag it had and this one lacks fails,
//! unless `crates/compat/intended.json` says why (`cli · <command>` or `cli · <command> · --flag`). Added ones are fine.
//! Without the released program this says so and passes, unless `SUPERCI_COMPAT_REQUIRED` is set (as CI does).

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

/// A program's help: the index and each resource's.
fn help(program: &str) -> String {
    let run = |args: &[&str]| { let o = Command::new(program).args(args).env("NO_COLOR", "1").output().unwrap(); format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) };
    let index = run(&["help"]);
    let resources: BTreeSet<String> = usage(&index).0.keys().filter_map(|c| c.split_once(' ').map(|(r, _)| r.to_string())).collect();
    resources.iter().fold(index, |all, r| all + "\n" + &run(&["help", r]))
}

/// Each command (`resource operation`, or a word alone) with the flags its usage lines name, and the flags said for all.
fn usage(text: &str) -> (BTreeMap<String, BTreeSet<String>>, BTreeSet<String>) {
    let flags = |line: &str| -> Vec<String> {
        line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).filter(|w| w.starts_with("--") && w.len() > 2).map(|w| w.trim_end_matches('-').to_string()).collect()
    };
    let (mut commands, mut global): (BTreeMap<String, BTreeSet<String>>, BTreeSet<String>) = Default::default();
    let mut last: Option<String> = None;
    for line in text.lines() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("superci ") {
            let words: Vec<&str> = rest.split_whitespace().take_while(|w| w.chars().all(|c| c.is_ascii_lowercase() || c == '-') && !w.starts_with('-')).take(2).collect();
            if words.is_empty() { last = None; continue }
            let key = words.join(" ");
            commands.entry(key.clone()).or_default().extend(flags(rest));
            last = Some(key);
        } else if line.starts_with("  --") {
            // ("  --confirm   Needed by …": an option said for every command.)
            global.extend(flags(t.split_whitespace().next().unwrap_or_default()));
            last = None;
        } else if t.starts_with('[') || t.starts_with('|') {
            // (A usage line carried on.)
            if let Some(key) = &last { commands.entry(key.clone()).or_default().extend(flags(t)); }
        } else {
            last = None;
        }
    }
    (commands, global)
}

#[test]
fn every_command_and_flag_of_the_last_release_is_still_here() {
    let Some(released) = std::env::var("SUPERCI_RELEASED_CLI").ok().filter(|p| !p.is_empty()) else {
        assert!(std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none(), "SUPERCI_RELEASED_CLI is not set: scripts/released-cli.sh fetches it");
        eprintln!("no released program (SUPERCI_RELEASED_CLI): skipped");
        return;
    };
    let (was, was_global) = usage(&help(&released));
    let (now, now_global) = usage(&help(env!("CARGO_BIN_EXE_superci")));
    assert!(was.len() > 20 && now.len() > 20, "too few commands read: {} then, {} now", was.len(), now.len());
    let intended: BTreeMap<String, serde_json::Value> = serde_json::from_str(include_str!("../../compat/intended.json")).unwrap();
    let meant = |key: &str| intended.get(key).is_some_and(|i| i["why"].as_str().is_some_and(|w| !w.trim().is_empty()));
    let mut gone = vec![];
    for (command, flags) in &was {
        let Some(here) = now.get(command) else {
            if !meant(&format!("cli · {command}")) { gone.push(format!("cli · {command}")) }
            continue;
        };
        for f in flags.iter().filter(|f| !here.contains(*f) && !now_global.contains(*f)) {
            if !meant(&format!("cli · {command} · {f}")) { gone.push(format!("cli · {command} · {f}")) }
        }
    }
    for f in was_global.difference(&now_global) { if !meant(&format!("cli · {f}")) { gone.push(format!("cli · {f}")) } }
    // (Each listed one still gone: one that came back is taken off the list.)
    for key in intended.keys().filter(|k| k.starts_with("cli · ")) {
        let parts: Vec<&str> = key.trim_start_matches("cli · ").split(" · ").collect();
        let back = match parts.as_slice() {
            [c] if c.starts_with("--") => now_global.contains(*c),
            [c] => now.contains_key(*c),
            [c, f] => now.get(*c).is_some_and(|fs| fs.contains(*f)),
            _ => false,
        };
        if back { gone.push(format!("{key}: listed in crates/compat/intended.json, but here again")) }
    }
    assert!(gone.is_empty(), "the last release had these, this build does not (list each in crates/compat/intended.json with why, or put it back):\n{}", gone.join("\n"));
}

/// What the last release kept on a computer, read by this build as it read it: workspaces it made and renamed, then
/// each command that reads them answers the same (`--json`), unless `crates/compat/intended.json` says why
/// (`cli state · <command>`, with `was` and `now`). Nothing of a cloud is asked: none is signed in.
#[test]
fn what_the_last_release_kept_on_a_computer_is_read_as_it_read_it() {
    let Some(released) = std::env::var("SUPERCI_RELEASED_CLI").ok().filter(|p| !p.is_empty()) else {
        assert!(std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none(), "SUPERCI_RELEASED_CLI is not set: scripts/released-cli.sh fetches it");
        eprintln!("no released program (SUPERCI_RELEASED_CLI): skipped");
        return;
    };
    let home = std::env::temp_dir().join(format!("superci-released-home-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let run = |program: &str, args: &[&str]| {
        let o = Command::new(program).args(args).env("SUPERCI_HOME", &home).env_remove("SUPERCI_WORKSPACE").env("NO_COLOR", "1").output().unwrap();
        let out = String::from_utf8_lossy(&o.stdout).to_string();
        serde_json::from_str::<serde_json::Value>(&out).unwrap_or(serde_json::Value::String(out))
    };
    for made in [&["workspaces", "create", "acme", "--json"][..], &["workspaces", "create", "beta", "--json"], &["workspaces", "update", "acme", "--id=acme2", "--json"]] {
        assert_eq!(run(&released, made)["ok"], true, "{made:?}");
    }
    let intended: BTreeMap<String, serde_json::Value> = serde_json::from_str(include_str!("../../compat/intended.json")).unwrap();
    let mut differs = vec![];
    for read in [&["workspaces", "list", "--json"][..], &["status", "--json"], &["status", "--workspace=beta", "--json"], &["labels", "list", "--workspace=acme2", "--json"],
        &["queues", "list", "--workspace=beta", "--json"], &["runners", "list", "--workspace=beta", "--json"]] {
        let (was, now) = (run(&released, read), run(env!("CARGO_BIN_EXE_superci"), read));
        let key = format!("cli state · {}", read.join(" "));
        let listed = intended.get(&key);
        match (was == now, listed) {
            (true, None) => {}
            (true, Some(_)) => differs.push(format!("{key}: listed in crates/compat/intended.json, but no longer differs")),
            (false, Some(i)) if i["was"] == was && i["now"] == now && i["why"].as_str().is_some_and(|w| !w.trim().is_empty()) => {}
            (false, _) => differs.push(format!("{key}: {}", serde_json::json!({ "was": was, "now": now }))),
        }
    }
    let _ = std::fs::remove_dir_all(&home);
    assert!(differs.is_empty(), "read otherwise than the last release read it (list each in crates/compat/intended.json with was, now and why, or fix it):\n{}", differs.join("\n"));
}
