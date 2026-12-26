//! The Images page: every image a CI's jobs run in, wherever each is kept; and one image's own page, with each place it
//! is kept, what is being made of it now, and making it again or deleting it.

use super::*;
use superci_core::icons::icon;

/// The image a page is of: its name, and whose folder it is (none: the list).
pub(super) static SHOWN: Mutex<(String, String)> = Mutex::new((String::new(), String::new()));

fn text<'a>(v: &'a serde_json::Value, k: &str) -> &'a str { v[k].as_str().unwrap_or_default() }
fn places(i: &serde_json::Value) -> impl Iterator<Item = &serde_json::Value> { i["at"].as_array().into_iter().flatten() }

/// Where it is kept, as people say it: a region by its city.
fn place(a: &serde_json::Value) -> String {
    if text(a, "place") == "aws" { format!("AWS {}", region_short(text(a, "whereabouts"))) } else { crate::images::whereabouts(a) }
}

fn link(i: &serde_json::Value) -> String { format!("/?p=images&image={}&repo={}", url_part(text(i, "name")), url_part(text(i, "repo"))) }

/// One line of the list. `end`: when it was last used, or what is being made of it.
fn line(link: &str, name: &str, whose: &str, at: &str, computer: bool, size: &str, end: &str) -> String {
    let (package, where_icon, go) = (icon("Package", false), icon(if computer { "DesktopTower" } else { "Cloud" }, false), icon("ArrowRight", false));
    let (name, whose, at) = (esc(name), esc(whose), esc(at));
    format!(r#"<a class="wf-row im-row" href="{}"><span class="wf-name">{package}<strong>{name}</strong></span><span class="wf-repo"><span>{whose}</span></span><span class="wf-queue" title="{at}">{where_icon}<span>{at}</span></span><span class="im-size">{size}</span><span class="im-end">{end}</span><span class="wf-go">{go}</span></a>"#, esc(link))
}

fn row(i: &serde_json::Value, now: u64) -> String {
    let at = places(i).map(place).collect::<Vec<_>>().join(", ");
    let end = match places(i).find(|a| a["making"].is_object()) {
        Some(a) => pill("accent", &format!("Being made{}", crate::images::line(&a["making"], " · "))),
        None => i["used_ms"].as_u64().map(|t| format!(r#"<span class="faint">{}</span>"#, ago_words(now.saturating_sub(t)))).unwrap_or_default(),
    };
    line(&link(i), text(i, "name"), if i["ours"] == true { "SuperCI" } else { text(i, "repo") }, &at, places(i).any(|a| a["host"].is_string()), &i["bytes"].as_u64().filter(|b| *b > 0).map(size_words).unwrap_or_default(), &end)
}

/// How one is made: a folder in git with a file, and the label that names it.
fn how(v: &PlaneView) -> String {
    let (folder, label) = if v.github { (".github/images/ios/Dockerfile", format!("runs-on: {}/os=macos/image=ios", v.label())) } else { (".gitlab/images/ios/Dockerfile", format!("tags: [{}/os=macos/image=ios]", v.label())) };
    format!(r#"<div class="im-how"><p class="note"><code>{folder}</code></p><pre class="snippet labels">FROM superci/xcode-27
RUN brew install swiftlint</pre><p class="note">Name it in the job's label</p><pre class="snippet labels">{}</pre></div>"#, esc(&label))
}

/// The page. `got`: the control plane's list, or why there is none; `aws`: the regions AWS machines have GitHub's
/// image in, when it is known here, each with whether that is a copy of the account's own.
pub(super) fn page(v: &PlaneView, got: &Result<serde_json::Value>, aws: &[(String, bool)]) -> String {
    let shown = lock(&SHOWN).clone();
    let bar = r#"<div class="bar"><h1 class="page-title">Images</h1></div>"#;
    let got = match got {
        Ok(got) => got,
        Err(e) => {
            let (title, why, action) = if e.contains("404") { ("Update your control plane first", "This one is from before images of your own.", r#"<a class="button primary" href="/?p=planes">Control plane</a>"#) } else { ("The images could not be read", e.as_str(), "") };
            return format!(r#"{bar}<div class="cards"><section class="card">{}</section></div>"#, empty_state(&icon("Package", false), title, why, action))
        }
    };
    let now = got["now_ms"].as_u64().unwrap_or_else(now_ms);
    let all: Vec<&serde_json::Value> = got["images"].as_array().into_iter().flatten().collect();
    if !shown.0.is_empty() { return one(all.iter().find(|i| (text(i, "name"), text(i, "repo")) == (shown.0.as_str(), shown.1.as_str())).copied(), &shown.0, got, now) }
    let head = |what: &str| format!(r#"<div class="wf-row im-row wf-head"><span class="wf-name">{what}</span><span class="wf-repo">From</span><span class="wf-queue">Kept in</span><span class="im-size">Size</span><span class="im-end">Last used</span><span class="wf-go"></span></div>"#);
    let (ours, own): (Vec<_>, Vec<_>) = all.into_iter().partition(|i| i["ours"] == true);
    let mine = if own.is_empty() { format!(r#"<section class="card">{}{}</section>"#, empty_state(&icon("Package", false), "No images of your own yet", "A folder in your repository with a Dockerfile, for Linux, macOS or Windows. The first job that names it makes it; the next ones start from it.", ""), how(v)) }
        else { format!(r#"<div class="wf-table">{}{}</div>"#, head("Image"), own.iter().map(|i| row(i, now)).collect::<String>()) };
    // SuperCI's own: what machines start from as they are, and what a computer made for others to be made on.
    let mut rows: String = ours.iter().map(|i| row(i, now)).collect();
    if !aws.is_empty() {
        let at = aws.iter().map(|(r, copy)| format!("{}{}", region_short(r), if *copy { " (your copy)" } else { "" })).collect::<Vec<_>>().join(", ");
        rows.push_str(&line("/?p=provider&id=aws#aws-account", "ubuntu-26.04", "GitHub's runner image", &format!("AWS {at}"), false, "", ""));
    }
    let theirs = if rows.is_empty() { String::new() } else { format!(r#"<h2 class="list-title im-ours">SuperCI's own</h2><div class="wf-table">{}{rows}</div>"#, head("Image")) };
    let macs = xcodes(got);
    // (Something being made: the page looks again by itself.)
    let live = if own.iter().chain(&ours).any(|i| places(i).any(|a| a["making"].is_object())) { r#"<div data-refresh="5"></div>"# } else { "" };
    format!(r#"{live}{bar}{mine}{theirs}{macs}"#)
}

/// The Xcodes the CI's Macs have, and those its jobs ask for that one lacks: what waits for each, and where to get it.
fn xcodes(got: &serde_json::Value) -> String {
    let list = |v: &serde_json::Value| v.as_array().cloned().unwrap_or_default();
    let macs = list(&got["macs"]);
    if macs.is_empty() { return String::new() }
    let names = |all: &[serde_json::Value]| all.iter().map(|m| text(m, "name").to_string()).collect::<Vec<_>>().join(", ");
    let row = |version: &str, said: String, end: String| format!(r#"<div class="limit"><span class="limit-text"><strong>Xcode {}</strong><small>{}</small></span><span class="limit-do">{end}</span></div>"#, esc(version), esc(&said));
    let wanted = list(&got["wanted"]);
    let mut rows: String = wanted.iter().map(|w| {
        let (version, lack, have, stopped) = (text(w, "version"), list(&w["lack"]), list(&w["have"]), list(&w["stopped"]).len());
        let mut said = match (have.is_empty(), lack.is_empty()) { (true, true) => "On none of your Macs".into(), (true, _) => format!("Missing on {}", names(&lack)), (_, true) => format!("On {}", names(&have)), _ => format!("On {}, missing on {}", names(&have), names(&lack)) };
        let held = superci_core::xcodes::held_up(w);
        if !held.is_empty() { said.push_str(" · "); said.push_str(&held) }
        let again = if stopped > 0 && !have.is_empty() { format!(r#"<form method="post" action="/xcodes/again"><input type="hidden" name="version" value="{}"><button class="button primary sm">Run {}</button></form>"#, esc(version), if stopped == 1 { "the stopped job".into() } else { format!("the {stopped} stopped jobs") }) } else { String::new() };
        let get = if lack.is_empty() { String::new() } else { format!(r#"<a class="button secondary sm" href="{}" target="_blank" rel="noopener">Get it</a>"#, esc(text(w, "page"))) };
        row(version, said, format!("{again}{get}"))
    }).collect();
    let mut have: Vec<String> = macs.iter().flat_map(|m| list(&m["xcodes"])).filter_map(|x| x.as_str().map(str::to_string)).filter(|x| !wanted.iter().any(|w| text(w, "version") == x)).collect();
    have.sort_by(|a, b| superci_core::ours::newer(b, a));
    have.dedup();
    rows.extend(have.iter().map(|x| { let at: Vec<_> = macs.iter().filter(|m| list(&m["xcodes"]).iter().any(|v| v == x.as_str())).cloned().collect(); let mut said = format!("On {}", names(&at)); list(&got["behind"]).iter().filter(|b| text(b, "version") == x).for_each(|b| { said.push_str(&format!(" · not on {}", text(b, "name"))); if let Some(s) = b["stays"].as_str() { said.push_str(&format!(", so jobs that name no number stay on {s}")) } }); row(x, said, String::new()) }));
    if rows.is_empty() { rows = row("", format!("None on {}. Jobs that need none run there", names(&macs)), String::new()).replace("<strong>Xcode </strong>", "<strong>No Xcode</strong>") }
    format!(r#"<h2 class="list-title im-ours" id="xcodes">Xcodes on your Macs</h2><div class="limits">{rows}</div>"#)
}

/// One image: each place it is kept, a line each; made again or deleted everywhere at once.
fn one(i: Option<&serde_json::Value>, name: &str, got: &serde_json::Value, now: u64) -> String {
    let crumb = format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=images">{}Images</a></div>"#, icon("ArrowLeft", false));
    let ago = |a: &serde_json::Value, k: &str| a[k].as_u64().map(|t| ago_words(now.saturating_sub(t)));
    let ready = matches!(superci_core::job_image::named(name), Ok(superci_core::job_image::Named::Ready(_)));
    let xcodes: Vec<String> = got["xcodes"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
    // (One of SuperCI's own: its file, as anyone's would be.)
    let file = if ready { crate::images::file(name, &xcodes) } else { None }.map(|f| format!(r#"<h2 class="list-title">Its file</h2><pre class="snippet labels">{}</pre>"#, esc(f.trim_end()))).unwrap_or_default();
    let Some(i) = i else {
        return format!(r#"{crumb}<div class="bar"><h1 class="page-title">{}</h1></div><div class="cards"><section class="card">{}</section></div>{file}"#, esc(name), empty_state(&icon("Package", false), "Nothing of it is kept now", "The next job that names it makes it.", ""))
    };
    let rows = places(i).map(|a| {
        let making = a["making"].is_object().then(|| format!(r#"{}<small class="im-said">{}</small>"#, pill("accent", &format!("Being made{}", crate::images::line(&a["making"], " · "))), esc(text(&a["making"], "said")))).unwrap_or_default();
        let n = a["versions"].as_u64().unwrap_or(0);
        let mut facts = vec![];
        if n > 1 { facts.push(format!("{n} versions")) }
        if n > 0 {
            if let Some(t) = ago(a, "made_ms") { facts.push(format!("made {t}{}", a["seconds"].as_u64().map(|s| format!(" in {}", crate::log_view::time_words(s * 1000))).unwrap_or_default())) }
            if let Some(c) = crate::images::commit(a) { facts.push(format!("from {c}")) }
            if let Some(t) = ago(a, "used_ms") { facts.push(format!("used {t}")) }
        }
        let size = a["bytes"].as_u64().filter(|b| n > 0 && *b > 0).map(size_words).unwrap_or_default();
        format!(r#"<div class="limit"><span class="limit-text"><strong>{}</strong><small>{}</small>{making}</span><span class="limit-do im-size">{size}</span></div>"#, esc(&place(a)), esc(&capitalized(&facts.join(" · "))))
    }).collect::<String>();
    let whose = if i["ours"] == true { "SuperCI's own".to_string() } else if text(i, "repo").is_empty() { "Shared by another repository".into() } else { format!("From {}", text(i, "repo")) };
    let hidden = format!(r#"<input type="hidden" name="name" value="{}"><input type="hidden" name="repo" value="{}">"#, esc(text(i, "name")), esc(text(i, "repo")));
    // (SuperCI's own come with its versions: nothing to make again.)
    let actions = if i["ours"] == true { String::new() } else { format!(r#"<span class="pick-end"><form method="post" action="/images/forget">{hidden}<button class="button secondary sm" title="The next job that names it makes it again, everywhere">{}Build again</button></form><form method="post" action="/images/forget" onsubmit="return confirm('Delete what is kept of {} everywhere? A job that names it makes it again.')">{hidden}<input type="hidden" name="then" value="list"><button class="button danger sm">Delete</button></form></span>"#, icon("ArrowsClockwise", false), esc(name)) };
    let by_hand = if i["ours"] == true || name.contains('/') { String::new() } else { format!(r#"<h2 class="list-title">On this computer</h2><p class="note">In its repository, before any push.</p><pre class="snippet labels">superci images build {0}
superci images shell {0}</pre>"#, esc(name)) };
    // What its lines installed; first what is another version at one place than at another, though the file is one.
    let other = crate::images::differs(i);
    let other = if other.is_empty() { String::new() } else { format!(r#"<h2 class="list-title">Not the same everywhere</h2><p class="note">The file names no version of these, so each place took the newest of its day. Name one, or build it again.</p><div class="limits">{}</div>"#,
        other.iter().map(|(n, at)| format!(r#"<div class="limit"><span class="limit-text"><strong>{}</strong><small>{}</small></span></div>"#, esc(n), esc(at))).collect::<String>()) };
    let all = crate::images::installed(i);
    let wide = all.iter().map(|(n, ..)| n.chars().count()).max().unwrap_or(0);
    let widest = all.iter().map(|(_, v, _)| v.chars().count()).max().unwrap_or(0);
    let installed = if all.is_empty() { String::new() } else { format!(r#"<h2 class="list-title">Installed by its file</h2><pre class="snippet labels">{}</pre>"#, esc(&all.iter().map(|(n, v, k)| format!("{n:<wide$}  {v:<widest$}  {k}")).collect::<Vec<_>>().join("\n"))) };
    let live = if places(i).any(|a| a["making"].is_object()) { r#"<div data-refresh="3"></div>"# } else { "" };
    format!(r#"{live}{crumb}<div class="bar"><h1 class="page-title">{}</h1>{actions}</div><p class="note im-whose">{}</p><div class="cards set-page"><h2 class="list-title set-h top">Kept in</h2><div class="limits">{rows}</div>{other}{installed}{by_hand}{file}</div>"#, esc(name), esc(&whose))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_rows_size_is_what_is_kept_and_none_where_it_is_not_known() {
        let row = |bytes: u64| super::row(&serde_json::json!({ "name": "api", "repo": "acme/app", "bytes": bytes, "at": [{ "place": "modal" }] }), 0);
        assert!(row(0).contains(r#"<span class="im-size"></span>"#), "{}", row(0));
        // (And on its own page, at each place.)
        let page = |bytes: u64| super::one(Some(&serde_json::json!({ "name": "api", "repo": "acme/app", "at": [{ "place": "modal", "versions": 1, "bytes": bytes }] })), "api", &serde_json::json!({}), 0);
        assert!(page(0).contains(r#"im-size"></span>"#) && page(2_000_000_000).contains(&format!(r#"im-size">{}</span>"#, super::size_words(2_000_000_000))), "{}", page(0));
        assert!(row(1_300_000_000).contains(&format!(r#"<span class="im-size">{}</span>"#, super::size_words(1_300_000_000))), "{}", row(1_300_000_000));
    }
}
