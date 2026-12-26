//! `superci images`: every image a CI's jobs run in. Those made of its repositories' folders, wherever each is kept, are
//! read from the control plane; one is built or looked into on this computer by `superci-host`, which runs jobs here too.
use serde_json::{json, Value};
use std::path::PathBuf;

fn size(b: u64) -> String { if b >= 1_000_000_000 { format!("{:.1} GB", b as f64 / 1e9) } else { format!("{} MB", b.div_ceil(1_000_000)) } }

/// Where an image is kept, in a few words: "AWS us-east-1", "Modal", "Mac studio".
pub fn whereabouts(at: &Value) -> String {
    let (place, there) = (at["place"].as_str().unwrap_or_default(), at["whereabouts"].as_str().unwrap_or_default());
    if at["host"].is_string() { return there.to_string() }
    let place = superci_core::plane::cloud_name(place);
    if there.is_empty() { place.to_string() } else { format!("{place} {there}") }
}

/// What it is called where several repositories have one of that name, and whose it is.
fn whose(i: &Value) -> String {
    match (i["ours"] == true, i["repo"].as_str().unwrap_or_default()) { (true, _) => "SuperCI's".into(), (_, "") => String::new(), (_, repo) => repo.to_string() }
}

/// The control plane's list, a line each.
pub fn lines(images: &[Value], now: u64) -> Vec<String> {
    let of = |i: &Value| [i["name"].as_str().unwrap_or_default().to_string(), whose(i), i["at"].as_array().into_iter().flatten().map(whereabouts).collect::<Vec<_>>().join(", ")];
    let widest = |n: usize| images.iter().map(|i| of(i)[n].chars().count()).max().unwrap_or(0);
    let (a, b, c) = (widest(0), widest(1), widest(2));
    images.iter().map(|i| {
        let [name, repo, places] = of(i);
        let making = i["at"].as_array().into_iter().flatten().find(|a| a["making"].is_object());
        let state = match making { Some(m) => format!("being made on {}{}", whereabouts(m), line(&m["making"], ", ")), None => match i["used_ms"].as_u64() { Some(ms) => format!("used {}", crate::commands::ago(now, ms)), None => String::new() } };
        format!("{name:<a$}  {repo:<b$}  {places:<c$}  {:>8}  {state}", i["bytes"].as_u64().filter(|b| *b > 0).map(size).unwrap_or_default()).trim_end().to_string()
    }).collect()
}

/// Which of its file's lines an image being made is at; nothing before the first.
pub fn line(making: &Value, before: &str) -> String {
    match making["of"].as_u64() { Some(of) if of > 0 => format!("{before}line {} of {of}", making["line"]), _ => String::new() }
}

/// What an image's files are of, where that is known.
pub fn commit(at: &Value) -> Option<String> {
    use superci_core::job_image::{short, NOT_COMMITTED};
    Some(match at["commit"].as_str()? { NOT_COMMITTED => format!("files {NOT_COMMITTED}"), c => short(c).to_string() })
}

/// One image, whole: a line for each place it is kept.
pub fn whole(i: &Value, now: u64) -> Vec<String> {
    let mut said = vec![format!("{}{}", i["name"].as_str().unwrap_or_default(), match whose(i) { w if w.is_empty() => w, w => format!("  ({w})") })];
    i["at"].as_array().into_iter().flatten().for_each(|a| {
        let mut facts = vec![];
        if let Some(m) = a["making"].as_object() { facts.push(format!("being made now{}: {}", line(&a["making"], ", "), m["said"].as_str().unwrap_or_default()).trim_end_matches(": ").to_string()) }
        if let Some(n) = a["versions"].as_u64().filter(|n| *n > 0) {
            // (Not every cloud says how large it is.)
            if n > 1 { facts.push(format!("{n} versions")) }
            if let Some(b) = a["bytes"].as_u64().filter(|b| *b > 0) { facts.push(size(b)) }
            if let Some(ms) = a["made_ms"].as_u64() { facts.push(format!("made {}{}", crate::commands::ago(now, ms), a["seconds"].as_u64().map(|s| format!(" in {}", crate::log_view::time_words(s * 1000))).unwrap_or_default())) }
            if let Some(c) = commit(a) { facts.push(format!("of {c}")) }
            if let Some(ms) = a["used_ms"].as_u64() { facts.push(format!("used {}", crate::commands::ago(now, ms))) }
        }
        said.push(format!("  {}: {}", whereabouts(a), facts.join(", ")));
    });
    let all: Vec<String> = installed(i).iter().map(|(n, v, kind)| format!("{n} {v} ({kind})")).collect();
    if !all.is_empty() { said.push(format!("  Installed by its file: {}", all.join(", "))) }
    let other = differs(i);
    if !other.is_empty() {
        said.extend(other.iter().map(|(n, at)| format!("  Not the same everywhere: {n} is {at}")));
        said.push(format!("  Name a version in the file, or have it made again everywhere: `superci images update {}`", i["name"].as_str().unwrap_or_default()));
    }
    said
}

