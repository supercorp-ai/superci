//! A job's log by its steps, kept on this computer for its app: GitHub's runner writes the whole job's lines (its
//! secrets masked) to a page under `_diag/pages`, and what its steps are and how each went to a log of its own
//! (`_diag/Worker_*.log`). The job's VM hands both on as they grow (`watched`) to its cache node (`/steps/…`), which keeps
//! them in the job's folder (`steps/`): the lines as they came (`log.txt`), and where each step's are in them with its
//! name, state and time (`steps.json`). They stay on this computer: the app reads them there, as the job runs and after.
use crate::faults::Step;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;

/// A job's lines kept, at most, all its pages together (more are left out, and said so in `steps.json`), and its runner's
/// own log's.
const MOST: u64 = 100 << 20;
/// The most steps told (GitHub's own jobs have a thousand at most).
const STEPS: usize = 1000;
/// What the ended jobs' lines take together, at most: the oldest's go first.
pub const KEPT: u64 = 500 << 20;

/// What a VM adds before its job's script (`runner`: the runner's folder there): once a second, the job's page held by a
/// second name (the runner deletes a page once GitHub has it), and what it and the runner's own log grew by sent on; and
/// the rest as the script ends the VM. A failure here is no matter of the job's.
const WATCH: &str = r#"superci_steps() {
  local d=RUNNER/_diag w j f n s p
  w=$(ls "$d"/Worker_*.log 2>/dev/null | head -1); [ -n "$w" ] || return 0
  j=$(cat "$d/superci/job" 2>/dev/null) || { j=$(grep -m1 -oE '"jobId": "[0-9a-f-]+"' "$w" | cut -d'"' -f4); [ -n "$j" ] || return 0; mkdir -p -m 700 "$d/superci" && echo "$j" >"$d/superci/job"; }
  for f in "$d"/pages/*_"$j"_*.log; do n=${f##*_}; [ ! -f "$f" ] || [ -e "$d/superci/$n" ] || ln "$f" "$d/superci/$n"; done
  for f in "$d"/superci/*.log "$w"; do
    [ -f "$f" ] || continue
    n=${f##*/}; [ "$f" != "$w" ] || n=worker.log
    s=$(($(wc -c <"$f"))); p=$(($(cat "$d/superci/$n.at" 2>/dev/null)))
    [ "$s" -gt "$p" ] || continue
    tail -c +$((p + 1)) "$f" | head -c $((s - p)) | curl -sf -m 10 --data-binary @- "NODE/steps/$n?at=$p" && echo "$s" >"$d/superci/$n.at"
  done
}
( while :; do superci_steps; sleep 1; done ) </dev/null >/dev/null 2>&1 &
superci_watch=$!
ENDS() { kill $superci_watch; superci_steps; command ENDS "$@"; } 2>/dev/null
"#;

/// A job's script with its steps' lines sent to its cache node as they are written (see `WATCH`).
pub fn watched(script: &str, macos: bool) -> String {
    let (runner, ends) = if macos { ("/Users/runner/actions-runner", "shutdown") } else { ("/home/runner", "poweroff") };
    let watch = WATCH.replace("RUNNER", runner).replace("ENDS", ends).replace("NODE", &format!("http://169.254.169.254:{}", crate::cache::PORT));
    // (After the line that says what runs it.)
    match script.split_once('\n') {
        Some((first, rest)) if first.starts_with("#!") => format!("{first}\n{watch}{rest}"),
        _ => format!("{watch}{script}"),
    }
}

