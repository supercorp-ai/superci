//! The jobs this computer ran (RecentJobs.swift): the host keeps the latest 20 VM consoles. Only a runner's
//! announcement says which job ran.
use base64::Engine;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome { Passed, Failed, Cancelled, Unknown }

impl Outcome {
    pub fn word(self) -> &'static str {
        match self { Outcome::Passed => "Passed", Outcome::Failed => "Failed", Outcome::Cancelled => "Cancelled", Outcome::Unknown => "Result unavailable" }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecentJob {
    pub log: PathBuf,
    pub name: String,
    /// When it started, in seconds since 1970 (UTC).
    pub started: i64,
    pub seconds: Option<u64>,
    pub result: Outcome,
    pub run: Option<String>,
    pub source: Option<String>,
    pub allocation: Option<String>,
    standard_private: bool,
    is_private: bool,
}

/// A line's first 20 characters, "2026-12-12 04:12:10Z", in seconds since 1970.
fn clock(line: &str) -> Option<i64> {
    let s = line.get(..20)?;
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || b[10] != b' ' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' { return None }
    let n = |r: std::ops::Range<usize>| s.get(r).filter(|d| d.bytes().all(|c| c.is_ascii_digit())).and_then(|d| d.parse::<i64>().ok());
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 { return None }
    // (Days from the civil date, Howard Hinnant's way.)
    let y = if mo <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + se)
}

fn repo_ok(r: &str) -> bool {
    let Some((owner, name)) = r.split_once('/') else { return false };
    !owner.is_empty() && !name.is_empty() && owner.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c)) && name != "." && name != ".."
}

impl RecentJob {
    /// The standard Linux arm64 list rate, before included minutes: only for a private repository's job of GitHub's
    /// private size (never guessed from a VM's size alone).
    pub fn github_estimate(&self) -> Option<f64> {
        if !(self.standard_private && self.is_private) { return None }
        Some((self.seconds? as f64 / 60.0).ceil().max(1.0) * 0.005)
    }

    pub fn parse(log: &Path, console: &str) -> Option<RecentJob> {
        let lines: Vec<&str> = console.lines().map(|l| l.trim_end_matches('\r')).collect();
        let (mut standard_private, mut allocation) = (false, None);
        if let Some(rest) = lines.first().and_then(|h| h.strip_prefix("SuperCI allocation ")) {
            let v: Vec<u64> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
            if v.len() == 3 {
                standard_private = v[0] == 2 && v[1] == 8192;
                allocation = Some(format!("{} CPUs · {} GB memory · {} GB disk limit", v[0], v[1] / 1024, v[2]));
            }
        }
        let (mut run, mut source, mut is_private) = (None, None, false);
        if let Some(marker) = lines.iter().find_map(|l| l.strip_prefix("SuperCI run ")) {
            let f: Vec<&str> = marker.split(' ').filter(|x| !x.is_empty()).collect();
            if f.len() >= 2 && repo_ok(f[0]) {
                if let Some(n) = f[1].parse::<u64>().ok().filter(|n| *n > 0) {
                    run = Some(format!("https://github.com/{}/actions/runs/{n}", f[0]));
                    source = Some(f[0].to_string());
                    is_private = f.len() == 4 && f[3] == "true";
                    if let Some(w) = f.get(2).and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()).and_then(|b| String::from_utf8(b).ok()).filter(|w| !w.is_empty()) {
                        source = Some(format!("{} · {w}", f[0]));
                    }
                }
            }
        }
        let (mut assigned, mut elapsed, mut outcome): (Option<(String, i64)>, Option<u64>, Outcome) = (None, None, Outcome::Unknown);
        for line in &lines {
            let Some(time) = clock(line) else { continue };
            let Some(message) = line.get(20..).and_then(|m| m.strip_prefix(": ")) else { continue };
            match &assigned {
                None => if let Some(t) = message.strip_prefix("Running job: ").filter(|t| !t.is_empty()) { assigned = Some((t.to_string(), time)) },
                Some((title, start)) => {
                    let Some(r) = message.strip_prefix(&format!("Job {title} completed with result: ")) else { continue };
                    if time < *start { continue }
                    elapsed = Some((time - start) as u64);
                    outcome = match r { "Succeeded" => Outcome::Passed, "Failed" => Outcome::Failed, "Canceled" | "Cancelled" => Outcome::Cancelled, _ => Outcome::Unknown };
                    break;
                }
            }
        }
        let (name, started) = assigned?;
        Some(RecentJob { log: log.to_path_buf(), name, started, seconds: elapsed, result: outcome, run, source, allocation, standard_private, is_private })
    }

    fn finished(&self) -> i64 { self.started + self.seconds.unwrap_or(0) as i64 }

    /// The one that finished last (two jobs can finish in the other order from their starts).
    pub fn last_finished(jobs: &[RecentJob]) -> Option<&RecentJob> {
        jobs.iter().filter(|j| j.result != Outcome::Unknown).max_by_key(|j| j.finished())
    }

    /// The menu's line for it: "Last job · build · Passed 3 min ago".
    pub fn menu_text(&self, now: i64) -> String {
        let short = if self.name.chars().count() > 36 { format!("{}…", self.name.chars().take(35).collect::<String>()) } else { self.name.clone() };
        format!("Last job · {short} · {} {}", self.result.word(), ago(now - self.finished()))
    }

    /// The consoles in a folder (regular `.log` files, no links; their first MB), latest start first.
    pub fn read(folder: &Path) -> Vec<RecentJob> { Logs::default().read(folder) }
}

/// The jobs' logs as last read: each one read again only once it changed (its time or size), for an app that looks
/// every two seconds at a folder of tens of logs, each up to a MB read.
#[derive(Default)]
pub struct Logs(std::collections::HashMap<std::path::PathBuf, (Option<std::time::SystemTime>, u64, Option<RecentJob>)>);

impl Logs {
    /// The jobs in `folder`'s logs (its regular `.log` files, the first MB of each), the latest started first.
    pub fn read(&mut self, folder: &Path) -> Vec<RecentJob> {
        use std::io::Read;
        let mut now = std::collections::HashMap::new();
        for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let p = e.path();
            // (Its own file's, not a link's: a link is not read.)
            let Some(m) = e.metadata().ok().filter(|m| m.file_type().is_file() && p.extension().is_some_and(|x| x == "log")) else { continue };
            let at = (m.modified().ok(), m.len());
            let job = match self.0.remove(&p) {
                Some((t, n, j)) if (t, n) == at => j,
                _ => {
                    let mut bytes = Vec::new();
                    std::fs::File::open(&p).and_then(|f| f.take(1 << 20).read_to_end(&mut bytes)).ok().and_then(|_| RecentJob::parse(&p, &String::from_utf8_lossy(&bytes)))
                }
            };
            now.insert(p, (at.0, at.1, job));
        }
        self.0 = now;
        let mut jobs: Vec<RecentJob> = self.0.values().filter_map(|(_, _, j)| j.clone()).collect();
        jobs.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| a.log.cmp(&b.log)));
        jobs
    }
}

/// How long ago, said short: "now", "3 min ago", "2 hr ago", "4 days ago".
pub fn ago(seconds: i64) -> String {
    let s = seconds.max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86399 => format!("{} hr ago", s / 3600),
        _ => { let d = s / 86400; if d == 1 { "yesterday".into() } else { format!("{d} days ago") } }
    }
}
