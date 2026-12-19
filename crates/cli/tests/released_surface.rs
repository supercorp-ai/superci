//! The last release's commands and flags, each still here: what a script or a person's habit calls keeps working.
//! The released program is `SUPERCI_RELEASED_CLI` (fetched from npm by `scripts/released-cli.sh`); its usage lines,
//! `superci help` and each resource's, are read beside this build's. A command or flag it had and this one lacks fails,
//! unless `crates/compat/intended.json` says why (`cli · <command>` or `cli · <command> · --flag`). Added ones are fine.
//! Without the released program this says so and passes, unless `SUPERCI_COMPAT_REQUIRED` or `SUPERCI_NO_SKIPS` is set
//! (as Coverage does).

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;
mod common;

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
        assert!(std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none() && std::env::var_os("SUPERCI_NO_SKIPS").is_none(), "SUPERCI_RELEASED_CLI is not set: scripts/released-cli.sh fetches it");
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
        assert!(std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none() && std::env::var_os("SUPERCI_NO_SKIPS").is_none(), "SUPERCI_RELEASED_CLI is not set: scripts/released-cli.sh fetches it");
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


/// A folder and all in it, copied (a workspace each dashboard has to itself: each may write what it reads).
fn copied(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map_while(Result::ok) {
        let (path, there) = (e.path(), to.join(e.file_name()));
        if path.is_dir() { copied(&path, &there) } else { std::fs::copy(&path, &there).unwrap(); }
    }
}

/// A tag's attributes (`name="value"`, as the dashboard writes them), its name first as `""`.
fn attributes(tag: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let name: String = tag.chars().take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/').collect();
    out.insert(String::new(), name.to_lowercase());
    let mut rest = &tag[name.len()..];
    while let Some(eq) = rest.find("=\"") {
        let key = rest[..eq].rsplit(|c: char| c.is_whitespace()).next().unwrap_or_default().to_lowercase();
        let Some(end) = rest[eq + 2..].find('"') else { break };
        out.insert(key, rest[eq + 2..eq + 2 + end].replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\""));
        rest = &rest[eq + 2 + end + 1..];
    }
    out
}

/// A page's address as the crawl keeps it: the dashboard's own (`/?…`), without what only says how it was asked
/// (its key, a fragment, a page of a list), its words in order.
fn kept_address(href: &str) -> Option<String> {
    let query = href.strip_prefix("/?").or_else(|| href.strip_prefix('?'))?;
    let pairs: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes()).into_owned()
        .filter(|(k, _)| !["k", "fragment", "went", "after", "w"].contains(&k.as_str())).collect();
    pairs.iter().any(|(k, _)| k == "p").then(|| format!("/?{}", url::form_urlencoded::Serializer::new(String::new()).extend_pairs(&pairs).finish()))
}

/// A word with its numbers as `N` (an id, a row's index): what a form is, not which one.
fn numbers_as_n(w: &str) -> String {
    let mut out = String::new();
    for c in w.chars() { if c.is_ascii_digit() { if !out.ends_with('N') { out.push('N') } } else { out.push(c) } }
    out
}

