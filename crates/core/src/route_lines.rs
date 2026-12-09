//! Each job's `runs-on` line routed through its repository's `SUPERCI` variable, keyed by the job itself (its
//! workflow file and id): the label it runs on is the variable's for the job when there is one (a vendor's, or
//! GitHub's own), else the line's own (SuperCI's label, or a GitHub label when the CI has no runners of its own):
//!
//! `runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/test'] || 'superci/cpu=8' }}`
//!
//! (GitHub leaves `github.job` empty in `runs-on`: the key is written in. The job's machine, its SuperCI label, is
//! told to the control plane by `superci workflows update`, which writes the line.)
//!
//! Only the line itself is changed in a workflow file: its comments, quoting elsewhere and layout stay as written.

use crate::spec::Spec;

/// The line's value for a job's key, with the fallback used when the variable has none for it.
pub fn line(key: &str, fallback: &str) -> String { format!("${{{{ fromJSON(vars.SUPERCI || '{{}}')['{key}'] || '{fallback}' }}}}") }

/// A routed line's key and fallback, if it is one.
pub fn routed(value: &str) -> Option<(String, String)> {
    let rest = value.trim().strip_prefix("${{ fromJSON(vars.SUPERCI || '{}')['")?;
    let (key, rest) = rest.split_once("'] || '")?;
    let fallback = rest.strip_suffix("' }}")?;
    (!key.contains('\'') && !fallback.contains('\'')).then(|| (key.to_string(), fallback.to_string()))
}

/// A job's key in the variable: its workflow file's name and its id under `jobs`, as the file has it (`ci.yml/jobs/test`;
/// a matrix job's legs, later, under it: `ci.yml/jobs/test/matrix/…`). None for one a line cannot say.
pub fn key_of(file: &str, id: &str) -> Option<String> { (!file.contains(['\'', '/']) && !id.contains('\'')).then(|| format!("{file}/jobs/{id}")) }

/// GitHub's own label closest to a machine: what a job falls back to when the CI has no runners of its own.
pub fn github_label(s: &Spec) -> &'static str {
    match (s.os(), s.arch()) { ("windows", _) => "windows-latest", ("macos", _) => "macos-latest", (_, "arm64") => "ubuntu-24.04-arm", _ => "ubuntu-latest" }
}

/// The SuperCI label for one of GitHub's standard labels (`ubuntu-latest` is `base/cpu=2`), if it is one.
pub fn from_github(label: &str, base: &str) -> Option<String> {
    let l = label.to_ascii_lowercase();
    let keys = if l == "ubuntu-latest" || l == "ubuntu-24.04" || l == "ubuntu-22.04" { "cpu=2" }
        else if l == "ubuntu-24.04-arm" || l == "ubuntu-22.04-arm" { "cpu=2/arch=arm64" }
        else if l.starts_with("windows-") { "cpu=2/os=windows" }
        else if l.starts_with("macos-") { "os=macos" }
        else { return None };
    Some(format!("{base}/{keys}"))
}

/// What a job's `runs-on` is to routing.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Route {
    /// Already the line, keyed by this job: its key, its machine's label and its fallback.
    Routed { key: String, label: String, fallback: String },
    /// Can be routed: the label it would read the variable for, and the fallback.
    Routable { label: String, fallback: String },
    /// Its machine is one only SuperCI's own runners have (`provider=`, a GPU, …): left as it is.
    Pinned { label: String, why: String },
    /// Something else (a list of labels, an expression, a self-hosted runner of the team's own): left.
    Other { runs_on: String },
}

/// One job of a workflow file: its id, the line its `runs-on` is on (0-based), and what it is to routing (a line keyed
/// by something else, as an older SuperCI wrote them by label, is routable: written again with this job's key).
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Job { pub id: String, pub line: usize, pub route: Route }

/// How a CI's labels are read for routing: its base label, whether it has runners of its own (a fallback is then its
/// own label, else GitHub's closest), and the jobs of this repository the control plane knows (key to label: a routed
/// line whose fallback is GitHub's says no machine of its own).
pub struct Ci<'a> { pub base: &'a str, pub own_runners: bool, pub known: &'a std::collections::BTreeMap<String, String> }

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

