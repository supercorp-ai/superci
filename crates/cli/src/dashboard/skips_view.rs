//! What keeps a queue's own jobs from one's own computers, said before any of them runs (a Mac runs arm64 jobs, and a plain
//! `superci` asks for x64; a computer gives a job less than GitHub does): a line under their row in Routing, on the
//! computers' page, for a job that waits for one or went past it, on Overview, and in the CLI. And the page where somebody
//! chooses what changes it
//! (`/?p=provider&id=RUNNER&takes=QUEUE`). All of it is the control plane's to know (`GET /hosts`' `skips`, a job's
//! `no_arch`: see core's `skips` and `archs`), so of one from before that nothing is said.

use super::*;
use superci_core::archs::{size_said, size_short, Lack, Way};
use superci_core::hosts::PROVIDER;
use superci_core::icons::icon;

// The queue whose jobs a page of computers is about (none: the computers themselves), and the job it was opened from.
asked!(takes, (String, String), (String::new(), String::new()));

fn text<'a>(v: &'a serde_json::Value, k: &str) -> &'a str { v[k].as_str().unwrap_or_default() }
/// What a row of `skips`, or a job, says these computers lack.
fn lack(said: &serde_json::Value) -> Lack { serde_json::from_value(said.clone()).unwrap_or_default() }
fn names(l: &Lack) -> Vec<&str> { l.names.iter().map(String::as_str).collect() }

/// What such a job asks for of what they lack: "x64", "2 CPUs and 8 GB of memory", "x64, 2 CPUs and 8 GB of memory".
fn asks(l: &Lack) -> String { Some(l.arch.clone()).filter(|_| l.other()).into_iter().chain(l.small.map(|s| s.asks_said())).collect::<Vec<_>>().join(", ") }
/// And what those do: "runs arm64", "gives a job at most 2 CPUs and 7 GB", "run arm64 jobs of at most 4 CPUs and 4 GB".
fn does(l: &Lack) -> String {
    let (run, give) = if l.names.len() == 1 { ("runs", "gives") } else { ("run", "give") };
    match l.small { None => format!("{run} {}", l.runs), Some(s) if l.other() => format!("{run} {} jobs of at most {}", l.runs, size_short(s.gives)), Some(s) => format!("{give} a job at most {}", size_short(s.gives)) }
}
/// Whether they are too small for the jobs of public repositories alone (GitHub's size for those is the larger).
fn public_alone(l: &Lack) -> bool { l.small.is_some_and(|s| s.public == Some(true)) }
/// What is written in backticks, as code.
fn coded(s: &str) -> String { esc(s).split('`').enumerate().map(|(i, t)| if i % 2 == 1 { format!("<code>{t}</code>") } else { t.to_string() }).collect() }

/// Computers, by name while they are few: at the start of a sentence, and inside one.
fn who(names: &[&str]) -> (String, String) {
    match names.len() { n if n > 3 => (format!("Your {n} computers"), format!("your {n} computers")), _ => { let n = view::names_said(names); (n.clone(), n) } }
}

/// A control plane's view with what its computers say of themselves, and which jobs go past them (`computers`, `skips`):
/// for the pages with a queue's rows. Asked only where it has such runners.
pub(super) fn with_computers<'a>(v: &'a PlaneView, key: &str) -> std::borrow::Cow<'a, PlaneView> {
    if computer_runners(&v.records()).is_empty() { return std::borrow::Cow::Borrowed(v) }
    let got = cloudflare::plane_get(v.plane.url(), key, "/hosts").unwrap_or_default();
    let mut v = v.clone();
    with(&mut v, &got);
    std::borrow::Cow::Owned(v)
}

/// The same from an answer of `/hosts` at hand.
pub(crate) fn with(v: &mut PlaneView, got: &serde_json::Value) {
    let s = v.status.get_or_insert_with(Default::default);
    (s["computers"], s["skips"]) = (got["hosts"].clone(), got["skips"].clone());
}

fn listed<'a>(v: &'a PlaneView, what: &str) -> impl Iterator<Item = &'a serde_json::Value> { v.status.as_ref().and_then(|s| s[what].as_array()).into_iter().flatten() }

/// What keeps a queue's own jobs from a row of computers, where something does.
pub(super) fn of<'a>(v: &'a PlaneView, queue: &str, row: &str) -> Option<&'a serde_json::Value> { listed(v, "skips").find(|s| s["queue"] == queue && s["runner"] == row) }

fn computers<'a>(v: &'a PlaneView, row: &str) -> Vec<&'a serde_json::Value> { listed(v, "computers").filter(|h| h["runner"] == row).collect() }

/// A row's computers, for its Machine column: "MacBook Pro · arm64", "3 computers · arm64, x64".
pub(super) fn machines(v: &PlaneView, row: &str) -> Option<String> {
    let its = computers(v, row);
    let who = match its.as_slice() { [] => return None, [one] => text(one, "name").to_string(), all => format!("{} computers", all.len()) };
    let mut archs: Vec<&str> = its.iter().flat_map(|h| [Some(text(h, "arch")), (h["room"]["x64"] == true).then_some("x64")]).flatten().collect();
    archs.sort_unstable();
    archs.dedup();
    Some(format!("{who} · {}", archs.join(", ")))
}