/// What a job's VM said its file `name` grew by, from byte `at`: `worker.log`, or a page of the job's lines by its number
/// (`1.log`, then `2.log` once the first is full). Kept in `dir`, and its steps told again when their log grew.
pub fn take(dir: &Path, name: &str, at: u64, sent: &[u8]) -> std::io::Result<bool> {
    let page = name.strip_suffix(".log").and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..1000).contains(n));
    if page.is_none() && name != "worker.log" { return Ok(false) }
    std::fs::create_dir_all(dir).step()?;
    let file = dir.join(name);
    let len = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let have = len(&file);
    // (A page's room is what the pages before and after it left.)
    let others = if page.is_some() { std::fs::read_dir(dir).step()?.flatten().map(|e| e.path()).filter(|p| *p != file && p.file_stem().is_some_and(|s| s.to_string_lossy().parse::<u32>().is_ok())).map(|p| len(&p)).sum() } else { 0 };
    // (What came before is not taken twice; past the most, or after a gap, nothing is: the VM goes on all the same.)
    let new = sent.get(have.saturating_sub(at) as usize..).unwrap_or_default();
    if at <= have && others + have + (new.len() as u64) <= MOST { std::fs::OpenOptions::new().create(true).append(true).open(&file).and_then(|mut f| f.write_all(new)).step()?; }
    // (A long log less often, as it is written whole: a second for each 2 MB of it.)
    let told = std::fs::metadata(dir.join("log.txt")).and_then(|m| m.modified().map(|t| (m.len(), t.elapsed().unwrap_or_default())));
    if name == "worker.log" && told.map_or(true, |(len, ago)| ago.as_secs() >= len / (2 << 20)) { tell(dir, false).step()?; }
    Ok(true)
}

/// Writes `log.txt` (the pages as one) and `steps.json` for what `dir` has now. (`over`: its job has ended, so a step still
/// running then was cut short.)
fn tell(dir: &Path, over: bool) -> std::io::Result<()> {
    let log: Vec<u8> = (1..).map_while(|n| std::fs::read(dir.join(format!("{n}.log"))).ok()).take(1000).flatten().take(MOST as usize).collect();
    let mut steps = steps(&String::from_utf8_lossy(&std::fs::read(dir.join("worker.log"))?), &log);
    if over { steps.iter_mut().filter(|s| s["state"] == "running").for_each(|s| s["state"] = json!("cancelled")) }
    let said = json!({ "steps": steps, "cut": log.len() as u64 >= MOST });
    // (Each whole or not at all: the app reads them meanwhile. The lines first: `steps.json` says where in them.)
    for (name, bytes) in [("log.txt", log), ("steps.json", said.to_string().into_bytes())] {
        let part = dir.join(format!("{name}.part"));
        std::fs::write(&part, bytes).and_then(|()| std::fs::rename(&part, dir.join(name))).step()?;
    }
    Ok(())
}

/// An ended job's steps kept beside its console (`<log>.steps/`: `log.txt` and `steps.json` alone), the oldest jobs' gone
/// past `most` bytes together.
pub fn keep(dir: &Path, logs: &Path, name: &str, most: u64) {
    let to = logs.join(format!("{name}.steps"));
    if tell(dir, true).is_ok() && std::fs::create_dir_all(&to).is_ok() {
        for f in ["log.txt", "steps.json"] { let _ = std::fs::copy(dir.join(f), to.join(f)); }
    }
    let mut kept: Vec<_> = std::fs::read_dir(logs).into_iter().flatten().flatten().map(|e| e.path().join("log.txt"))
        .filter_map(|p| p.metadata().and_then(|m| m.modified().map(|t| (t, m.len()))).ok().map(|(t, len)| (t, len, p))).collect();
    kept.sort_by_key(|k| std::cmp::Reverse(k.0));
    let mut all = 0;
    for (_, len, p) in kept { all += len; if all > most { let _ = std::fs::remove_dir_all(p.parent().unwrap_or(&p)); } }
}