/// The jobs of a workflow file (`file`: its name, `ci.yml`), each with its `runs-on` line, found as the file is
/// written (a job's key under `jobs:`, its `runs-on:` one level in). Jobs without a `runs-on` (calling another
/// workflow) are none.
pub fn jobs(yaml: &str, file: &str, ci: &Ci) -> Vec<Job> {
    let lines: Vec<&str> = yaml.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let Some(at) = lines.iter().position(|l| indent(l) == 0 && key(l).is_some_and(|(k, _)| k == "jobs")) else { return vec![] };
    let mut out = vec![];
    let (mut job_indent, mut current): (Option<usize>, Option<(String, Option<(usize, String)>)>) = (None, None);
    let finish = |current: Option<(String, Option<(usize, String)>)>, out: &mut Vec<Job>| {
        if let Some((id, Some((line, value)))) = current { let route = route(&value, key_of(file, &id), ci); out.push(Job { id, line, route }) }
    };
    for (i, l) in lines.iter().enumerate().skip(at + 1) {
        if l.trim().is_empty() || l.trim_start().starts_with('#') { continue }
        let n = indent(l);
        if n == 0 { break }
        let ji = *job_indent.get_or_insert(n);
        if n == ji {
            finish(current.take(), &mut out);
            current = key(l).map(|(k, _)| (k, None));
        } else if let Some((_, runs_on)) = current.as_mut() {
            let Some((k, rest)) = key(l) else { continue };
            // (The job's own keys, one level in: a step's `runs-on` is no such thing.)
            let own = lines[at + 1..i].iter().rev().find(|p| !p.trim().is_empty() && !p.trim_start().starts_with('#') && indent(p) < n).is_some_and(|p| indent(p) == ji);
            if own && k == "runs-on" { *runs_on = Some((i, rest.split(" #").next().unwrap_or_default().trim().to_string())) }
        }
    }
    finish(current, &mut out);
    out
}

/// What a `runs-on` value is to routing, for the job keyed `key` (None: one no line can key).
fn route(value: &str, key: Option<String>, ci: &Ci) -> Route {
    if let Some((was, fallback)) = routed(value) {
        // (Its machine: as the control plane knows the key, else as the line says it: a key that is a label (an
        // older line's), or its fallback.)
        let label = ci.known.get(&was).cloned()
            .or_else(|| [&was, &fallback].into_iter().find(|l| matches!(Spec::parse(l, ci.base), Some(Ok(_)))).cloned())
            .or_else(|| from_github(&fallback, ci.base)).unwrap_or(fallback.clone());
        return match key {
            Some(key) if key == was => Route::Routed { key, label, fallback },
            Some(_) => routable(&label, ci),
            None => Route::Other { runs_on: value.trim().to_string() },
        }
    }
    let v = unquote(value);
    if v.is_empty() || v.contains("${{") || v.starts_with('[') { return Route::Other { runs_on: v.to_string() } }
    if matches!(Spec::parse(v, ci.base), Some(Ok(_))) || from_github(v, ci.base).is_some() {
        if key.is_none() { return Route::Other { runs_on: v.to_string() } }
        return routable(v, ci)
    }
    Route::Other { runs_on: v.to_string() }
}

/// A label (SuperCI's, or one of GitHub's standard ones) as a job routes: SuperCI's label for its machine, and what
/// the line falls back to (that label with runners of its own, else the GitHub label it was or GitHub's closest).
fn routable(v: &str, ci: &Ci) -> Route {
    let label = match Spec::parse(v, ci.base) {
        Some(Ok(s)) => {
            if let Some(why) = crate::vendors::pinned(&s) { return Route::Pinned { label: v.to_string(), why: why.to_string() } }
            v.to_string()
        }
        _ => from_github(v, ci.base).unwrap_or_else(|| v.to_string()),
    };
    let spec = Spec::parse(&label, ci.base).and_then(Result::ok).unwrap_or_default();
    let fallback = if ci.own_runners { label.clone() } else if from_github(v, ci.base).is_some() { v.to_string() } else { github_label(&spec).to_string() };
    Route::Routable { label, fallback }
}

