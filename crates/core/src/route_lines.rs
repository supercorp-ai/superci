//! Each job's `runs-on` line routed through SuperCI, job by job: a fork's pull request runs on GitHub's own runner
//! (SuperCI's machines never run a fork's code), every other job carries SuperCI's label and is placed by the control
//! plane when it is queued (on a machine of its own, or carried to a runner service's: see `label_rows::carry`):
//!
//! `runs-on: ${{ github.event.pull_request.head.repo.fork && 'ubuntu-latest' || 'superci/cpu=8' }}`
//!
//! Only the line itself is changed in a workflow file: its comments, quoting elsewhere and layout stay as written.

use crate::spec::Spec;

/// What starts and ends a routed line, around the fork's label and SuperCI's.
const FORK: &str = "${{ github.event.pull_request.head.repo.fork && '";
const OR: &str = "' || '";
const END: &str = "' }}";

/// A job's line: GitHub's `fork` label for a fork's pull request, else SuperCI's `label`.
pub fn line(fork: &str, label: &str) -> String { format!("{FORK}{fork}{OR}{label}{END}") }

/// A routed line's fork label and SuperCI label, if it is one.
pub fn routed(value: &str) -> Option<(String, String)> {
    let (fork, label) = value.trim().strip_prefix(FORK)?.strip_suffix(END)?.split_once(OR)?;
    (!fork.contains('\'') && !label.contains('\'')).then(|| (fork.to_string(), label.to_string()))
}

/// A line an earlier SuperCI wrote, reading the `SUPERCI` variable (`${{ fromJSON(vars.SUPERCI || '{}')['KEY'] ||
/// 'FALLBACK' }}`): its key and fallback, to be written again as a routed line.
fn read_variable(value: &str) -> Option<(String, String)> {
    let (key, fallback) = value.trim().strip_prefix("${{ fromJSON(vars.SUPERCI || '{}')['")?.strip_suffix(END)?.split_once("'] || '")?;
    (!key.contains('\'') && !fallback.contains('\'')).then(|| (key.to_string(), fallback.to_string()))
}

/// GitHub's own label closest to a machine: where a fork's pull request runs.
pub fn github_label(s: &Spec) -> &'static str {
    // (One of SuperCI's images named as GitHub's machine is, or by its Xcode: the machine whose macOS it has.)
    let version = s.ready_image().map(|r| (r.os, r.version));
    match (s.os(), s.arch()) { ("windows", _) if version == Some(("windows", "2025")) => "windows-2025", ("windows", _) => "windows-latest",
        ("macos", _) => match version { Some((_, "26")) => "macos-26", Some((_, "27")) => "xcode-27", _ => "macos-latest" },
        (_, "arm64") if s.machine_image() == Some("ubuntu26") => "ubuntu-26.04-arm", (_, "arm64") => "ubuntu-24.04-arm",
        _ if s.machine_image() == Some("ubuntu24") => "ubuntu-24.04", _ if s.machine_image() == Some("ubuntu26") => "ubuntu-26.04", _ if s.machine_image() == Some("ubuntu-slim") => "ubuntu-slim", _ => "ubuntu-latest" }
}

/// The SuperCI label for one of GitHub's standard labels (`ubuntu-latest` is `base`: GitHub's standard machine for
/// the repository, as SuperCI's plain label is; a version of Ubuntu named, that one), if it is one.
pub fn from_github(label: &str, base: &str) -> Option<String> {
    let l = label.to_ascii_lowercase();
    // (An Ubuntu named keeps it: 26.04, or 24.04 for an older one, as SuperCI's machines have no 22.04.)
    let keys = if l == "ubuntu-latest" { "" }
        else if l == "ubuntu-26.04" { "/image=ubuntu26" }
        else if l == "ubuntu-24.04" || l == "ubuntu-22.04" { "/image=ubuntu24" }
        else if l == "ubuntu-26.04-arm" { "/arch=arm64/image=ubuntu26" }
        else if l == "ubuntu-24.04-arm" || l == "ubuntu-22.04-arm" { "/arch=arm64/image=ubuntu24" }
        // (Windows on arm64, a Mac with Intel's processor and GitHub's larger machines: no label says those, and a plain
        // one would run them on another processor. Left.)
        else if (l.starts_with("windows-") || l.starts_with("macos-")) && ["-arm", "-intel", "-large", "-xlarge", "-cores"].iter().any(|end| l.ends_with(end)) { return None }
        else if l.starts_with("windows-") { "/os=windows" }
        // (These two say which Xcode they have, so what runs on them needs it: SuperCI's image by the same name. The
        // others are any Mac.)
        else if l == "macos-26" { "/image=macos-26" }
        else if l == "xcode-27" { "/image=xcode-27" }
        else if l.starts_with("macos-") { "/os=macos" }
        else { return None };
    Some(format!("{base}{keys}"))
}