/// What a dashboard offers, found by following its own links from Overview: each page (`page · p[ · tab|inspect]`),
/// each form it sends (`form · METHOD path · action=…`) and each field of it (`field · path · action=… · name`), and
/// each link of its own elsewhere (`link · path`).
fn offered(link: &str) -> BTreeSet<String> {
    // (Each answer within a few seconds: a page that never ends is a finding, not a wait.)
    let (base, key) = link.split_once("/?k=").unwrap();
    let cookie = format!("superci_local_{}={key}", base.rsplit(':').next().unwrap());
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(std::time::Duration::from_secs(10))).build().into();
    let get = |path: &str| agent.get(&format!("{base}{path}")).header("cookie", &cookie).header("sec-fetch-site", "same-origin").call()
        .map(|mut r| r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_else(|e| panic!("{path}: {e}"));
    let read = |path: &str| -> String {
        // (Read until it has read the control plane: the first look takes a moment.)
        let sep = if path.contains('?') { '&' } else { '?' };
        // (The whole page holds the loader that says so until its part comes: only the part is waited for.)
        let mut part = String::new();
        for _ in 0..40 {
            part = get(&format!("{path}{sep}fragment=1"));
            if !part.contains(r#"class="loading-note""#) && !part.contains("data-loading=") { break }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
        get(path) + &part
    };
    let (mut found, mut todo, mut seen, mut per_page) = (BTreeSet::new(), vec!["/?p=overview".to_string()], BTreeSet::new(), BTreeMap::<String, usize>::new());
    while let Some(path) = (!todo.is_empty()).then(|| todo.remove(0)) {
        if !seen.insert(path.clone()) || seen.len() > 150 { continue }
        let began = std::time::Instant::now();
        let pairs: BTreeMap<String, String> = url::form_urlencoded::parse(path.trim_start_matches("/?").as_bytes()).into_owned().collect();
        let mut page = format!("page · {}", pairs.get("p").cloned().unwrap_or_default());
        for k in ["tab", "inspect"] { if let Some(v) = pairs.get(k) { page += &format!(" · {k}={v}") } }
        found.insert(page);
        let html = read(&path);
        // (Each tag in turn: a form's fields are the tags up to its end.)
        let mut form: Option<(String, String, BTreeSet<String>, BTreeSet<String>)> = None;
        let close = |f: (String, String, BTreeSet<String>, BTreeSet<String>), found: &mut BTreeSet<String>| {
            let (method, action, actions, names) = f;
            let actions: Vec<String> = if actions.is_empty() { vec![String::new()] } else { actions.into_iter().collect() };
            for a in &actions {
                found.insert(format!("form · {method} {action} · action={a}"));
                for n in &names { found.insert(format!("field · {action} · action={a} · {n}")); }
            }
        };
        let mut rest = html.as_str();
        while let Some(at) = rest.find('<') {
            rest = &rest[at + 1..];
            let end = rest.find('>').unwrap_or(rest.len());
            let tag = &rest[..end];
            if tag.starts_with("/form") { if let Some(f) = form.take() { close(f, &mut found) } continue }
            let a = attributes(tag);
            match a[""].as_str() {
                "form" => {
                    if let Some(f) = form.take() { close(f, &mut found) }
                    let action = a.get("action").cloned().unwrap_or_default();
                    let action = action.split('?').next().unwrap_or_default().to_string();
                    form = Some((a.get("method").map(|m| m.to_uppercase()).unwrap_or_else(|| "GET".into()), if action.is_empty() { "/".into() } else { action }, BTreeSet::new(), BTreeSet::new()));
                }
                "input" | "select" | "textarea" | "button" => {
                    if let (Some(f), Some(name)) = (form.as_mut(), a.get("name")) {
                        if name == "action" { if let Some(v) = a.get("value") { f.2.insert(v.clone()); } }
                        else { f.3.insert(numbers_as_n(name)); }
                    }
                }
                "a" => {
                    let Some(href) = a.get("href") else { continue };
                    if let Some(next) = kept_address(href) {
                        // (Up to twelve of each page, a tab or a view of one being a page of its own.)
                        let kind: Vec<String> = url::form_urlencoded::parse(next.trim_start_matches("/?").as_bytes()).into_owned().filter(|(k, _)| ["p", "tab", "inspect"].contains(&k.as_str())).map(|(k, v)| format!("{k}={v}")).collect();
                        let n = per_page.entry(kind.join("&")).or_default();
                        if !seen.contains(&next) && !todo.contains(&next) && *n < 12 { *n += 1; todo.push(next) }
                    } else if href.starts_with('/') && !href.starts_with("//") {
                        found.insert(format!("link · {}", numbers_as_n(href.split('?').next().unwrap_or_default())));
                    }
                }
                _ => {}
            }
        }
        if let Some(f) = form.take() { close(f, &mut found) }
        eprintln!("{path}: {} ms", began.elapsed().as_millis());
    }
    found
}

/// `program`'s dashboard for `home`'s workspace (with its stand-in for the clouds, which only a debug build follows),
/// and its link.
fn dashboard_of(program: &str, home: &std::path::Path) -> (common::Dashboard, String) {
    let mut child = Command::new(program).args(["dashboard", "--no-browser", "--workspace=default"]).env("SUPERCI_HOME", home).env("SUPERCI_PORT", "0")
        .env("SUPERCI_STAND_IN", std::fs::read_to_string(home.join("aws-at")).unwrap_or_default())
        .env_remove("SUPERCI_PLANE").env_remove("SUPERCI_KEY").env_remove("SUPERCI_WORKSPACE").stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    use std::io::BufRead;
    let mut lines = std::io::BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
    let link = lines.find_map(|l| l.split_whitespace().find(|w| w.starts_with("http://localhost")).map(str::to_string)).expect("the dashboard's link");
    std::thread::spawn(move || lines.for_each(drop));
    (common::Dashboard::of(child), link)
}

/// The last release's dashboard, and this one, on the same control plane: each page, form, action and field of a form
/// it offered is offered here too, unless `crates/compat/intended.json` says why (`dashboard · <what>`). Added ones
/// are fine. Neither is signed in to a cloud (the released program asks the real ones): the control plane's key alone.
#[test]
fn every_page_and_form_of_the_last_releases_dashboard_is_still_here() {
    let Some(released) = std::env::var("SUPERCI_RELEASED_CLI").ok().filter(|p| !p.is_empty()) else {
        assert!(std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none() && std::env::var_os("SUPERCI_NO_SKIPS").is_none(), "SUPERCI_RELEASED_CLI is not set: scripts/released-cli.sh fetches it");
        eprintln!("no released program (SUPERCI_RELEASED_CLI): skipped");
        return;
    };
    let served = superci_testkit::serve(|_| {});
    served.connect_github();
    // (Its order with a cloud of each kind and two runner services, and a second queue, as a person leaves them.)
    served.store.0.lock().unwrap().insert("settings".into(), serde_json::json!({ "version": 1,
        "routing": { "order": [{ "cloud": "aws" }, { "cloud": "cloudflare" }, { "cloud": "blacksmith" }, { "cloud": "github" }], "monthly_usd": 100.0 },
        "queues": [{ "name": "standard", "order": ["aws", "cloudflare", "blacksmith", "github"] }, { "name": "release", "order": ["aws-on-demand"], "max_jobs": 2, "pins": ["acme/app"] }] }).to_string());
    let checkout = common::temp("checkout");
    common::played(&served, &checkout);
    let home = common::home(&served);
    let (was_home, now_home) = (common::temp("released-dashboard"), common::temp("this-dashboard"));
    copied(&home, &was_home);
    copied(&home, &now_home);
    let start = dashboard_of;
    let (mut was_child, was_link) = start(&released, &was_home);
    let was = offered(&was_link);
    let _ = was_child.kill();
    let (mut now_child, now_link) = start(env!("CARGO_BIN_EXE_superci"), &now_home);
    let now = offered(&now_link);
    let _ = now_child.kill();
    let count = |set: &BTreeSet<String>, kind: &str| set.iter().filter(|i| i.starts_with(kind)).count();
    for (who, set) in [("the last release", &was), ("this build", &now)] {
        eprintln!("{who}: {} pages, {} forms, {} fields, {} links", count(set, "page ·"), count(set, "form ·"), count(set, "field ·"), count(set, "link ·"));
    }
    if std::env::var_os("SUPERCI_SHOW_OFFERED").is_some() { eprintln!("{}", was.iter().cloned().collect::<Vec<_>>().join("\n")) }
    assert!(count(&was, "page ·") >= 12 && count(&was, "form ·") >= 15, "too little read of the last release's dashboard:\n{}", was.iter().cloned().collect::<Vec<_>>().join("\n"));
    let intended: BTreeMap<String, serde_json::Value> = serde_json::from_str(include_str!("../../compat/intended.json")).unwrap();
    let meant = |key: &str| intended.get(key).is_some_and(|i| i["why"].as_str().is_some_and(|w| !w.trim().is_empty()));
    let mut gone: Vec<String> = was.difference(&now).map(|i| format!("dashboard · {i}")).filter(|k| !meant(k)).collect();
    for key in intended.keys().filter(|k| k.starts_with("dashboard · ")) {
        if now.contains(key.trim_start_matches("dashboard · ")) { gone.push(format!("{key}: listed in crates/compat/intended.json, but here again")) }
    }
    for h in [&home, &was_home, &now_home, &checkout] { let _ = std::fs::remove_dir_all(h); }
    assert!(gone.is_empty(), "the last release's dashboard had these, this one does not (list each in crates/compat/intended.json with why, or put it back):\n{}", gone.join("\n"));
}

/// A CI with one of everything a page offers forms for, signed in to every cloud (the test kit's stand-ins): GitHub
/// and GitLab connected, a run played, its own AWS account and a second one, Modal's and Cloudflare's further
/// accounts, further runners, runner services, two queues with limits. Its workspace, and what to remove after.
fn everything(served: &superci_testkit::Served) -> (std::path::PathBuf, std::path::PathBuf) {
    use superci_testkit::PLANE;
    served.connect_github();
    served.connect_gitlab();
    served.aws.put(&format!("/superci/{PLANE}/CONTAINERS"), "off");
    let (second, account) = ("2222222222222222222222222222222b", "222222222222");
    let launchers = serde_json::json!([{ "cloud": "modal", "url": format!("https://acmeorg--superci-runners-{PLANE}.modal.run") },
        { "cloud": "modal-acme-two", "url": format!("https://acme-two--superci-runners-{PLANE}.modal.run") }, { "cloud": "cf-globex", "url": format!("https://superci-runners-{PLANE}.globex.workers.dev") }]);
    served.aws.put(&format!("/superci/{PLANE}/LAUNCHERS"), &launchers.to_string());
    served.store.0.lock().unwrap().insert("settings".into(), serde_json::json!({ "version": 1, "launchers": launchers,
        "routing": { "order": [{ "cloud": "aws" }, { "cloud": "aws-acme" }, { "cloud": "cloudflare" }, { "cloud": "modal" }, { "cloud": "modal-acme-two" }, { "cloud": "cf-globex" }, { "cloud": "blacksmith" }, { "cloud": "github" }],
            "monthly_usd": 100.0, "public_repos": ["acme/site"], "images": { "rust-ci": { "reference": "ghcr.io/acme/ci:1" } }, "carriers": ["acme/app"] },
        "accounts": [{ "name": "aws-acme", "provider": "aws", "cloud_id": account }, { "name": "modal-acme-two", "provider": "modal", "cloud_id": "acme-two" }, { "name": "cf-globex", "provider": "cloudflare", "cloud_id": second }],
        "runners": [{ "name": "aws-acme", "account": "aws-acme" }, { "name": "aws-acme-on-demand", "account": "aws-acme", "on_demand": true }, { "name": "modal-acme-two", "account": "modal-acme-two" },
            { "name": "modal-acme-two-functions", "account": "modal-acme-two", "function": true }, { "name": "cf-globex", "account": "cf-globex" }],
        "queues": [{ "name": "standard", "order": ["aws", "aws-acme", "cloudflare", "modal", "blacksmith", "github"] }, { "name": "release", "order": ["aws-on-demand"], "max_jobs": 2, "monthly_usd": 40.0, "pins": ["acme/app"] }] }).to_string());
    served.store.0.lock().unwrap().insert("aws:connection:aws-acme".into(), serde_json::json!({ "account_id": account, "region": "eu-west-1", "regions": ["eu-west-1", "eu-west-2"],
        "role_arn": format!("arn:aws:iam::{account}:role/superci-plane-{PLANE}"), "connected": true, "error": null, "name": "aws-acme" }).to_string());
    let checkout = common::temp("checkout");
    common::played(served, &checkout);
    let home = common::signed_in(served);
    let file = home.join("workspaces/default/sign-ins.json");
    let mut kept: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let mut other = kept["aws"].clone();
    (other["account_id"], other["creds"]["access_key_id"]) = ("222222222222".into(), "ASIATWO".into());
    kept["aws_more"] = serde_json::json!([other]);
    let session = |w: &str| serde_json::json!({ "token_id": format!("ak-{w}"), "token_secret": format!("as-{w}"), "workspace": w });
    (kept["modal"], kept["modal_more"]) = (session("acmeorg"), serde_json::json!([session("acme-two")]));
    std::fs::write(&file, kept.to_string()).unwrap();
    served.aws.second_account("aws:ASIATWO", "222222222222");
    (home, checkout)
}

/// What the last release's dashboard offered with every cloud signed in (`everything`), kept as
/// `crates/compat/released/dashboard.txt` (written by that release's own debug build, which follows the test kit's
/// stand-ins: `SUPERCI_OFFERED_PROGRAM=<it> SUPERCI_WRITE_OFFERED=1`), is offered by this one too, unless
/// `crates/compat/intended.json` says why (`dashboard · <what>`). Written anew at each release, as the compat suite moves.
#[test]
fn every_page_and_form_the_last_releases_dashboard_offered_signed_in_is_still_here() {
    let served = superci_testkit::serve(|c| (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())),
        Some(superci_core::aws::Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: Some("tok".into()), expires_at_ms: u64::MAX })));
    let (home, checkout) = everything(&served);
    let program = std::env::var("SUPERCI_OFFERED_PROGRAM").ok().filter(|p| !p.is_empty()).unwrap_or_else(|| env!("CARGO_BIN_EXE_superci").to_string());
    let (mut child, link) = dashboard_of(&program, &home);
    let now = offered(&link);
    let _ = child.kill();
    for h in [&home, &checkout] { let _ = std::fs::remove_dir_all(h); }
    let at = concat!(env!("CARGO_MANIFEST_DIR"), "/../compat/released/dashboard.txt");
    if std::env::var_os("SUPERCI_WRITE_OFFERED").is_some() { std::fs::write(at, now.iter().cloned().collect::<Vec<_>>().join("\n") + "\n").unwrap(); return }
    let was: BTreeSet<String> = std::fs::read_to_string(at).unwrap().lines().filter(|l| !l.is_empty()).map(str::to_string).collect();
    let count = |set: &BTreeSet<String>, kind: &str| set.iter().filter(|i| i.starts_with(kind)).count();
    eprintln!("the last release: {} pages, {} forms, {} fields; this build: {} pages, {} forms, {} fields", count(&was, "page ·"), count(&was, "form ·"), count(&was, "field ·"), count(&now, "page ·"), count(&now, "form ·"), count(&now, "field ·"));
    let intended: BTreeMap<String, serde_json::Value> = serde_json::from_str(include_str!("../../compat/intended.json")).unwrap();
    let meant = |key: &str| intended.get(key).is_some_and(|i| i["why"].as_str().is_some_and(|w| !w.trim().is_empty()));
    let gone: Vec<String> = was.difference(&now).map(|i| format!("dashboard · {i}")).filter(|k| !meant(k)).collect();
    assert!(gone.is_empty(), "the last release's dashboard offered these signed in, this one does not (list each in crates/compat/intended.json with why, or put it back):\n{}", gone.join("\n"));
}
