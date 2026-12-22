//! A job's log for the app's own page of it (JobLog.swift): its steps as GitHub shows them, each with how it went, how
//! long it took and its lines, read from what the host keeps (`steps.json` and `log.txt`: in a running job's folder, then
//! beside its console, `<log>.steps/`). A job kept before the host did so has its console alone.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Where a job's log is: its steps' folder, and its console once it has ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Source { pub steps: PathBuf, pub console: Option<PathBuf> }

impl Source {
    /// An ended job's, by its console (`logs/<job>.log`).
    pub fn ended(console: &Path) -> Source { Source { steps: console.with_extension("steps"), console: Some(console.into()) } }
    /// A running job's, by its steps' folder.
    pub fn running(steps: &Path) -> Source { Source { steps: steps.into(), console: None } }
}

/// One of a job's steps: its name, how it went (`success`, `failure`, `cancelled`, `skipped`, `running`, or `console`: what the
/// job's machine said), its time, and where its lines are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step { pub name: String, pub state: String, pub ms: Option<u64>, #[serde(default)] pub from: u64, #[serde(default)] pub to: u64 }

/// A line: its number in its step, its time (hh:mm:ss, when it says one), what it is (`group`, `error`, `warning`, `notice`,
/// `command`, or nothing) and its text, in pieces of one colour each.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line { pub n: usize, pub time: String, pub kind: &'static str, pub text: Vec<Piece> }

/// A piece of a line: its text, its colour (the terminal's: `red`, `green`, … or nothing) and whether it is bold.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Piece { pub text: String, pub color: &'static str, pub bold: bool }

#[derive(Deserialize)]
struct Told { steps: Vec<Step>, #[serde(default)] cut: bool }

/// A job's steps, then what its machine said; whether its lines were cut (more than the host keeps).
pub fn steps(s: &Source) -> (Vec<Step>, bool) {
    let told = std::fs::read(s.steps.join("steps.json")).ok().and_then(|b| serde_json::from_slice::<Told>(&b).ok());
    let (mut steps, cut) = told.map_or((vec![], false), |t| (t.steps, t.cut));
    if let Some(len) = s.console.as_ref().and_then(|c| std::fs::metadata(c).ok()).map(|m| m.len()) {
        steps.push(Step { name: "Machine".into(), state: "console".into(), ms: None, from: 0, to: len });
    }
    (steps, cut)
}

/// A step's lines, or those with `find` in them (its case aside): the last `most`, and how many before them are left out
/// (the file has them all).
pub fn lines(s: &Source, step: &Step, find: &str, most: usize) -> (Vec<Line>, usize) {
    use std::io::{Read, Seek, SeekFrom};
    let file = if step.state == "console" { s.console.clone().unwrap_or_default() } else { s.steps.join("log.txt") };
    let mut bytes = vec![];
    let _ = std::fs::File::open(file).and_then(|mut f| { f.seek(SeekFrom::Start(step.from))?; f.take(step.to.saturating_sub(step.from)).read_to_end(&mut bytes) });
    let text = String::from_utf8_lossy(&bytes);
    let find = find.trim().to_lowercase();
    let kept: Vec<(usize, &str)> = text.trim_start_matches('\u{feff}').lines().filter(|l| !split_time(l).1.starts_with("##[endgroup]")).enumerate()
        .filter(|(_, l)| find.is_empty() || line(0, l).text.iter().map(|p| p.text.as_str()).collect::<String>().to_lowercase().contains(&find)).collect();
    let left = kept.len().saturating_sub(most);
    (kept[left..].iter().map(|(i, l)| line(i + 1, l)).collect(), left)
}

/// A line's time, when it begins with one as GitHub's runner writes it, and the rest.
fn split_time(raw: &str) -> (&str, &str) {
    let b = raw.as_bytes();
    if b.len() > 20 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[10] == b'T' {
        if let Some((when, rest)) = raw.split_once("Z ").filter(|(w, _)| w.len() < 40 && w.is_ascii()) { return (&when[11..19], rest) }
        // (An empty line: its time alone.)
        if let Some(when) = raw.strip_suffix('Z').filter(|w| w.len() < 40 && w.is_ascii()) { return (&when[11..19], "") }
    }
    ("", raw)
}

fn line(n: usize, raw: &str) -> Line {
    const MARKS: [(&str, &str); 5] = [("##[group]", "group"), ("##[error]", "error"), ("##[warning]", "warning"), ("##[notice]", "notice"), ("[command]", "command")];
    let (time, rest) = split_time(raw);
    let (kind, rest) = MARKS.iter().find_map(|(m, k)| rest.strip_prefix(m).map(|r| (*k, r))).unwrap_or(("", rest));
    Line { n, time: time.into(), kind, text: pieces(rest) }
}

/// A line's text by its colours (SGR: bold, the terminal's eight, dim or bright); every other control left out.
fn pieces(s: &str) -> Vec<Piece> {
    const COLORS: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];
    let mut out = vec![Piece { text: String::new(), color: "", bold: false }];
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            let (mut code, mut end) = (String::new(), ' ');
            for n in chars.by_ref() { if n.is_ascii_alphabetic() { end = n; break } code.push(n) }
            if end != 'm' { continue }
            let (mut color, mut bold) = out.last().map_or(("", false), |p| (p.color, p.bold));
            let mut codes = code.split(';').map(|p| p.parse::<usize>().unwrap_or(0));
            while let Some(p) = codes.next() {
                match p {
                    0 => (color, bold) = ("", false),
                    1 => bold = true,
                    22 => bold = false,
                    30..=37 => color = COLORS[p - 30],
                    90..=97 => color = COLORS[p - 90],
                    39 => color = "",
                    // (One of 256, or its own: not the terminal's eight, so the line's own colour.)
                    38 | 48 => { let more = if codes.next() == Some(5) { 1 } else { 3 }; codes.by_ref().take(more).for_each(drop) }
                    _ => {}
                }
            }
            out.push(Piece { text: String::new(), color, bold });
        } else if c == '\t' || !c.is_control() { if let Some(p) = out.last_mut() { p.text.push(c) } }
    }
    out.retain(|p| !p.text.is_empty());
    out
}

/// A step's time as the app says it ("4 s", "1m 52s"; under a second "0.4 s"), nothing when it has none.
pub fn time(step: &Step) -> String {
    match step.ms { Some(ms) if ms < 950 => format!("{:.1}s", (ms.max(50)) as f64 / 1000.0), Some(ms) => crate::took((ms + 500) / 1000), None => String::new() }
}
