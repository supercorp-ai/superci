//! The Usage page: a period's four figures, what it spent step by step, and where it went: by provider, by queue, by
//! repository, each a row with its share, its jobs, their machine time, their median wait and their cost.

use super::*;
use superci_core::icons::icon;

/// What a breakdown groups jobs by: its tab's word, its name, and a job's group (its name, and its page).
const BY: [(&str, &str); 4] = [("provider", "Provider"), ("queue", "Queue"), ("repo", "Repository"), ("pricing", "Pricing")];

/// How a job's est. cost was come by: the provider's billed rate, its meter, a list price, a running job's estimate so
/// far, the minutes a code host or a runner service includes, your own machine, or no price at all.
fn pricing(j: &serde_json::Value) -> &'static str {
    let (cloud, _) = runs_view::ran_on(j);
    let cost = job_cost(j);
    if ["machine", "computers"].contains(&cloud.as_str()) { return "Own machine" }
    if cost.is_none() { return "Unpriced" }
    if j["started_ms"].is_u64() && !j["ended_ms"].is_u64() { return "Running estimate" }
    match cloud.as_str() {
        "github" | "gitlab" if cost != Some(0.0) => "Billed rates",
        // (AWS's rows, its on-demand one and further accounts'; Modal's and Cloudflare's, each account's.)
        c if c.starts_with("aws") => "Billed rates",
        c if c.contains("modal") || c.contains("cloudflare") => "Metered usage",
        _ if cost == Some(0.0) => "Included minutes",
        _ => "List estimate",
    }
}

