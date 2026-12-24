//! What the app's pages say, whole, as plain data: an app that only draws (SuperCI for Windows, through its native
//! library) says what SuperCI for Linux and for Mac say, in their words.
use crate::recent::{ago, Outcome, RecentJob};
use crate::standing::{Look, Now, Tone};
use crate::{since, took, Ci, Issue, Joining, Page, Resources, Status};
use serde::Serialize;

/// What one look at this computer gives the pages: its name and size, where it stands, what it asks of the person,
/// its jobs and what it keeps for them, and the jobs it ran.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct View {
    pub computer: String,
    /// Its size: "8 cores · 32 GB RAM".
    pub machine: String,
    pub state: String,
    pub tone: &'static str,
    /// The tray icon's look, and the jobs said beside it (none: 0).
    pub look: &'static str,
    pub count: usize,
    /// The one thing to do first: `pair`, `start`, `pause`, `resume` or `keep-running`.
    pub primary: &'static str,
    /// A join waiting: its code, and where it is approved.
    pub pairing: Option<Pairing>,
    pub issues: Vec<IssueView>,
    pub jobs: Vec<JobView>,
    /// What the jobs list says with none running.
    pub no_jobs: String,
    /// What it keeps for jobs now: rows of a name and what it is.
    pub allocated: Vec<Row>,
    pub cis: Vec<Ci>,
    pub recent: Vec<RecentView>,
}

/// A row: its title and the line under it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row { pub title: String, pub detail: String }

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pairing { pub code: String, pub hint: String }

/// Something to look at, and the pages that fix it (each its page's name and the button's words).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct IssueView { pub title: String, pub detail: String, pub fixes: Vec<Fix> }

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fix { pub page: &'static str, pub label: String }

/// A job running here: its name, the line under it, and its steps' folder (for its log as it runs).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct JobView { pub title: String, pub detail: String, pub steps: Option<String> }

/// A job it ran: its name, outcome (`passed`, `failed`, `cancelled`, `unknown`), the line under it, its log, its run's
/// page, and the size it was given.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RecentView { pub name: String, pub outcome: &'static str, pub detail: String, pub log: String, pub run: Option<String>, pub allocation: Option<String> }

/// What the app knows now, for `view`.
pub struct Seen<'a> {
    pub computer: &'a str,
    pub machine: Resources,
    pub joined: bool,
    pub joining: Option<&'a Joining>,
    pub status: Option<&'a Status>,
    pub fresh: bool,
    pub paused: bool,
    pub quitting: bool,
    pub recent: &'a [RecentJob],
    pub now_ms: u64,
}

/// A page by the name the pages go by.
pub fn page_name(p: Page) -> &'static str {
    match p { Page::ThisComputer => "this", Page::Recent => "recent", Page::Resources => "resources", Page::Images => "images", Page::Workspaces => "workspaces", Page::General => "general" }
}

/// The word for a tone.
pub fn tone_name(t: Tone) -> &'static str { match t { Tone::Neutral => "neutral", Tone::Good => "good", Tone::Warn => "warn" } }

/// The word for a look (as the icons are named: `dev.superci.SuperCI-<look>-symbolic`).
pub fn look_name(l: Look) -> &'static str {
    match l { Look::Out => "out", Look::Joining => "joining", Look::Idle => "idle", Look::Running => "running", Look::Paused => "paused", Look::Attention => "attention" }
}

/// The pages' whole say, for what the app knows now.
pub fn view(s: &Seen) -> View {
    const COMPUTER: &str = "computer";
    let now = Now { joined: s.joined, joining: s.joining.is_some(), status: s.status, fresh: s.fresh, quitting: s.quitting };
    let (state, tone) = now.state();
    let primary = match (s.joined, s.fresh) {
        (true, true) if s.quitting => "keep-running",
        (true, true) => if s.paused { "resume" } else { "pause" },
        (true, false) => "start",
        (false, _) => "pair",
    };
    let pairing = s.joining.map(|j| Pairing { code: j.code.clone().unwrap_or_else(|| "…".into()), hint: "Approve on your dashboard: Providers → Your computers, or superci hosts approve.".into() });
    let live = s.status.filter(|_| s.fresh);
    let free = live.and_then(|st| st.room.as_ref()).and_then(|r| r.free_disk_gb);
    let issues = live.and_then(|st| st.room.as_ref()).and_then(|r| r.notes.as_ref()).into_iter().flatten().map(|n| {
        let i = Issue::of(n, free);
        IssueView { title: i.title, detail: i.detail, fixes: i.fixes.into_iter().map(|p| Fix { page: page_name(p), label: p.fixing(COMPUTER) }).collect() }
    }).collect();
    let jobs = live.and_then(|st| st.running.as_ref()).into_iter().flatten().map(|j| {
        let mut sub = vec![j.making().unwrap_or_else(|| j.repo.clone().unwrap_or_default()), format!("{} CPUs · {} GB", j.cpu, j.memory_mb / 1024)];
        if let Some(ms) = j.started_ms { sub.push(format!("for {}", since(ms, s.now_ms))) }
        JobView { title: j.title.clone().unwrap_or_else(|| j.name.clone()), detail: sub.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), steps: j.steps.as_ref().map(|p| p.display().to_string()) }
    }).collect();
    let allocated = live.and_then(|st| st.room.as_ref()).map(|room| vec![
        Row { title: "Jobs now".into(), detail: format!("{} at GitHub's private size · {} at the public size", room.github_count(false), room.github_count(true)) },
        Row { title: "For jobs".into(), detail: format!("{} cores · {} GB memory{}", room.cpus, room.memory_mb / 1024, free.map(|f| format!(" · {f} GB disk free")).unwrap_or_default()) },
    ]).unwrap_or_default();
    let now_s = (s.now_ms / 1000) as i64;
    let recent = s.recent.iter().map(|j| {
        let mut sub = vec![j.result.word().to_string(), ago(now_s - j.started)];
        if let Some(t) = j.seconds { sub.push(took(t)) }
        if let Some(src) = &j.source { sub.push(src.clone()) }
        if let Some(e) = j.github_estimate() { sub.push(format!("${e:.3} on GitHub")) }
        let outcome = match j.result { Outcome::Passed => "passed", Outcome::Failed => "failed", Outcome::Cancelled => "cancelled", Outcome::Unknown => "unknown" };
        RecentView { name: j.name.clone(), outcome, detail: sub.join(" · "), log: j.log.display().to_string(), run: j.run.clone(), allocation: j.allocation.clone() }
    }).collect();
    View {
        computer: s.computer.to_string(), machine: format!("{} cores · {} GB RAM", s.machine.cpus, s.machine.memory_gb),
        state, tone: tone_name(tone), look: look_name(now.look()), count: now.count(), primary, pairing, issues, jobs,
        no_jobs: now.no_jobs().to_string(), allocated, cis: s.status.and_then(|st| st.joins.clone()).unwrap_or_default(), recent,
    }
}