/// What a job's `runs-on` is to routing.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Route {
    /// Already routed: SuperCI's label, and GitHub's for a fork's pull request.
    Routed { label: String, fork: String },
    /// Can be routed (a label of SuperCI's or GitHub's, or a line reading the `SUPERCI` variable): the same.
    Routable { label: String, fork: String },
    /// Something else (a list of labels, an expression, a runner service's label, a self-hosted runner): left.
    Other { runs_on: String },
}

/// One job of a workflow file: its id, the line its `runs-on` is on (0-based), what it is to routing, and whether
/// its steps plainly start VMs of their own (see `starts_vms`).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Job { pub id: String, pub line: usize, pub route: Route, #[serde(skip_serializing_if = "std::ops::Not::not")] pub vms: bool }

/// What in a job's lines plainly says it starts VMs and needs `/dev/kvm`: the device itself, Android's emulator
/// action, QEMU asked for KVM. Read as written, never learnt from a run.
const VM_SIGNS: [&str; 4] = ["/dev/kvm", "reactivecircus/android-emulator-runner", "-enable-kvm", "accel=kvm"];

/// Whether these lines of a job plainly start VMs (see `VM_SIGNS`); a comment says nothing.
fn starts_vms<'a>(lines: impl Iterator<Item = &'a str>) -> bool {
    lines.map(|l| l.split(" #").next().unwrap_or_default()).filter(|l| !l.trim_start().starts_with('#')).any(|l| VM_SIGNS.iter().any(|s| l.contains(s)))
}

/// A note for a job that starts VMs on a label that does not ask for a machine with nested virtualisation: what to
/// add. None for any other job.
pub fn vm_note(job: &Job) -> Option<String> {
    let label = match &job.route { Route::Routed { label, .. } | Route::Routable { label, .. } => label, Route::Other { .. } => return None };
    (job.vms && !label.contains("nested-virt=true")).then(|| format!("it starts VMs (/dev/kvm): runs-on {label}/nested-virt=true sends it to a machine whose jobs can"))
}

/// A scalar as YAML writes it: quotes taken off.
fn unquote(v: &str) -> &str {
    let v = v.trim();
    for q in ['"', '\''] { if let Some(inner) = v.strip_prefix(q).and_then(|r| r.strip_suffix(q)) { return inner } }
    v
}

/// A line's mapping key (as written, quotes taken off) and what follows its colon; None for a comment, a list item or
/// text that is no key.
fn key(l: &str) -> Option<(String, &str)> {
    let (k, rest) = l.trim_start().split_once(':')?;
    let plain = !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.\"'".contains(&b)) && !k.starts_with('-');
    plain.then(|| (k.trim_matches(['"', '\'']).to_string(), rest))
}

/// The jobs of a workflow file, each with its `runs-on` line, found as the file is written (a job's key under `jobs:`,
/// its `runs-on:` one level in), read with `base`, the CI's label. Jobs without a `runs-on` (calling another workflow)
/// are none.
pub fn jobs(yaml: &str, base: &str) -> Vec<Job> {
    let lines: Vec<&str> = yaml.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let Some(at) = lines.iter().position(|l| indent(l) == 0 && key(l).is_some_and(|(k, _)| k == "jobs")) else { return vec![] };
    let mut out = vec![];
    let (mut job_indent, mut current): (Option<usize>, Option<(String, Option<(usize, String)>)>) = (None, None);
    let mut start = 0;
    let finish = |current: Option<(String, Option<(usize, String)>)>, from: usize, to: usize, out: &mut Vec<Job>| {
        if let Some((id, Some((line, value)))) = current { out.push(Job { id, line, route: route(&value, base), vms: starts_vms(lines[from..to].iter().copied()) }) }
    };
    for (i, l) in lines.iter().enumerate().skip(at + 1) {
        if l.trim().is_empty() || l.trim_start().starts_with('#') { continue }
        let n = indent(l);
        if n == 0 { finish(current.take(), start, i, &mut out); return out }
        let ji = *job_indent.get_or_insert(n);
        if n == ji {
            finish(current.take(), start, i, &mut out);
            start = i;
            current = key(l).map(|(k, _)| (k, None));
        } else if let Some((_, runs_on)) = current.as_mut() {
            let Some((k, rest)) = key(l) else { continue };
            // (The job's own keys, one level in: a step's `runs-on` is no such thing.)
            let own = lines[..i].iter().rev().find(|p| !p.trim().is_empty() && !p.trim_start().starts_with('#') && indent(p) < n).is_some_and(|p| indent(p) == ji);
            if own && k == "runs-on" { *runs_on = Some((i, rest.split(" #").next().unwrap_or_default().trim().to_string())) }
        }
    }
    finish(current, start, lines.len(), &mut out);
    out
}

