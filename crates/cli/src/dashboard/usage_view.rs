//! The Usage page: a period's four figures, what it spent step by step, and where it went: by provider, by queue, by
//! repository, each a row with its share, its jobs, their machine time, their median wait and their cost.

use super::*;
use superci_core::icons::icon;

/// What a breakdown groups jobs by: its tab's word, its name, and a job's group (its name, and its page).
const BY: [(&str, &str); 3] = [("provider", "Provider"), ("queue", "Queue"), ("repo", "Repository")];

/// The page: its period switch in the bar, the four figures, the spend chart, the breakdown.
pub(super) fn usage_page(v: &PlaneView, period: &str, by: &str) -> String {
    let by = if BY.iter().any(|(w, _)| *w == by) { by } else { "provider" };
    let switch = usage_switch(period).replace("/?p=overview&amp;usage=", &format!("/?p=usage&amp;by={by}&amp;usage="));
    let bar = format!(r#"<div class="bar"><h1 class="page-title">Usage</h1>{switch}</div>"#);
    let jobs: Vec<serde_json::Value> = v.jobs().iter().map(|j| with_hosts(v, j)).collect();
    let Some(u) = v.status.as_ref().map(|s| &s["usage"][period]).filter(|u| u.is_object()) else {
        return format!(r#"{bar}<div class="cards"><section class="card">{}</section></div>"#, empty_state(&icon("ChartBar", false), "No usage yet", "Once jobs run, what they took and cost shows here.", ""))
    };
    let figures = usage_figures(u, period, &jobs);
    format!(r#"{bar}<section class="ov-figures">{figures}</section>{}{}"#, chart(u, period), breakdown(&jobs, u, period, by))
}

/// What the period spent, step by step (hours of a day, days of a week or month), as bars on a ruled field, the
/// times beneath; what the code host's runners would have charged, to the right of its title.
fn chart(u: &serde_json::Value, period: &str) -> String {
    let steps = u["steps"].as_array().cloned().unwrap_or_default();
    if steps.is_empty() { return String::new() }
    let usd_of = |s: &serde_json::Value| s["usd"].as_f64().unwrap_or(0.0);
    let most = steps.iter().map(usd_of).fold(0.0_f64, f64::max).max(f64::MIN_POSITIVE);
    let (since, step) = (u["since_ms"].as_u64().unwrap_or(0), u["step_ms"].as_u64().unwrap_or(3_600_000));
    let n = steps.len();
    let bars: String = steps.iter().enumerate().map(|(i, s)| {
        let h = usd_of(s) / most * 100.0;
        let at = since + step * i as u64;
        format!(r#"<span class="uc-bar" data-ms="{at}" data-usd="{}"><i style="height:{:.1}%"></i></span>"#, esc(&usd(usd_of(s))), if usd_of(s) > 0.0 { h.max(2.0) } else { 0.0 })
    }).collect();
    // (Six times under it, evenly; the last says now.)
    let ticks: String = (0..6).map(|k| {
        let i = k * (n - 1) / 5;
        let said = if i == n - 1 { "Now".to_string() } else { when(since + step * i as u64, period) };
        format!(r#"<span style="left:{:.2}%">{said}</span>"#, (i as f64 + 0.5) / n as f64 * 100.0)
    }).collect();
    let (spent, theirs) = (u["usd"].as_f64().unwrap_or(0.0), u["host_usd"].as_f64().unwrap_or(0.0));
    let below = if theirs > spent { format!(r#"<span class="good-text">{} below GitHub</span>"#, usd(theirs - spent)) } else { String::new() };
    format!(r#"<section class="uc"><div class="uc-head"><span class="faint">Est. spend per {}</span>{below}</div><div class="uc-field" style="--n:{n}">{bars}</div><div class="uc-axis">{ticks}</div></section>"#,
        if period == "day" { "hour" } else { "day" })
}

/// A step's start, as its axis says it, on the reader's clock (see `superciTimes`): the hour of a day, the date of a
/// week or month.
fn when(ms: u64, period: &str) -> String { format!(r#"<time data-ms="{ms}" data-only="{}"></time>"#, if period == "day" { "hm" } else { "date" }) }

/// Where the period's jobs went, by the tab chosen: a row each, the most spent first.
fn breakdown(jobs: &[serde_json::Value], u: &serde_json::Value, period: &str, by: &str) -> String {
    let since = u["since_ms"].as_u64().unwrap_or(0);
    let mine: Vec<&serde_json::Value> = jobs.iter().filter(|j| j["at_ms"].as_u64().is_some_and(|a| a >= since)).collect();
    let tabs: String = BY.iter().map(|(w, name)| format!(r#"<a href="/?p=usage&amp;by={w}&amp;usage={period}"{}>{name}</a>"#, if *w == by { r#" class="on" aria-current="true""# } else { "" })).collect();
    // (A job's group: its name and the page it opens.)
    let group = |j: &serde_json::Value| -> (String, String) {
        match by {
            "queue" => { let q = j["queue"].as_str().filter(|q| !q.is_empty()).unwrap_or("standard"); (q.to_string(), format!("/?p=queue&name={q}")) }
            "repo" => { let r = j["repo"].as_str().unwrap_or_default(); (r.to_string(), "/?p=runs".to_string()) }
            _ => {
                let (cloud, prov) = runs_view::ran_on(j);
                // (Computers as one: your own, not each by its name.)
                let prov = if ["machine", "computers"].contains(&cloud.as_str()) { "Your computers".to_string() } else { prov };
                if cloud.is_empty() { ("No machine".into(), String::new()) } else { (prov, format!("/?p=provider&id={cloud}")) }
            }
        }
    };
    let mut rows: Vec<(String, String, usize, u64, Vec<u64>, Option<f64>)> = vec![];
    for j in &mine {
        let (name, href) = group(j);
        let ms = j["started_ms"].as_u64().map(|s| j["ended_ms"].as_u64().unwrap_or_else(now_ms).saturating_sub(s)).unwrap_or(0);
        let wait = j["started_ms"].as_u64().map(|s| s.saturating_sub(j["at_ms"].as_u64().unwrap_or(s)));
        let cost = job_cost(j);
        match rows.iter_mut().find(|r| r.0 == name) {
            Some(r) => { r.2 += 1; r.3 += ms; r.4.extend(wait); r.5 = match (r.5, cost) { (Some(a), Some(b)) => Some(a + b), (a, b) => a.or(b) } }
            None => rows.push((name, href, 1, ms, wait.into_iter().collect(), cost)),
        }
    }
    rows.sort_by(|a, b| b.5.unwrap_or(-1.0).total_cmp(&a.5.unwrap_or(-1.0)).then(b.2.cmp(&a.2)));
    let total: f64 = rows.iter().filter_map(|r| r.5).sum::<f64>().max(f64::MIN_POSITIVE);
    let head = BY.iter().find(|(w, _)| *w == by).map(|(_, n)| *n).unwrap_or("Provider");
    let body: String = rows.iter_mut().map(|(name, href, n, ms, waits, cost)| {
        waits.sort_unstable();
        let share = cost.map(|c| c / total * 100.0).unwrap_or(0.0);
        let row = format!(r#"<span class="ub-name">{}</span><span class="ub-share"><i style="width:{share:.1}%"></i></span><span class="fig">{n}</span><span class="fig">{}</span><span class="fig">{}</span><span class="fig">{}</span>{}"#,
            esc(name), if *ms == 0 { "—".to_string() } else { format!("{:.1} min", *ms as f64 / 60_000.0) }, waits.get(waits.len() / 2).map(|w| wait_words(*w)).unwrap_or_else(|| "—".into()),
            cost.map(usd_fine).unwrap_or_else(|| "—".into()), icon("ArrowRight", false));
        if href.is_empty() { format!(r#"<div class="ub-row">{row}</div>"#) } else { format!(r#"<a class="ub-row" href="{}">{row}</a>"#, esc(href)) }
    }).collect();
    let body = if body.is_empty() { r#"<p class="note">No jobs listed in this period.</p>"#.to_string() } else { body };
    let runs = u["runs"].as_u64().map(|r| format!("{r} runs · ")).unwrap_or_default();
    // (The figures above count every job; the rows, the jobs the control plane lists.)
    let listed = if (mine.len() as u64) < u["jobs"].as_u64().unwrap_or(0) { format!(" · rows from the latest {} of {} jobs", mine.len(), u["jobs"].as_u64().unwrap_or(0)) } else { String::new() };
    format!(r#"<section class="ub"><div class="sec-head"><h2>Breakdown</h2><nav class="seg seg-links" aria-label="Group by">{tabs}</nav></div><div class="ub-row ub-cols"><span>{head}</span><span>Share of est. spend</span><span class="fig">Jobs</span><span class="fig">Machine time</span><span class="fig">Median wait</span><span class="fig">Est. cost</span><span></span></div>{body}<div class="ub-foot"><span class="faint">{runs}{} GitHub billable min{listed}</span><a class="button secondary sm" href="/?p=routing">Spend limits{}</a></div></section>"#,
        u["billed_minutes"].as_u64().unwrap_or(0), icon("ArrowRight", false))
}
