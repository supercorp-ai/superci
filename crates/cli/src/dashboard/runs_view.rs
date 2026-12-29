//! Runs as the new design lists them: a row per run (its workflow, repository, branch, its jobs and how they stand,
//! where they ran, how long, what it cost, when), each opening in place on its jobs along one time axis: how long
//! each waited for a machine and how long it ran. The run's own page is a button away.

use super::*;
use superci_core::icons::icon;

/// How many of a run's jobs its row shows when opened, past which the ones that need a look come first.
const SHOWN: usize = 8;
/// Of a big run, how many.
const SAMPLE: usize = 5;

/// A job's state as an icon: passed, failed, running, waiting, or neither.
pub(super) fn state_icon(kind: &str) -> String {
    let (name, class) = match kind { "good" => ("CheckCircle", "good"), "bad" => ("XCircle", "bad"), "accent" => ("Spinner", "run"), "open" => ("Clock", "wait"), _ => ("MinusCircle", "none") };
    // (Named for a screen reader: the icon alone says how it stands.)
    let said = match kind { "good" => "Passed", "bad" => "Failed", "accent" => "Running", "open" => "Waiting", _ => "Ended" };
    icon(name, name != "Spinner").replacen(r#"class="ph""#, &format!(r#"class="ph st {class}" role="img" aria-label="{said}""#), 1).replacen(r#" aria-hidden="true""#, "", 1)
}

/// Where a job ran, by name: "AWS spot", "Cloudflare", "Blacksmith", the computer's name. Nothing: it ran nowhere yet.
pub(super) fn ran_on(j: &serde_json::Value) -> (String, String) {
    let cloud = j["cloud"].as_str().unwrap_or_default();
    let name = match cloud {
        "" => return (String::new(), String::new()),
        "aws" if j["on_demand"] == true => "AWS on-demand".to_string(),
        "aws" => "AWS spot".to_string(),
        "machine" | "computers" => j["computer"].as_str().filter(|c| !c.is_empty()).unwrap_or("Your computer").to_string(),
        c if CLOUD_NAMES.iter().any(|(k, _)| *k == c) => cloud_name(c).to_string(),
        // (A further account's runner: by its provider and its word, as `with_hosts` names it.)
        c => j["cloud_named"].as_str().map_or_else(|| provider_name(c).to_string(), str::to_string),
    };
    (cloud.to_string(), name)
}

/// A provider's mark, square and small.
/// The logo a job's place is drawn with: its runner's provider's for a further account's runner (`with_hosts`).
pub(super) fn logo_key(j: &serde_json::Value) -> String { j["cloud_logo"].as_str().or(j["cloud"].as_str()).unwrap_or_default().to_string() }

fn mark(cloud: &str, size: u32) -> String { format!(r#"<span class="pm">{}</span>"#, logo(cloud, size)) }

/// Where a run's jobs ran: one by name, a few as marks, many as marks with how many on each.
fn providers(jobs: &[&serde_json::Value]) -> String {
    let mut by: Vec<(String, String, usize)> = vec![];
    for j in jobs.iter().filter(|j| j["started_ms"].is_u64()) {
        let (cloud, name) = ran_on(j);
        if cloud.is_empty() { continue }
        match by.iter_mut().find(|b| b.1 == name) { Some(b) => b.2 += 1, None => by.push((logo_key(j), name, 1)) }
    }
    let said = by.iter().map(|(_, name, n)| format!("{name}: {n}")).collect::<Vec<_>>().join(", ");
    let inner = match by.len() {
        0 => {
            let waiting = jobs.iter().any(|j| ["waiting", "launching", "launched", ""].contains(&j["state"].as_str().unwrap_or_default()));
            return format!(r#"<span class="faint">{}</span>"#, if waiting { "Pending" } else { "—" })
        }
        1 => format!(r#"{}<span class="one">{}</span>"#, mark(&by[0].0, 20), esc(&by[0].1)),
        n if n <= 3 && jobs.len() <= 3 => by.iter().map(|(c, _, _)| mark(c, 20)).collect(),
        n if n <= 3 => by.iter().map(|(c, _, k)| format!(r#"<span class="pn">{}<span>{k}</span></span>"#, mark(c, 20))).collect(),
        n => format!(r#"{}<span class="pn more">{n} providers</span>"#, by.iter().take(2).map(|(c, _, _)| mark(c, 20)).collect::<String>()),
    };
    format!(r#"<span class="provs" title="{}">{inner}</span>"#, esc(&said))
}

/// A run's jobs as small bars, coloured by how they stand (at most a dozen; a big run one bar per kind, as wide as its share).
fn checks(jobs: &[&serde_json::Value]) -> String {
    let kinds: Vec<&str> = jobs.iter().map(|j| job_ended(j).0).collect();
    let class = |k: &str| match k { "good" => "good", "bad" => "bad", "accent" => "run", "open" => "wait", _ => "none" };
    let bars = if kinds.len() <= 12 {
        let mut sorted = kinds.clone();
        sorted.sort_by_key(|k| match *k { "good" => 0, "accent" => 1, "open" => 2, "bad" => 3, _ => 4 });
        sorted.iter().map(|k| format!(r#"<i class="{}"></i>"#, class(k))).collect::<String>()
    } else {
        ["good", "accent", "open", "bad", ""].iter().filter_map(|k| { let n = kinds.iter().filter(|x| *x == k).count(); (n > 0).then(|| format!(r#"<i class="{}" style="flex:{n}"></i>"#, class(k))) }).collect()
    };
    format!(r#"<span class="jobs-n"><span>{}</span><span class="jchecks">{bars}</span></span>"#, jobs.len())
}

/// The jobs of a run, by its `job_ids`.
pub(super) fn jobs_of<'a>(r: &serde_json::Value, jobs: &'a [serde_json::Value]) -> Vec<&'a serde_json::Value> {
    let ids: Vec<u64> = r["job_ids"].as_array().map(|a| a.iter().filter_map(|i| i.as_u64()).collect()).unwrap_or_default();
    let attempt = r["attempt"].as_u64();
    let mut of: Vec<&serde_json::Value> = jobs.iter().filter(|j| j["repo"] == r["repo"] && j["run_id"] == r["id"] && (attempt.is_none() || j["attempt"].as_u64() == attempt) && j["job_id"].as_u64().is_some_and(|i| ids.contains(&i))).collect();
    // (A job seen twice, as the latest list may give it: once.)
    let mut seen = HashSet::new();
    of.retain(|j| seen.insert(j["job_id"].as_u64()));
    of.sort_by_key(|j| j["at_ms"].as_u64().unwrap_or_default());
    of
}

/// The time axis's marks over `total` ms: its start, middle and end, a mark said once (a run of a second has no middle
/// "0s" beside its start; one under a second, no end either).
fn scale(total: u64) -> String {
    let said = |ms: u64| Some(span(ms)).filter(|s| s != "0s").unwrap_or_default();
    let (mid, end) = (said(total / 2), said(total));
    format!(r#"<span class="tl-scale"><span>0s</span><span>{mid}</span><span>{end}</span></span>"#)
}

/// A run's jobs along one time axis from its first job queued: each job's wait for a machine hatched, its run solid.
pub(super) fn timeline(jobs: &[&serde_json::Value], total: usize, open_run: &str) -> String {
    let now = now_ms();
    let start = jobs.iter().filter_map(|j| j["at_ms"].as_u64()).min().unwrap_or(now);
    let end = jobs.iter().map(|j| j["ended_ms"].as_u64().unwrap_or(now)).max().unwrap_or(now).max(start + 1000);
    let width = (end - start) as f64;
    let pct = |t: u64| (t.saturating_sub(start) as f64 / width * 100.0).clamp(0.0, 100.0);
    let rows = jobs.iter().map(|j| {
        let (kind, word) = job_ended(j);
        let (name, _) = job_names(j);
        let (cloud, prov) = ran_on(j);
        let at = j["at_ms"].as_u64().unwrap_or(start);
        let started = j["started_ms"].as_u64();
        let stop = j["ended_ms"].as_u64().unwrap_or(now);
        let wait_ms = started.unwrap_or(stop.min(now)).saturating_sub(at);
        let run_ms = started.map(|s| stop.saturating_sub(s));
        let class = match kind { "bad" => " failed", "" => " quiet", _ => "" };
        let bar = format!(r#"<span class="track{class}" style="margin-left:{:.2}%;width:{:.2}%"><i style="flex:{}"></i>{}</span>"#,
            pct(at), (pct(stop.max(at)) - pct(at)).max(0.4), wait_ms.max(1), run_ms.map(|r| format!(r#"<b style="flex:{}"></b>"#, r.max(1))).unwrap_or_default());
        let provider = if cloud.is_empty() { r#"<span class="faint">—</span>"#.to_string() } else { format!(r#"{}<span>{}</span>"#, mark(&logo_key(j), 18), esc(&prov)) };
        let cost = job_cost(j).filter(|c| *c > 0.0).map(usd_fine).unwrap_or_else(|| if run_ms.is_some() { "$0.00".into() } else { String::new() });
        format!(r#"<a class="tl-row" href="{}" title="{word}"><span class="tl-job">{}<span>{}</span></span><span class="tl-prov">{provider}</span><span class="fig">{}</span><span class="fig">{}</span><span class="tl-bar">{bar}</span><span class="fig">{cost}</span></a>"#,
            esc(&job_page_link(j)), state_icon(kind), esc(&name), span(wait_ms), run_ms.map(span).unwrap_or_else(|| "—".into()))
    }).collect::<String>();
    let head = format!(r#"<div class="tl-row tl-head"><span>Job</span><span>Provider</span><span class="fig"><i class="wait-key"></i>Wait</span><span class="fig">Run</span>{}<span class="fig">Est. cost</span></div>"#, scale(end - start));
    // What the first failed job said, with its log a click away.
    let failed = jobs.iter().find(|j| job_ended(j).0 == "bad");
    let note = failed.map(|j| { let why = brief(&plain_reason(j)); format!(r#"<span class="tl-note bad">{}<a class="button secondary xs" href="{}">{}Open job</a></span>"#,
        if why.is_empty() { String::new() } else { format!("<span>{}</span>", esc(&why)) }, esc(&job_page_link(j)), icon("TerminalWindow", false)) }).unwrap_or_default();
    let more = if total > jobs.len() { format!(r#"<span class="tl-note">{} of {total} jobs: the ones to look at first</span>"#, jobs.len()) } else { String::new() };
    format!(r#"<div class="tl">{head}{rows}</div><div class="tl-foot">{note}{more}<a class="button secondary xs" href="{}">Open run{}</a></div>"#, esc(open_run), icon("ArrowUpRight", false))
}

/// Of a big run, the jobs its row shows first: failed, then running and waiting, then the longest.
fn sample<'a>(jobs: &[&'a serde_json::Value]) -> Vec<&'a serde_json::Value> {
    if jobs.len() <= SHOWN { return jobs.to_vec() }
    let mut picked: Vec<&serde_json::Value> = jobs.to_vec();
    let took = |j: &serde_json::Value| j["ended_ms"].as_u64().unwrap_or(now_ms()).saturating_sub(j["at_ms"].as_u64().unwrap_or_default());
    picked.sort_by_key(|j| (match job_ended(j).0 { "bad" => 0, "accent" => 1, "open" => 2, _ => 3 }, std::cmp::Reverse(took(j))));
    picked.truncate(SAMPLE);
    picked.sort_by_key(|j| j["at_ms"].as_u64().unwrap_or_default());
    picked
}

/// Runs as rows, each opening in place on its jobs (kept open when the page is drawn again).
pub(super) fn run_list(runs: &[serde_json::Value], jobs: &[serde_json::Value]) -> String {
    let rows = runs.iter().map(|r| {
        let (kind, word) = run_state(r);
        // (Its tooltip says which job ended it last, and how long that one waited, where the run says so.)
        let word = match super::run_last(r) { l if l.is_empty() => word.to_string(), l => format!("{word} · {l}") };
        let of = jobs_of(r, jobs);
        let repo = r["repo"].as_str().unwrap_or_default();
        let host = if r["code_host"] == "local" { format!(r#"<span class="host-mark">{}</span>"#, superci_core::icons::icon("TerminalWindow", false)) } else if r["code_host"] == "gitlab" { format!(r#"<span class="host-mark">{}</span>"#, crate::logos::bare("gitlab", 14)) } else { format!(r#"<span class="host-mark">{}</span>"#, crate::logos::bare("github", 14)) };
        let (title, _) = run_names(r);
        let again = r["attempt"].as_u64().filter(|a| *a > 1).map(|a| format!(r#"<span class="faint">attempt {a}</span>"#)).unwrap_or_default();
        // (Its number at GitHub, #N, where the control plane knows it.)
        let number = r["number"].as_u64().map(|n| format!(r#"<span class="run-no">#{n}</span>"#)).unwrap_or_default();
        let branch = r["branch"].as_str().map(|b| format!(r#"{}<span>{}</span>"#, icon("GitBranch", false), esc(b))).unwrap_or_default();
        let id = format!("run-{}-{}-{}", repo.replace('/', "-"), r["id"].as_u64().unwrap_or_default(), r["attempt"].as_u64().unwrap_or(0));
        // (Nothing charged for what ran, on free minutes or a computer of your own: $0.00, as its page and its jobs say.)
        let cost = r["cost_usd"].as_f64().or_else(|| of.iter().any(|j| j["started_ms"].is_u64()).then_some(0.0)).map(usd_fine).unwrap_or_else(|| "—".into());
        let open = if of.is_empty() { String::new() } else { format!(r#"<div class="rec-open">{}</div>"#, timeline(&sample(&of), of.len(), &run_page_link(r))) };
        format!(r#"<details class="rec" id="{}" data-fold data-st="{kind}" data-find="{}"><summary class="rec-row" title="{}"><span class="c-wf">{}<strong>{}</strong>{number}{again}</span><span class="c-repo">{host}<span>{}</span></span><span class="c-br">{branch}</span><span class="c-jobs">{}</span><span class="c-prov">{}</span><span class="fig c-dur">{}</span><span class="fig c-cost">{}</span><span class="fig faint c-queued">{}</span></summary>{open}</details>"#,
            esc(&id), esc(&format!("{title} {repo} {} {}", r["branch"].as_str().unwrap_or_default(), of.iter().map(|j| j["name"].as_str().unwrap_or_default()).collect::<Vec<_>>().join(" ")).to_lowercase()), esc(&word), state_icon(kind), esc(&title), esc(repo), if of.is_empty() { format!(r#"<span class="jobs-n"><span>{}</span></span>"#, r["jobs"].as_u64().unwrap_or_default()) } else { checks(&of) }, providers(&of),
            r["duration_ms"].as_u64().map(span).unwrap_or_default(), cost, ago(time_ms(&r["created_at"])))
    }).collect::<String>();
    format!(r#"<div class="rt"><div class="rt-head"><span>Workflow</span><span class="c-repo">Repository</span><span class="c-br">Branch</span><span class="c-jobs">Jobs</span><span class="c-prov">Providers</span><span class="fig c-dur">Duration</span><span class="fig c-cost">Est. cost</span><span class="fig c-queued">Queued</span></div>{rows}<p class="rt-none faint" hidden>No runs match.</p></div>"#)
}

/// A moment, as the reader's clock says it (the page puts it in their time; until then, UTC).
pub(super) fn clock(ms: u64, with_day: bool) -> String {
    let s = (ms / 1000) % 86_400;
    format!(r#"<time data-ms="{ms}"{}>{:02}:{:02}:{:02}</time>"#, if with_day { r#" data-day="1""# } else { "" }, s / 3600, s / 60 % 60, s % 60)
}

/// Four figures in a row, ruled apart: a run's or a job's.
pub(super) fn stats(items: &[(&str, String)]) -> String {
    let cells = items.iter().map(|(name, value)| format!(r#"<div class="stat"><span>{name}</span><strong>{value}</strong></div>"#)).collect::<String>();
    format!(r#"<div class="stats">{cells}</div>"#)
}

/// Where a job's words point at getting an Xcode (`superci_core::xcodes::page`): the words before it, the version, and
/// the words after.
fn xcode_in(said: &str) -> Option<(&str, &str, &str)> {
    let page = superci_core::xcodes::page("");
    let at = said.find(&page)?;
    let rest = &said[at + page.len()..];
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).unwrap_or(rest.len());
    let version = rest[..end].trim_end_matches('.');
    let (before, after) = (&said[..at], &rest[version.len()..]);
    // (Said in brackets, or after "Get it:": the link says that itself.)
    Some(match (before.strip_suffix(" ("), after.strip_prefix(')')) { (Some(b), Some(a)) => (b, version, a), _ => (before.trim_end_matches("Get it: ").trim_end().trim_end_matches('.'), version, after) })
}

/// What is said of a job, for a page: its words, and the way to get an Xcode it lacked as a link.
pub(super) fn linked(said: &str) -> String {
    match xcode_in(said) {
        Some((before, version, after)) if superci_core::xcodes::valid(version) => format!(r#"{}. <a href="{}" target="_blank" rel="noopener">Get Xcode {}</a>{}"#, esc(before), esc(&superci_core::xcodes::page(version)), esc(version), esc(after)),
        _ => esc(said),
    }
}

/// The same for a row that is a link itself: its words alone.
pub(super) fn brief(said: &str) -> String {
    match xcode_in(said) { Some((before, _, after)) => format!("{before}{after}"), None => said.to_string() }
}

/// A job opened in place under its row: where it went and why, then how it ran (its wait and run against each other,
/// and when it was queued, began and ended). Its page is the button beside the row.
pub(super) fn preview(j: &serde_json::Value) -> String {
    let now = now_ms();
    let (kind, word) = job_ended(j);
    let (cloud, prov) = ran_on(j);
    let at = j["at_ms"].as_u64().unwrap_or(now);
    let started = j["started_ms"].as_u64();
    let ended = j["ended_ms"].as_u64();
    let stop = ended.unwrap_or(now);
    let wait_ms = started.unwrap_or(stop).saturating_sub(at);
    let run_ms = started.map(|s| stop.saturating_sub(s));
    let mut why: Vec<String> = vec![];
    if let Some(q) = j["queue"].as_str().filter(|q| !q.is_empty()) { why.push(format!(r#"{}<span>Queue <strong>{}</strong></span>"#, icon("Stack", false), esc(q))) }
    if let Some(said) = choice_said(j) { why.push(format!("<span>{}</span>", linked(&said))) }
    if let Some((off, _)) = off_spot(j) { why.push(format!("<span>{}</span>", esc(&off))) }
    let reason = plain_reason(j);
    if !reason.is_empty() && (kind == "bad" || kind == "open") { why.push(format!(r#"<span class="{}">{}</span>"#, if kind == "bad" { "bad-text" } else { "" }, linked(&reason))) }
    let machine = runner_text(j).1;
    let machine = if machine == prov || machine == cloud_name(&cloud) { String::new() } else { machine };
    let placed = if cloud.is_empty() { r#"<p class="faint">No machine yet.</p>"#.to_string() } else {
        format!(r#"<div class="pv-pick">{}<strong>{}</strong><span class="faint">{}</span></div>"#, mark(&logo_key(j), 18), esc(&prov), esc(&machine))
    };
    let lines = why.iter().map(|w| format!(r#"<div class="pv-line">{w}</div>"#)).collect::<String>();
    let total = wait_ms + run_ms.unwrap_or(0);
    let bar = format!(r#"<span class="track wide{}"><i style="flex:{}"></i>{}</span>"#, match kind { "bad" => " failed", "" => " quiet", _ => "" }, wait_ms.max(1), run_ms.map(|r| format!(r#"<b style="flex:{}"></b>"#, r.max(1))).unwrap_or_default());
    let times = [("Queued", Some(clock(at, false))), ("Started", started.map(|s| clock(s, false))), ("Ended", ended.map(|e| clock(e, false))), ("Est. cost", job_cost(j).map(usd_fine))]
        .iter().map(|(k, v)| format!(r#"<div><span>{k}</span><strong>{}</strong></div>"#, v.clone().unwrap_or_else(|| "—".into()))).collect::<String>();
    format!(r#"<div class="pv"><div class="pv-side"><div class="pv-title">{}<strong>Placement</strong></div>{placed}{lines}</div><div class="pv-side"><div class="pv-title">{}<strong>Execution</strong><span class="jt-state {kind}">{word}</span></div><div class="pv-took"><strong>{}</strong><span class="pv-legend"><span><i class="wait-key"></i>Wait {}</span><span><i class="run-key"></i>Run {}</span></span></div>{bar}<div class="pv-times">{times}</div></div></div>"#,
        icon("SlidersHorizontal", false), icon("Timer", false), span(total), span(wait_ms), run_ms.map(span).unwrap_or_else(|| "—".into()))
}

/// A job's machine as the design says it: the machine first, then its CPUs ("m7i.large · 2 CPU", "Container ·
/// 4 CPU"). Nothing: no machine yet.
pub(super) fn machine_said(j: &serde_json::Value) -> String {
    let (cloud, prov) = ran_on(j);
    // (A computer of your own: by its name.)
    if let Some(c) = j["computer"].as_str().filter(|c| !c.is_empty()) { return match j["cpu"].as_u64() { Some(n) => format!("{c} · {n} CPU"), None => c.to_string() } }
    let said = runner_text(j).1;
    let mut parts: Vec<&str> = said.split(" · ").take(2).collect();
    // (Its type first, "m8a.xlarge · 4 CPU"; CPUs and memory stay as said, "4 CPU · 12 GB".)
    if parts.len() == 2 && parts[0].ends_with("CPU") && !parts[1].ends_with("GB") { parts.swap(0, 1) }
    let machine = parts.join(" · ");
    if !(machine == prov || machine == cloud_name(&cloud) || machine.is_empty()) { return machine }
    let cpu = j["cpu"].as_u64().map(|c| format!("{c} CPU"));
    let kind_of = match cloud.as_str() { "cloudflare" => Some("Container"), "modal" => Some("Sandbox"), _ => None };
    match (j["machine"].as_str().filter(|m| !m.is_empty()).or(kind_of), cpu) { (Some(m), Some(c)) => format!("{m} · {c}"), (None, Some(c)) => c, (Some(m), None) => m.to_string(), _ => String::new() }
}

/// A run's jobs on its page: a row each along one time axis, opening in place on where it went and how it ran, with
/// its page a button away; a search over them and how many ran on each provider above.
pub(super) fn run_jobs(jobs: &[serde_json::Value]) -> String {
    let refs: Vec<&serde_json::Value> = jobs.iter().collect();
    let now = now_ms();
    let start = jobs.iter().filter_map(|j| j["at_ms"].as_u64()).min().unwrap_or(now);
    let end = jobs.iter().map(|j| j["ended_ms"].as_u64().unwrap_or(now)).max().unwrap_or(now).max(start + 1000);
    let width = (end - start) as f64;
    let pct = |t: u64| (t.saturating_sub(start) as f64 / width * 100.0).clamp(0.0, 100.0);
    let rows = jobs.iter().map(|j| {
        let (kind, _) = job_ended(j);
        let (name, _) = job_names(j);
        let (cloud, prov) = ran_on(j);
        let at = j["at_ms"].as_u64().unwrap_or(start);
        let started = j["started_ms"].as_u64();
        let stop = j["ended_ms"].as_u64().unwrap_or(now);
        let wait_ms = started.unwrap_or(stop).saturating_sub(at);
        let run_ms = started.map(|s| stop.saturating_sub(s));
        let class = match kind { "bad" => " failed", "" => " quiet", _ => "" };
        let bar = format!(r#"<span class="track{class}" style="margin-left:{:.2}%;width:{:.2}%"><i style="flex:{}"></i>{}</span>"#,
            pct(at), (pct(stop.max(at)) - pct(at)).max(0.4), wait_ms.max(1), run_ms.map(|r| format!(r#"<b style="flex:{}"></b>"#, r.max(1))).unwrap_or_default());
        let provider = if cloud.is_empty() { r#"<span class="faint">—</span>"#.to_string() } else { format!(r#"{}<span>{}</span>"#, mark(&logo_key(j), 18), esc(&prov)) };
        let machine = machine_said(j);
        let machine = if machine.is_empty() { "—".to_string() } else { machine };
        let cost = job_cost(j).filter(|c| *c > 0.0).map(usd_fine).unwrap_or_else(|| if run_ms.is_some() { "$0.00".into() } else { String::new() });
        let id = format!("job-{}", j["job_id"].as_u64().unwrap_or_default());
        format!(r#"<details class="jrec" id="{id}" data-fold data-find="{}"><summary class="jrow"><span class="j-name">{}<span>{}</span></span><span class="j-prov">{provider}</span><span class="j-mach faint">{}</span><span class="fig">{}</span><span class="fig">{}</span><span class="tl-bar">{bar}</span><span class="fig">{cost}</span><span class="j-open"><a class="open-job" href="{}">Open job{}</a></span></summary>{}</details>"#,
            esc(&format!("{name} {prov} {machine}").to_lowercase()), state_icon(kind), esc(&name), esc(&machine), span(wait_ms), run_ms.map(span).unwrap_or_else(|| "—".into()), esc(&job_page_link(j)), icon("ArrowRight", false), preview(j))
    }).collect::<String>();
    let head = format!(r#"<div class="jrow j-head"><span>Job</span><span>Provider</span><span>Machine</span><span class="fig">{sort}Wait</span><span class="fig">{sort}Run</span>{}<span class="fig">Est. cost</span><span></span></div>"#, scale(end - start), sort = icon("ArrowsDownUp", false));
    // How many ran on each provider.
    // (Each place by its cloud: a further account's runner apart, with its provider's logo and its own name.)
    let mut by: Vec<(String, String, String, usize)> = vec![];
    for j in refs.iter().filter(|j| j["started_ms"].is_u64()) {
        let (c, _) = ran_on(j);
        if c.is_empty() { continue }
        let name = j["cloud_named"].as_str().map_or_else(|| cloud_name(&c).to_string(), str::to_string);
        match by.iter_mut().find(|b| b.0 == c) { Some(b) => b.3 += 1, None => by.push((c, logo_key(j), name, 1)) }
    }
    let prov_rows = by.iter().map(|(_, l, name, n)| format!(r#"<span class="where-row"><span>{}{}</span><b>{n}</b></span>"#, mark(l, 18), esc(name))).collect::<String>();
    let counts = if by.is_empty() { String::new() } else { format!(r#"<details class="menu lt-menu prov-pill"><summary class="button secondary sm">{}{} {}</summary><div class="menu-pop">{prov_rows}</div></details>"#, icon("SlidersHorizontal", false), by.len(), if by.len() == 1 { "provider" } else { "providers" }) };
    // How many stand each way, when not all alike: failed first.
    let mut states: Vec<(&str, &str, usize)> = vec![];
    for j in jobs { let (k, w) = job_ended(j); match states.iter_mut().find(|s| s.0 == k) { Some(s) => s.2 += 1, None => states.push((k, w, 1)) } }
    states.sort_by_key(|s| match s.0 { "bad" => 0, "accent" => 1, "open" => 2, "good" => 3, _ => 4 });
    let states = if states.len() < 2 { String::new() } else { states.iter().map(|(k, w, n)| format!(r#"<span class="st-count">{}{w}<b>{n}</b></span>"#, state_icon(k))).collect() };
    let find = if !jobs.is_empty() { format!(r#"<label class="find">{}<input type="search" placeholder="Find a job" aria-label="Find a job" oninput="var q=this.value.trim().toLowerCase();document.querySelectorAll('.jrec').forEach(function(d){{d.hidden=!!q&&d.dataset.find.indexOf(q)<0}})"></label>"#, icon("MagnifyingGlass", false)) } else { String::new() };
    format!(r#"<div class="sec-head"><h2>Jobs on SuperCI <span class="count">{}</span><span class="st-counts">{states}</span></h2><span class="sec-tools">{counts}{find}</span></div><div class="jt2">{head}{rows}</div>"#, jobs.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// A job that ended as `conclusion` (None: one still `state`), queued, started and ended at those times (seconds).
    fn job(id: u64, state: &str, conclusion: Option<&str>, at: u64, started: Option<u64>, ended: Option<u64>) -> Value {
        let mut j = json!({ "job_id": id, "repo": "acme/app", "run_id": 7, "name": format!("job {id}"), "state": state, "cloud": "aws", "at_ms": at * 1000, "installation_id": 1, "seen_in_progress": false });
        if let Some(c) = conclusion { j["conclusion"] = c.into() }
        if let Some(s) = started { j["started_ms"] = (s * 1000).into() }
        if let Some(e) = ended { j["ended_ms"] = (e * 1000).into() }
        j
    }
    fn passed(id: u64, at: u64, started: u64, ended: u64) -> Value { job(id, "done", Some("success"), at, Some(started), Some(ended)) }
    fn failed(id: u64, at: u64, started: u64, ended: u64) -> Value { job(id, "done", Some("failure"), at, Some(started), Some(ended)) }
    /// The text between `from` and the next `to` after it.
    fn between<'a>(s: &'a str, from: &str, to: &str) -> &'a str { let a = s.find(from).map(|a| a + from.len()).unwrap_or_else(|| panic!("no {from} in {s}")); &s[a..a + s[a..].find(to).unwrap_or(s.len() - a)] }

    /// An Xcode a job lacks is a link to where it is got; an address with none in it stays words.
    #[test]
    fn the_way_to_get_an_xcode_is_a_link() {
        let page = superci_core::xcodes::page("26.3");
        let said = format!("Mac studio has no Xcode 26.3 ({page}): it waits");
        assert_eq!(linked(&said), format!(r#"Mac studio has no Xcode 26.3. <a href="{page}" target="_blank" rel="noopener">Get Xcode 26.3</a>: it waits"#));
        let odd = format!("See {} first", superci_core::xcodes::page(""));
        assert_eq!((linked(&odd), brief(&said), brief("It waits")), (odd.clone(), "Mac studio has no Xcode 26.3: it waits".into(), "It waits".into()));
    }

    #[test]
    fn a_state_is_its_own_icon_and_word() {
        for (kind, class, said) in [("good", "good", "Passed"), ("bad", "bad", "Failed"), ("accent", "run", "Running"), ("open", "wait", "Waiting"), ("", "none", "Ended")] {
            assert!(state_icon(kind).contains(&format!(r#"class="ph st {class}" role="img" aria-label="{said}""#)), "{kind}: {}", state_icon(kind));
        }
        // (Drawn filled, the spinner alone in its regular weight; each named once, not hidden from a screen reader.)
        let drawn = |kind: &str, name: &str, filled: bool| state_icon(kind).ends_with(&icon(name, filled).split_once('>').unwrap().1.to_string());
        assert!(drawn("good", "CheckCircle", true) && drawn("bad", "XCircle", true) && drawn("open", "Clock", true) && drawn("", "MinusCircle", true) && drawn("accent", "Spinner", false));
        assert!(!drawn("accent", "Spinner", true) && !drawn("good", "CheckCircle", false));
        assert!(!state_icon("good").contains("aria-hidden"));
    }

    #[test]
    fn where_a_job_ran_is_said_by_its_place() {
        let on = |j: Value| ran_on(&j).1;
        assert_eq!(on(json!({ "cloud": "aws", "on_demand": true })), "AWS on-demand");
        assert_eq!(on(json!({ "cloud": "aws" })), "AWS spot");
        // (A cloud of SuperCI's own by its own name, whatever else the record names; a further account's by its word.)
        assert_eq!(on(json!({ "cloud": "cloudflare", "cloud_named": "edge" })), "Cloudflare");
        assert_eq!(on(json!({ "cloud": "blacksmith-ci", "cloud_named": "Blacksmith (ci)" })), "Blacksmith (ci)");
        assert_eq!(ran_on(&json!({})), (String::new(), String::new()));
    }

    #[test]
    fn a_runs_providers_are_marks_with_counts_past_three_jobs() {
        let on = |id, cloud: &str| { let mut j = passed(id, 0, 1, 2); j["cloud"] = cloud.into(); j };
        let (a, b, c, d) = (on(1, "aws"), on(2, "cloudflare"), on(3, "aws"), on(4, "modal"));
        let two = providers(&[&a, &b]);
        assert!(two.contains(r#"title="AWS spot: 1, Cloudflare: 1""#) && !two.contains("pn"), "{two}");
        let counted = providers(&[&a, &b, &c, &on(6, "aws")]);
        assert!(counted.contains(r#"<span class="pn">"#) && counted.contains("<span>3</span>") && counted.contains("<span>1</span>"), "{counted}");
        let many = providers(&[&a, &b, &d, &on(5, "blacksmith")]);
        assert!(many.contains("4 providers"), "{many}");
    }

    #[test]
    fn a_runs_jobs_are_bars_by_how_they_stand_passed_first() {
        let kinds = [job(5, "done", Some("cancelled"), 0, Some(1), Some(2)), job(2, "running", None, 0, Some(1), None), passed(3, 0, 1, 2), failed(1, 0, 1, 2), job(4, "waiting", None, 0, None, None)];
        let refs: Vec<&Value> = kinds.iter().collect();
        assert_eq!(between(&checks(&refs), r#"class="jchecks">"#, "</span>"), r#"<i class="good"></i><i class="run"></i><i class="wait"></i><i class="bad"></i><i class="none"></i>"#);
        // (A big run: a bar per kind, as wide as how many.)
        let big: Vec<Value> = (0..13).map(|i| if i < 10 { passed(i, 0, 1, 2) } else { failed(i, 0, 1, 2) }).collect();
        let refs: Vec<&Value> = big.iter().collect();
        assert_eq!(between(&checks(&refs), r#"class="jchecks">"#, "</span>"), r#"<i class="good" style="flex:10"></i><i class="bad" style="flex:3"></i>"#);
    }

    #[test]
    fn a_runs_time_axis_places_each_job_by_its_times() {
        // From the first queued (1000 s) to the last ended (1100 s): 100 s wide.
        let (a, mut b) = (passed(1, 1000, 1010, 1050), failed(2, 1020, 1030, 1100));
        b["machine_id"] = "i-1".into();
        b["usd_per_hour"] = 36.0.into();
        let quiet = job(3, "done", Some("cancelled"), 1000, Some(1001), Some(1002));
        let html = timeline(&[&a, &b, &quiet], 3, "/run");
        assert!(html.contains(r#"<span class="track" style="margin-left:0.00%;width:50.00%"><i style="flex:10000"></i><b style="flex:40000"></b></span>"#), "{html}");
        assert!(html.contains(r#"<span class="track failed" style="margin-left:20.00%;width:80.00%"><i style="flex:10000"></i><b style="flex:70000"></b></span>"#), "{html}");
        assert!(html.contains(r#"<span class="track quiet" style="margin-left:0.00%;width:2.00%">"#), "{html}");
        // (Its cost: 70 s at $36 an hour, $0.70; none for one no machine of SuperCI's ran, yet it ran.)
        assert!(html.contains(r#"<span class="fig">$0.70</span></a>"#) && html.contains(r#"<span class="fig">$0.00</span></a>"#), "{html}");
        // The first failed job's note, with its page.
        assert!(between(&html, r#"class="tl-note bad""#, "</span></div>").contains("id=2"), "{html}");
        assert!(html.contains("<span>0s</span><span>50s</span><span>1m 40s</span>"), "{html}");
        // A job that never started, its machine said and priced at nothing: no cost shown.
        let mut held = job(4, "failed", None, 1000, None, None);
        (held["machine_id"], held["usd_per_hour"]) = ("i-2".into(), 36.0.into());
        let html = timeline(&[&a, &held], 2, "/run");
        assert!(html.contains(r#"<span class="fig"></span></a>"#), "{html}");
    }

    #[test]
    fn a_big_runs_row_shows_what_needs_a_look_first() {
        let now = now_ms() / 1000;
        let mut jobs: Vec<Value> = (1..=6).map(|i| passed(i, 100, 101, 101 + i * 100)).collect();
        jobs.push(failed(7, 100, 101, 102));
        jobs.push(job(8, "running", None, now - 1, Some(now - 1), None));
        jobs.push(job(9, "waiting", None, now - 1, None, None));
        let refs: Vec<&Value> = jobs.iter().collect();
        let mut ids: Vec<u64> = sample(&refs).iter().map(|j| j["job_id"].as_u64().unwrap()).collect();
        ids.sort_unstable();
        assert_eq!(ids, [5, 6, 7, 8, 9]);
    }

    #[test]
    fn a_runs_row_says_how_it_stood_and_which_job_ended_it_last() {
        let jobs = [passed(1, 0, 1, 2)];
        let run = |extra: Value| { let mut r = json!({ "repo": "acme/app", "id": 7, "job_ids": [1], "status": "passed", "jobs": 1, "created_at": "2026-12-20T10:00:00Z" }); for (k, v) in extra.as_object().unwrap() { r[k] = v.clone() } r };
        assert!(run_list(&[run(json!({}))], &jobs).contains(r#"<summary class="rec-row" title="Passed">"#));
        let last = run(json!({ "jobs": 2, "last": { "job": "E2E", "ran_ms": 5000, "waited_ms": 0 } }));
        assert!(run_list(&[last], &jobs).contains(r#"title="Passed · Last to end: E2E, 5s""#));
    }

    /// What a run cost, in its row: $0.00 where nothing was charged for jobs that ran, as on its own page; no figure
    /// while none has started.
    #[test]
    fn a_runs_row_says_what_it_cost_also_when_that_was_nothing() {
        let cost = |usd: Value, j: Value| {
            let r = json!({ "repo": "acme/app", "id": 7, "job_ids": [1], "status": "passed", "jobs": 1, "created_at": "2026-12-20T10:00:00Z", "cost_usd": usd });
            run_list(&[r], &[j]).rsplit(r#"<span class="fig c-cost">"#).next().unwrap().split('<').next().unwrap().to_string()
        };
        let (ran, waits) = (passed(1, 0, 1, 2), job(1, "launched", None, 0, None, None));
        assert_eq!([cost(json!(0.53), ran.clone()), cost(Value::Null, ran), cost(Value::Null, waits)], ["$0.53", "$0.00", "—"]);
    }

    #[test]
    fn a_moment_is_said_on_the_clock_and_figures_side_by_side() {
        assert_eq!(clock(2 * 86_400_000 + 3_723_000, false), r#"<time data-ms="176523000">01:02:03</time>"#);
        assert_eq!(clock(59_000, true), r#"<time data-ms="59000" data-day="1">00:00:59</time>"#);
        assert_eq!(stats(&[("Jobs", "3".into()), ("Cost", "$1".into())]), r#"<div class="stats"><div class="stat"><span>Jobs</span><strong>3</strong></div><div class="stat"><span>Cost</span><strong>$1</strong></div></div>"#);
    }

    #[test]
    fn a_jobs_preview_says_why_where_and_how_long() {
        let mut j = failed(1, 1000, 1010, 1050);
        (j["machine_type"], j["cpu"], j["queue"], j["error"]) = ("c8a.large".into(), 2.into(), "".into(), "AWS said no".into());
        let html = preview(&j);
        assert!(!html.contains("Queue <strong>"), "{html}");
        assert!(html.contains(r#"<strong>AWS spot</strong><span class="faint">2 CPU · c8a.large</span>"#), "{html}");
        assert!(html.contains(r#"<span class="bad-text">AWS said no</span>"#), "{html}");
        assert!(html.contains(r#"<div class="pv-took"><strong>50s</strong>"#), "{html}");
        j["queue"] = "release".into();
        assert!(preview(&j).contains("Queue <strong>release</strong>"));
        // Why is said of a job that failed or waits, never of one that passed, nor an empty why.
        let mut ok = passed(2, 1000, 1010, 1050);
        ok["error"] = "AWS said no".into();
        assert!(!preview(&ok).contains("AWS said no"));
        assert!(!preview(&failed(3, 1000, 1010, 1050)).contains("bad-text"));
        let waiting = job(4, "waiting", None, now_ms() / 1000, None, None);
        assert!(preview(&waiting).contains(r#"<span class="">Waiting for a free runner</span>"#), "{}", preview(&waiting));
    }

    #[test]
    fn a_jobs_machine_is_said_type_first_and_by_kind_where_untyped() {
        let said = |v: Value| machine_said(&v);
        assert_eq!(said(json!({ "cloud": "cloudflare", "machine_type": "4cpu-12gb" })), "4 CPU · 12 GB");
        assert_eq!(said(json!({ "cloud": "cloudflare", "cpu": 4 })), "Container · 4 CPU");
        assert_eq!(said(json!({ "cloud": "modal", "cpu": 2 })), "Sandbox · 2 CPU");
        assert_eq!(said(json!({ "cloud": "aws", "machine_type": "m8a.xlarge", "cpu": 4 })), "m8a.xlarge · 4 CPU");
    }

    #[test]
    fn a_runs_page_lists_its_jobs_on_one_axis_with_counts() {
        let (a, mut b, c) = (passed(1, 1000, 1010, 1050), failed(2, 1020, 1030, 1100), passed(3, 1000, 1001, 1002));
        b["machine_id"] = "i-1".into();
        b["usd_per_hour"] = 36.0.into();
        let quiet = job(4, "done", Some("cancelled"), 1000, Some(1001), Some(1002));
        let html = run_jobs(&[a.clone(), b.clone(), c, quiet]);
        assert!(html.contains(r#"<span class="track" style="margin-left:0.00%;width:50.00%"><i style="flex:10000"></i><b style="flex:40000"></b></span>"#), "{html}");
        assert!(html.contains(r#"<span class="track failed" style="margin-left:20.00%;width:80.00%">"#), "{html}");
        assert!(html.contains(r#"<span class="track quiet" style="margin-left:0.00%;width:2.00%">"#), "{html}");
        assert!(html.contains(r#"<span class="fig">$0.70</span>"#) && html.contains(r#"<span class="fig">$0.00</span>"#), "{html}");
        // Four on AWS; failed first among the states, each counted.
        assert!(html.contains("<b>4</b></span>"), "{html}");
        let states = between(&html, r#"<span class="st-counts">"#, "</h2>");
        assert!(states.find("Failed<b>1</b>").unwrap() < states.find("Passed<b>2</b>").unwrap() && states.find("Passed<b>2</b>").unwrap() < states.find("Cancelled<b>1</b>").unwrap(), "{states}");
        // (Each way in its place, whatever order its jobs came in.)
        let mixed = run_jobs(&[job(5, "done", Some("cancelled"), 1000, Some(1001), Some(1002)), passed(3, 1000, 1001, 1002), job(4, "waiting", None, 1000, None, None), job(2, "running", None, 1000, Some(1001), None), failed(1, 1000, 1001, 1002)]);
        let order: Vec<&str> = mixed.split(r#"<span class="st-count">"#).skip(1).map(|s| s.split("</svg>").nth(1).unwrap().split('<').next().unwrap()).collect();
        assert_eq!(order, ["Failed", "Running", "Waiting", "Passed", "Cancelled"]);
        // Two ways a run's jobs stand is already worth saying; one is not.
        assert!(run_jobs(&[a.clone(), b]).contains(r#"class="st-count""#));
        assert!(!run_jobs(&[a]).contains(r#"class="st-count""#));
        let mut held = job(5, "failed", None, 1000, None, None);
        (held["machine_id"], held["usd_per_hour"]) = ("i-2".into(), 36.0.into());
        assert!(run_jobs(&[held]).contains(r#"<span class="fig"></span><span class="j-open">"#));
    }

    #[test]
    fn a_time_axis_says_each_mark_once() {
        let marks = |ms| super::scale(ms).split("<span>").skip(1).map(|m| m.split('<').next().unwrap_or_default().to_string()).collect::<Vec<_>>();
        assert_eq!(marks(400), ["0s", "", ""]);
        assert_eq!(marks(1500), ["0s", "", "1s"]);
        assert_eq!(marks(10_000), ["0s", "5s", "10s"]);
        assert_eq!(marks(1_500_000), ["0s", "12m", "25m"]);
    }
}