/// What a `runs-on` value is to routing.
fn route(value: &str, base: &str) -> Route {
    if let Some((fork, label)) = routed(value) { return Route::Routed { label, fork } }
    // (A line reading the variable: as its fallback says, or its key where that was a label.)
    if let Some((key, fallback)) = read_variable(value) {
        return [fallback.as_str(), key.as_str()].into_iter().find_map(|l| routable(l, base)).unwrap_or(Route::Other { runs_on: value.trim().to_string() })
    }
    // (An expression or a list is no label: neither reads as one.)
    let v = unquote(value);
    routable(v, base).unwrap_or(Route::Other { runs_on: v.to_string() })
}

/// A label (SuperCI's, or one of GitHub's standard ones) as a job routes: SuperCI's label for its machine, and the
/// GitHub label a fork's pull request runs on (the one it was, else GitHub's closest).
fn routable(v: &str, base: &str) -> Option<Route> {
    if let Some(label) = from_github(v, base) { return Some(Route::Routable { label, fork: v.to_string() }) }
    let Some(Ok(spec)) = Spec::parse(v, base) else { return None };
    Some(Route::Routable { label: v.to_string(), fork: github_label(&spec).to_string() })
}

/// The file with each routable job's `runs-on` line routed: only those lines changed.
pub fn update(yaml: &str, base: &str) -> String { update_but(yaml, base, &|_| None).text }

/// The same, each job whose label can never run here (`never`: why) left as it is.
pub fn update_but(yaml: &str, base: &str, never: &dyn Fn(&str) -> Option<String>) -> Through {
    let (mut moved, mut left) = (vec![], vec![]);
    let jobs: Vec<Job> = jobs(yaml, base).into_iter().filter(|j| match &j.route {
        Route::Routable { label, .. } => match never(label) { Some(why) => { left.push((j.id.clone(), why)); false } None => { moved.push(j.id.clone()); true } },
        _ => false,
    }).collect();
    let text =
    yaml.split('\n').enumerate().map(|(i, l)| {
        let Some(Job { route: Route::Routable { label, fork }, .. }) = jobs.iter().find(|j| j.line == i) else { return l.to_string() };
        let (head, rest) = l.split_once("runs-on:").unwrap_or((l, ""));
        let comment = rest.split_once(" #").map(|(_, c)| format!(" #{c}")).unwrap_or_default();
        format!("{head}runs-on: {}{comment}", line(fork, label))
    }).collect::<Vec<_>>().join("\n");
    Through { text, moved, left }
}

/// A workflow file with jobs sent through its route job (see `through_route`): the file, the jobs sent, and those left as
/// they are, each with why.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Through { pub text: String, pub moved: Vec<String>, pub left: Vec<(String, String)> }