/// That none of a row's computers is on.
pub(super) fn off(v: &PlaneView, row: &str) -> Option<String> {
    let its = computers(v, row);
    (!its.is_empty() && its.iter().all(|h| h["on"] != true)).then(|| format!(r#"<span class="avail none">{}</span>"#, if its.len() == 1 { "Off" } else { "None on" }))
}

/// How the row stands for them, in its Availability column, and what the preview says of it.
pub(super) fn state(s: &serde_json::Value) -> (String, &'static str) {
    let (l, tag) = (lack(&s["lack"]), |kind: &str, said: String| format!(r#"<span class="avail {kind}">{}</span>"#, esc(&said)));
    if l.soon { return (tag("soon", format!("Getting ready for {}", l.arch)), "Not yet") }
    let said = match (s["fine"] == true, l.other()) {
        (true, true) => tag("none", format!("{} jobs only", l.runs)), (true, false) => tag("none", "Smaller jobs only".into()),
        (false, true) => tag("amb", format!("No {} jobs", l.arch)), (false, false) => tag("amb", if public_alone(&l) { "Some jobs do not fit" } else { "Jobs do not fit" }.into()),
    };
    (said, "Skipped")
}

/// A row of any queue as people call it.
fn row_name(v: &PlaneView, word: &str) -> String { pool_text(v, &v.routing().pool(word).cloned().unwrap_or_else(|| Pool::of(word))).1 }

/// The rows of a queue that are no computers of one's own.
fn others(v: &PlaneView, queue: &str) -> Vec<String> {
    let (queues, default) = view_queues(v);
    let rows = match queues.into_iter().find(|q| q.name == queue && queue != default) { Some(q) => q.order, None => v.order().into_iter().filter(|p| !p.off).map(|p| p.cloud).collect() };
    let records = v.records();
    rows.into_iter().filter(|w| records.provider_of(w) != PROVIDER).collect()
}

/// How far a computer is with what x64 jobs start from: "62".
fn percent(v: &PlaneView, names: &[&str]) -> Option<String> {
    let said = listed(v, "computers").filter(|h| names.contains(&text(h, "name"))).find_map(|h| h["making"]["x64_image"].as_str())?;
    let upto = said.rsplit_once('%')?.0;
    Some(upto[upto.rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1)..].to_string()).filter(|n| !n.is_empty())
}

/// What is said of a row of computers that jobs go past: what happens to them, and why (code in backticks).
pub(crate) fn said(v: &PlaneView, s: &serde_json::Value) -> (String, String) {
    let l = lack(&s["lack"]);
    let names = names(&l);
    let ((start, who), one, arch) = (who(&names), names.len() == 1, &l.arch);
    let jobs = format!("{} with `runs-on: {}`", if public_alone(&l) { "Public repositories' jobs" } else { "Jobs" }, text(s, "label"));
    let it = if one { "it" } else { "them" };
    let to = s["to"].as_str().map(|w| row_name(v, w));
    let past = to.as_ref().filter(|_| s["first"] == true);
    // (Where such a job goes meanwhile: to that place, past these where it comes before them anyway, or nowhere.)
    let goes = match (past, &to) { (Some(to), _) => format!("go to {to}"), (None, Some(_)) => format!("go past {it}"), _ => (if s["fails"] == true { "fail" } else { "wait" }).to_string() };
    let count = |n: &str, one: &str, more: &str, end: &str| match s[n].as_u64().unwrap_or(0) { 0 => String::new(), 1 => format!(" 1 job {one}{end}."), n => format!(" {n} jobs {more}{end}.") };
    if l.soon {
        let title = match percent(v, &names) {
            Some(n) => format!("{start} {} {arch} image · {n}%", if one { "is making its" } else { "are making their" }),
            None => format!("{start} {} getting ready for {arch} jobs", if one { "is" } else { "are" }),
        };
        return (title, format!("{jobs} {goes} until then{}.", past.map(|_| format!(", and to {who} after")).unwrap_or_default()))
    }
    if let Some(why) = &l.why { return (format!("{start} {} no {arch} jobs yet", if one { "runs" } else { "run" }), format!("{}. {jobs} {goes} until {} does.", capitalized(why), if one { "it" } else { "one" })) }
    if to.is_none() && (s["never"] == true || s["fails"] == true) {
        let records = v.records();
        let none = if !others(v, text(s, "queue")).is_empty() { "no other provider here can take them" }
            else if v.order().iter().any(|p| records.provider_of(&p.cloud) != PROVIDER) { "no other provider is in the order" } else { "no other provider is connected" };
        return (format!("{jobs} have nowhere to run, so they {goes}"), format!("They ask for {}, {who} {}, and {none}.{}", asks(&l), does(&l), count("waits", "waits", "wait", " now")))
    }
    let title = match past { Some(to) => format!("{jobs} go past {who} to {to}"), None => format!("{jobs} skip {who}") };
    (title, format!("They ask for {}, and {} {}.{}", asks(&l), if one { "it" } else { "those" }, does(&l), count("week", "went past", "went past", &format!(" {it} this week"))))
}

/// Where somebody chooses what changes it: the page of what these computers take of a queue's jobs.
fn link(runner: &str, queue: &str, job: Option<u64>) -> String { format!("/?p=provider&id={}&takes={}{}", url_part(runner), url_part(queue), job.map(|n| format!("&job={n}")).unwrap_or_default()) }

/// A line of it: its mark, what happens and why, and the one button that leads on.
fn say(class: &str, mark: &str, title: &str, detail: &str, button: Option<(&str, &str)>) -> String {
    let button = button.map(|(name, to)| format!(r#"<a class="button {} sm" href="{}">{name}</a>"#, if class.contains("box") && class.contains("warn") { "primary" } else { "secondary" }, esc(to))).unwrap_or_default();
    format!(r#"<div class="say {class}">{}<span><b>{}</b>{}</span>{button}</div>"#, icon(mark, mark == "Warning"), coded(title), coded(detail))
}

/// The line under a row of computers that a queue's own jobs go past: nothing once somebody said it is fine.
pub(super) fn line(v: &PlaneView, s: &serde_json::Value) -> String {
    if s["fine"] == true { return String::new() }
    let ((title, detail), l) = (said(v, s), lack(&s["lack"]));
    let to = link(text(s, "runner"), text(s, "queue"), None);
    say(if l.soon { "" } else { "warn" }, if l.soon { "Clock" } else { "Warning" }, &title, &detail, (!l.ways().is_empty()).then_some(("Fix this", to.as_str())))
}

/// The same in the CLI, for `superci hosts list`: with the commands there are for each way to change it.
pub(crate) fn commands(v: &PlaneView, got: &serde_json::Value) -> Vec<String> {
    let mut v = v.clone();
    with(&mut v, got);
    let default = view_queues(&v).1;
    listed(&v, "skips").filter(|s| s["fine"] != true).flat_map(|s| {
        let ((title, detail), l) = (said(&v, s), lack(&s["lack"]));
        let mut out = vec![format!("{title}. {detail}")];
        if l.soon { return out }
        let queue = text(s, "queue");
        let of = if queue == default { String::new() } else { format!(" --queue={queue}") };
        let mut ways = l.ways();
        ways.sort_by_key(|w| w.there);
        for (i, w) in ways.iter().enumerate() {
            let or = if i == 0 && w.there { "On" } else { "Or on" };
            let x64 = format!("in SuperCI under Images & cache: Run {} Linux jobs", l.arch);
            let more = l.small.filter(|_| w.size).map(|s| (s.asks, s.gives));
            out.push(match (w.there, more) {
                (true, None) => format!("  {or} the Mac, {x64}."),
                (true, Some((asks, _))) if w.arch => format!("  {or} the Mac, {x64}; and under Resources, {} for each job.", size_said(asks)),
                (true, Some((asks, _))) => format!("  {or} {}, in SuperCI under Resources: {} for each job (superci-host's --cpus={} --memory-gb={}).", if l.names.len() == 1 { l.names[0].as_str() } else { "one of them" }, size_said(asks), asks.0, asks.1),
                (false, more) => {
                    let gives = more.map(|m| m.1);
                    let flags = [w.arch.then(|| format!(" --arch={}", l.runs)), gives.map(|(cpu, gb)| format!(" --cpu={cpu} --ram={gb}"))].into_iter().flatten().collect::<String>();
                    format!("  `superci machine update{of}{flags}`: they ask for {} instead, of every provider in the order.", asked(&l, w))
                }
            });
        }
        out.push(format!("  Or leave it so: `superci runners update {} --without={}`.", text(s, "runner"), l.what()));
        out
    }).collect()
}

/// What a label is to ask for instead: "arm64", "2 CPUs and 7 GB", "arm64, 4 CPUs and 4 GB".
fn asked(l: &Lack, w: &Way) -> String { Some(l.runs.clone()).filter(|_| w.arch).into_iter().chain(l.small.filter(|_| w.size).map(|s| size_short(s.gives))).collect::<Vec<_>>().join(", ") }

/// What the computers' page says of the jobs that do not come to them: GitHub not connected yet (unless every page says so
/// already), no place in the order, a queue's own jobs that go past them, and who comes first.
pub(super) fn lines(v: &PlaneView, runners: &[String]) -> String {
    let mut out = String::new();
    if !(v.gitlab || v.github && v.installed) && place::here().notice().is_empty() { out.push_str(&say("warn", "Warning", &format!("{} is not connected to GitHub yet", v.name()), "No jobs can come until it is.", Some(("Connect GitHub", "/?p=repos")))) }
    let order: Vec<String> = v.order().into_iter().filter(|p| !p.off).map(|p| p.cloud).collect();
    let (queues, default) = view_queues(v);
    if !order.iter().chain(queues.iter().flat_map(|q| q.order.iter())).any(|w| runners.contains(w)) {
        return out + &say("warn", "Warning", "No jobs are sent to your computers", "They are not in the order that jobs go by.", Some(("Change the order", "/?p=routing")))
    }
    out.extend(listed(v, "skips").map(|s| line(v, s)));
    let first = order.first().filter(|w| order.iter().any(|w| runners.contains(w)) && !runners.contains(w));
    if let Some(name) = first.map(|w| row_name(v, w)) { out.push_str(&say("", "FlowArrow", &format!("{name} comes first"), &format!("Jobs of the queue {default} that {name} can take go there before your computers."), Some(("Change the order", "/?p=routing")))) }
    out
}

/// What a job lacks at the computers that could run it otherwise.
fn lack_of(j: &serde_json::Value) -> Option<Lack> { serde_json::from_value(j["no_arch"].clone()).ok() }

/// Whether what a job waits for is said under its queue's row of computers: what its plain label asks for.
pub(super) fn said_in_row(j: &serde_json::Value) -> bool { lack_of(j).is_some_and(|l| l.plain()) }

/// Why a job waits for a computer as it is set now, in a few words, without the commands its own record names.
pub(super) fn waits_for(j: &serde_json::Value) -> Option<String> { lack_of(j).filter(|_| j["state"] == "waiting").map(|l| l.said()) }

/// Where it is changed for a job: on its queue's page, unless its label says itself what it asks for.
fn job_link(v: &PlaneView, j: &serde_json::Value, l: &Lack) -> String {
    let queue = Some(text(j, "queue")).filter(|q| !q.is_empty()).map_or_else(|| view_queues(v).1, str::to_string);
    link(&l.runner, &queue, j["job_id"].as_u64().filter(|_| !l.plain()))
}

/// On a waiting job's page, after why it waits: when it starts, and the button to what lets it.
pub(super) fn job_waits(v: &PlaneView, j: &serde_json::Value) -> Option<(String, String)> {
    let l = lack_of(j).filter(|_| j["state"] == "waiting")?;
    let button = if l.ways().is_empty() { String::new() } else { format!(r#"<a class="button primary sm" href="{}">Fix this</a>"#, esc(&job_link(v, j, &l))) };
    Some((format!("{}. The job starts by itself once {}.", l.said(), if l.soon { "it is ready" } else { "that changes" }), button))
}

/// On the page of a job that ran elsewhere: that it went past a computer, and why.
pub(super) fn job_went(v: &PlaneView, j: &serde_json::Value) -> String {
    let Some(l) = lack_of(j).filter(|_| j["state"] != "waiting") else { return String::new() };
    let to = job_link(v, j, &l);
    say("box went", "FlowArrow", &format!("It went past {}", who(&names(&l)).1), &format!("{}.", l.said()), (!l.ways().is_empty()).then_some(("Fix this", to.as_str())))
}

/// Overview's line of the jobs that wait for one, the newest named.
pub(super) fn jobs_wait(v: &PlaneView, jobs: &[serde_json::Value]) -> String {
    let its: Vec<(&serde_json::Value, Lack)> = jobs.iter().filter(|j| j["state"] == "waiting").filter_map(|j| Some((j, lack_of(j).filter(|l| !l.soon)?))).collect();
    let Some((j, l)) = its.first() else { return String::new() };
    let who = who(&names(l)).1;
    let does = match &l.why { Some(why) => format!("{} none yet: {why}", if l.names.len() == 1 { "runs" } else { "run" }), None => does(l) };
    let (wait, more) = match its.len() { 1 => ("1 job waits: it asks".to_string(), String::new()), n => (format!("{n} jobs wait: they ask"), format!(", and {} more", n - 1)) };
    say("box warn", "Warning", &format!("{wait} for {}, and {who} {does}", asks(l)), &format!("{} in {}{more}.", job_names(j).0, text(j, "repo")), Some(("Fix this", &job_link(v, j, l))))
}

/// Whether a row's provider has Linux machines of an architecture.
fn has(v: &PlaneView, row: &str, arch: &str) -> bool {
    if let Some(x) = superci_core::vendors::vendor(row) { return x.picked().any(|m| m.os == "linux" && m.arch == arch) }
    let its = match v.records().provider_of(row) { "aws" => Capacity::aws(), "cloudflare" => Capacity::cloudflare(), _ => Sandboxes::of(row).map_or_else(Capacity::modal, |s| s.capacity()) };
    its.arch.iter().any(|a| a == arch)
}

/// A job as a row of `skips` is, for one whose label names its architecture: what is said is of it alone.
fn of_job(j: &serde_json::Value) -> serde_json::Value {
    let waits = j["state"] == "waiting";
    serde_json::json!({ "queue": j["queue"], "label": j["label"], "runner": j["no_arch"]["runner"], "to": if waits { &serde_json::Value::Null } else { &j["cloud"] }, "never": waits, "first": true, "lack": j["no_arch"] })
}

/// The page of what lets a queue's jobs come to computers they go past: the ways there are, each with what it brings and one
/// button, the one that suits this CI first. It is read again by itself: done on the computer, it says so.
pub(super) fn page(v: &PlaneView, key: &str, runner: &str) -> String {
    let (queue, job) = lock(takes()).clone();
    page_of(&with_computers(v, key), runner, &queue, &job)
}

fn page_of(v: &PlaneView, runner: &str, queue: &str, job: &str) -> String {
    let back = format!(r#"<div data-refresh="5"></div><div class="bar crumbs"><a class="crumb" href="/?p=provider&id={PROVIDER}">{}Your computers</a></div>"#, icon("ArrowLeft", false));
    let its = v.jobs().into_iter().find(|j| j["job_id"].as_u64().is_some_and(|n| n.to_string() == job) && j["no_arch"].is_object()).map(|j| of_job(&j));
    let Some(s) = its.or_else(|| of(v, queue, runner).cloned()) else {
        let all = computers(v, runner);
        let who = who(&all.iter().map(|h| text(h, "name")).collect::<Vec<_>>()).1;
        return format!(r#"{back}<div class="bar"><h1 class="page-title">Jobs for {}</h1></div><div class="cards"><section class="card">{}</section></div>"#, esc(&who),
            empty_state(&icon("CheckCircle", false), "Nothing to change here", &format!("Nothing set here keeps jobs from {} now.", esc(&who)), r#"<a class="button secondary" href="/?p=routing">Routing</a>"#))
    };
    let l = lack(&s["lack"]);
    let (names, label) = (names(&l), text(&s, "label"));
    let ((_, who), one) = (who(&names), names.len() == 1);
    let (arch, runs) = (l.arch.as_str(), l.runs.as_str());
    let (title, detail) = said(v, &s);
    let head = format!(r#"{back}<div class="bar"><h1 class="page-title">Jobs for {}</h1></div><p class="lead">{}. {}{}</p>"#, esc(&who), coded(&title), coded(&detail), if l.whole() { "" } else { " It takes both of these changes." });
    if l.soon { return head }
    let of = |there: bool| l.ways().into_iter().find(|w| w.there == there);
    let (there, asking, to) = (of(true), of(false), s["to"].as_str().map(|w| row_name(v, w)));
    // (Other providers that have no such machines, were it another architecture that they are asked for.)
    let (with, without): (Vec<String>, Vec<String>) = others(v, text(&s, "queue")).into_iter().partition(|w| !asking.is_some_and(|a| a.arch) || has(v, w, runs));
    let called = |rows: &[String]| view::names_said(&rows.iter().map(|w| row_name(v, w)).collect::<Vec<_>>().iter().map(String::as_str).collect::<Vec<_>>());
    let fine = s["fine"] == true;
    // (Of another architecture, best where another provider takes these jobs: the same kind of machine in both places. Where
    // none does: what works right away, unless it would keep them from a provider. Only too small: the size they ask for; and
    // where only public repositories' jobs are too large, and another provider takes those, to leave it so: what the label
    // asks for is every job's.)
    let best = match (there.is_some(), asking.is_some() && without.is_empty()) {
        _ if !l.whole() => "",
        (true, false) => "computer",
        (true, true) if to.is_some() || !l.other() => "computer",
        (false, true) if to.is_some() && public_alone(&l) && !l.other() => if fine { "" } else { "leave" },
        (_, true) => "queue",
        _ => "",
    };
    let (on, what) = (if one { who.clone() } else { "one of them".into() }, l.what());
    let mut ways: Vec<(&str, String, String, Box<dyn Fn(&str) -> String>)> = vec![];
    if let Some(w) = there {
        let more = l.small.filter(|_| w.size).map(|s| (s.asks, match s.public { Some(true) => "as GitHub gives a public repository's job", Some(false) => "as GitHub gives a private repository's job", None => "what these jobs ask for" }));
        let (title, detail, open, link) = if w.arch {
            let same = match &to { Some(to) => format!("Your workflows stay as they are, and a job gets the same kind of machine here and at {to}."), None => format!("For jobs that need {arch}.") };
            let then = more.map(|(asks, of)| format!(" Then, under Resources: {} for each job, {of}.", size_said(asks))).unwrap_or_default();
            (format!("Run {arch} jobs on {on} too{}", if w.size { ", and give each more" } else { "" }),
                format!("{same} Rust, Go and C builds run about as fast as at GitHub; Node, Python and Docker steps can take twice as long. Uses about 55 GB more disk. On the Mac: SuperCI, Images & cache, Run {arch} Linux jobs.{then}"), "Open SuperCI on the Mac", "superci://x64")
        } else {
            let (asks, of) = more.unwrap_or_default();
            (format!("Give each job more on {on}"), format!("{}, {of}. Your workflows stay as they are. On that computer: SuperCI, Resources. Without the app: `superci-host serve --cpus={} --memory-gb={}`.", size_said(asks), asks.0, asks.1), "Open SuperCI there", "superci://resources")
        };
        ways.push(("computer", title, detail, Box::new(move |kind| format!(r#"<a class="button {kind} sm" href="{link}">{open}</a>"#))));
    }
    if let Some(w) = asking {
        let gives = l.small.filter(|_| w.size).map(|s| s.gives);
        let kept = if without.is_empty() { String::new() } else { format!(" {} {} no {runs} machines, so these jobs no longer go there.", called(&without), if without.len() == 1 { "has" } else { "have" }) };
        let there = if with.is_empty() { String::new() } else { format!(" At {} they get {} too.", called(&with), if w.arch { format!("{runs} machines") } else { "that size".into() }) };
        let (title, detail) = if w.arch {
            (format!("Let `{label}` ask for {}", asked(&l, &w)), format!("Works right away, at {who}'s full speed.{there} Most jobs run as they are. What they build is {runs} too: programs, Docker images.{kept}"))
        } else {
            let (cpu, gb) = gives.unwrap_or_default();
            (format!("Let `{label}` ask for less"), format!("{}, what {who} {} a job now. Works right away.{} A job that needs more says so: `runs-on: {label}/cpu={}/ram={}`.", size_said((cpu, gb)), if one { "gives" } else { "give" },
                if public_alone(&l) { format!(" Private repositories' jobs ask for that too then.{there}") } else { there }, cpu.max(4), 2 * gb.max(8)))
        };
        let field = |name: &str, value: String| format!(r#"<input type="hidden" name="{name}" value="{}">"#, esc(&value));
        let asks: String = [w.arch.then(|| field("arch", runs.to_string())), gives.map(|(cpu, gb)| field("cpu", cpu.to_string()) + &field("ram", gb.to_string()))].into_iter().flatten().collect();
        let (queue, use_it) = (field("name", text(&s, "queue").to_string()), esc(&asked(&l, &w)));
        ways.push(("queue", title, detail, Box::new(move |kind| format!(r#"<form method="post" action="/queue"><input type="hidden" name="action" value="update">{queue}<input type="hidden" name="part" value="asks">{asks}<input type="hidden" name="to" value="runners"><button class="button {kind} sm">Use {use_it}</button></form>"#))));
    }
    // (Which jobs still come, by the label that says so where theirs says nothing.)
    let says: String = [Some(format!("/arch={runs}")).filter(|_| l.other()), l.small.map(|s| format!("/cpu={}/ram={}", s.gives.0, s.gives.1))].into_iter().flatten().collect();
    let only = match (l.plain(), l.other()) {
        (true, _) if public_alone(&l) && !l.other() => format!("Private repositories' jobs come here, and those that ask for less: `runs-on: {label}{says}`."),
        (true, true) => format!("Only jobs that say so come here: `runs-on: {label}{says}`."), (true, false) => format!("Only jobs that ask for less come here: `runs-on: {label}{says}`."),
        (false, true) => format!("Only jobs that ask for {runs} come here."), (false, false) => "Only smaller jobs come here.".into(),
    };
    ways.push(("leave", "Leave it".into(), format!("{only}{}{}", if to.is_none() { " The others wait until another provider takes them." } else { "" }, if fine { "" } else { " This note goes away." }),
        Box::new(|kind| format!(r#"<form method="post" action="/routing"><input type="hidden" name="action" value="arch_fine"><input type="hidden" name="runner" value="{}"><input type="hidden" name="arch" value="{}"><input type="hidden" name="fine" value="{}"><button class="button {kind} sm">{}</button></form>"#, esc(text(&s, "runner")), esc(what), if fine { "no" } else { "yes" }, if fine { "Show the note again" } else { "Leave it" }))));
    ways.sort_by_key(|w| w.0 != best);
    let list: String = ways.iter().map(|(id, title, detail, button)| {
        let tag = if *id == best { r#"<i class="fix-tag">Recommended</i>"# } else if *id == "leave" && fine { r#"<i class="fix-tag">Chosen</i>"# } else { "" };
        format!(r#"<div class="fix"><span><b>{}{tag}</b>{}</span>{}</div>"#, coded(title), coded(detail), button(if *id == best { "primary" } else { "secondary" }))
    }).collect();
    format!(r#"{head}<div class="fixes">{list}</div>"#)
}

#[cfg(test)]
mod tests {
    use super::super::rest_tests::{aws_plane, seen_as, NOWHERE};
    use super::*;
    use serde_json::{json, Value};

    /// A CI with these rows in its default queue's order, a queue `web` of its computers alone, and these computers, which
    /// the control plane says these things of.
    fn ci(order: &[&str], hosts: Value, skips: Value) -> PlaneView {
        let mut v = seen_as(aws_plane("p0", NOWHERE), json!({
            "routing": { "default_queue": "standard", "order": order.iter().map(|c| json!({ "cloud": c })).collect::<Vec<_>>() }, "queues_kept": true,
            "queues": [{ "name": "standard", "order": order }, { "name": "web", "order": ["computers"] }],
            "containers": order.contains(&"cloudflare"), "launchers": order.iter().filter(|c| **c == "modal").map(|c| json!({ "cloud": c, "url": NOWHERE })).collect::<Vec<_>>(), "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "computers", "account": "computers" }] }));
        (v.github, v.installed, v.aws) = (true, true, order.contains(&"aws"));
        with(&mut v, &json!({ "hosts": hosts, "skips": skips }));
        v
    }
    /// What it says of the default queue's plain label, whose jobs ask these Macs for x64, with this besides.
    fn skip(names: &[&str], more: Value) -> Value {
        let mut s = json!({ "queue": "standard", "label": "superci", "runner": "computers", "to": null, "never": true, "fails": false, "first": false, "week": 0, "waits": 0, "fine": false,
            "lack": { "runner": "computers", "names": names, "runs": "arm64", "arch": "x64", "unsaid": true, "could": true } });
        for (k, v) in more.as_object().into_iter().flatten() { if let Some(l) = k.strip_prefix("lack.") { s["lack"][l] = v.clone() } else { s[k] = v.clone() } }
        s
    }
    /// The same of x64 PCs that give a job 2 CPUs and 7 GB, where a private repository's asks for 8: what they give and it asks
    /// for with these changes.
    fn short(names: &[&str], small: Value, more: Value) -> Value {
        let mut s = json!({ "gives": [2, 7], "asks": [2, 8], "could": true, "unsaid": true, "public": false });
        for (k, v) in small.as_object().into_iter().flatten() { s[k] = v.clone() }
        let mut all = json!({ "lack.runs": "x64", "lack.unsaid": false, "lack.could": false, "lack.small": s });
        for (k, v) in more.as_object().into_iter().flatten() { all[k] = v.clone() }
        skip(names, all)
    }
    /// One of a public repository's job alone, on a PC of 16 GB: more than it has.
    fn public_short(more: Value) -> Value { short(&["Office PC"], json!({ "gives": [4, 8], "asks": [4, 16], "could": false, "public": true }), more) }
    /// One of a Mac that is both: arm64, and of 4 CPUs and 4 GB a job.
    fn both_short(more: Value) -> Value {
        let mut all = json!({ "lack.runs": "arm64", "lack.unsaid": true, "lack.could": true });
        for (k, v) in more.as_object().into_iter().flatten() { all[k] = v.clone() }
        short(&["MacBook Air"], json!({ "gives": [4, 4] }), all)
    }
    fn mac(name: &str, more: Value) -> Value {
        let mut h = json!({ "name": name, "runner": "computers", "arch": "arm64", "on": true, "room": {} });
        for (k, v) in more.as_object().into_iter().flatten() { h[k] = v.clone() }
        h
    }
    /// A page's words, its buttons' among them.
    fn plain(html: &str) -> String {
        let mut out = String::new();
        let mut tag = false;
        for c in html.chars() { match c { '<' => tag = true, '>' => { tag = false; out.push(' ') } c if !tag => out.push(c), _ => {} } }
        out.replace("&#39;", "'").replace("&amp;", "&").split_whitespace().collect::<Vec<_>>().join(" ").replace(" .", ".").replace(" ,", ",")
    }

    /// What happens to a plain label's jobs that go past computers, and why, however many those are and wherever the jobs
    /// go instead.
    #[test]
    fn what_becomes_of_jobs_that_go_past_computers_is_said_in_a_sentence() {
        let alone = ci(&["computers"], json!([]), json!([]));
        let beside = ci(&["computers", "aws"], json!([]), json!([]));
        let both = |v: &PlaneView, s: Value| { let (a, b) = said(v, &s); format!("{a} | {b}") };
        let pro = &["MacBook Pro"][..];
        let two = &["MacBook Pro", "Mac mini"][..];
        // Nowhere to go: they wait, or fail where they do not; so many wait already.
        assert_eq!(both(&alone, skip(pro, json!({}))), "Jobs with `runs-on: superci` have nowhere to run, so they wait | They ask for x64, MacBook Pro runs arm64, and no other provider is connected.");
        assert_eq!(both(&alone, skip(two, json!({ "waits": 1 }))), "Jobs with `runs-on: superci` have nowhere to run, so they wait | They ask for x64, MacBook Pro and Mac mini run arm64, and no other provider is connected. 1 job waits now.");
        assert_eq!(both(&alone, skip(pro, json!({ "never": false, "fails": true, "waits": 2 }))), "Jobs with `runs-on: superci` have nowhere to run, so they fail | They ask for x64, MacBook Pro runs arm64, and no other provider is connected. 2 jobs wait now.");
        // (Others there are: in this order, none that can take them; or in another queue's alone.)
        assert!(both(&beside, skip(pro, json!({}))).ends_with("MacBook Pro runs arm64, and no other provider here can take them."));
        assert!(both(&beside, skip(pro, json!({ "queue": "web" }))).ends_with("MacBook Pro runs arm64, and no other provider is in the order."));
        // They go on to a place after them; to one that comes before them anyway; and so many did this week.
        assert_eq!(both(&beside, skip(pro, json!({ "to": "aws", "never": false, "first": true }))), "Jobs with `runs-on: superci` go past MacBook Pro to AWS spot | They ask for x64, and it runs arm64.");
        assert_eq!(both(&beside, skip(pro, json!({ "to": "aws", "never": false, "week": 1 }))), "Jobs with `runs-on: superci` skip MacBook Pro | They ask for x64, and it runs arm64. 1 job went past it this week.");
        assert_eq!(both(&beside, skip(two, json!({ "to": "aws", "never": false, "first": true, "week": 14 }))), "Jobs with `runs-on: superci` go past MacBook Pro and Mac mini to AWS spot | They ask for x64, and those run arm64. 14 jobs went past them this week.");
        assert!(both(&beside, skip(&["a", "b", "c", "d"], json!({ "to": "aws", "never": false }))).starts_with("Jobs with `runs-on: superci` skip your 4 computers |"));
        // Busy places now, that would take them: they wait for those.
        assert_eq!(both(&beside, skip(pro, json!({ "never": false }))), "Jobs with `runs-on: superci` skip MacBook Pro | They ask for x64, and it runs arm64.");
        // They are getting ready for them: how far, where it is known.
        let at = |v: &PlaneView, how: &str| { let mut v = v.clone(); with(&mut v, &json!({ "hosts": [mac("Mac mini", json!({})), mac("MacBook Pro", json!({ "making": { "x64_image": how } }))] })); v };
        assert_eq!(both(&at(&beside, "Making the x64 image: 62%."), skip(pro, json!({ "lack.soon": true, "to": "aws", "first": true, "never": false }))), "MacBook Pro is making its x64 image · 62% | Jobs with `runs-on: superci` go to AWS spot until then, and to MacBook Pro after.");
        assert_eq!(both(&at(&beside, "7%"), skip(two, json!({ "lack.soon": true, "to": "aws", "never": false }))), "MacBook Pro and Mac mini are making their x64 image · 7% | Jobs with `runs-on: superci` go past them until then.");
        for (how, names, said) in [("Unpacking.", pro, "MacBook Pro is getting ready for x64 jobs"), ("%", pro, "MacBook Pro is getting ready for x64 jobs"), ("Unpacking.", two, "MacBook Pro and Mac mini are getting ready for x64 jobs")] {
            assert_eq!(both(&at(&alone, how), skip(names, json!({ "lack.soon": true }))), format!("{said} | Jobs with `runs-on: superci` wait until then."), "{how}");
        }
        // They were to take them, and cannot: in their own words.
        let full = json!({ "lack.why": "its image needs about 32 GB more disk", "to": "aws", "first": true, "never": false });
        assert_eq!(both(&beside, skip(pro, full.clone())), "MacBook Pro runs no x64 jobs yet | Its image needs about 32 GB more disk. Jobs with `runs-on: superci` go to AWS spot until it does.");
        assert_eq!(both(&beside, skip(two, full)), "MacBook Pro and Mac mini run no x64 jobs yet | Its image needs about 32 GB more disk. Jobs with `runs-on: superci` go to AWS spot until one does.");
        // They give a job too little: how much, and what it asks for. All of them, or only those of public repositories.
        let (pc, pcs) = (&["Office PC"][..], &["Office PC", "Lab PC"][..]);
        assert_eq!(both(&alone, short(pc, json!({}), json!({ "waits": 1 }))), "Jobs with `runs-on: superci` have nowhere to run, so they wait | They ask for 2 CPUs and 8 GB of memory, Office PC gives a job at most 2 CPUs and 7 GB, and no other provider is connected. 1 job waits now.");
        assert_eq!(both(&beside, short(pcs, json!({}), json!({ "to": "aws", "never": false, "first": true, "week": 3 }))), "Jobs with `runs-on: superci` go past Office PC and Lab PC to AWS spot | They ask for 2 CPUs and 8 GB of memory, and those give a job at most 2 CPUs and 7 GB. 3 jobs went past them this week.");
        assert_eq!(both(&beside, public_short(json!({ "to": "aws", "never": false }))), "Public repositories' jobs with `runs-on: superci` skip Office PC | They ask for 4 CPUs and 16 GB of memory, and it gives a job at most 4 CPUs and 8 GB.");
        // (Its CPUs alone are too few.)
        assert_eq!(both(&beside, short(pc, json!({ "gives": [1, 12] }), json!({ "to": "aws", "never": false }))), "Jobs with `runs-on: superci` skip Office PC | They ask for 2 CPUs, and it gives a job at most 1 CPU and 12 GB.");
        // Another architecture as well.
        assert_eq!(both(&alone, both_short(json!({}))), "Jobs with `runs-on: superci` have nowhere to run, so they wait | They ask for x64, 2 CPUs and 8 GB of memory, MacBook Air runs arm64 jobs of at most 4 CPUs and 4 GB, and no other provider is connected.");
        assert!(both(&beside, both_short(json!({ "lack.names": ["a", "b"], "to": "aws", "never": false }))).ends_with("and those run arm64 jobs of at most 4 CPUs and 4 GB."));
    }

    /// A row of computers in Routing: which they are and what they run, that none is on, and how it stands for the queue's
    /// own jobs, with a line that leads to what changes it.
    #[test]
    fn a_row_of_computers_says_what_they_run_and_which_jobs_skip_them() {
        let of_these = |hosts: Value| ci(&["computers"], hosts, json!([]));
        let (pro, mini) = (mac("MacBook Pro", json!({})), mac("Mac mini", json!({ "room": { "x64": true } })));
        assert_eq!(machines(&of_these(json!([pro])), "computers").as_deref(), Some("MacBook Pro · arm64"));
        assert_eq!(machines(&of_these(json!([pro, mini])), "computers").as_deref(), Some("2 computers · arm64, x64"));
        assert_eq!((machines(&of_these(json!([pro])), "lab"), machines(&of_these(json!([])), "computers")), (None, None));
        let off_now = |hosts: Value| off(&of_these(hosts), "computers").map(|o| plain(&o));
        let gone = mac("MacBook Pro", json!({ "on": false }));
        assert_eq!((off_now(json!([gone])).as_deref(), off_now(json!([gone, gone])).as_deref(), off_now(json!([gone, pro])), off_now(json!([]))), (Some("Off"), Some("None on"), None, None));
        let stands = |more: Value| { let (html, pick) = state(&skip(&["MacBook Pro"], more)); (html.split('"').nth(1).unwrap().to_string(), plain(&html), pick) };
        assert_eq!(stands(json!({})), ("avail amb".into(), "No x64 jobs".into(), "Skipped"));
        assert_eq!(stands(json!({ "lack.soon": true })), ("avail soon".into(), "Getting ready for x64".into(), "Not yet"));
        assert_eq!(stands(json!({ "fine": true })), ("avail none".into(), "arm64 jobs only".into(), "Skipped"));
        for (s, tag, said) in [(short(&["Office PC"], json!({}), json!({})), "avail amb", "Jobs do not fit"), (public_short(json!({})), "avail amb", "Some jobs do not fit"), (public_short(json!({ "fine": true })), "avail none", "Smaller jobs only"),
            (both_short(json!({})), "avail amb", "No x64 jobs"), (both_short(json!({ "fine": true })), "avail none", "arm64 jobs only")] {
            let (html, pick) = state(&s);
            assert_eq!((html.split('"').nth(1).unwrap(), plain(&html).as_str(), pick), (tag, said, "Skipped"));
        }
        // The line under it: none once somebody said it is fine; with no button while there is only to wait, or nothing to do.
        let v = of_these(json!([pro]));
        let said = |more: Value| line(&v, &skip(&["MacBook Pro"], more));
        assert!(said(json!({})).contains(r#"class="say warn""#) && said(json!({})).contains(r#"<a class="button secondary sm" href="/?p=provider&amp;id=computers&amp;takes=standard">Fix this</a>"#), "{}", said(json!({})));
        assert!(said(json!({ "lack.unsaid": false })).contains("Fix this") && said(json!({ "lack.could": false })).contains("Fix this"));
        assert!(!said(json!({ "lack.unsaid": false, "lack.could": false })).contains("Fix this"));
        assert!(line(&v, &short(&["Office PC"], json!({}), json!({}))).contains("Fix this") && !line(&v, &short(&["Office PC"], json!({ "unsaid": false, "could": false }), json!({}))).contains("Fix this"));
        assert!(!said(json!({ "lack.soon": true })).contains("Fix this") && !said(json!({ "lack.soon": true })).contains("warn"));
        assert_eq!(said(json!({ "fine": true })), "");
        // (A queue and a row that nothing is said of.)
        let v = ci(&["computers"], json!([pro]), json!([skip(&["MacBook Pro"], json!({}))]));
        assert_eq!((of(&v, "standard", "computers").is_some(), of(&v, "web", "computers").is_some(), of(&v, "standard", "lab").is_some()), (true, false, false));
    }

    /// A page asks the control plane what its computers say only where there is a runner of them.
    #[test]
    fn a_control_plane_with_no_computers_is_not_asked_of_them() {
        let none = seen_as(aws_plane("p0", NOWHERE), json!({}));
        assert!(matches!(with_computers(&none, "k"), std::borrow::Cow::Borrowed(_)));
        // (One that does not answer: nothing is said of them.)
        let v = ci(&["computers"], json!([mac("MacBook Pro", json!({}))]), json!([skip(&["MacBook Pro"], json!({}))]));
        let asked = with_computers(&v, "k");
        assert!(matches!(asked, std::borrow::Cow::Owned(_)) && machines(&asked, "computers").is_none() && of(&asked, "standard", "computers").is_none());
        let mut bare = PlaneView { status: None, ..none };
        assert_eq!(listed(&bare, "skips").count(), 0);
        with(&mut bare, &json!({ "skips": [{}] }));
        assert_eq!(listed(&bare, "skips").count(), 1);
    }

    /// The computers' page: what keeps jobs from them, each with the page where it is changed.
    #[test]
    fn the_computers_page_says_what_keeps_jobs_from_them() {
        let runners = ["computers".to_string()];
        let of = |v: &PlaneView| plain(&lines(v, &runners));
        assert_eq!(of(&ci(&["computers"], json!([]), json!([]))), "");
        // GitHub or GitLab connected; made and not installed is not.
        let mut v = ci(&["computers"], json!([]), json!([]));
        v.installed = false;
        assert!(of(&v).contains("is not connected to GitHub yet No jobs can come until it is. Connect GitHub"), "{}", of(&v));
        v.github = false;
        assert!(of(&v).contains("Connect GitHub"));
        // (Said above every page there: not again here.)
        struct Says;
        impl place::Place for Says { fn notice(&self) -> String { "GitHub is not connected yet".into() } }
        place::OF_THIS_TEST.with(|p| p.set(Some(&Says)));
        let there = of(&v);
        place::OF_THIS_TEST.with(|p| p.set(None));
        assert_eq!(there, "");
        v.gitlab = true;
        assert_eq!(of(&v), "");
        // In the default order; in another queue's alone; in none.
        let mut v = ci(&["aws", "computers"], json!([]), json!([skip(&["MacBook Pro"], json!({ "to": "aws", "never": false }))]));
        assert_eq!(of(&v), "Jobs with runs-on: superci skip MacBook Pro They ask for x64, and it runs arm64. Fix this AWS spot comes first Jobs of the queue standard that AWS spot can take go there before your computers. Change the order");
        let s = v.status.as_mut().unwrap();
        (s["routing"]["order"], s["skips"]) = (json!([{ "cloud": "aws" }, { "cloud": "computers", "off": true }]), json!([]));
        s["queues"][0]["order"] = json!(["aws"]);
        assert_eq!(of(&v), "");
        v.status.as_mut().unwrap()["queues"][1]["order"] = json!(["aws"]);
        assert_eq!(of(&v), "No jobs are sent to your computers They are not in the order that jobs go by. Change the order");
    }

    /// Routing before any job ran, for a queue whose plain label goes past its computers: who takes its jobs is picked; or
    /// nobody does, and they wait, or fail.
    #[test]
    fn routing_shows_where_jobs_that_skip_computers_go_before_any_ran() {
        let shown = |order: &[&str], more: Value| {
            let v = ci(order, json!([mac("MacBook Pro", json!({}))]), json!([skip(&["MacBook Pro"], more)]));
            let html = super::super::queue_cards(&v, |a| super::super::pools_card(&v, &Default::default(), None, a));
            let picked: Vec<String> = html.split("<li class=\"pool step").skip(1).filter(|r| r.starts_with(" selected")).map(|r| r.split("data-cloud=\"").nth(1).unwrap().split('"').next().unwrap().to_string()).collect();
            (plain(&html), picked)
        };
        let (beside, picked) = shown(&["computers", "aws"], json!({ "to": "aws", "never": false, "first": true }));
        assert!(picked == ["aws"] && beside.contains("AWS spot Takes them") && beside.contains("Selected"), "{picked:?} {beside}");
        for (more, says) in [(json!({}), "Nowhere yet Jobs wait"), (json!({ "never": false, "fails": true }), "Nowhere yet Jobs fail")] {
            let (alone, picked) = shown(&["computers"], more);
            assert!(picked.is_empty() && alone.contains(says) && !alone.contains("Selected"), "{says}: {alone}");
        }
    }

    /// A job that waits for a computer, or went past one: said on its page, in a list and on Overview, with a link to what
    /// changes it for jobs like it.
    #[test]
    fn a_job_says_that_it_waits_for_a_computer_or_went_past_it() {
        let v = ci(&["computers"], json!([]), json!([]));
        let job = |id: u64, state: &str, more: Value| {
            let lack = skip(&["MacBook Pro"], more)["lack"].clone();
            json!({ "job_id": id, "name": format!("test {id}"), "repo": "acme/site", "state": state, "queue": "web", "label": "superci/queue=web", "cloud": "aws", "no_arch": lack })
        };
        let waits = job(1, "waiting", json!({}));
        assert_eq!(waits_for(&waits).as_deref(), Some("MacBook Pro runs arm64 jobs, and this one asks for x64"));
        assert_eq!(plain_reason(&waits), "MacBook Pro runs arm64 jobs, and this one asks for x64");
        assert_eq!((waits_for(&job(1, "done", json!({}))), waits_for(&json!({ "state": "waiting" }))), (None, None));
        // (Said under its row in Routing too, unless its label says what it asks for itself.)
        assert_eq!([&waits, &job(1, "waiting", json!({ "lack.unsaid": false })), &json!({ "state": "waiting" })].map(said_in_row), [true, false, false]);
        let (said, button) = job_waits(&v, &waits).unwrap();
        assert_eq!(said, "MacBook Pro runs arm64 jobs, and this one asks for x64. The job starts by itself once that changes.");
        assert!(button.contains(r#"href="/?p=provider&amp;id=computers&amp;takes=web">Fix this</a>"#), "{button}");
        assert_eq!(job_waits(&v, &job(1, "waiting", json!({ "lack.soon": true }))), Some(("MacBook Pro is getting ready for x64 jobs. The job starts by itself once it is ready.".into(), String::new())));
        assert_eq!((job_waits(&v, &job(1, "running", json!({}))), job_waits(&v, &json!({ "state": "waiting" }))), (None, None));
        // Its label says x64 itself: the page is about it alone. With no queue said, the default one's.
        let mut own = job(7, "waiting", json!({ "lack.unsaid": false }));
        assert!(job_waits(&v, &own).unwrap().1.contains("takes=web&amp;job=7"));
        own["queue"] = "".into();
        assert!(job_waits(&v, &own).unwrap().1.contains("takes=standard&amp;job=7"));
        // One that went on.
        let went = |more: Value| plain(&job_went(&v, &job(2, "done", more)));
        assert_eq!(went(json!({})), "It went past MacBook Pro MacBook Pro runs arm64 jobs, and this one asks for x64. Fix this");
        assert_eq!(went(json!({ "lack.soon": true })), "It went past MacBook Pro MacBook Pro is getting ready for x64 jobs.");
        assert!(!went(json!({ "lack.unsaid": false, "lack.could": false })).contains("Fix this"));
        assert_eq!((job_went(&v, &waits), job_went(&v, &json!({ "state": "done" }))), (String::new(), String::new()));
        // Overview: those that wait for somebody, the newest named.
        let over = |jobs: &[Value]| plain(&jobs_wait(&v, jobs));
        let soon = job(3, "waiting", json!({ "lack.soon": true }));
        assert_eq!(over(&[soon.clone(), job(2, "done", json!({})), json!({ "state": "waiting" })]), "");
        assert_eq!(over(&[soon, waits.clone()]), "1 job waits: it asks for x64, and MacBook Pro runs arm64 test 1 in acme/site. Fix this");
        let mut two = job(4, "waiting", json!({ "lack.why": "its image needs about 32 GB more disk" }));
        two["no_arch"]["names"] = json!(["a", "b"]);
        assert_eq!(over(&[two, waits.clone()]), "2 jobs wait: they ask for x64, and a and b run none yet: its image needs about 32 GB more disk test 4 in acme/site, and 1 more. Fix this");
        let mut one = job(6, "waiting", json!({ "lack.why": "its image needs about 32 GB more disk" }));
        assert!(over(&[one.clone()]).contains("and MacBook Pro runs none yet: its image needs about 32 GB more disk"), "{}", over(&[one]));
        // Given too little: how much, each time. One whose label says its size: the page is about it alone.
        one = waits;
        one["no_arch"] = short(&["Office PC"], json!({}), json!({}))["lack"].clone();
        assert_eq!(job_waits(&v, &one).unwrap().0, "Office PC gives a job at most 2 CPUs and 7 GB of memory, and this one asks for 2 CPUs and 8 GB. The job starts by itself once that changes.");
        assert!(job_waits(&v, &one).unwrap().1.contains(r#"takes=web">Fix this"#) && said_in_row(&one));
        assert_eq!(over(&[one.clone()]), "1 job waits: it asks for 2 CPUs and 8 GB of memory, and Office PC gives a job at most 2 CPUs and 7 GB test 1 in acme/site. Fix this");
        one["no_arch"] = short(&["Office PC"], json!({ "asks": [4, 7], "unsaid": false, "public": null }), json!({}))["lack"].clone();
        assert_eq!(job_waits(&v, &one).unwrap().0, "Office PC gives a job at most 2 CPUs and 7 GB of memory, and this one asks for 4 CPUs. The job starts by itself once that changes.");
        assert!(job_waits(&v, &one).unwrap().1.contains("takes=web&amp;job=1") && !said_in_row(&one));
        // Nothing anybody could change: no button.
        one["no_arch"]["small"]["could"] = false.into();
        assert_eq!(job_waits(&v, &one).unwrap().1, "");
    }

    /// The page of what changes it: the ways there are, the one that suits this CI first.
    #[test]
    fn the_ways_to_have_such_jobs_come_are_offered_with_the_one_that_suits_first() {
        let shown = |order: &[&str], more: Value| { let v = ci(order, json!([mac("MacBook Pro", json!({}))]), json!([skip(&["MacBook Pro"], more)])); page_of(&v, "computers", "standard", "") };
        let titles = |html: &str| html.split(r#"<div class="fix"><span><b>"#).skip(1).map(|w| plain(w.split("</b>").next().unwrap())).collect::<Vec<_>>();
        // Alone: what works right away.
        let alone = shown(&["computers"], json!({}));
        assert_eq!(titles(&alone), ["Let superci ask for arm64 Recommended", "Run x64 jobs on MacBook Pro too", "Leave it"]);
        assert!(plain(&alone).contains("For jobs that need x64.") && plain(&alone).contains("The others wait until another provider takes them. This note goes away.") && !plain(&alone).contains("machines too"), "{alone}");
        assert!(alone.contains(r#"<input type="hidden" name="part" value="asks"><input type="hidden" name="arch" value="arm64"><input type="hidden" name="to" value="runners"><button class="button primary sm">Use arm64</button>"#), "{alone}");
        // Another provider takes them: the same kind of machine in both places.
        let go = json!({ "to": "aws", "never": false, "first": true });
        let beside = shown(&["computers", "aws"], go.clone());
        assert_eq!(titles(&beside), ["Run x64 jobs on MacBook Pro too Recommended", "Let superci ask for arm64", "Leave it"]);
        assert!(plain(&beside).contains("the same kind of machine here and at AWS spot.") && plain(&beside).contains("At AWS spot and AWS on-demand they get arm64 machines too.") && beside.contains(r#"<a class="button primary sm" href="superci://x64">Open SuperCI on the Mac</a>"#), "{beside}");
        // One that has no such machines: these jobs would no longer go there.
        let v = ci(&["computers", "cloudflare"], json!([]), json!([skip(&["MacBook Pro"], json!({ "to": "cloudflare", "never": false, "first": true }))]));
        let html = page_of(&v, "computers", "standard", "");
        assert!(plain(&html).contains("Cloudflare has no arm64 machines, so these jobs no longer go there.") && !plain(&html).contains("they get arm64 machines too"), "{html}");
        // (It takes none of them now: the Mac is what is left, once it runs them.)
        let mut stuck = v.clone();
        stuck.status.as_mut().unwrap()["skips"][0]["to"] = Value::Null;
        assert_eq!(titles(&page_of(&stuck, "computers", "standard", ""))[0], "Run x64 jobs on MacBook Pro too Recommended");
        // Computers that cannot run them however they are set; and a label that says what it asks for.
        assert_eq!(titles(&shown(&["computers"], json!({ "lack.could": false }))), ["Let superci ask for arm64 Recommended", "Leave it"]);
        assert_eq!(titles(&shown(&["computers"], json!({ "lack.why": "its image needs about 32 GB more disk" }))), ["Let superci ask for arm64 Recommended", "Leave it"]);
        assert_eq!(titles(&shown(&["computers"], json!({ "lack.could": false, "lack.unsaid": false }))), ["Leave it"]);
        // Left as it is, somebody said: that way is marked, and takes it back.
        let left = shown(&["computers", "aws"], json!({ "to": "aws", "never": false, "fine": true }));
        assert_eq!(titles(&left).last().map(String::as_str), Some("Leave it Chosen"));
        assert!(left.contains(r#"name="fine" value="no"><button class="button secondary sm">Show the note again</button>"#) && !left.contains("This note goes away"), "{left}");
        // Being made ready: only that. Nothing past them any more: so it is said.
        let soon = shown(&["computers"], json!({ "lack.soon": true }));
        assert!(titles(&soon).is_empty() && plain(&soon).contains("MacBook Pro is getting ready for x64 jobs. Jobs with runs-on: superci wait until then."), "{soon}");
        let v = ci(&["computers"], json!([mac("MacBook Pro", json!({}))]), json!([]));
        assert!(plain(&page_of(&v, "computers", "standard", "9")).contains("Nothing set here keeps jobs from MacBook Pro now."));
        // Several others that have none of its machines; one whose arm64 machines are Macs is none for these jobs.
        let v = ci(&["computers", "cloudflare", "modal"], json!([]), json!([skip(&["MacBook Pro"], json!({ "to": "modal", "never": false }))]));
        assert!(plain(&page_of(&v, "computers", "standard", "")).contains("Cloudflare and Modal have no arm64 machines, so these jobs no longer go there."));
        // For one job, whose label names x64: about it alone.
        let mut v = ci(&["computers", "aws"], json!([]), json!([]));
        let lack = skip(&["MacBook Pro", "Mac mini"], json!({ "lack.unsaid": false }))["lack"].clone();
        for (id, state) in [(8, "waiting"), (9, "done")] { v.status.as_mut().unwrap()["jobs"].as_array_mut().map(|a| a.len()).unwrap_or_default(); let s = v.status.as_mut().unwrap(); if s["jobs"].is_null() { s["jobs"] = json!([]) } s["jobs"].as_array_mut().unwrap().push(json!({ "job_id": id, "state": state, "queue": "standard", "label": "superci/arch=x64", "cloud": "aws", "no_arch": lack })) }
        let one = |id: &str| page_of(&v, "computers", "standard", id);
        assert_eq!(titles(&one("8")), ["Run x64 jobs on one of them too Recommended", "Leave it"]);
        assert!(plain(&one("8")).contains("Jobs with runs-on: superci/arch=x64 have nowhere to run, so they wait.") && plain(&one("8")).contains("Only jobs that ask for arm64 come here."), "{}", one("8"));
        assert!(plain(&one("9")).contains("Jobs with runs-on: superci/arch=x64 go past MacBook Pro and Mac mini to AWS spot."), "{}", one("9"));
        // (One that lacks nothing: its queue's.)
        v.status.as_mut().unwrap()["jobs"].as_array_mut().unwrap().push(json!({ "job_id": 10, "state": "done", "queue": "standard", "label": "superci", "cloud": "aws" }));
        assert!(plain(&page_of(&v, "computers", "standard", "10")).contains("Nothing to change here"));
    }

    /// The same for computers that give a job too little: more there, or less asked for; and what is said where only public
    /// repositories' jobs do not fit, or they are of another architecture as well.
    #[test]
    fn the_ways_to_have_jobs_fit_are_offered_with_the_one_that_suits_first() {
        let shown = |order: &[&str], s: Value| { let v = ci(order, json!([]), json!([s])); page_of(&v, "computers", "standard", "") };
        let ways = |html: &str| html.split(r#"<div class="fix">"#).skip(1).map(plain).collect::<Vec<_>>();
        let (pc, go) = (&["Office PC"][..], json!({ "to": "aws", "never": false, "first": true }));
        let html = shown(&["computers"], short(pc, json!({}), json!({})));
        assert_eq!(ways(&html), [
            "Give each job more on Office PC Recommended 2 CPUs and 8 GB of memory, as GitHub gives a private repository's job. Your workflows stay as they are. On that computer: SuperCI, Resources. Without the app: superci-host serve --cpus=2 --memory-gb=8. Open SuperCI there",
            "Let superci ask for less 2 CPUs and 7 GB of memory, what Office PC gives a job now. Works right away. A job that needs more says so: runs-on: superci/cpu=4/ram=16. Use 2 CPUs and 7 GB",
            "Leave it Only jobs that ask for less come here: runs-on: superci/cpu=2/ram=7. The others wait until another provider takes them. This note goes away. Leave it"]);
        assert!(html.contains(r#"<a class="button primary sm" href="superci://resources">Open SuperCI there</a>"#) && html.contains(r#"<input type="hidden" name="part" value="asks"><input type="hidden" name="cpu" value="2"><input type="hidden" name="ram" value="7"><input type="hidden" name="to" value="runners">"#)
            && html.contains(r#"<input type="hidden" name="arch" value="size"><input type="hidden" name="fine" value="yes">"#), "{html}");
        // Beside others, which get that size too; of several PCs.
        let beside = ways(&shown(&["computers", "aws"], short(&["Office PC", "Lab PC"], json!({}), go.clone())));
        assert!(beside[0].starts_with("Give each job more on one of them Recommended") && beside[1].contains("what Office PC and Lab PC give a job now. Works right away. At AWS spot and AWS on-demand they get that size too. A job"), "{beside:?}");
        // Public repositories' jobs alone: another provider takes those, so it may stay so; with none, less is asked for.
        let public = ways(&shown(&["computers", "aws"], public_short(go.clone())));
        assert_eq!(public, ["Leave it Recommended Private repositories' jobs come here, and those that ask for less: runs-on: superci/cpu=4/ram=8. This note goes away. Leave it",
            "Let superci ask for less 4 CPUs and 8 GB of memory, what Office PC gives a job now. Works right away. Private repositories' jobs ask for that too then. At AWS spot and AWS on-demand they get that size too. A job that needs more says so: runs-on: superci/cpu=4/ram=16. Use 4 CPUs and 8 GB"]);
        assert!(ways(&shown(&["computers"], public_short(json!({}))))[0].starts_with("Let superci ask for less Recommended"));
        // (A private one's too large as well, and nobody can give it more; or theirs alone, and another architecture besides:
        // they ask for what there is.)
        let fewer = ways(&shown(&["computers", "aws"], short(pc, json!({ "could": false }), go.clone())));
        assert!(fewer[0].starts_with("Let superci ask for less Recommended") && fewer[1].starts_with("Leave it Only jobs that ask for less come here"), "{fewer:?}");
        let mut other = go.clone();
        (other["lack.could"], other["lack.small"]) = (false.into(), json!({ "gives": [4, 4], "asks": [4, 16], "could": false, "unsaid": true, "public": true }));
        let other = ways(&shown(&["computers", "aws"], both_short(other)));
        assert!(other[0].starts_with("Let superci ask for arm64, 4 CPUs and 4 GB Recommended") && other[1].starts_with("Leave it Only jobs that say so come here: runs-on: superci/arch=arm64/cpu=4/ram=4."), "{other:?}");
        let mut left = go.clone();
        left["fine"] = true.into();
        assert!(ways(&shown(&["computers", "aws"], public_short(left)))[1].starts_with("Leave it Chosen Private repositories' jobs come here"));
        let room = short(pc, json!({ "asks": [4, 16], "public": true }), json!({}));
        assert!(ways(&shown(&["computers"], room))[0].starts_with("Give each job more on Office PC Recommended 4 CPUs and 16 GB of memory, as GitHub gives a public repository's job."));
        // Both: each way settles both.
        let both = ways(&shown(&["computers"], both_short(json!({}))));
        assert!(both[0].starts_with("Let superci ask for arm64, 4 CPUs and 4 GB Recommended Works right away, at MacBook Air's full speed. Most jobs") && both[0].ends_with("Use arm64, 4 CPUs and 4 GB"), "{both:?}");
        assert!(both[1].starts_with("Run x64 jobs on MacBook Air too, and give each more For jobs that need x64.") && both[1].contains("Run x64 Linux jobs. Then, under Resources: 2 CPUs and 8 GB of memory for each job, as GitHub gives a private repository's job."), "{both:?}");
        assert!(both[2].contains("Only jobs that say so come here: runs-on: superci/arch=arm64/cpu=4/ram=4. The others"), "{both:?}");
        // For one job, by its label: what it asks for itself, and where it takes both.
        let of_job = |lack: Value| {
            let mut v = ci(&["computers"], json!([]), json!([]));
            v.status.as_mut().unwrap()["jobs"] = json!([{ "job_id": 8, "state": "waiting", "queue": "standard", "label": "superci/cpu=4", "no_arch": lack }]);
            page_of(&v, "computers", "standard", "8")
        };
        let named = ways(&of_job(short(pc, json!({ "asks": [4, 7], "unsaid": false, "public": null }), json!({}))["lack"].clone()));
        assert_eq!(named.len(), 2);
        assert!(named[0].starts_with("Give each job more on Office PC Recommended 4 CPUs and 7 GB of memory, what these jobs ask for.") && named[1].starts_with("Leave it Only smaller jobs come here."), "{named:?}");
        let html = of_job(both_short(json!({ "lack.could": false }))["lack"].clone());
        assert!(!plain(&html).contains("It takes both"), "{html}");
        let mut lack = both_short(json!({ "lack.could": false }))["lack"].clone();
        (lack["small"]["unsaid"], lack["small"]["public"]) = (false.into(), Value::Null);
        let html = of_job(lack);
        assert!(plain(&html).contains("no other provider is connected. It takes both of these changes.") && !html.contains("Recommended"), "{html}");
        assert_eq!(ways(&html).iter().map(|w| w.split(' ').take(4).collect::<Vec<_>>().join(" ")).collect::<Vec<_>>(), ["Give each job more", "Let superci/cpu=4 ask for", "Leave it Only jobs"]);
    }

    /// Which places have arm64 machines for Linux: by their own word lists.
    #[test]
    fn a_place_has_machines_of_an_architecture_as_its_own_list_says() {
        let v = ci(&["computers"], json!([]), json!([]));
        for (row, arm) in [("aws", true), ("cloudflare", false), ("modal", false), ("github", true), ("e2b", false)] { assert_eq!((has(&v, row, "arm64"), has(&v, row, "x64")), (arm, true), "{row}") }
        // (Of Linux: an arm64 Mac there is none for these jobs.)
        let macs = superci_core::vendors::VENDORS.iter().find(|x| x.picked().any(|m| m.arch == "arm64" && m.os != "linux") && !x.picked().any(|m| m.arch == "arm64" && m.os == "linux")).expect("one that has arm64 Macs alone");
        assert!(!has(&v, macs.word, "arm64"), "{}", macs.word);
    }

    /// `superci hosts list`: the same, with the command of each way.
    #[test]
    fn the_cli_says_it_with_the_commands_that_change_it() {
        let v = ci(&["computers"], json!([]), json!([]));
        let of = |more: Value| commands(&v, &json!({ "skips": [skip(&["MacBook Pro"], more)] }));
        assert_eq!(of(json!({})), ["Jobs with `runs-on: superci` have nowhere to run, so they wait. They ask for x64, MacBook Pro runs arm64, and no other provider is connected.",
            "  `superci machine update --arch=arm64`: they ask for arm64 instead, of every provider in the order.", "  Or on the Mac, in SuperCI under Images & cache: Run x64 Linux jobs.", "  Or leave it so: `superci runners update computers --without=x64`."]);
        assert_eq!(of(json!({ "queue": "web", "label": "superci/queue=web", "lack.could": false }))[1..], ["  `superci machine update --queue=web --arch=arm64`: they ask for arm64 instead, of every provider in the order.", "  Or leave it so: `superci runners update computers --without=x64`."]);
        assert_eq!(of(json!({ "lack.unsaid": false }))[1..], ["  On the Mac, in SuperCI under Images & cache: Run x64 Linux jobs.", "  Or leave it so: `superci runners update computers --without=x64`."]);
        // (Nothing there changes it, nor its label.)
        assert_eq!(of(json!({ "lack.unsaid": false, "lack.could": false }))[1..], ["  Or leave it so: `superci runners update computers --without=x64`."]);
        assert_eq!(of(json!({ "lack.soon": true })).len(), 1);
        assert!(of(json!({ "fine": true })).is_empty());
        // Given too little; of public repositories' jobs alone; and both.
        let of = |s: Value| commands(&v, &json!({ "skips": [s] }));
        assert_eq!(of(short(&["Office PC"], json!({}), json!({}))), ["Jobs with `runs-on: superci` have nowhere to run, so they wait. They ask for 2 CPUs and 8 GB of memory, Office PC gives a job at most 2 CPUs and 7 GB, and no other provider is connected.",
            "  `superci machine update --cpu=2 --ram=7`: they ask for 2 CPUs and 7 GB instead, of every provider in the order.", "  Or on Office PC, in SuperCI under Resources: 2 CPUs and 8 GB of memory for each job (superci-host's --cpus=2 --memory-gb=8).", "  Or leave it so: `superci runners update computers --without=size`."]);
        assert_eq!(of(public_short(json!({ "queue": "web" })))[1..], ["  `superci machine update --queue=web --cpu=4 --ram=8`: they ask for 4 CPUs and 8 GB instead, of every provider in the order.", "  Or leave it so: `superci runners update computers --without=size`."]);
        assert_eq!(of(short(&["a", "b"], json!({ "unsaid": false }), json!({})))[1], "  On one of them, in SuperCI under Resources: 2 CPUs and 8 GB of memory for each job (superci-host's --cpus=2 --memory-gb=8).");
        assert_eq!(of(both_short(json!({})))[1..], ["  `superci machine update --arch=arm64 --cpu=4 --ram=4`: they ask for arm64, 4 CPUs and 4 GB instead, of every provider in the order.",
            "  Or on the Mac, in SuperCI under Images & cache: Run x64 Linux jobs; and under Resources, 2 CPUs and 8 GB of memory for each job.", "  Or leave it so: `superci runners update computers --without=x64`."]);
    }
}