/// A step as the runner's own log tells it: when it came to it, and how it went once it has.
#[derive(Default)]
struct Told { name: String, start: u64, finish: Option<u64>, state: Option<&'static str>, ran: bool }

/// Each step in the runner's own log, in their order.
fn told(worker: &str) -> Vec<Told> {
    let mut all: Vec<Told> = vec![];
    let mut lines = worker.lines();
    while let Some(l) = lines.next().filter(|_| all.len() < STEPS) {
        // (`[2026-12-22 16:12:05Z INFO StepsRunner] Processing step: DisplayName='Run make'`)
        let Some((when, said)) = l.strip_prefix('[').and_then(|l| l.split_once("] ")) else { continue };
        let at = || ms(&when.get(..19).unwrap_or_default().replacen(' ', "T", 1));
        if let Some(name) = said.strip_prefix("Processing step: DisplayName='") {
            let Some(start) = at() else { continue };
            // (One whose end was not told ended when the next began, unless it runs beside it.)
            all.push(Told { name: name.trim_end_matches('\'').to_string(), start, ran: true, ..Told::default() });
        } else if let (Some(last), "Skipping step due to condition evaluation.") = (all.last_mut(), said) {
            (last.ran, last.state, last.finish) = (false, Some("skipped"), Some(last.start));
        } else if said.starts_with("Publish step telemetry for current step {") {
            let text: String = std::iter::once("{").chain(lines.by_ref().take_while(|l| !l.starts_with('}'))).chain(["}"]).collect::<Vec<_>>().join("\n");
            let Ok(t) = serde_json::from_str::<Value>(&text) else { continue };
            let (Some(start), finish) = (t["startTime"].as_str().and_then(ms), t["finishTime"].as_str().and_then(ms)) else { continue };
            // (Which it is: the one begun nearest to it, as steps can run side by side.)
            let step = all.iter_mut().filter(|s| s.ran && s.finish.is_none()).min_by_key(|s| (start / 1000).abs_diff(s.start / 1000));
            if let Some(s) = step { (s.start, s.finish, s.state) = (start, finish.or(Some(start)), Some(state(t["result"].as_str().unwrap_or_default()))) }
        }
    }
    all
}

fn state(result: &str) -> &'static str {
    match result.to_ascii_lowercase().as_str() { "failed" => "failure", "canceled" | "cancelled" => "cancelled", "skipped" => "skipped", _ => "success" }
}

/// A job's steps, each with its name, state, time, and which bytes of `log` are its lines: `Set up job` before the
/// first, the runner's own; `Complete job` after the last.
fn steps(worker: &str, log: &[u8]) -> Vec<Value> {
    let told = told(worker);
    let over = worker.lines().any(|l| l.contains("] Job result after all job steps finish: "));
    let mut out: Vec<(String, &str, Option<u64>, u64, u64)> = vec![("Set up job".into(), if told.is_empty() && !over { "running" } else { "success" }, None, 0, 0)];
    out.extend(told.iter().map(|s| (s.name.clone(), s.state.unwrap_or(if over { "success" } else { "running" }), s.finish.map(|f| f.saturating_sub(s.start)), 0, 0)));
    out.push(("Complete job".into(), "success", None, 0, 0));
    let (mut at, mut step, mut first, mut last) = (0u64, 0usize, None, None);
    let ended = told.iter().all(|s| s.finish.is_some()).then(|| told.iter().filter_map(|s| s.finish).max()).flatten();
    for line in log.split_inclusive(|b| *b == b'\n') {
        // (Its time: `2026-12-22T16:12:05.7963687Z `. A line with none is the one before's.)
        let when = std::str::from_utf8(line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line).get(..28).unwrap_or_default()).ok().and_then(ms);
        if let Some(t) = when {
            let is = if ended.is_some_and(|e| t > e) { told.len() + 1 } else { told.iter().rposition(|s| s.ran && s.start <= t).map_or(0, |i| i + 1) };
            if is > step { step = is; out[step].3 = at; }
            (first, last) = (first.or(Some(t)), Some(t));
        }
        at += line.len() as u64;
        out[step].4 = at;
    }
    if let (Some(f), Some(s)) = (first, told.first()) { out[0].2 = Some(s.start.saturating_sub(f)) }
    if let (Some(e), Some(l)) = (ended, last) { out[told.len() + 1].2 = Some(l.saturating_sub(e)) }
    // (The last only once it has said something: till then the job is not at it.)
    if out[told.len() + 1].4 == 0 { out.pop(); }
    out.into_iter().map(|(name, state, ms, from, to)| json!({ "name": name, "state": state, "ms": ms, "from": from, "to": to })).collect()
}