/// The file with each job that can be routed placed by a route job: providers such as Blacksmith take jobs only so. The
/// route job is added (or the file's own given the lines), and each job waits for it and reads its `runs-on` from it;
/// nothing else changes. `never`: why a label can never run here (such a job fails the whole route), None when it can.
pub fn through_route(yaml: &str, base: &str, never: &dyn Fn(&str) -> Option<String>) -> Through {
    let read = crate::workflow::parse(yaml).ok();
    let node = |id: &str| read.as_ref().and_then(|r| r.get("jobs")).and_then(|j| j.get(id));
    let mut lines: Vec<String> = yaml.split('\n').map(str::to_string).collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let blank = |l: &str| l.trim().is_empty() || l.trim_start().starts_with('#');
    let all = jobs(yaml, base);
    let as_it_was = |left| Through { text: yaml.to_string(), moved: vec![], left };
    let Some(top) = lines.iter().position(|l| indent(l) == 0 && key(l).is_some_and(|(k, _)| k == "jobs")) else { return as_it_was(vec![]) };
    let Some(ji) = lines[top + 1..].iter().find(|l| !blank(l)).map(|l| indent(l)).filter(|n| *n > 0) else { return as_it_was(vec![]) };
    // The route job there is, by what it uses; else one named `superci`, unless a job has that name.
    let ids: Vec<(String, bool)> = read.as_ref().and_then(|r| r.get("jobs")).map(|j| j.pairs().iter().map(|(k, v)| (k.text().unwrap_or_default().to_string(), v.get("uses").and_then(|u| u.text()).is_some_and(|u| u.contains("/.github/workflows/route.yml")))).collect()).unwrap_or_default();
    let there = ids.iter().find(|(_, route)| *route).map(|(id, _)| id.clone());
    let name = there.clone().unwrap_or_else(|| if ids.iter().any(|(id, _)| id == "superci") { "superci-route" } else { "superci" }.to_string());
    let (mut moved, mut left, mut listed) = (vec![], vec![], vec![]);
    // (From the last job up: a line put in moves only those below it.)
    for j in all.iter().rev() {
        let (Route::Routable { label, .. } | Route::Routed { label, .. }) = &j.route else { continue };
        if let Some(why) = never(label) { left.push((j.id.clone(), why)); continue }
        let Some(job) = node(&j.id) else { left.push((j.id.clone(), "this file cannot be read".into())); continue };
        // (A matrix's legs each take their own of the route's answers.)
        let legs = if crate::workflow::matrix_later(job) { None } else { crate::workflow::matrix(job).ok().map(|m| m.map(|m| m.len())) };
        let Some(legs) = legs else { left.push((j.id.clone(), "its matrix is made while the run goes: its number of legs is not known here".into())); continue };
        let own = indent(&lines[j.line]);
        let start = lines[..j.line].iter().rposition(|l| !blank(l) && indent(l) == ji).unwrap_or(top);
        let end = lines[j.line..].iter().position(|l| !blank(l) && indent(l) <= ji).map_or(lines.len(), |n| j.line + n);
        let need = (start + 1..end).find(|i| !blank(&lines[*i]) && indent(&lines[*i]) == own && key(&lines[*i]).is_some_and(|(k, _)| k == "needs"));
        let changed = match need {
            None => None,
            Some(i) => {
                let (value, comment) = { let v = lines[i].split_once(':').map_or("", |(_, v)| v); let (v, c) = v.split_once(" #").map_or((v, None), |(v, c)| (v, Some(c))); (v.trim().to_string(), c.map(|c| format!(" #{c}")).unwrap_or_default()) };
                let pad = " ".repeat(own);
                // (A list in brackets that goes on over lines, or starts on the next one: the first in it.)
                let next = (i + 1..end).find(|n| !blank(&lines[*n]));
                if let Some(n) = next.filter(|n| value.is_empty() && lines[*n].trim_start().starts_with('[')) {
                    Some((n, lines[n].replacen('[', &format!("[{name}, "), 1)))
                } else if value.is_empty() {
                    Some((i, format!("{}\n{}- {name}", lines[i], " ".repeat(next.map_or(own, |n| indent(&lines[n]))))))
                } else if value.starts_with('[') && !value.ends_with(']') {
                    Some((i, lines[i].replacen('[', &format!("[{name}, "), 1)))
                } else if let Some(inner) = value.strip_prefix('[') {
                    let inner = inner.trim_end_matches(']').trim();
                    Some((i, format!("{pad}needs: [{name}{}{inner}]{comment}", if inner.is_empty() { "" } else { ", " })))
                } else { Some((i, format!("{pad}needs: [{name}, {value}]{comment}"))) }
            }
        };
        let comment = lines[j.line].split_once("runs-on:").and_then(|(_, r)| r.split_once(" #")).map(|(_, c)| format!(" #{c}")).unwrap_or_default();
        let pad = " ".repeat(own);
        let runs_on = format!("{pad}runs-on: ${{{{ fromJSON(needs.{name}.outputs.runs-on).{}{} }}}}{comment}", j.id, if legs.is_some() { "[strategy.job-index]" } else { "" });
        match changed { Some((i, l)) => { lines[i] = l; lines[j.line] = runs_on } None => lines[j.line] = format!("{pad}needs: {name}\n{runs_on}") }
        listed.push(match legs { Some(n) => format!("{}: {{ runs-on: {label}, count: {n} }}", j.id), None => format!("{}: {label}", j.id) });
        moved.push(j.id.clone());
    }
    moved.reverse(); left.reverse(); listed.reverse();
    if moved.is_empty() { return as_it_was(left) }
    let (one, step) = (" ".repeat(ji), if ji >= 4 { ji } else { 2 });
    let deeper = |n: usize| " ".repeat(ji + step * n);
    if there.is_some() {
        // (Its list, a block of lines: the new ones after its last.)
        let at = lines.iter().position(|l| indent(l) == ji && key(l).is_some_and(|(k, _)| k == name)).unwrap_or(top);
        let list = (at + 1..lines.len()).take_while(|i| lines[*i].trim().is_empty() || indent(&lines[*i]) > ji).find(|i| key(&lines[*i]).is_some_and(|(k, v)| k == "jobs" && v.trim_start().starts_with('|')));
        let Some(list) = list else { return as_it_was(all.iter().filter(|j| moved.contains(&j.id)).map(|j| (j.id.clone(), format!("the route job {name} has its list in a form not written here"))).chain(left).collect()) };
        let depth = indent(&lines[list]);
        let last = (list + 1..lines.len()).take_while(|i| lines[*i].trim().is_empty() || indent(&lines[*i]) > depth).filter(|i| !lines[*i].trim().is_empty()).last();
        let pad = " ".repeat(last.map_or(depth + 2, |l| indent(&lines[l])));
        let new = listed.iter().map(|l| format!("\n{pad}{l}")).collect::<String>();
        lines[last.unwrap_or(list)].push_str(&new);
    } else {
        let label = if base == "superci" { String::new() } else { format!("{}label: {base}\n", deeper(2)) };
        let list = listed.iter().map(|l| format!("\n{}{l}", deeper(3))).collect::<String>();
        lines[top].push_str(&format!("\n{one}{name}:\n{}uses: {}\n{}with:\n{label}{}jobs: |{list}", deeper(1), crate::route::USES, deeper(1), deeper(2)));
    }
    Through { text: lines.join("\n"), moved, left }
}

