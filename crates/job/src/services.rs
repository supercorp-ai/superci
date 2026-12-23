//! What an image has the machine start by itself: a database a line installed runs in a line's shell, in the machines
//! the image is started on later, and from the job's first step, as on a machine of GitHub's. (By systemd; in a container,
//! which has none, by the scripts a package brings for that. macOS starts all of it before anybody is signed in.)
use std::path::Path;
use std::process::{Command, Stdio};

fn asked(what: &str, args: &[&str]) -> Option<String> {
    if !cfg!(target_os = "linux") { return None }
    let o = Command::new(what).args(args).stdin(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Whether nothing starts services here: a container.
fn bare() -> bool { cfg!(target_os = "linux") && !Path::new("/run/systemd/system").is_dir() }

/// What the machine starts at each start of it, as its lines are now.
pub fn wanted() -> Vec<String> {
    if bare() { return linked(Path::new("/etc/systemd/system")) }
    asked("systemctl", &["list-dependencies", "--plain", "--no-pager", "default.target"]).map(|t| units(&t)).unwrap_or_default()
}

/// The services a machine with systemd would start, read from where installing one says so.
fn linked(at: &Path) -> Vec<String> {
    let names = |d: &str| std::fs::read_dir(at.join(d)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();
    let mut all: Vec<String> = ["multi-user.target.wants", "default.target.wants", "graphical.target.wants"].iter().flat_map(|d| names(d)).filter(|n| n.ends_with(".service")).collect();
    all.sort();
    all.dedup();
    all
}

/// Starts these in a container: each by its own script, which most packages of a service bring.
fn up_bare(units: &[String]) -> Option<String> {
    let (mut down, mut without) = (vec![], vec![]);
    for unit in units {
        let name = unit.trim_end_matches(".service");
        if !Path::new("/etc/init.d").join(name).exists() { without.push(name) }
        else if asked("timeout", &["30", "service", name, "start"]).is_none() { down.push(name) }
    }
    let said = [(down, "did not start in this container"), (without, "can be started by a machine alone, not in a container: start it in a step, or have the job run on a machine")];
    let said: Vec<String> = said.iter().filter(|(names, _)| !names.is_empty()).map(|(names, why)| format!("{} {why}", names.join(", "))).collect();
    (!said.is_empty()).then(|| said.join("; "))
}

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
    if bare() { return up_bare(units) }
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
    while cfg!(target_os = "linux") && !bare() && began.elapsed().as_secs() < 15 && on_its_way() { std::thread::sleep(std::time::Duration::from_millis(100)) }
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

    #[test]
    fn a_containers_services_are_read_from_where_they_are_turned_on() {
        let d = std::env::temp_dir().join(format!("superci-units-{}", std::process::id()));
        std::fs::create_dir_all(d.join("multi-user.target.wants")).unwrap();
        std::fs::create_dir_all(d.join("default.target.wants")).unwrap();
        for n in ["multi-user.target.wants/redis-server.service", "multi-user.target.wants/docker.socket", "default.target.wants/redis-server.service", "default.target.wants/api.service"] { std::fs::write(d.join(n), "").unwrap() }
        assert_eq!(linked(&d), ["api.service", "redis-server.service"]);
        std::fs::remove_dir_all(&d).unwrap();
        assert!(linked(&d).is_empty());
        let said = up_bare(&["superci-none.service".into()]).unwrap();
        assert!(said.starts_with("superci-none can be started by a machine alone"), "{said}");
        assert_eq!(up_bare(&[]), None);
    }
}