/// A time the runner writes (`2026-12-22T16:12:05.7963687Z`, its fraction of any length or none), in ms since 1970.
fn ms(t: &str) -> Option<u64> {
    let b = t.as_bytes();
    if b.len() < 19 || !t.is_ascii() || [b[4], b[7], b[10], b[13], b[16]] != *b"--T::" { return None }
    let parts: Vec<i64> = [0..4, 5..7, 8..10, 11..13, 14..16, 17..19].into_iter().filter_map(|r| t[r].parse().ok()).collect();
    let [y, mo, d, h, mi, s] = parts[..] else { return None };
    // Days from the civil date (Howard Hinnant's algorithm).
    let (y, m) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + d - 1 - 719_468;
    let part: String = t[19..].strip_prefix('.').unwrap_or_default().chars().take_while(char::is_ascii_digit).chain("000".chars()).take(3).collect();
    u64::try_from((days * 86_400 + h * 3600 + mi * 60 + s) * 1000 + part.parse::<i64>().unwrap_or(0)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKER: &str = include_str!("../tests/fixtures/steps/worker.log");
    const LOG: &str = include_str!("../tests/fixtures/steps/log.txt");

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("superci-steps-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    fn json_of(dir: &Path) -> Value { serde_json::from_slice(&std::fs::read(dir.join("steps.json")).unwrap()).unwrap() }
    /// Each step's name, state and time, and its first and last lines without their times.
    fn told_of(dir: &Path) -> Vec<(String, String, Option<u64>, String, String)> {
        let log = std::fs::read(dir.join("log.txt")).unwrap();
        json_of(dir)["steps"].as_array().unwrap().iter().map(|s| {
            let lines = String::from_utf8(log[s["from"].as_u64().unwrap() as usize..s["to"].as_u64().unwrap() as usize].to_vec()).unwrap();
            let line = |l: Option<&str>| l.map_or(String::new(), |l| l.split_once("Z ").map_or(l, |(_, r)| r).to_string());
            (s["name"].as_str().unwrap().into(), s["state"].as_str().unwrap().into(), s["ms"].as_u64(), line(lines.lines().next()), line(lines.lines().last()))
        }).collect()
    }

    /// A real job's files (GitHub's runner 2.339.1, in a VM of this program), as they came.
    #[test]
    fn a_jobs_steps_are_told_with_their_results_times_and_lines() {
        let dir = temp("whole");
        assert!(take(&dir, "1.log", 0, LOG.as_bytes()).unwrap() && take(&dir, "worker.log", 0, WORKER.as_bytes()).unwrap());
        let all = told_of(&dir);
        let said: Vec<(&str, &str)> = all.iter().map(|s| (s.0.as_str(), s.1.as_str())).collect();
        assert_eq!(said, [("Set up job", "success"), ("Run actions/checkout@v4", "success"), ("Run actions/setup-node@v4", "success"), ("Run npm --version", "success"), ("Colours and groups", "success"),
            ("Allowed to fail", "success"), ("Only on main", "skipped"), ("Slow tests", "success"), ("Check", "failure"), ("Run echo not run", "skipped"),
            ("Post Run actions/setup-node@v4", "skipped"), ("Post Run actions/checkout@v4", "success"), ("Complete job", "success")]);
        assert_eq!((all[0].3.as_str(), all[0].4.as_str()), ("Current runner version: '2.339.1'", "Complete job name: test (1)"));
        assert_eq!((all[1].3.as_str(), all[7].2), ("##[group]Run actions/checkout@v4", Some(11055)));
        assert_eq!((all[8].3.as_str(), all[8].4.as_str()), ("##[group]Run echo \"expected 3, got 4\"; exit 1", "##[error]Process completed with exit code 1."));
        assert_eq!((all[6].3.as_str(), all[6].2, all[12].3.as_str()), ("", Some(0), "Cleaning up orphan processes"));
        assert_eq!(json_of(&dir)["cut"], false);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_running_jobs_steps_grow_piece_by_piece_and_one_cut_short_is_cancelled() {
        let dir = temp("live");
        // Its runner only starting: the job being set up.
        let begun = WORKER.find("[2026-12-22 16:20:11Z").unwrap_or(0);
        take(&dir, "worker.log", 0, &WORKER.as_bytes()[..begun]).unwrap();
        assert_eq!(told_of(&dir).iter().map(|s| (s.0.as_str(), s.1.as_str())).collect::<Vec<_>>(), [("Set up job", "running")]);
        // In its slow step: it runs, with the lines so far, and nothing after it.
        let (w, l) = (WORKER.find("DisplayName='Slow tests'").unwrap() + "DisplayName='Slow tests'\n".len(), LOG.find("slow test number 3").unwrap());
        take(&dir, "1.log", 0, &LOG.as_bytes()[..l]).unwrap();
        take(&dir, "worker.log", begun as u64, &WORKER.as_bytes()[begun..w]).unwrap();
        let now = told_of(&dir);
        assert_eq!(now.last().map(|s| (s.0.as_str(), s.1.as_str(), s.2)), Some(("Slow tests", "running", None)));
        // Sent again from an earlier byte: only what is new is taken. After a gap: nothing.
        take(&dir, "1.log", 10, &LOG.as_bytes()[10..l + 5]).unwrap();
        take(&dir, "1.log", l as u64 + 900, b"later").unwrap();
        assert_eq!(std::fs::read(dir.join("1.log")).unwrap(), &LOG.as_bytes()[..l + 5]);
        // Its VM ended there: kept beside its console, that step cancelled.
        let logs = temp("live-logs");
        keep(&dir, &logs, "job", KEPT);
        assert_eq!(told_of(&logs.join("job.steps")).last().map(|s| s.1.clone()), Some("cancelled".into()));
        // (Without what the runner logged itself.)
        assert_eq!(std::fs::read_dir(logs.join("job.steps")).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
        std::fs::remove_dir_all(logs).unwrap();
    }

    #[test]
    fn only_the_runners_own_files_are_taken_and_no_more_than_the_most() {
        let dir = temp("most");
        for name in ["../1.log", "0.log", "1000.log", "steps.json", "x.log", "1"] { assert!(!take(&dir, name, 0, b"x").unwrap(), "{name}") }
        assert!(!dir.exists());
        // Its pages one after the other, in their order; past the most together, no more, and said so.
        take(&dir, "2.log", 0, b"2026-12-22T16:20:12.1Z second\n").unwrap();
        take(&dir, "1.log", 0, b"2026-12-22T16:20:11.1Z first\n").unwrap();
        take(&dir, "worker.log", 0, b"[2026-12-22 16:20:10Z INFO JobRunner] Job result after all job steps finish: Succeeded\n").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("log.txt")).unwrap(), "2026-12-22T16:20:11.1Z first\n2026-12-22T16:20:12.1Z second\n");
        assert_eq!(told_of(&dir).iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["success"]);
        std::fs::File::create(dir.join("3.log")).unwrap().set_len(MOST - 59).unwrap();
        take(&dir, "2.log", 30, b"more").unwrap();
        assert_eq!(std::fs::metadata(dir.join("2.log")).unwrap().len(), 30);
        // (A log so long is not written again at once.)
        tell(&dir, false).unwrap();
        assert_eq!(json_of(&dir)["cut"], true);
        let was = std::fs::metadata(dir.join("log.txt")).unwrap().modified().unwrap();
        take(&dir, "worker.log", 87, b"more\n").unwrap();
        assert_eq!(std::fs::metadata(dir.join("log.txt")).unwrap().modified().unwrap(), was);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A time the runner writes, as the milliseconds it is: across a day, a month and a leap year.
    #[test]
    fn a_time_the_runner_writes_is_that_moment() {
        assert_eq!([ms("2026-12-22T16:12:05.7963687Z"), ms("2026-12-22T16:12:05Z"), ms("2028-02-29T23:59:58.9Z")], [Some(1_797_955_925_796), Some(1_797_955_925_000), Some(1_835_481_598_900)]);
    }

    /// Two steps side by side: the one whose end is told first is the one begun when that says, not the last begun. A
    /// line of the very moment the last step ended is that step's; `Complete job` begins after it.
    #[test]
    fn a_steps_end_is_its_own_and_the_last_lines_go_to_the_step_they_were_in() {
        let worker = "[2026-12-22 16:20:10Z INFO] Processing step: DisplayName='a'\n[2026-12-22 16:20:12Z INFO] Processing step: DisplayName='b'\n\
            [2026-12-22 16:20:13Z INFO] Publish step telemetry for current step {\n\"startTime\": \"2026-12-22T16:20:10Z\", \"finishTime\": \"2026-12-22T16:20:13Z\", \"result\": \"failed\"\n}.\n\
            [2026-12-22 16:20:14Z INFO] Publish step telemetry for current step {\n\"startTime\": \"2026-12-22T16:20:12Z\", \"finishTime\": \"2026-12-22T16:20:14Z\"\n}.\n";
        assert_eq!(told(worker).into_iter().map(|t| (t.name, t.state, t.finish.map(|f| f - t.start))).collect::<Vec<_>>(), [("a".to_string(), Some("failure"), Some(3000)), ("b".to_string(), Some("success"), Some(2000))]);
        let log = "2026-12-22T16:20:12.0000000Z b's\n2026-12-22T16:20:14.0000000Z b's last\n2026-12-22T16:20:14.5000000Z after\n";
        let after = log.find("2026-12-22T16:20:14.5").unwrap();
        let all = steps(worker, log.as_bytes());
        let of = |i: usize| (all[i]["name"].as_str().unwrap(), &log[all[i]["from"].as_u64().unwrap() as usize..all[i]["to"].as_u64().unwrap() as usize], all[i]["ms"].as_u64());
        assert_eq!((all.len(), of(2), of(3)), (4, ("b", &log[..after], Some(2000)), ("Complete job", &log[after..], Some(500))));
    }

    /// The pages' room together: a page is counted once, with what it has already.
    #[test]
    fn a_page_counts_once_in_the_room_all_have_and_its_own_length_counts() {
        let dir = temp("room");
        take(&dir, "1.log", 0, b"x").unwrap();
        let page = |len: u64| std::fs::OpenOptions::new().write(true).open(dir.join("1.log")).unwrap().set_len(len).unwrap();
        let len = || std::fs::metadata(dir.join("1.log")).unwrap().len();
        page(MOST / 2 + 10);
        take(&dir, "1.log", MOST / 2 + 10, b"more").unwrap();
        assert_eq!(len(), MOST / 2 + 14);
        page(MOST - 2);
        take(&dir, "1.log", MOST - 2, b"more").unwrap();
        assert_eq!(len(), MOST - 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_short_log_is_told_again_each_time_the_runners_own_grows() {
        let dir = temp("again");
        let line = |name: &str| format!("[2026-12-22 16:20:10Z INFO] Processing step: DisplayName='{name}'\n");
        take(&dir, "1.log", 0, b"2026-12-22T16:20:10.1000000Z a line\n").unwrap();
        take(&dir, "worker.log", 0, line("a").as_bytes()).unwrap();
        take(&dir, "worker.log", line("a").len() as u64, line("b").as_bytes()).unwrap();
        assert_eq!(json_of(&dir)["steps"].as_array().unwrap().last().unwrap()["name"], "b");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_oldest_jobs_lines_go_first_past_the_most_kept() {
        let logs = temp("kept");
        for (i, name) in ["old", "mid", "new"].into_iter().enumerate() {
            std::fs::create_dir_all(logs.join(format!("{name}.steps"))).unwrap();
            let f = std::fs::File::create(logs.join(format!("{name}.steps/log.txt"))).unwrap();
            f.set_len(10).unwrap();
            f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(100 - i as u64)).unwrap();
        }
        // (Nowhere to keep them: the job's are left where they are.)
        let (job, file) = (temp("kept-job"), logs.join("file"));
        take(&job, "worker.log", 0, b"x").unwrap();
        std::fs::write(&file, "").unwrap();
        keep(&job, &file, "job", KEPT);
        assert!(file.is_file() && job.join("steps.json").exists());
        std::fs::remove_dir_all(job).unwrap();
        // (A job that kept no steps: none made for it.)
        keep(&logs.join("none"), &logs, "none", 20);
        assert!(!logs.join("none.steps").exists() && !logs.join("old.steps").exists() && logs.join("mid.steps").exists() && logs.join("new.steps").exists());
        std::fs::remove_dir_all(logs).unwrap();
    }

    #[test]
    fn what_a_runner_logs_unlike_its_own_is_passed_over() {
        let worker = "no time\n[] \n[bad INFO] Processing step: DisplayName='x'\n[2026-12-22 16:20:10Z INFO] Skipping step due to condition evaluation.\n\
            [2026-12-22 16:20:10Z INFO] Processing step: DisplayName='a'\n[2026-12-22 16:20:11Z INFO] Publish step telemetry for current step {\nnot json\n}.\n\
            [2026-12-22 16:20:11Z INFO] Publish step telemetry for current step {\n\"result\": \"failed\"\n}.\n\
            [2026-12-22 16:20:12Z INFO] Processing step: DisplayName='b'\n[2026-12-22 16:20:12Z INFO] Publish step telemetry for current step {\n\"startTime\": \"2026-12-22T16:20:12Z\", \"result\": \"canceled\"\n}.\n\
            [2026-12-22 16:20:13Z INFO] Publish step telemetry for current step {\n\"startTime\": \"2026-12-22T16:20:10Z\", \"finishTime\": \"2026-12-22T16:20:13.5Z\"\n}.\n\
            [2026-12-22 16:20:13Z INFO] Publish step telemetry for current step {\n\"startTime\": \"2026-12-22T16:20:10Z\"\n}.\n";
        let said: Vec<_> = told(worker).into_iter().map(|t| (t.name, t.state, t.finish.map(|f| f - t.start))).collect();
        assert_eq!(said, [("a".to_string(), Some("success"), Some(3500)), ("b".to_string(), Some("cancelled"), Some(0))]);
        assert_eq!(told(&"[2026-12-22 16:20:10Z INFO] Processing step: DisplayName='a'\n".repeat(STEPS + 5)).len(), STEPS);
        assert_eq!((state("Skipped"), state("cancelled"), state("")), ("skipped", "cancelled", "success"));
        // A line that says no time is the one before's.
        assert_eq!(steps("", b"no time\n2026-12-22T16:20:10Z x\nmore\n")[0]["to"], 36);
        for (t, at) in [("1970-01-01T00:00:01.5Z", Some(1500)), ("2026-01-31T00:00:00Z", Some(1_769_817_600_000)), ("1969-12-31T00:00:00Z", None), ("2026-12-22 16:20:10", None), ("2026-12-22T16:20:1xZ", None), ("2026", None), ("2026-12-22T16:20:1é", None)] { assert_eq!(ms(t), at, "{t}") }
    }

    #[test]
    fn a_jobs_script_sends_them_on_after_the_line_that_says_what_runs_it() {
        let linux = watched("#!/bin/bash\necho hi\npoweroff\n", false);
        assert!(linux.starts_with("#!/bin/bash\nsuperci_steps() {\n  local d=/home/runner/_diag ") && linux.ends_with("echo hi\npoweroff\n") && linux.contains("http://169.254.169.254:82/steps/") && linux.contains("\npoweroff() { "));
        let mac = watched("true", true);
        // (Its first line, when that says nothing of what runs it, after them.)
        assert!(watched("true\nfalse", false).ends_with("\ntrue\nfalse"));
        assert!(mac.starts_with("superci_steps() {\n  local d=/Users/runner/actions-runner/_diag ") && mac.ends_with("\ntrue") && mac.contains("\nshutdown() { "));
    }
}