#[cfg(test)]
mod tests {
    /// Jobs sent through a route job: what the file says after, for each way `needs` is written, a matrix, a job that can
    /// never run here, and a file that has its route job; every one read back as a workflow.
    #[test]
    fn jobs_go_through_a_route_job_added_or_there() {
        let never = |l: &str| l.contains("os=macos").then(|| "no provider here has a Mac".to_string());
        let yaml = "name: CI\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest # fast\n    steps:\n      - run: make\n  test:\n    needs: build\n    runs-on: superci/cpu=8\n    strategy:\n      matrix:\n        shard: [1, 2, 3]\n    steps: []\n  lint:\n    needs: [build] # first\n    runs-on: ubuntu-24.04\n  docs:\n    needs:\n      - build\n    runs-on: ubuntu-latest\n  ios:\n    runs-on: macos-15\n  theirs:\n    runs-on: [self-hosted, linux]\n";
        let t = through_route(yaml, "superci", &never);
        assert_eq!(t.moved, ["build", "test", "lint", "docs"]);
        assert_eq!(t.left, [("ios".to_string(), "no provider here has a Mac".to_string())]);
        assert_eq!(t.text, format!("name: CI\non: push\njobs:\n  superci:\n    uses: {}\n    with:\n      jobs: |\n        build: superci\n        test: {{ runs-on: superci/cpu=8, count: 3 }}\n        lint: superci/image=ubuntu24\n        docs: superci\n  build:\n    needs: superci\n    runs-on: ${{{{ fromJSON(needs.superci.outputs.runs-on).build }}}} # fast\n    steps:\n      - run: make\n  test:\n    needs: [superci, build]\n    runs-on: ${{{{ fromJSON(needs.superci.outputs.runs-on).test[strategy.job-index] }}}}\n    strategy:\n      matrix:\n        shard: [1, 2, 3]\n    steps: []\n  lint:\n    needs: [superci, build] # first\n    runs-on: ${{{{ fromJSON(needs.superci.outputs.runs-on).lint }}}}\n  docs:\n    needs:\n      - superci\n      - build\n    runs-on: ${{{{ fromJSON(needs.superci.outputs.runs-on).docs }}}}\n  ios:\n    runs-on: macos-15\n  theirs:\n    runs-on: [self-hosted, linux]\n", crate::route::USES));
        let read = crate::workflow::parse(&t.text).unwrap();
        let job = |id: &str| crate::workflow::needs(read.get("jobs").unwrap().get(id).unwrap());
        assert_eq!([job("build"), job("test"), job("docs")], [vec!["superci".to_string()], vec!["superci".into(), "build".into()], vec!["superci".into(), "build".into()]]);
        // Again: nothing more to send. A job added later goes into the list there is.
        assert_eq!(through_route(&t.text, "superci", &never).moved, Vec::<String>::new());
        let more = through_route(&t.text.replace("  theirs:", "  new:\n    runs-on: ubuntu-latest\n  theirs:"), "superci", &never);
        assert_eq!(more.moved, ["new"]);
        assert!(more.text.contains("        docs: superci\n        new: superci\n  build:") && more.text.matches("route.yml").count() == 1, "{}", more.text);
        // A label of one's own, a job named superci, four spaces, and an empty `needs`.
        let own = through_route("jobs:\n    superci:\n        needs: []\n        runs-on: ubuntu-latest\n", "acmeci", &|_| None);
        assert_eq!(own.text, format!("jobs:\n    superci-route:\n        uses: {}\n        with:\n            label: acmeci\n            jobs: |\n                superci: acmeci\n    superci:\n        needs: [superci-route]\n        runs-on: ${{{{ fromJSON(needs.superci-route.outputs.runs-on).superci }}}}\n", crate::route::USES));
        // `needs` in brackets over several lines, begun on its own line or the next, its last with a comma or none: read
        // back, the route job is one of them, and the others stay.
        for needs in ["needs: [b,\n      c]", "needs: [\n      b,\n      c,\n    ]", "needs:\n      [\n        b, # first\n        c,\n      ]", "needs:\n      # why\n      [b, c]"] {
            let t = through_route(&format!("jobs:\n  a:\n    runs-on: ubuntu-latest\n    {needs}\n    steps: []\n"), "superci", &|_| None);
            let read = crate::workflow::parse(&t.text).unwrap_or_else(|e| panic!("{e}\n{}", t.text));
            assert_eq!((t.moved.len(), crate::workflow::needs(read.get("jobs").unwrap().get("a").unwrap())), (1, vec!["superci".to_string(), "b".into(), "c".into()]), "{}", t.text);
        }
        // A line routed before, for machines of one's own: through the route job too.
        assert_eq!(through_route(&format!("jobs:\n  a:\n    runs-on: {}\n", line("ubuntu-latest", "superci/cpu=4")), "superci", &|_| None).moved, ["a"]);
    }