/// The file with each routable job's `runs-on` line routed (and a routed one's fallback brought up to date): only those
/// lines changed. Each job routed, its key and its machine's label, for the control plane.
pub fn update(yaml: &str, file: &str, ci: &Ci) -> (String, Vec<(String, String)>) {
    let jobs = jobs(yaml, file, ci);
    let mut routed = vec![];
    let lines: Vec<String> = yaml.split('\n').enumerate().map(|(i, l)| {
        let Some(job) = jobs.iter().find(|j| j.line == i) else { return l.to_string() };
        let Some(key) = key_of(file, &job.id) else { return l.to_string() };
        let (label, fallback) = match &job.route {
            Route::Routable { label, fallback } => (label, fallback.clone()),
            // (A routed line's fallback follows whether the CI has runners of its own.)
            Route::Routed { label, fallback, .. } => {
                let spec = Spec::parse(label, ci.base).and_then(Result::ok).unwrap_or_default();
                (label, if ci.own_runners { label.clone() } else if fallback == label { github_label(&spec).to_string() } else { fallback.clone() })
            }
            _ => return l.to_string(),
        };
        routed.push((key.clone(), label.clone()));
        let (head, rest) = l.split_once("runs-on:").unwrap_or((l, ""));
        let comment = rest.split_once(" #").map(|(_, c)| format!(" #{c}")).unwrap_or_default();
        format!("{head}runs-on: {}{comment}", line(&key, &fallback))
    }).collect();
    (lines.join("\n"), routed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    static NONE: BTreeMap<String, String> = BTreeMap::new();
    fn ci() -> Ci<'static> { Ci { base: "superci", own_runners: true, known: &NONE } }

    #[test]
    fn a_line_says_its_key_and_fallback_and_is_read_back() {
        let l = line("ci.yml/jobs/test", "superci/cpu=8");
        assert_eq!(l, "${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/test'] || 'superci/cpu=8' }}");
        assert_eq!(routed(&l), Some(("ci.yml/jobs/test".into(), "superci/cpu=8".into())));
        assert_eq!(routed("${{ fromJSON(vars.SUPERCI || '{}')['a'] || 'c'd' }}"), None);
        for not in ["superci", "${{ vars.X }}", "${{ fromJSON(vars.SUPERCI || '{}')['a'] }}", "${{ fromJSON(vars.SUPERCI || '{}')['a'b'] || 'c' }}", "${{ fromJSON(vars.SUPERCI || '{}')['a'] || 'c' }} x"] { assert_eq!(routed(not), None, "{not}") }
        // A key is the file's name and the job's id; one a line cannot hold is none.
        assert_eq!([key_of("ci.yml", "test"), key_of("c'i.yml", "test"), key_of("a/b.yml", "test"), key_of("ci.yml", "te'st")], [Some("ci.yml/jobs/test".into()), None, None, None]);
    }

    #[test]
    fn a_runs_on_that_is_an_expression_a_list_or_nothing_is_left_as_it_is() {
        for v in ["${{ matrix.os }}", "[self-hosted, linux]", "\"\"", "self-hosted"] {
            assert!(matches!(route(v, Some("ci.yml/jobs/a".into()), &ci()), Route::Other { .. }), "{v}: {:?}", route(v, Some("ci.yml/jobs/a".into()), &ci()));
        }
        // A job no line can key: left, routed or not.
        assert_eq!(route("superci/cpu=8", None, &ci()), Route::Other { runs_on: "superci/cpu=8".into() });
        assert_eq!(route(&line("x", "superci"), None, &ci()), Route::Other { runs_on: line("x", "superci") });
    }

    #[test]
    fn githubs_labels_and_superci_ones_map_both_ways() {
        let s = |l: &str| Spec::parse(l, "superci").unwrap().unwrap();
        assert_eq!([github_label(&s("superci/os=windows")), github_label(&s("superci/os=macos")), github_label(&s("superci/arch=arm64")), github_label(&s("superci/cpu=8"))], ["windows-latest", "macos-latest", "ubuntu-24.04-arm", "ubuntu-latest"]);
        let from = |l: &str| from_github(l, "superci");
        assert_eq!([from("ubuntu-latest"), from("Ubuntu-24.04"), from("ubuntu-22.04"), from("ubuntu-24.04-arm"), from("ubuntu-22.04-arm"), from("windows-2025"), from("macos-15"), from("self-hosted")],
            [Some("superci/cpu=2".into()), Some("superci/cpu=2".into()), Some("superci/cpu=2".into()), Some("superci/cpu=2/arch=arm64".into()), Some("superci/cpu=2/arch=arm64".into()), Some("superci/cpu=2/os=windows".into()), Some("superci/os=macos".into()), None]);
    }

    const FILE: &str = "name: CI\non: push\njobs:\n  test:\n    runs-on: superci/cpu=8 # fast\n    steps:\n      - run: echo runs-on: x\n  # a comment\n  lint:\n    name: lint\n    runs-on: \"ubuntu-latest\"\n    steps: []\n  gpu:\n    runs-on: superci/gpu=any\n  deploy:\n    environment: prod\n    runs-on: superci\n  many:\n    runs-on: [self-hosted, linux]\n  call:\n    uses: ./.github/workflows/x.yml\n  done:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/done'] || 'ubuntu-latest' }}\n  old:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['superci/cpu=4'] || 'ubuntu-latest' }}\nenv:\n  A: b\n";

    #[test]
    fn each_jobs_runs_on_is_found_and_said_as_routing_reads_it() {
        let found = jobs(FILE, "ci.yml", &ci());
        let got: Vec<(&str, usize, &Route)> = found.iter().map(|j| (j.id.as_str(), j.line, &j.route)).collect();
        assert_eq!(got, [
            ("test", 4, &Route::Routable { label: "superci/cpu=8".into(), fallback: "superci/cpu=8".into() }),
            ("lint", 10, &Route::Routable { label: "superci/cpu=2".into(), fallback: "superci/cpu=2".into() }),
            ("gpu", 13, &Route::Pinned { label: "superci/gpu=any".into(), why: "it asks for a GPU".into() }),
            ("deploy", 16, &Route::Routable { label: "superci".into(), fallback: "superci".into() }),
            ("many", 18, &Route::Other { runs_on: "[self-hosted, linux]".into() }),
            // (Its fallback GitHub's and the control plane not knowing it: GitHub's label read back as SuperCI's.)
            ("done", 22, &Route::Routed { key: "ci.yml/jobs/done".into(), label: "superci/cpu=2".into(), fallback: "ubuntu-latest".into() }),
            // (An older line, keyed by its label: routable again, as that label.)
            ("old", 24, &Route::Routable { label: "superci/cpu=4".into(), fallback: "superci/cpu=4".into() }),
        ]);
        // What the control plane knows of a key is its machine.
        let known = BTreeMap::from([("ci.yml/jobs/done".to_string(), "superci/cpu=16".to_string())]);
        let with = Ci { known: &known, ..ci() };
        assert_eq!(jobs(FILE, "ci.yml", &with)[5].route, Route::Routed { key: "ci.yml/jobs/done".into(), label: "superci/cpu=16".into(), fallback: "ubuntu-latest".into() });
        // A routed line whose fallback is SuperCI's says its machine; one that is neither SuperCI's nor GitHub's
        // standard label is taken as it is.
        // (And keyed by something else, as rc.3 keyed jobs without `jobs`, with such a fallback: routable again as it.)
        let own = "jobs:\n  a:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['w.yml/jobs/a'] || 'superci/cpu=4' }}\n  b:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['w.yml/jobs/b'] || 'blacksmith-4vcpu-ubuntu-2404' }}\n  c:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['w.yml/c'] || 'blacksmith-4vcpu-ubuntu-2404' }}\n";
        assert_eq!(jobs(own, "w.yml", &ci()).into_iter().map(|j| j.route).collect::<Vec<_>>(), [
            Route::Routed { key: "w.yml/jobs/a".into(), label: "superci/cpu=4".into(), fallback: "superci/cpu=4".into() },
            Route::Routed { key: "w.yml/jobs/b".into(), label: "blacksmith-4vcpu-ubuntu-2404".into(), fallback: "blacksmith-4vcpu-ubuntu-2404".into() },
            Route::Routable { label: "blacksmith-4vcpu-ubuntu-2404".into(), fallback: "blacksmith-4vcpu-ubuntu-2404".into() }]);
        assert!(jobs(FILE.replace("jobs:", "steps:").as_str(), "ci.yml", &ci()).is_empty());
        assert_eq!(jobs("jobs:\n  a:\n    runs-on: ''\n", "ci.yml", &ci())[0].route, Route::Other { runs_on: String::new() });
        assert_eq!(jobs("jobs:\n  a:\n    runs-on: ${{ matrix.os }}\n", "ci.yml", &ci())[0].route, Route::Other { runs_on: "${{ matrix.os }}".into() });
        // Blank lines and comments between a job's keys; a key deeper in (a matrix's) is not the job's; a job whose
        // key is no key, and its lines, are none.
        let odd = "jobs:\n\n  a:\n    # c\n\n    strategy:\n      runs-on: nested\n    runs-on: real\n    steps:\n      - plain\n  b c:\n    runs-on: x\n";
        assert_eq!(jobs(odd, "ci.yml", &ci()), [Job { id: "a".into(), line: 7, route: Route::Other { runs_on: "real".into() } }]);
        assert!(jobs("jobs:\n", "ci.yml", &ci()).is_empty());
        // What is no key of a job: an empty one, a list item, text with spaces before its colon; a quoted key is one.
        assert_eq!([key(": x"), key("-a: b"), key("a b: c"), key("#a: b")], [None, None, None, None]);
        assert_eq!(key("  \"runs-on\": x"), Some(("runs-on".to_string(), " x")));
    }

    #[test]
    fn only_the_lines_routed_change_keyed_by_their_jobs_and_the_fallback_follows_the_ci() {
        let (out, routed) = update(FILE, "ci.yml", &ci());
        let changed: Vec<(&str, &str)> = FILE.split('\n').zip(out.split('\n')).filter(|(a, b)| a != b).collect();
        assert_eq!(changed, [
            ("    runs-on: superci/cpu=8 # fast", "    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/test'] || 'superci/cpu=8' }} # fast"),
            ("    runs-on: \"ubuntu-latest\"", "    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/lint'] || 'superci/cpu=2' }}"),
            ("    runs-on: superci", "    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/deploy'] || 'superci' }}"),
            ("    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/done'] || 'ubuntu-latest' }}", "    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/done'] || 'superci/cpu=2' }}"),
            ("    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['superci/cpu=4'] || 'ubuntu-latest' }}", "    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/old'] || 'superci/cpu=4' }}"),
        ]);
        let pairs = |r: &[(String, String)]| r.iter().map(|(k, l)| format!("{k} {l}")).collect::<Vec<_>>();
        assert_eq!(pairs(&routed), ["ci.yml/jobs/test superci/cpu=8", "ci.yml/jobs/lint superci/cpu=2", "ci.yml/jobs/deploy superci", "ci.yml/jobs/done superci/cpu=2", "ci.yml/jobs/old superci/cpu=4"]);
        // Again: nothing more changes. Another file's jobs have its name in their keys.
        assert_eq!(update(&out, "ci.yml", &ci()).0, out);
        assert!(update(FILE, "release.yaml", &ci()).0.contains("['release.yaml/jobs/test']"));
        // A file no key can name: nothing changes in it.
        assert_eq!(update(FILE, "c'i.yml", &ci()), (FILE.to_string(), vec![]));
        // No runners of its own: GitHub's labels to fall back to (a GitHub label its own; a routed line's back to GitHub's).
        let none = Ci { own_runners: false, ..ci() };
        let bare = update(&out, "ci.yml", &none).0;
        assert!(bare.contains("['ci.yml/jobs/test'] || 'ubuntu-latest'") && bare.contains("['ci.yml/jobs/deploy'] || 'ubuntu-latest'") && bare.contains("['ci.yml/jobs/lint'] || 'ubuntu-latest'"), "{bare}");
        assert_eq!(update(FILE, "ci.yml", &none).0.lines().nth(10), Some("    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['ci.yml/jobs/lint'] || 'ubuntu-latest' }}"));
        // A job with an `environment:` is routed as any other.
        assert!(pairs(&routed).contains(&"ci.yml/jobs/deploy superci".to_string()) && bare.lines().nth(16).is_some_and(|l| l.contains("['ci.yml/jobs/deploy']")));
        // A routed line whose fallback is GitHub's stays so without runners of its own.
        let kept = "jobs:\n  a:\n    runs-on: ${{ fromJSON(vars.SUPERCI || '{}')['w.yml/jobs/a'] || 'macos-15' }}\n";
        assert_eq!(update(kept, "w.yml", &none).0, kept);
    }
}