/// What the lines of an image installed where it was made last: each package's name, version and kind.
pub fn installed(i: &Value) -> Vec<(String, String, String)> {
    let newest = i["at"].as_array().into_iter().flatten().filter(|a| a["has"].is_object()).max_by_key(|a| a["made_ms"].as_u64());
    newest.and_then(|a| a["has"]["installed"].as_object()).into_iter().flatten().filter_map(|(n, v)| { let (kind, n) = n.split_once(' ')?; Some((n.to_string(), v.as_str()?.to_string(), kind.to_string())) }).collect()
}

/// The packages that are another version at one place than at another, and which where: "10.1.0 on Mac studio, 10.2.0 on
/// Modal".
pub fn differs(i: &Value) -> Vec<(String, String)> {
    i["differs"].as_array().into_iter().flatten().map(|d| {
        let mut by: Vec<(&str, Vec<String>)> = vec![];
        d["at"].as_array().into_iter().flatten().for_each(|a| {
            let v = a["version"].as_str().unwrap_or_default();
            match by.iter_mut().find(|(x, _)| *x == v) { Some((_, at)) => at.push(whereabouts(a)), None => by.push((v, vec![whereabouts(a)])) }
        });
        let name = d["name"].as_str().unwrap_or_default();
        (name.split_once(' ').map_or(name, |n| n.1).to_string(), by.iter().map(|(v, at)| format!("{v} on {}", at.join(" and "))).collect::<Vec<_>>().join(", "))
    }).collect()
}

/// The file of one of SuperCI's own images, as it would be written, if `name` is one that has any.
/// (`xcodes`: those the CI's Macs have, for a name that says no number.)
pub fn file(name: &str, xcodes: &[String]) -> Option<String> {
    let image = superci_core::job_image::ready(name)?;
    let xcode = match &image.xcode {
        superci_core::job_image::Xcode::Exact(v) => v.clone(),
        superci_core::job_image::Xcode::Newest(major) => superci_core::ours::xcode(&image, xcodes).unwrap_or_else(|| format!("{major}.x")),
        superci_core::job_image::Xcode::None => String::new(),
    };
    superci_core::ours::file(&image, Some(&xcode))
}

/// `superci-host` on this computer, where its installers put it.
fn program() -> Option<PathBuf> {
    const NAME: &str = if cfg!(windows) { "superci-host.exe" } else { "superci-host" };
    let known = std::env::home_dir().into_iter().flat_map(|h| [h.join(".superci").join("bin"), h.join(".local").join("bin")]);
    let on_path = std::env::var_os("PATH").into_iter().flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>());
    std::env::var_os("SUPERCI_HOST").map(PathBuf::from).into_iter().chain(known.chain(on_path).map(|d| d.join(NAME))).find(|p| p.is_file())
}

/// Builds an image of a folder here, or opens a shell in it: as `superci-host` does it, its output as it comes. `plane`:
/// the CI in use; the image is made for it where this computer is one of its own.
pub fn by_hand(what: &str, name: &str, plane: Option<&str>) -> Result<(), String> {
    let get = "`curl -fsSL https://superci.dev/install-host.sh | sh` gets it (this computer need not join your CI for it)";
    let program = program().ok_or_else(|| format!("An image is built by superci-host, SuperCI's program for your own computer, which is not on this one: {get}, then run this again."))?;
    let quiet = |args: &[&str]| std::process::Command::new(&program).args(args).stdin(std::process::Stdio::null()).output().map_err(|e| format!("{}: {e}", program.display()));
    if !String::from_utf8_lossy(&quiet(&["help"])?.stdout).contains("images build") { return Err(format!("The superci-host on this computer is from before images: {get}, then run this again.")) }
    // (Where this computer has not joined it, the image is made for no CI.)
    let of = plane.map(|p| format!("--plane={p}")).filter(|p| quiet(&["images", "list", p]).is_ok_and(|o| o.status.success()));
    let done = std::process::Command::new(&program).args(["images", what, name]).args(of).status().is_ok_and(|s| s.success());
    // (It said why itself.)
    if done { Ok(()) } else { Err(format!("{name} is not built.")) }
}