    /// A file as people keep them: other keys' lines before its jobs, a note and blank lines above a job's `runs-on`, and its
    /// route job further down, with blank lines in it and in its list. A job added goes to that list's end.
    #[test]
    fn a_route_job_further_down_with_blank_lines_in_it_is_given_a_job_added() {
        let yaml = format!("name: CI\non:\n  push:\n    branches: [main]\njobs:\n  first:\n    uses: ./.github/workflows/other.yml\n  superci:\n\n    uses: {}\n    with:\n      jobs: |\n        a: superci\n\n        b: superci\n  new:\n    # why\n\n    runs-on: ubuntu-latest\n", crate::route::USES);
        let t = through_route(&yaml, "superci", &|_| None);
        assert_eq!(t.moved, ["new"]);
        assert_eq!(t.text, yaml.replace("        b: superci\n", "        b: superci\n        new: superci\n").replace("    runs-on: ubuntu-latest\n", "    needs: superci\n    runs-on: ${{ fromJSON(needs.superci.outputs.runs-on).new }}\n"));
    }

    /// What it cannot write is left as it is, said with why.
    #[test]
    fn what_a_route_job_is_not_written_for_is_left_with_why() {
        let left = |yaml: &str| { let t = through_route(yaml, "superci", &|_| None); assert_eq!((t.text.as_str(), t.moved.len()), (yaml, 0)); t.left.into_iter().map(|(_, why)| why).collect::<Vec<_>>().join("; ") };
        assert_eq!(left("on: push\n"), "");
        assert_eq!(left("jobs:\n"), "");
        assert_eq!(left("jobs:\n  a:\n    uses: ./.github/workflows/other.yml\n"), "");
        assert!(left("jobs:\n  a:\n    runs-on: ubuntu-latest\n    strategy:\n      matrix: ${{ fromJSON(needs.x.outputs.m) }}\n").contains("its matrix is made while the run goes"));
        assert!(left("jobs:\n  a:\n    runs-on: ubuntu-latest\n    x: [\n").contains("cannot be read"));
        for with in ["{ jobs: 'b: superci' }", "\n      jobs: 'b: superci'"] {
            assert!(left(&format!("jobs:\n  r:\n    uses: supercorp-ai/superci/.github/workflows/route.yml@v0\n    with: {with}\n  a:\n    runs-on: ubuntu-latest\n")).contains("has its list in a form not written here"), "{with}");
        }
    }


    /// A job whose steps plainly start VMs is noted with the label that sends it where its jobs can, unless its
    /// label says so already; a comment, another job's steps or a label not SuperCI's say nothing.
    #[test]
    fn a_job_that_starts_vms_is_told_to_ask_for_nested_virtualization() {
        let yaml = "on: push\njobs:\n  emulator:\n    runs-on: superci\n    steps:\n      - uses: reactivecircus/android-emulator-runner@v2\n  vm:\n    runs-on: superci/cpu=8/nested-virt=true\n    steps:\n      - run: qemu-system-x86_64 -enable-kvm -m 1G\n  plain:\n    runs-on: superci\n    steps:\n      - run: echo hi # not /dev/kvm\n  theirs:\n    runs-on: blacksmith-4vcpu-ubuntu-2404\n    steps:\n      - run: ls /dev/kvm\nafter: 1\n";
        let jobs = jobs(yaml, "superci");
        assert_eq!(jobs.iter().map(|j| (j.id.as_str(), j.vms)).collect::<Vec<_>>(), [("emulator", true), ("vm", true), ("plain", false), ("theirs", true)]);
        assert_eq!(jobs.iter().map(vm_note).collect::<Vec<_>>(), [Some("it starts VMs (/dev/kvm): runs-on superci/nested-virt=true sends it to a machine whose jobs can".to_string()), None, None, None]);
        assert!(serde_json::to_value(&jobs[2]).unwrap().get("vms").is_none() && serde_json::to_value(&jobs[0]).unwrap()["vms"] == true);
    }