/// The page: its period switch in the bar, the four figures, the spend chart, the breakdown.
pub(super) fn usage_page(v: &PlaneView, period: &str, by: &str) -> String {
    let by = if BY.iter().any(|(w, _)| *w == by) { by } else { "provider" };
    let switch = usage_switch(period).replace("/?p=overview&amp;usage=", &format!("/?p=usage&amp;by={by}&amp;usage="));
    let bar = format!(r#"<div class="bar"><h1 class="page-title">Usage</h1>{switch}</div>"#);
    let jobs: Vec<serde_json::Value> = v.jobs().iter().map(|j| with_hosts(v, j)).collect();
    let Some(u) = v.status.as_ref().map(|s| &s["usage"][period]).filter(|u| u.is_object()) else {
        return format!(r#"{bar}<div class="cards"><section class="card">{}</section></div>"#, empty_state(&icon("ChartBar", false), "No usage yet", "Once jobs run, what they took and cost shows here.", ""))
    };
    format!(r#"{bar}{}{}"#, tiles(u, period, &charging(&jobs)), breakdown(&jobs, u, period, by))
}

/// The four figures as tiles, each choosing the chart under them (in the page: a radio each).
fn tiles(u: &serde_json::Value, period: &str, charges: &Option<String>) -> String {
    let f = |k: &str| u[k].as_f64().unwrap_or(0.0);
    let minutes = f("machine_minutes");
    let time = if minutes == 0.0 { "0 min".to_string() } else if minutes >= 6000.0 { format!("{:.1} h", minutes / 60.0) } else { format!("{minutes:.1} min") };
    let wait = u["wait_median_ms"].as_u64().map(|w| wait_words(w).replace(" s", "s")).unwrap_or_else(|| "—".into());
    let jobs = u["jobs"].as_u64().unwrap_or(0).to_string();
    let all = [("spend", "CurrencyDollar", "Est. spend", usd(f("usd"))), ("time", "Timer", "Machine time", time), ("wait", "Clock", "Median wait", wait), ("jobs", "PlayCircle", "Jobs", jobs)];
    let tiles: String = all.iter().enumerate().map(|(i, (k, ic, name, val))| format!(r#"<label class="u-tile"><input type="radio" name="u-metric" value="{k}"{}><span class="u-cap">{}{name}</span><strong>{}</strong></label>"#, if i == 0 { " checked" } else { "" }, icon(ic, false), esc(val))).collect();
    let charts: String = [
        ("spend", chart(u, period, "Est. spend", &|s| s["usd"].as_f64().unwrap_or(0.0), &|x| usd(x), charges.as_deref())),
        ("time", chart(u, period, "Machine time", &|s| s["minutes"].as_f64().unwrap_or(0.0), &|x| format!("{x:.1} min"), None)),
        ("wait", chart(u, period, "Median wait", &|s| s["wait_median_ms"].as_f64().unwrap_or(0.0), &|x| wait_words(x as u64).replace(" s", "s"), None)),
        ("jobs", chart(u, period, "Jobs", &|s| s["ran"].as_f64().unwrap_or(0.0) + s["not_ran"].as_f64().unwrap_or(0.0), &|x| format!("{x:.0}"), None)),
    ].iter().map(|(k, c)| format!(r#"<div class="u-chart" data-m="{k}">{c}</div>"#)).collect();
    format!(r#"<section class="u-tiles">{tiles}</section>{charts}"#)
}

/// What the period spent, step by step (hours of a day, days of a week or month), as bars on a ruled field, the
/// times beneath; what the code host's runners would have charged, to the right of its title.
fn chart(u: &serde_json::Value, period: &str, title: &str, usd_of: &dyn Fn(&serde_json::Value) -> f64, said: &dyn Fn(f64) -> String, beside: Option<&str>) -> String {
    let steps = u["steps"].as_array().cloned().unwrap_or_default();
    if steps.is_empty() { return String::new() }
    let usd = |x: f64| said(x);
    let most = steps.iter().map(usd_of).fold(0.0_f64, f64::max).max(f64::MIN_POSITIVE);
    let (since, step) = (u["since_ms"].as_u64().unwrap_or(0), u["step_ms"].as_u64().unwrap_or(3_600_000));
    let n = steps.len();
    let bars: String = steps.iter().enumerate().map(|(i, s)| {
        let h = usd_of(s) / most * 100.0;
        let at = since + step * i as u64;
        format!(r#"<span class="uc-bar" data-ms="{at}" data-usd="{}"><i style="height:{:.1}%"></i></span>"#, esc(&usd(usd_of(s))), if usd_of(s) > 0.0 { h.max(2.0) } else { 0.0 })
    }).collect();
    // (Six times under it, the same number of steps apart, counted back from the last, which says now: never 4 hours,
    // then 5. Fewer steps than that: each.)
    let gap = ((n - 1) / 5).max(1);
    let ticks: String = (0..n.min(6)).rev().map(|k| {
        let i = n - 1 - k * gap;
        let said = if i == n - 1 { "Now".to_string() } else { when(since + step * i as u64, period) };
        format!(r#"<span style="left:{:.2}%">{said}</span>"#, (i as f64 + 0.5) / n as f64 * 100.0)
    }).collect();
    let (spent, theirs) = (u["usd"].as_f64().unwrap_or(0.0), u["host_usd"].as_f64().unwrap_or(0.0));
    let below = beside.filter(|_| theirs > spent).map(|host| format!(r#"<span class="good-text">{} below {host}</span>"#, super::usd(theirs - spent))).unwrap_or_default();
    format!(r#"<section class="uc"><div class="uc-head"><span class="faint">{title} per {}</span>{below}</div><div class="uc-field" style="--n:{n}">{bars}</div><div class="uc-axis">{ticks}</div></section>"#,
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
            "pricing" => (pricing(j).to_string(), String::new()),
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
        let wait = j["started_ms"].as_u64().map(|s| s.saturating_sub(waits_since(j).unwrap_or(s)));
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
            esc(name), if *ms == 0 { "—".to_string() } else if *ms < 60_000 { format!("{}s", (*ms + 999) / 1000) } else { format!("{:.1} min", *ms as f64 / 60_000.0) }, waits.get(waits.len() / 2).map(|w| wait_words(*w).replace(" s", "s")).unwrap_or_else(|| "—".into()),
            cost.map(usd_fine).unwrap_or_else(|| "—".into()), icon("ArrowRight", false));
        if href.is_empty() { format!(r#"<div class="ub-row">{row}</div>"#) } else { format!(r#"<a class="ub-row" href="{}">{row}</a>"#, esc(href)) }
    }).collect();
    let body = if body.is_empty() { r#"<p class="note">No jobs listed in this period.</p>"#.to_string() } else { body };

    // (Runs as the control plane counts them, when it has counted any: "0 runs" beside a job read wrongly.)
    let runs = u["runs"].as_u64().filter(|r| *r > 0).map(|r| format!("{r} {} · ", if r == 1 { "run" } else { "runs" })).unwrap_or_default();
    // (The figures above count every job; the rows, the jobs the control plane lists.)
    let listed = if (mine.len() as u64) < u["jobs"].as_u64().unwrap_or(0) { format!(" · rows from the latest {} of {} jobs", mine.len(), u["jobs"].as_u64().unwrap_or(0)) } else { String::new() };
    format!(r#"<section class="ub"><div class="sec-head"><h2>Breakdown</h2><nav class="seg seg-links" aria-label="Group by">{tabs}</nav></div>{}<div class="ub-row ub-cols"><span>{head}</span><span>Share of est. spend</span><span class="fig">Jobs</span><span class="fig">Machine time</span><span class="fig">Median wait</span><span class="fig">Est. cost</span><span></span></div>{body}<div class="ub-foot"><span class="faint">{runs}{}{listed}</span><a class="button secondary sm" href="/?p=routing">Spend limits{}</a></div></section>"#,
        if by == "pricing" { r#"<p class="ub-note faint">Running jobs can still change. Unpriced jobs count no spend.</p>"# } else { "" },
        charging(jobs).map(|host| format!("{} {host} billable min", u["billed_minutes"].as_u64().unwrap_or(0))).unwrap_or_else(|| "Gitea bills no minutes".into()), icon("ArrowRight", false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    /// A job that ran on `cloud` from `at` (seconds): queued, then started a second later, ended `ran` seconds after;
    /// its machine priced at `usd` an hour (None: no machine of SuperCI's).
    fn ran(id: u64, cloud: &str, at: u64, ran: u64, usd: Option<f64>) -> Value {
        let mut j = json!({ "job_id": id, "run_id": 1, "repo": "acme/app", "state": "done", "conclusion": "success", "cloud": cloud, "at_ms": at * 1000,
            "started_ms": (at + 1) * 1000, "ended_ms": (at + 1 + ran) * 1000, "installation_id": 1, "seen_in_progress": true });
        if let Some(u) = usd { (j["machine_id"], j["usd_per_hour"]) = ("m".into(), u.into()) }
        j
    }

    #[test]
    fn a_jobs_cost_is_said_by_how_it_was_come_by() {
        assert_eq!(pricing(&ran(1, "github", 0, 60, Some(0.0))), "Included minutes");
        assert_eq!(pricing(&ran(1, "github", 0, 60, Some(0.48))), "Billed rates");
        for cloud in ["aws", "aws-on-demand", "aws-acme"] { assert_eq!(pricing(&ran(1, cloud, 0, 60, Some(0.1))), "Billed rates", "{cloud}") }
        for cloud in ["cloudflare", "modal", "modal-functions", "cloudflare-edge"] { assert_eq!(pricing(&ran(1, cloud, 0, 60, Some(0.1))), "Metered usage", "{cloud}") }
        assert_eq!(pricing(&ran(1, "blacksmith", 0, 60, Some(0.1))), "List estimate");
        assert_eq!(pricing(&ran(1, "blacksmith", 0, 60, Some(0.0))), "Included minutes");
    }

    #[test]
    fn a_periods_chart_has_a_bar_per_step_as_tall_as_its_share_of_the_most() {
        let u = json!({ "since_ms": 1_000_000, "step_ms": 3_600_000, "usd": 1.0, "host_usd": 1.0,
            "steps": [{ "usd": 0.5, "ran": 2, "not_ran": 1 }, { "usd": 2.0, "ran": 1, "not_ran": 0 }, { "usd": 0.0, "ran": 0, "not_ran": 4 }] });
        let spend = chart(&u, "day", "Est. spend", &|s| s["usd"].as_f64().unwrap_or(0.0), &|x| usd(x), Some("GitHub"));
        assert!(spend.contains(r#"<span class="uc-bar" data-ms="1000000" data-usd="$0.50"><i style="height:25.0%"></i></span><span class="uc-bar" data-ms="4600000" data-usd="$2.00"><i style="height:100.0%"></i></span><span class="uc-bar" data-ms="8200000" data-usd="$0.00"><i style="height:0.0%"></i></span>"#), "{spend}");
        assert!(spend.contains(r#"<span style="left:16.67%"><time data-ms="1000000" data-only="hm"></time></span><span style="left:50.00%"><time data-ms="4600000" data-only="hm"></time></span><span style="left:83.33%">Now</span>"#), "{spend}");
        // (Spent what GitHub would have charged: nothing below it.)
        assert!(!spend.contains("below GitHub"), "{spend}");
        let less = chart(&json!({ "steps": [{ "usd": 1.0 }], "usd": 1.0, "host_usd": 3.0 }), "week", "Est. spend", &|s| s["usd"].as_f64().unwrap_or(0.0), &|x| usd(x), Some("GitHub"));
        assert!(less.contains(r#"<span class="good-text">$2.00 below GitHub</span>"#), "{less}");
        // Jobs per step: those that ran and those that did not.
        let tiles = tiles(&u, "day", &None);
        assert!(tiles.contains(r#"data-usd="3""#) && tiles.contains(r#"data-usd="1""#) && tiles.contains(r#"data-usd="4""#), "{tiles}");
    }

    #[test]
    fn a_breakdown_row_sums_its_jobs_and_its_share_of_the_spend() {
        // At $18 an hour, AWS: two jobs, 70 s and 35 s ($0.525); Blacksmith: one of 175 s ($0.875); GitHub: one unpriced.
        // Most spent first, the unpriced last (below any spent, however little).
        let jobs = [ran(1, "aws", 100, 70, Some(18.0)), ran(2, "aws", 200, 35, Some(18.0)), ran(3, "blacksmith", 300, 175, Some(18.0)), ran(4, "github", 400, 10, None)];
        let html = breakdown(&jobs, &json!({ "since_ms": 0 }), "day", "provider");
        let rows: Vec<&str> = html.split(r#"<span class="ub-name">"#).skip(1).collect();
        assert_eq!(rows.iter().map(|r| r.split('<').next().unwrap()).collect::<Vec<_>>(), ["Blacksmith", "AWS spot", "GitHub"], "{html}");
        // (Its share of $1.40, its jobs, their machine time, their median wait, their cost.)
        assert!(rows[0].contains(r#"<i style="width:62.5%"></i></span><span class="fig">1</span><span class="fig">2.9 min</span><span class="fig">1s</span><span class="fig">$0.875</span>"#), "{}", rows[0]);
        assert!(rows[1].contains(r#"<i style="width:37.5%"></i></span><span class="fig">2</span><span class="fig">1.8 min</span><span class="fig">1s</span><span class="fig">$0.525</span>"#), "{}", rows[1]);
        assert!(rows[2].contains(r#"<i style="width:0.0%"></i></span><span class="fig">1</span><span class="fig">10s</span><span class="fig">1s</span><span class="fig">—</span>"#), "{}", rows[2]);
        // (The same whichever row comes first.)
        for first in [ran(4, "github", 400, 10, None), ran(3, "blacksmith", 300, 175, Some(18.0))] {
            let mut rest: Vec<_> = jobs.iter().filter(|j| j["job_id"] != first["job_id"]).cloned().collect();
            rest.insert(0, first);
            let html = breakdown(&rest, &json!({ "since_ms": 0 }), "day", "provider");
            assert_eq!(html.split(r#"<span class="ub-name">"#).skip(1).map(|r| r.split('<').next().unwrap()).collect::<Vec<_>>(), ["Blacksmith", "AWS spot", "GitHub"], "{html}");
        }
        // The column says what the rows are grouped by.
        assert!(breakdown(&jobs, &json!({ "since_ms": 0 }), "day", "queue").contains("<span>Queue</span><span>Share of est. spend</span>"));
    }
}