/// Those a word names, or why none.
pub fn found<'a>(all: &'a [Value], word: &str) -> Result<&'a Value, String> {
    let (repo, name) = match word.split_once(':') { Some((r, n)) if !r.contains('@') => (Some(r), n), _ => (None, word) };
    let of: Vec<&Value> = all.iter().filter(|i| i["name"] == name && repo.is_none_or(|r| i["repo"].as_str().is_some_and(|x| x.eq_ignore_ascii_case(r)))).collect();
    match of.as_slice() {
        [one] => Ok(one),
        [] => Err(format!("No image {word} is kept anywhere: a job that names it makes it (`superci images list`).")),
        several => Err(format!("Several repositories have an image {name}. Say whose: {}.", several.iter().map(|i| format!("{}:{name}", i["repo"].as_str().unwrap_or_default())).collect::<Vec<_>>().join(", "))),
    }
}

/// What to say of a folder's image that is made anew at its next job.
pub fn forgotten(image: &Value, versions: u64) -> Value { json!({ "ok": true, "name": image["name"], "repo": image["repo"], "versions": versions }) }

/// The Macs' Xcodes, a line each: those one lacks that jobs ask for first, with what each holds up and where to get it.
pub fn xcodes(got: &Value) -> Vec<String> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let names = |all: &[Value]| all.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect::<Vec<_>>().join(", ");
    let macs = list(&got["macs"]);
    if macs.is_empty() { return vec!["No Mac here makes images: `superci-host serve --plane=URL` on one joins it.".into()] }
    let wanted = list(&got["wanted"]);
    let mut all: Vec<String> = wanted.iter().map(|w| {
        let (lack, have, held) = (list(&w["lack"]), list(&w["have"]), superci_core::xcodes::held_up(w));
        let at = if lack.is_empty() { format!("on {}", if have.is_empty() { "none of your Macs".into() } else { names(&have) }) } else { format!("missing on {}{}", names(&lack), if have.is_empty() { String::new() } else { format!(", on {}", names(&have)) }) };
        let version = w["version"].as_str().unwrap_or_default();
        let next = if !have.is_empty() && !list(&w["stopped"]).is_empty() { format!(". `superci xcodes retry {version}` runs the stopped ones again") } else if lack.is_empty() { String::new() } else { format!(". Get it: {}", w["page"].as_str().unwrap_or_default()) };
        format!("{version:<12} {at}{}{next}", if held.is_empty() { String::new() } else { format!(": {held}") })
    }).collect();
    let mut have: Vec<String> = macs.iter().flat_map(|m| list(&m["xcodes"])).filter_map(|x| x.as_str().map(str::to_string)).filter(|x| !wanted.iter().any(|w| w["version"] == x.as_str())).collect();
    have.sort_by(|a, b| superci_core::ours::newer(b, a));
    have.dedup();
    all.extend(have.iter().map(|x| format!("{x:<12} on {}", names(&macs.iter().filter(|m| list(&m["xcodes"]).iter().any(|v| v == x.as_str())).cloned().collect::<Vec<_>>()))));
    all.extend(list(&got["behind"]).iter().filter(|b| !wanted.iter().any(|w| w["version"] == b["version"])).map(|b| superci_core::xcodes::behind_said(b, b["name"].as_str().unwrap_or_default())));
    if all.is_empty() { all.push(format!("No Xcode on {}. Jobs that need none run there.", names(&macs))) }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> Vec<Value> {
        vec![json!({ "name": "api", "repo": "acme/app", "ours": false, "bytes": 1_300_000_000u64, "used_ms": 1_000_000, "at": [
                { "place": "aws", "whereabouts": "us-east-1", "versions": 2, "bytes": 250_000_000, "made_ms": 900_000, "used_ms": 1_000_000 },
                { "place": "computers", "whereabouts": "Mac studio", "host": "h1", "versions": 1, "bytes": 1_000_000_000, "made_ms": 800_000, "seconds": 75, "commit": "0123456789", "used_ms": 900_000, "has": { "files": "f1", "installed": { "npm eslint": "10.2.0", "apt jq": "1.8.1-2" } } },
                { "place": "modal", "whereabouts": "", "versions": 1, "bytes": 1, "made_ms": 700_000 }],
                "differs": [{ "name": "npm eslint", "at": [{ "place": "modal", "whereabouts": "", "version": "10.1.0" }, { "place": "computers", "whereabouts": "Mac studio", "host": "h1", "version": "10.2.0" }, { "place": "aws", "whereabouts": "us-east-1", "version": "10.2.0" }] }] }),
            json!({ "name": "ios", "repo": "acme/app", "ours": false, "bytes": 0, "at": [{ "place": "computers", "whereabouts": "Mac studio", "host": "h1", "versions": 0, "bytes": 0, "making": { "line": 2, "of": 3, "said": "RUN brew install swiftlint" } }] }),
            json!({ "name": "xcode-27", "repo": "", "ours": true, "bytes": 30_000_000_000u64, "used_ms": 1_000_000, "at": [{ "place": "computers", "whereabouts": "Mac studio", "host": "h1", "versions": 1, "bytes": 30_000_000_000u64 }] })]
    }

    #[test]
    fn images_are_said_a_line_each_and_one_whole() {
        let all = some();
        let said = lines(&all, 1_060_000);
        assert!(said[0].starts_with("api       acme/app   AWS us-east-1, Mac studio") && said[0].contains("1.3 GB") && said[0].contains("used "), "{said:?}");
        assert!(said[1].ends_with("being made on Mac studio, line 2 of 3") && said[2].contains("SuperCI's"), "{said:?}");
        let one = whole(&all[0], 1_060_000);
        assert!(one[0] == "api  (acme/app)" && one[1].starts_with("  AWS us-east-1: 2 versions, 250 MB, made ") && one[2].contains("in 1m 15s, of 0123456"), "{one:?}");
        let by_hand = json!({ "name": "api", "at": [{ "place": "computers", "whereabouts": "Mac studio", "host": "h1", "versions": 1, "bytes": 0, "commit": superci_core::job_image::NOT_COMMITTED }] });
        assert_eq!(whole(&by_hand, 1)[1], "  Mac studio: of files not committed");
        assert_eq!(one[4..], ["  Installed by its file: jq 1.8.1-2 (apt), eslint 10.2.0 (npm)", "  Not the same everywhere: eslint is 10.1.0 on Modal, 10.2.0 on Mac studio and AWS us-east-1",
            "  Name a version in the file, or have it made again everywhere: `superci images update api`"]);
        assert!(whole(&all[1], 1_060_000)[1].ends_with("being made now, line 2 of 3: RUN brew install swiftlint"));
        assert_eq!((forgotten(&all[0], 3), commit(&json!({}))), (json!({ "ok": true, "name": "api", "repo": "acme/app", "versions": 3 }), None));
        // (One that is made and was never used, or whose clouds say neither.)
        let bare = json!({ "name": "web", "at": [{ "place": "modal", "whereabouts": "", "versions": 1, "has": { "installed": { "odd": "1", "npm eslint": 2 } } }] });
        assert_eq!((lines(&[bare.clone()], 1), whole(&bare, 1), installed(&bare)), (vec!["web    Modal".to_string()], vec!["web".to_string(), "  Modal: ".into()], vec![]));
        // (Before its first line: no number, and what it is made on where that is being fetched.)
        let begun = json!({ "name": "ios", "repo": "acme/app", "at": [{ "place": "computers", "whereabouts": "Mac studio", "host": "h1", "making": { "line": 0, "of": 0, "said": "" } }] });
        assert!(whole(&begun, 1_060_000)[1].ends_with("being made now") && lines(&[begun], 1_060_000)[0].ends_with("being made on Mac studio"));
        let said = |i: serde_json::Value| crate::commands::image_said(&json!({ "running": true, "image": i })).unwrap();
        assert_eq!(said(json!({ "image": "macos-26", "line": 0, "of": 0, "said": "Downloading macOS from Apple: 16% of 19 GB." })), "Its image macos-26 is being made. Downloading macOS from Apple: 16% of 19 GB.");
        // (Made, or its job over: nothing to say.)
        for (running, over) in [(true, true), (false, false)] { assert_eq!(crate::commands::image_said(&json!({ "running": running, "image": { "image": "ios", "over": over } })), None) }
        assert_eq!((said(json!({ "image": "ios", "line": 2, "of": 3, "said": "RUN make" })), said(json!({ "image": "ios" }))), ("Its image ios is being made: line 2 of 3, RUN make".into(), "Its image ios is being made".into()));
    }

    #[test]
    fn the_xcodes_no_job_waits_for_are_listed_the_newest_first() {
        let macs = json!([{ "name": "studio", "xcodes": ["26.3", "27.3"] }, { "name": "mini", "xcodes": ["26.10", "27.3"] }]);
        assert_eq!(xcodes(&json!({ "macs": macs })).iter().map(|l| l.split_whitespace().next().unwrap_or_default()).collect::<Vec<_>>(), ["27.3", "26.10", "26.3"]);
    }

    #[test]
    fn one_is_found_by_its_name_or_with_its_repository() {
        let mut all = some();
        assert_eq!(found(&all, "api").unwrap()["repo"], "acme/app");
        assert!(found(&all, "none").unwrap_err().contains("No image none"));
        all.push(json!({ "name": "api", "repo": "acme/other", "at": [] }));
        assert_eq!(found(&all, "api").unwrap_err(), "Several repositories have an image api. Say whose: acme/app:api, acme/other:api.");
        assert_eq!(found(&all, "acme/other:api").unwrap()["repo"], "acme/other");
        // (A shared one's name has a version after its @, which may have a colon of its own.)
        all.push(json!({ "name": "acme/images/ios@v2:beta", "repo": "", "at": [] }));
        assert!(found(&all, "acme/images/ios@v2:beta").is_ok() && file("ios", &[]).is_none());
        let line = |name: &str, has: &[&str]| file(name, &has.iter().map(|x| x.to_string()).collect::<Vec<_>>()).and_then(|t| t.lines().find(|l| l.starts_with("COPY --from=mac")).and_then(|l| l.split_whitespace().nth(2)).map(str::to_string));
        assert!(file("ubuntu-26.04", &[]).is_none() && file("macos-27-base", &[]).is_some());
        assert_eq!((line("xcode-27.3", &[]).as_deref(), line("xcode-27", &["27.2", "27.4"]).as_deref(), line("xcode-27", &[]).as_deref()), (Some("Xcode_27.3.app"), Some("Xcode_27.4.app"), Some("Xcode_27.x.app")));
    }

    #[test]
    fn the_macs_xcodes_are_said_with_what_a_missing_one_holds_up() {
        let macs = json!([{ "name": "studio", "xcodes": ["27.3", "26.6"] }, { "name": "mini", "xcodes": ["27.3"] }]);
        let got = json!({ "macs": macs, "wanted": [{ "version": "26.6", "page": "p6", "have": [macs[0]], "lack": [macs[1]], "stopped": [{}], "waiting": [], "went_week": 0 }, { "version": "26.3", "page": "p3", "have": [], "lack": macs, "stopped": [], "waiting": [{}, {}], "went_week": 1 }] });
        assert_eq!(super::xcodes(&got), ["26.6         missing on mini, on studio: 1 job stopped. `superci xcodes retry 26.6` runs the stopped ones again", "26.3         missing on studio, mini: 2 jobs waiting, 1 job ran elsewhere this week. Get it: p3", "27.3         on studio, mini"]);
        // (The Mac that stopped a job for it is gone.)
        assert_eq!(super::xcodes(&json!({ "macs": macs, "wanted": [{ "version": "26.1", "page": "p1", "have": [], "lack": [], "stopped": [{}] }] }))[0], "26.1         on none of your Macs: 1 job stopped");
        // (A newer one that only one Mac has is a word at the end.)
        let ahead = json!({ "macs": macs, "behind": [{ "version": "26.7", "name": "mini", "on": ["studio"], "stays": null }] });
        assert_eq!(super::xcodes(&ahead).last().map(String::as_str), Some("studio has Xcode 26.7, mini not. A job that names no number gets another one on each until they have one in common."));
        // (That one too when jobs ask for another by its number, and not said twice when it is the one they ask for.)
        let asked = |version: &str| { let mut a = ahead.clone(); a["wanted"] = json!([{ "version": version, "page": "p", "have": [macs[0]], "lack": [macs[1]], "stopped": [], "waiting": [{}] }]); super::xcodes(&a).iter().filter(|l| l.starts_with("studio has Xcode 26.7")).count() };
        assert_eq!((asked("26.6"), asked("26.7")), (1, 0));
        // (On every Mac now: what it stopped can run again, and what only waited goes by itself.)
        let there = json!({ "macs": macs, "wanted": [{ "version": "27.3", "page": "p", "have": macs, "lack": [], "stopped": [{}], "waiting": [], "went_week": 0 }, { "version": "26.6", "page": "p", "have": [macs[0]], "lack": [], "stopped": [], "waiting": [], "went_week": 0 }] });
        assert_eq!(super::xcodes(&there), ["27.3         on studio, mini: 1 job stopped. `superci xcodes retry 27.3` runs the stopped ones again", "26.6         on studio"]);
        assert_eq!(super::xcodes(&json!({ "macs": [{ "name": "mini", "xcodes": [] }] })), ["No Xcode on mini. Jobs that need none run there."]);
        assert!(super::xcodes(&json!({}))[0].starts_with("No Mac here makes images"));
    }
}