    use super::*;

    #[test]
    fn a_line_says_its_fork_label_and_superci_label_and_is_read_back() {
        let l = line("ubuntu-latest", "superci/cpu=8");
        assert_eq!(l, "${{ github.event.pull_request.head.repo.fork && 'ubuntu-latest' || 'superci/cpu=8' }}");
        assert_eq!(routed(&l), Some(("ubuntu-latest".into(), "superci/cpu=8".into())));
        for not in ["superci", "${{ vars.X }}", "${{ github.event.pull_request.head.repo.fork && 'a' }}", "${{ github.event.pull_request.head.repo.fork && 'a'b' || 'c' }}", "${{ github.event.pull_request.head.repo.fork && 'a' || 'c'd' }}", "${{ github.event.pull_request.head.repo.fork && 'a' || 'c' }} x"] { assert_eq!(routed(not), None, "{not}") }
        assert_eq!(read_variable("${{ fromJSON(vars.SUPERCI || '{}')['a'] || 'c'd' }}"), None);
        assert_eq!(read_variable("${{ fromJSON(vars.SUPERCI || '{}')['a'b'] || 'c' }}"), None);
        assert_eq!(read_variable("${{ fromJSON(vars.SUPERCI || '{}')['a'] || 'c' }} x"), None);
        assert_eq!(read_variable("${{ fromJSON(vars.SUPERCI || '{}')['a' }}"), None);
    }

    #[test]
    fn githubs_labels_and_superci_ones_map_both_ways() {
        let s = |l: &str| Spec::parse(l, "superci").unwrap().unwrap();
        assert_eq!(github_label(&s("superci/arch=arm64/image=ubuntu26")), "ubuntu-26.04-arm");
        assert_eq!(github_label(&s("superci/image=ubuntu26")), "ubuntu-26.04");
        assert_eq!(github_label(&s("superci/image=ubuntu24")), "ubuntu-24.04");
        assert_eq!([github_label(&s("superci/os=windows")), github_label(&s("superci/os=macos")), github_label(&s("superci/arch=arm64")), github_label(&s("superci/cpu=8"))], ["windows-latest", "macos-latest", "ubuntu-24.04-arm", "ubuntu-latest"]);
        assert_eq!([github_label(&s("superci/image=macos-26")), github_label(&s("superci/image=xcode-26.3")), github_label(&s("superci/image=xcode-27.3")), github_label(&s("superci/os=ubuntu-slim")), github_label(&s("superci/image=ubuntu-24.04")), github_label(&s("superci/image=windows-2025"))],
            ["macos-26", "macos-26", "xcode-27", "ubuntu-slim", "ubuntu-24.04", "windows-2025"]);
        let from = |l: &str| from_github(l, "superci");
        for other in ["windows-11-arm", "macos-15-intel", "macos-26-intel", "macos-15-large", "macos-26-xlarge", "windows-latest-8-cores"] { assert_eq!(from(other), None, "{other}: not the same machine") }
        assert_eq!([from("macos-26"), from("xcode-27"), from("macos-latest")], [Some("superci/image=macos-26".into()), Some("superci/image=xcode-27".into()), Some("superci/os=macos".into())]);
        // (`ubuntu-latest` is SuperCI's plain label: GitHub's standard machine for the repository, with no size said.)
        assert_eq!([from("ubuntu-latest"), from("ubuntu-26.04"), from("Ubuntu-24.04"), from("ubuntu-22.04"), from("ubuntu-26.04-arm"), from("ubuntu-24.04-arm"), from("ubuntu-22.04-arm"), from("windows-2025"), from("macos-15"), from("self-hosted")],
            [Some("superci".into()), Some("superci/image=ubuntu26".into()), Some("superci/image=ubuntu24".into()), Some("superci/image=ubuntu24".into()), Some("superci/arch=arm64/image=ubuntu26".into()), Some("superci/arch=arm64/image=ubuntu24".into()), Some("superci/arch=arm64/image=ubuntu24".into()), Some("superci/os=windows".into()), Some("superci/os=macos".into()), None]);
    }

    const FILE: &str = "name: CI\non: push\njobs:\n  test:\n    runs-on: superci/cpu=8 # fast\n    steps:\n      - run: echo runs-on: x\n  # a comment\n  lint:\n    name: lint\n    runs-on: \"ubuntu-22.04\"\n    steps: []\n  gpu:\n    runs-on: superci/gpu=any\n  deploy:\n    environment: prod\n    runs-on: superci\n  many:\n    runs-on: [self-hosted, linux]\n  call:\n    uses: ./.github/workflows/x.yml\n  done:\n    runs-on: ${{ github.event.pull_request.head.repo.fork && 'ubuntu-latest' || 'superci/cpu=4' }}\n  old:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/old'] || 'ubuntu-latest' }}\n  older:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['superci/cpu=4'] || 'blacksmith-4vcpu-ubuntu-2404' }}\n  vendor:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['w.yml/jobs/b'] || 'blacksmith-4vcpu-ubuntu-2404' }}\nenv:\n  A: b\n";

