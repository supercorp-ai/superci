//! What the app's pages say, whole, as plain data: an app that only draws (SuperCI for Windows, through its native
//! library) says what SuperCI for Linux and for Mac say, in their words.
use crate::recent::{ago, Outcome, RecentJob};
use crate::standing::{Look, Now, Tone};
use crate::{gb, since, took, Ci, Issue, Joining, Lack, Page, Resources, Room, Status};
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
    /// The jobs' image while it is being made: how far it is (0 to 1, where it says), and in words.
    pub image: Option<Making>,
    /// The room it has for jobs now, and what it takes on the disk: rows of a name and what it is.
    pub allocated: Vec<Row>,
    /// What it takes on the disk, part by part.
    pub takes: Vec<Row>,
    pub cis: Vec<CiView>,
    pub recent: Vec<RecentView>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Making { pub fraction: Option<f64>, pub words: String }

/// A CI it is in: what it goes by, its address, and whether it answers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CiView { pub title: String, pub plane: String, pub state: &'static str, pub tone: &'static str }

impl CiView {
    pub fn of(ci: &Ci) -> CiView {
        // (Paired, not connected: whether its jobs reach it is another matter, said apart.)
        let (state, tone) = if ci.answers() { ("Paired", "good") } else { ("Can't reach it", "warn") };
        CiView { title: ci.title().into(), plane: ci.plane.clone(), state, tone }
    }
}

/// A row: its title and the line under it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Row { pub title: String, pub detail: String }

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Pairing { pub code: String, pub hint: String }

/// Something to look at, or only to know (`quiet`), and what fixes it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct IssueView { pub title: String, pub detail: String, pub quiet: bool, pub fixes: Vec<Fix> }

/// A button that fixes something: the page of the app it opens, or the address of one of a dashboard's, and its words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Fix { pub page: &'static str, #[serde(skip_serializing_if = "Option::is_none")] pub url: Option<String>, pub label: String }

impl IssueView {
    /// What is left until a CI's jobs come here.
    pub fn of(l: &Lack) -> IssueView {
        let fix = l.way().map(|(label, page)| Fix { page: "", url: Some(page.into()), label: label.into() }).or_else(|| l.here().map(|(label, p)| Fix { page: page_name(p), url: None, label: label.into() }));
        IssueView { title: l.title.clone(), detail: l.detail.clone(), quiet: !l.bad(), fixes: fix.into_iter().collect() }
    }
}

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

/// The room it has for jobs now, and last what SuperCI takes on the disk and what is free there.
pub fn allocated(st: &Status) -> Vec<Row> {
    let more = |room: &Room| match (room.github_count(false), room.github_count(true)) {
        (0, 0) => "None now. A private repository's job takes 2 cores and 8 GB.".to_string(),
        (private, 0) => format!("{private} of a private repository's jobs, or none of a public one's"),
        (private, public) => format!("{private} of a private repository's jobs, or {public} of a public one's"),
    };
    let mut rows = st.room.as_ref().map(|room| vec![
        Row { title: "Room for more".into(), detail: more(room) },
        Row { title: "Left for them".into(), detail: format!("{} cores · {} GB memory", room.cpus, room.memory_mb / 1024) },
    ]).unwrap_or_default();
    let (takes, free) = (st.takes.filter(|t| t.all > 0).map(|t| format!("SuperCI takes {}", gb(t.all))), st.room.as_ref().and_then(|r| r.free_disk_gb).map(|f| format!("{f} GB free")));
    let disk: Vec<String> = takes.into_iter().chain(free).collect();
    if !disk.is_empty() { rows.push(Row { title: "Disk".into(), detail: disk.join(" · ") }) }
    rows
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
    let noted = live.and_then(|st| st.room.as_ref()).and_then(|r| r.notes.as_ref()).into_iter().flatten().map(|n| {
        let i = Issue::of(n, free);
        IssueView { title: i.title, detail: i.detail, quiet: false, fixes: i.fixes.into_iter().map(|p| Fix { page: page_name(p), url: None, label: p.fixing(COMPUTER) }).collect() }
    });
    // (First what keeps jobs from coming at all, then what is up here.)
    let issues = live.map(Status::lacks).unwrap_or_default().into_iter().map(IssueView::of).chain(noted).collect();
    let jobs = live.and_then(|st| st.running.as_ref()).into_iter().flatten().map(|j| {
        let mut sub = vec![j.making().unwrap_or_else(|| j.repo.clone().unwrap_or_default()), format!("{} CPUs · {} GB", j.cpu, j.memory_mb / 1024)];
        if let Some(ms) = j.started_ms { sub.push(format!("for {}", since(ms, s.now_ms))) }
        JobView { title: j.title.clone().unwrap_or_else(|| j.name.clone()), detail: sub.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "), steps: j.steps.as_ref().map(|p| p.display().to_string()) }
    }).collect();
    let making = live.filter(|st| st.getting_ready()).and_then(|st| st.image.as_ref()).map(|i| { let (fraction, words) = i.progress(); Making { fraction, words } });
    let allocated = live.map(allocated).unwrap_or_default();
    let takes = live.and_then(|st| st.takes.as_ref()).filter(|t| t.all > 0);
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
        no_jobs: now.no_jobs().to_string(), image: making, allocated, takes: takes.into_iter().flat_map(|t| t.parts()).map(|(title, b)| Row { title: title.into(), detail: gb(b) }).collect(),
        cis: s.status.and_then(|st| st.joins.as_ref()).into_iter().flatten().map(CiView::of).collect(), recent,
    }
}
