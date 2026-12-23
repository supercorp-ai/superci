//! What an image has the machine start by itself: a database a line installed runs in a line's shell, in the machines
//! the image is started on later, and from the job's first step, as on a machine of GitHub's. (With systemd alone: a
//! container starts nothing by itself, and macOS starts all of it before anybody is signed in.)
use std::process::{Command, Stdio};

fn asked(what: &str, args: &[&str]) -> Option<String> {
    if !cfg!(target_os = "linux") { return None }
    let o = Command::new(what).args(args).stdin(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// What the machine starts at each start of it, as its lines are now.
pub fn wanted() -> Vec<String> { asked("systemctl", &["list-dependencies", "--plain", "--no-pager", "default.target"]).map(|t| units(&t)).unwrap_or_default() }

fn units(tree: &str) -> Vec<String> {
    tree.lines().filter_map(|l| l.split_whitespace().last()).filter(|u| [".service", ".socket", ".timer", ".path"].iter().any(|k| u.ends_with(k))).map(str::to_string).collect()
}

/// `starts` after a line: with what is wanted since, without what is no longer.
pub fn since(starts: &mut Vec<String>, before: &[String], now: &[String]) {
    starts.retain(|u| now.contains(u));
    for u in now { if !before.contains(u) && !starts.contains(u) { starts.push(u.clone()) } }
}

/// Starts these, those that do not run yet, and waits till they do: half a minute at most, as a job goes on without one
/// that cannot start, and says so itself. What did not come up is said.
pub fn up(units: &[String]) -> Option<String> {
    if units.is_empty() || !cfg!(target_os = "linux") { return None }
    let of = |first: &[&str]| first.iter().map(|s| s.to_string()).chain(units.iter().cloned()).collect::<Vec<_>>();
    let args = of(&["30", "systemctl", "start"]);
    asked("timeout", &args.iter().map(String::as_str).collect::<Vec<_>>());
    let down: Vec<&str> = units.iter().map(String::as_str).filter(|u| asked("systemctl", &["is-failed", u]).is_some()).collect();
    (!down.is_empty()).then(|| format!("{} did not start on this machine", down.join(", ")))
}

/// Waits, a quarter of a minute at most, till none of these is on its way up any more.
pub fn settled(units: &[&str]) {
    let began = std::time::Instant::now();
    let on_its_way = || Command::new("systemctl").arg("is-active").args(units).stdin(Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).lines().any(|l| l == "activating"));
    while cfg!(target_os = "linux") && began.elapsed().as_secs() < 15 && on_its_way() { std::thread::sleep(std::time::Duration::from_millis(100)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_line_has_the_machine_start_is_known_after_it() {
        let v = |u: &[&str]| u.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let before = units("default.target\n  udisks2.service\n  multi-user.target\n    cron.service\n    docker.service\n");
        assert_eq!(before, ["udisks2.service", "cron.service", "docker.service"]);
        let mut starts = v(&[]);
        let now = [before.clone(), v(&["redis-server.service"])].concat();
        since(&mut starts, &before, &now);
        since(&mut starts, &now, &now);
        assert_eq!(starts, ["redis-server.service"]);
        // (Turned off by a later line.)
        since(&mut starts, &now, &before);
        assert!(starts.is_empty() && up(&starts).is_none());
        settled(&[]);
    }
}