    #[test]
    fn each_jobs_runs_on_is_found_and_said_as_routing_reads_it() {
        let found = jobs(FILE, "superci");
        let got: Vec<(&str, usize, &Route)> = found.iter().map(|j| (j.id.as_str(), j.line, &j.route)).collect();
        let r = |label: &str, fork: &str| Route::Routable { label: label.into(), fork: fork.into() };
        assert_eq!(got, [
            ("test", 4, &r("superci/cpu=8", "ubuntu-latest")),
            ("lint", 10, &r("superci/image=ubuntu24", "ubuntu-22.04")),
            // (A fork's GPU job on GitHub's closest: it fails there, never on SuperCI's machines.)
            ("gpu", 13, &r("superci/gpu=any", "ubuntu-latest")),
            ("deploy", 16, &r("superci", "ubuntu-latest")),
            ("many", 18, &Route::Other { runs_on: "[self-hosted, linux]".into() }),
            ("done", 22, &Route::Routed { label: "superci/cpu=4".into(), fork: "ubuntu-latest".into() }),
            // (Lines reading the variable, from 0.22.0: their fallback, or a key that was a label; a runner service's
            // label is left.)
            ("old", 24, &r("superci", "ubuntu-latest")),
            ("older", 26, &r("superci/cpu=4", "ubuntu-latest")),
            ("vendor", 28, &Route::Other { runs_on: "${{ fromJSON(vars.SUPERCI || '{}')['w.yml/jobs/b'] || 'blacksmith-4vcpu-ubuntu-2404' }}".into() }),
        ]);
        assert!(jobs(FILE.replace("jobs:", "steps:").as_str(), "superci").is_empty());
        assert_eq!(jobs("jobs:\n  a:\n    runs-on: ''\n", "superci")[0].route, Route::Other { runs_on: String::new() });
        assert_eq!(jobs("jobs:\n  a:\n    runs-on: ${{ matrix.os }}\n", "superci")[0].route, Route::Other { runs_on: "${{ matrix.os }}".into() });
        // (A label with an expression in it, or a list of one: left as written.)
        for v in ["superci/cpu=${{ matrix.cpu }}", "[superci]"] { assert_eq!(jobs(&format!("jobs:\n  a:\n    runs-on: {v}\n"), "superci")[0].route, Route::Other { runs_on: v.into() }, "{v}") }
        // Blank lines and comments between a job's keys; a key deeper in (a matrix's) is not the job's; a job whose
        // key is no key, and its lines, are none.
        let odd = "jobs:\n\n  a:\n    # c\n\n    strategy:\n      runs-on: nested\n    runs-on: real\n    steps:\n      - plain\n  b c:\n    runs-on: x\n";
        assert_eq!(jobs(odd, "superci"), [Job { id: "a".into(), line: 7, route: Route::Other { runs_on: "real".into() }, vms: false }]);
        assert!(jobs("jobs:\n", "superci").is_empty());
        // What is no key of a job: an empty one, a list item, text with spaces before its colon; a quoted key is one.
        assert_eq!([key(": x"), key("-a: b"), key("a b: c"), key("#a: b")], [None, None, None, None]);
        assert_eq!(key("  \"runs-on\": x"), Some(("runs-on".to_string(), " x")));
    }

    #[test]
    fn only_the_lines_routed_change() {
        let out = update(FILE, "superci");
        let changed: Vec<(&str, &str)> = FILE.split('\n').zip(out.split('\n')).filter(|(a, b)| a != b).collect();
        let l = |fork: &str, label: &str| format!("    runs-on: {}", line(fork, label));
        assert_eq!(changed.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>(), [
            ("    runs-on: superci/cpu=8 # fast".to_string(), format!("{} # fast", l("ubuntu-latest", "superci/cpu=8"))),
            ("    runs-on: \"ubuntu-22.04\"".into(), l("ubuntu-22.04", "superci/image=ubuntu24")),
            ("    runs-on: superci/gpu=any".into(), l("ubuntu-latest", "superci/gpu=any")),
            ("    runs-on: superci".into(), l("ubuntu-latest", "superci")),
            ("    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/old'] || 'ubuntu-latest' }}".into(), l("ubuntu-latest", "superci")),
            ("    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['superci/cpu=4'] || 'blacksmith-4vcpu-ubuntu-2404' }}".into(), l("ubuntu-latest", "superci/cpu=4")),
        ]);
        // Again: nothing more changes.
        assert_eq!(update(&out, "superci"), out);
    }
}
