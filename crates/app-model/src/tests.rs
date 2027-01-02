//! The Mac app's own tests (apps/mac/Tests/SuperCITests), case by case: the apps for Linux and Windows say and count
//! as SuperCI for Mac does.
use super::*;
use std::path::Path;

const MAC: Resources = Resources { cpus: 15, memory_gb: 24 };

fn settings(jobs: u32, cpus: u32, memory_gb: u32, total: Resources, total_disk_gb: u32) -> Settings {
    Settings { jobs, cpus, memory_gb, disk_gb: 20, macos_jobs: 0, slim: true, total, total_disk_gb, cache_gb: 0, x64_jobs: false }
}
fn has(s: &Settings, flag: &str) -> bool { s.flags().iter().any(|f| f == flag) }

#[test]
fn github_defaults_respect_shared_limits_and_explicit_caps() {
    let mut s = settings(16, 7, 8, MAC.at_first(), 120);
    assert!(has(&s, "--github-sizing=true") && has(&s, "--shared-jobs=16") && has(&s, "--jobs=1"));
    s.macos_jobs = 2;
    assert!(has(&s, "--macos-jobs=1"));
    s.total_disk_gb = 99;
    assert!(has(&s, "--macos-jobs=0"));
    s.total_disk_gb = 120;
    s.macos_jobs = 0;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 0);
    assert_eq!(s.capacity(Some(151)).github_jobs(false), 1);
    s.total = MAC;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 0);
    assert_eq!(s.capacity(Some(151)).github_jobs(false), 3);
    s.memory_gb = 16;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 1);
    assert_eq!(s.capacity(Some(29)).github_jobs(false), 0);
    s.cpus = 3;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 0);
    // (Exactly GitHub's size is enough.)
    s.cpus = 4;
    assert!(s.capacity(Some(151)).github_jobs(true) > 0);
    // A service rolled back before shared limits: as many jobs as its CPUs, then its memory, hold.
    let by_cpus = settings(10, 4, 8, Resources { cpus: 8, memory_gb: 32 }, 1000);
    assert!(has(&by_cpus, "--jobs=2"), "{:?}", by_cpus.flags());
    let by_memory = settings(10, 2, 8, Resources { cpus: 16, memory_gb: 16 }, 1000);
    assert!(has(&by_memory, "--jobs=2"), "{:?}", by_memory.flags());
}

#[test]
fn caches_are_automatic_until_a_limit_is_chosen_and_x64_is_asked_for() {
    let mut s = settings(16, 4, 8, MAC, 120);
    assert!(!s.flags().iter().any(|f| f.starts_with("--cache-gb") || f.starts_with("--x64")));
    assert!(has(&s, "--image=slim"));
    s.cache_gb = 50;
    s.x64_jobs = true;
    s.slim = false;
    assert!(has(&s, "--cache-gb=50") && has(&s, "--x64-jobs=true") && has(&s, "--image=full"));
    // (Off a Mac: no macOS jobs, no Rosetta; the legacy count as with no macOS VM.)
    s.macos_jobs = 2;
    s.total_disk_gb = 200;
    let off = s.flags_for(false);
    assert!(!off.iter().any(|f| f.starts_with("--macos-jobs") || f.starts_with("--x64")));
    assert!(off.contains(&"--cache-gb=50".to_string()) && off.contains(&"--jobs=3".to_string()));
    assert!(has(&s, "--jobs=2") && has(&s, "--macos-jobs=2"));
}

#[test]
fn room_for_a_job_of_githubs_size_raises_only_the_limits_that_need_it() {
    let mut s = settings(16, 7, 8, MAC.at_first(), 60);
    let before = s.clone();
    s.allow_job(Resources { cpus: 8, memory_gb: 8 }, true);
    assert_eq!(s, before);
    s.allow_job(Resources { cpus: 3, memory_gb: 64 }, true);
    assert_eq!(s, before);
    s.allow_job(MAC, true);
    assert_eq!(s.total, Resources { cpus: 7, memory_gb: 16 });
    assert_eq!((s.cpus, s.memory_gb), (7, 16));
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 1);
    assert_eq!((s.total_disk_gb, s.disk_gb), (60, 20));
    assert!(has(&s, "--jobs=1"));
    let mut small = settings(1, 1, 2, Resources { cpus: 2, memory_gb: 4 }, 60);
    // (A private repository's first: 2 CPUs and 8 GB.)
    small.allow_job(Resources { cpus: 4, memory_gb: 16 }, false);
    assert_eq!((small.total, small.cpus, small.memory_gb), (Resources { cpus: 2, memory_gb: 8 }, 2, 8));
    small.allow_job(Resources { cpus: 4, memory_gb: 16 }, true);
    assert_eq!((small.total, small.cpus, small.memory_gb), (Resources { cpus: 4, memory_gb: 16 }, 4, 16));
}

/// Where a job of GitHub's size gets no room by what is given, on a computer that has it, a button makes some: for a private
/// repository's before a public one's. What no setting changes is said.
#[test]
fn a_computer_that_gives_a_job_too_little_offers_to_make_room() {
    let pc = Resources { cpus: 4, memory_gb: 15 };
    let of = |cpus: u32, memory_gb: u32, total: Resources| settings(2, cpus, memory_gb, total, 200);
    let asks = |kind: &str, needs: &str, has: &str| Some(Allow { public: kind == "public", why: format!("A job from a {kind} repository needs {needs}. You allow {has} per job."), label: format!("Allow {needs} per job") });
    // Half of a "16 GB" PC, as it was at first before 0.34.0; each limit alone, and both; enough. Only what is too little is named.
    let (memory, cores) = (asks("private", "8 GB of memory", "7 GB"), asks("private", "2 cores", "1 core"));
    assert_eq!(of(2, 7, Resources { cpus: 2, memory_gb: 7 }).room_to_make(pc), memory);
    for s in [of(2, 7, pc), of(2, 8, Resources { cpus: 2, memory_gb: 7 })] { assert_eq!(s.room_to_make(pc), memory, "{s:?}") }
    for s in [of(1, 8, pc), of(2, 8, Resources { cpus: 1, memory_gb: 8 })] { assert_eq!(s.room_to_make(pc), cores, "{s:?}") }
    assert_eq!(of(1, 4, pc).room_to_make(pc), asks("private", "2 cores and 8 GB of memory", "1 core and 4 GB"));
    assert_eq!(of(2, 8, Resources { cpus: 2, memory_gb: 8 }).room_to_make(pc), None);
    // One of 32 GB: then a public repository's; nothing once both fit.
    let big = Resources { cpus: 8, memory_gb: 31 };
    let mut s = of(4, 7, Resources { cpus: 4, memory_gb: 15 });
    assert_eq!(s.room_to_make(big), memory);
    s.allow_job(big, false);
    assert_eq!((s.room_to_make(big), s.memory_gb), (asks("public", "16 GB of memory", "8 GB"), 8));
    s.allow_job(big, true);
    assert_eq!((s.room_to_make(big), s.total, s.memory_gb), (None, Resources { cpus: 4, memory_gb: 16 }, 16));
    // More than it has: whose, and how much it has.
    assert_eq!(Settings::beyond(pc, "PC").as_deref(), Some("A job from a public repository needs 16 GB of memory. This PC has 15 GB."));
    assert_eq!(Settings::beyond(Resources { cpus: 4, memory_gb: 7 }, "computer").as_deref(), Some("A job from a private repository needs 8 GB of memory. This computer has 7 GB."));
    assert_eq!(Settings::beyond(Resources { cpus: 2, memory_gb: 8 }, "computer").as_deref(), Some("A job from a public repository needs 4 cores and 16 GB of memory. This computer has 2 cores and 8 GB."));
    assert_eq!(Settings::beyond(big, "PC"), None);
    // GitHub's image is larger for x64.
    assert!(image_words("x86_64").contains("takes about 55 GB; Slim") && image_words("aarch64").contains("takes about 32 GB; Slim"));
}

#[test]
fn existing_settings_keep_half_until_changed_and_save_round_trips() {
    let mut k = Kept { jobs: Some(16), cpus: Some(7), memory_gb: Some(8), disk_gb: Some(20), ..Kept::default() };
    // (One 100 GB macOS VM and six 20 GB Linux VMs, or seven Linux VMs on their own.)
    assert_eq!(Settings::load(&k, MAC).total_disk_gb, 220);
    k.macos_jobs = Some(0);
    let mut s = Settings::load(&k, MAC);
    assert_eq!(s.total_disk_gb, 140);
    s.total_disk_gb = 60;
    assert!(has(&s, "--total-disk-gb=60"));
    assert_eq!(s.total, Resources { cpus: 7, memory_gb: 12 });
    assert_eq!(s.capacity(Some(151)).jobs(), 1);
    s.total = MAC;
    let full = s.capacity(Some(151));
    assert_eq!(full.jobs(), 3);
    assert_eq!(full.standard(), Resources { cpus: 4, memory_gb: 8 });
    assert_eq!(full.peak(), MAC);
    assert!(has(&s, "--total-cpus=15") && has(&s, "--total-memory-gb=24"));
    s.save(&mut k);
    assert_eq!(Settings::load(&k, MAC), s);
    s.memory_gb = 16;
    assert_eq!(s.capacity(Some(151)).jobs(), 1);
    s.cpus = 15;
    s.memory_gb = 24;
    assert_eq!(s.capacity(Some(151)).standard(), Resources { cpus: 4, memory_gb: 16 });
    assert!(has(&s, "--cpus=15") && has(&s, "--memory-gb=24"));
}

#[test]
fn kept_values_are_held_within_what_the_computer_has() {
    let k = Kept { total_cpus: Some(99), total_memory_gb: Some(0), jobs: Some(40), cpus: Some(0), memory_gb: Some(99), disk_gb: Some(5), macos_jobs: Some(9), total_disk_gb: Some(1), cache_gb: Some(5000), ..Kept::default() };
    let s = Settings::load(&k, MAC);
    assert_eq!(s.total, Resources { cpus: 15, memory_gb: 2 });
    assert_eq!((s.jobs, s.cpus, s.memory_gb, s.disk_gb, s.macos_jobs, s.total_disk_gb, s.cache_gb), (16, 1, 2, 14, 2, 14, 1000));
    let d = Settings::load(&Kept::default(), MAC);
    assert_eq!((d.total, d.jobs, d.cpus, d.memory_gb, d.disk_gb, d.macos_jobs, d.slim, d.x64_jobs), (MAC.at_first(), 2, 4, 12, 60, 2, false, false));
    assert_eq!(d.total_disk_gb, 2 * 60 + 40);
    // (One macOS job at once, kept before: as many as fit now. None stays none.)
    assert_eq!([0, 1, 2].map(|n| Settings::load(&Kept { macos_jobs: Some(n), ..Kept::default() }, MAC).macos_jobs), [0, 2, 2]);
    let big = Kept { total_disk_gb: Some(20000), disk_gb: Some(5000), ..Kept::default() };
    assert_eq!((Settings::load(&big, MAC).total_disk_gb, Settings::load(&big, MAC).disk_gb), (16000, 1000));
    assert_eq!(Resources { cpus: 1, memory_gb: 1 }.at_first(), Resources { cpus: 1, memory_gb: 2 });
}

/// What computers say they have, as Windows and Linux say it (a "16 GB" PC: 15), and what the app gives jobs at first: from
/// 16 GB on one job of a private repository fits, from 32 GB on one of a public repository, each as GitHub sizes it. A
/// computer with no more than such a job takes keeps half.
#[test]
fn what_a_computer_gives_jobs_at_first_fits_one_of_github_s_size() {
    for ((cpus, memory_gb), (gives_cpus, gives_gb), private, public) in [
        ((2, 3), (1, 2), 0, 0), ((4, 7), (2, 3), 0, 0), ((8, 11), (4, 5), 0, 0), ((2, 15), (1, 7), 0, 0),
        ((3, 12), (2, 8), 1, 0), ((4, 13), (2, 8), 1, 0), ((4, 15), (2, 8), 1, 0), ((8, 15), (4, 8), 1, 0), ((8, 16), (4, 8), 1, 0),
        ((8, 23), (4, 11), 1, 0), ((4, 31), (2, 15), 1, 0), ((8, 27), (4, 13), 1, 0),
        ((6, 28), (4, 16), 2, 1), ((6, 31), (4, 16), 2, 1), ((16, 31), (8, 16), 2, 1), ((16, 32), (8, 16), 2, 1), ((24, 63), (12, 31), 2, 1),
    ] {
        let s = Settings::load(&Kept::default(), Resources { cpus, memory_gb });
        let c = s.capacity(None);
        assert_eq!((s.total, c.github_jobs(false), c.github_jobs(true)), (Resources { cpus: gives_cpus, memory_gb: gives_gb }, private, public), "of {cpus} CPUs and {memory_gb} GB");
    }
    // (What was saved stays, whatever fits.)
    let kept = Kept { total_cpus: Some(2), total_memory_gb: Some(7), ..Kept::default() };
    assert_eq!(Settings::load(&kept, Resources { cpus: 4, memory_gb: 15 }).total, Resources { cpus: 2, memory_gb: 7 });
}

#[test]
fn disk_reserve_and_job_count_limit_the_preview() {
    let mut s = settings(16, 4, 8, MAC, 120);
    assert_eq!(s.capacity(Some(29)).jobs(), 0);
    assert_eq!(s.capacity(Some(50)).jobs(), 2);
    assert_eq!(s.capacity(None).jobs(), 3);
    s.total_disk_gb = 14;
    assert!(s.valid());
    assert!(has(&s, "--disk-gb=14"));
    assert_eq!(s.capacity(Some(24)).jobs(), 1);
    s.total_disk_gb = 13;
    assert!(!s.valid());
    s.total_disk_gb = 16001;
    assert!(!s.valid());
    s.total_disk_gb = 16000;
    assert!(s.valid());
    s.total_disk_gb = 39;
    assert_eq!(s.capacity(Some(151)).jobs(), 1);
    s.total_disk_gb = 40;
    assert_eq!(s.capacity(Some(151)).jobs(), 2);
    s.jobs = 1;
    assert_eq!(s.capacity(Some(151)).peak(), Resources { cpus: 4, memory_gb: 8 });
    s.total.cpus = 3;
    assert!(!s.valid());
    s.total.cpus = 15;
    s.total.memory_gb = 7;
    assert!(!s.valid());
    // (No job size at all: no jobs, not a division by nothing.)
    let none = Capacity { slots: 4, available: MAC, per_job: Resources { cpus: 0, memory_gb: 8 }, grows: false };
    assert_eq!(none.jobs(), 0);
    assert_eq!(Capacity { per_job: Resources { cpus: 4, memory_gb: 0 }, ..none }.jobs(), 0);
}

#[test]
fn what_keeps_more_jobs_out_is_said_with_its_numbers() {
    // (12 cores and 24 GB: 3 of a private repository's jobs, 1 of a public one's; and so much disk for theirs.)
    let of = |jobs: u32, disk: u32, total: u32| Settings { disk_gb: disk, ..settings(jobs, 4, 16, Resources { cpus: 12, memory_gb: 24 }, total) };
    assert_eq!(of(16, 14, 200).held(None), None);
    assert_eq!(of(2, 14, 200).held(None).as_deref(), Some("Limited to 2 jobs at once."));
    assert_eq!(of(1, 14, 200).held(Some(500)).as_deref(), Some("Limited to 1 job at once."));
    assert_eq!(of(16, 14, 20).held(Some(67)).as_deref(), Some("Job disks are limited to 20 GB. That fits 1 job: each needs 14 GB."));
    assert_eq!(of(16, 14, 20).held(None).as_deref(), Some("Job disks are limited to 20 GB. That fits 1 job: each needs 14 GB."));
    assert_eq!(of(16, 14, 200).held(Some(40)).as_deref(), Some("40 GB is free on this disk. That fits 2 jobs: each needs 14 GB, and 10 GB stays free."));
    assert_eq!(of(16, 14, 200).held(Some(12)).as_deref(), Some("12 GB is free on this disk. That fits no jobs: each needs 14 GB, and 10 GB stays free."));
    assert_eq!((of(16, 14, 200).capacity(None).room_for(false), of(16, 14, 200).capacity(None).room_for(true)), (3, 1));
    assert_eq!(Capacity { slots: 9, available: Resources { cpus: 12, memory_gb: 12 }, per_job: MAC, grows: true }.room_for(true), 0);
    let pc = Resources { cpus: 12, memory_gb: 31 };
    let fits = |s: &Settings, machine: Resources, status: Option<&Status>| { let f = api::fits(s, machine, "PC", status); (f.private, f.public, f.held, f.make.map(|m| m.0)) };
    let said = |private: &str, public: &str, held: Option<&str>, make: Option<bool>| (private.to_string(), public.to_string(), held.map(str::to_string), make);
    assert_eq!(fits(&of(16, 14, 20), pc, None), said("1 job", "1 job", Some("Job disks are limited to 20 GB. That fits 1 job: each needs 14 GB."), None));
    // (Settings that cannot be: what is wrong with them is said, not this.)
    assert_eq!(fits(&Settings { cpus: 13, ..of(1, 14, 200) }, Resources { cpus: 12, memory_gb: 15 }, None), said("1 job", "1 job", None, None));
    assert_eq!(fits(&of(16, 14, 200), pc, Some(&status("on", 2, &[], "[]"))), said("3 jobs", "1 job", None, None));
    // Too little for each, on a PC that has it: a button makes room. On one that has only a private repository's: that, and
    // what stays out however it is set, after what else keeps jobs out.
    let too_little = "A job from a private repository needs 8 GB of memory. You allow 7 GB per job.";
    assert_eq!(fits(&Settings { memory_gb: 7, ..of(2, 14, 200) }, pc, None), said("None", "None", Some(too_little), Some(false)));
    let small = Resources { cpus: 4, memory_gb: 15 };
    let little = settings(1, 2, 7, Resources { cpus: 4, memory_gb: 15 }, 200);
    let beyond = "A job from a public repository needs 16 GB of memory. This PC has 15 GB.";
    assert_eq!(fits(&little, small, None), said("None", "None", Some(&format!("{too_little} {beyond}")), Some(false)));
    assert_eq!(fits(&Settings { memory_gb: 8, ..little }, small, None), said("1 job", "None", Some(beyond), None));
    assert_eq!(fits(&Settings { memory_gb: 8, jobs: 2, total_disk_gb: 20, ..settings(1, 2, 8, Resources { cpus: 4, memory_gb: 16 }, 20) }, small, None).2.as_deref(), Some(format!("Job disks are limited to 20 GB. That fits 1 job: each needs 20 GB. {beyond}").as_str()));
}

fn room(json: &str) -> Room { serde_json::from_str(json).unwrap() }

#[test]
fn menu_uses_remaining_resources_and_image_readiness() {
    let r = |cpu: u32, mb: u32, linux: u32| room(&format!(r#"{{"jobs":7,"cpus":{cpu},"memory_mb":{mb},"job_cpus":7,"job_memory_mb":8192,"linux_jobs":{linux},"macos_jobs":2}}"#));
    assert_eq!(r(7, 12288, 7).linux_count(), 1);
    assert_eq!(r(3, 12288, 7).linux_count(), 0);
    assert_eq!(r(7, 4096, 7).linux_count(), 0);
    assert_eq!(r(15, 24576, 0).linux_count(), 0);
    assert_eq!(r(15, 24576, 7).mac_count(), Some(2));
    assert_eq!(r(7, 12288, 7).mac_count(), Some(1));
    assert_eq!(room(r#"{"jobs":3,"cpus":16,"memory_mb":65536,"job_cpus":4,"job_memory_mb":16384}"#).linux_count(), 3);
    assert_eq!(room(r#"{"jobs":3,"cpus":16,"memory_mb":65536,"job_cpus":4,"job_memory_mb":16384}"#).mac_count(), None);
}

#[test]
fn growing_vms_count_as_the_control_plane_does() {
    let json = r#"{"jobs":16,"cpus":12,"memory_mb":16384,"job_cpus":7,"job_memory_mb":16384,"github_sizing":true,"grows":true,"macos_jobs":1}"#;
    let r = room(json);
    assert_eq!((r.github_count(true), r.github_count(false), r.linux_count(), r.mac_count()), (2, 4, 2, Some(1)));
    assert_eq!(room(&json.replace(r#""grows":true,"#, "")).github_count(true), 1);
    // (Counted at half, one GB at least.)
    let tiny = Capacity { slots: 9, available: Resources { cpus: 9, memory_gb: 3 }, per_job: Resources { cpus: 1, memory_gb: 1 }, grows: true };
    assert_eq!(tiny.jobs(), 3);
}

fn status(state: &str, linux: u32, notes: &[&str], running: &str) -> Status {
    serde_json::from_str(&format!(r#"{{"state":"{state}","room":{{"jobs":2,"linux_jobs":{linux},"cpus":12,"memory_mb":16384,"job_cpus":4,"job_memory_mb":8192,"notes":{}}},"running":{running}}}"#,
        serde_json::to_string(notes).unwrap())).unwrap()
}

#[test]
fn a_computer_on_with_no_room_for_a_reason_cannot_take_jobs() {
    assert!(status("on", 0, &["No jobs: ghcr.io: operation timed out."], "[]").blocked());
    assert!(!status("on", 2, &["No x64 jobs: ghcr.io: operation timed out."], "[]").blocked(), "room for Linux jobs");
    assert!(!status("on", 0, &["Paused: no new jobs."], "[]").blocked(), "paused is said apart");
    assert!(!status("on", 0, &[], "[]").blocked(), "no reason given");
    assert!(!status("paused", 0, &["No jobs: ghcr.io: operation timed out."], "[]").blocked());
    let busy = r#"[{"name":"j1","os":"linux","cpu":4,"memory_mb":8192}]"#;
    assert!(!status("on", 0, &["No jobs: ghcr.io: operation timed out."], busy).blocked(), "its own jobs running");
    assert!(!serde_json::from_str::<Status>(r#"{"state":"on"}"#).unwrap().blocked());
}

/// A computer on, in a CI called `name` that says these things are left, with this besides (its image, its room).
fn said(name: &str, lacks: serde_json::Value, more: serde_json::Value) -> Status {
    let mut s = serde_json::json!({ "state": "on", "running": [], "image": { "state": "made" }, "joins": [{ "plane": "https://ci.example", "host": "h1", "runner": "computers", "state": "on", "name": name, "lacks": lacks }] });
    for (k, v) in more.as_object().unwrap() { s[k] = v.clone() }
    serde_json::from_value(s).unwrap()
}
fn lack(what: &str) -> serde_json::Value {
    let page = format!("https://ci.example/{what}");
    match what {
        "github" => serde_json::json!({ "what": what, "title": "Acme is not connected to GitHub yet", "detail": "No jobs can come until it is.", "button": "Connect GitHub", "page": page }),
        "off" => serde_json::json!({ "what": what, "title": "No jobs are sent to this PC", "detail": "Your computers are not in the order that jobs go by.", "button": "Change the order", "page": page }),
        "arch" => serde_json::json!({ "what": what, "title": "Jobs with runs-on: superci wait", "detail": "They ask for an arm64 machine, and this PC runs x64 ones. Nothing else is connected that can run them.", "button": "Fix this", "page": page }),
        _ => serde_json::json!({ "what": what, "title": "GitHub comes first", "detail": "Jobs that GitHub can take go there before this PC.", "button": "Change the order", "page": page }),
    }
}

#[test]
fn a_computer_is_ready_only_once_a_job_can_come_to_it() {
    use serde_json::json;
    let is = |s: &Status| (s.unheard(), s.getting_ready(), s.blocked());
    // Its CI not connected to GitHub, or no job sent here: none can come at all, whatever else is so.
    for what in ["github", "off"] { assert_eq!(is(&said("Acme", json!([lack("order"), lack(what)]), json!({}))), (true, false, false), "{what}") }
    // Some skip it, or another place is asked first: others come.
    for what in ["arch", "order"] { assert_eq!(is(&said("Acme", json!([lack(what)]), json!({}))), (false, false, false), "{what}") }
    assert_eq!(is(&said("Acme", json!([]), json!({}))), (false, false, false));
    // Jobs running, paused, not reached: said by those.
    let github = || json!([lack("github")]);
    assert!(!said("Acme", github(), json!({ "running": [{ "name": "j1", "os": "linux", "cpu": 2, "memory_mb": 8192 }] })).unheard());
    assert!(!said("Acme", github(), json!({ "state": "paused" })).unheard());
    // In several: only when none of those that answer can send any. (What one said before it stopped answering is not said.)
    let two = |second: serde_json::Value| { let mut j = vec![json!({ "plane": "https://ci.example", "host": "h1", "runner": "computers", "state": "on", "lacks": [lack("github")] })]; j.push(second); said("", json!([]), json!({ "joins": j })) };
    let other = |state: &str, lacks: serde_json::Value| json!({ "plane": "https://ci2.example", "host": "h2", "runner": "computers", "state": state, "lacks": lacks });
    assert!(!two(other("on", json!([]))).unheard() && two(other("on", json!([lack("off")]))).unheard());
    let gone = two(other("off", json!([lack("off")])));
    assert!(gone.unheard() && gone.lacks().len() == 1);
    assert!(!said("", json!([]), json!({ "joins": [other("off", json!([lack("off")]))] })).unheard());
    // One from before says nothing of it.
    let before = said("", json!([]), json!({ "joins": [{ "plane": "https://ci.example", "host": "h1", "runner": "computers", "state": "on" }] }));
    assert_eq!((is(&before), before.lacks().len(), before.joins.as_ref().unwrap()[0].title()), ((false, false, false), 0, "computers"));
    assert_eq!((said("Acme", json!([]), json!({})).joins.unwrap()[0].title(), said("", json!([]), json!({})).joins.unwrap()[0].title()), ("Acme", "computers"));
    // Its image being made: none fits yet, which is no fault; what it lacks besides is.
    let making = |more: serde_json::Value| { let mut m = json!({ "image": { "state": "making" }, "room": { "jobs": 2, "linux_jobs": 0, "cpus": 8, "memory_mb": 16384, "job_cpus": 4, "job_memory_mb": 8192, "notes": [] } }); for (k, v) in more.as_object().unwrap() { m[k] = v.clone() } said("Acme", json!([]), m) };
    assert_eq!(is(&making(json!({}))), (false, true, false));
    assert!(!making(json!({ "state": "off" })).getting_ready() && !making(json!({ "image": { "state": "failed" } })).getting_ready());
}

#[test]
fn how_far_an_image_is_is_said_short() {
    let of = |said: Option<&str>| Making { state: "making".into(), said: said.map(str::to_string) }.progress();
    assert_eq!(of(Some("layer 3 of 16, 86 of 172 MB")), (Some(2.5 / 16.0), "Downloading the image · layer 3 of 16".into()));
    assert_eq!(of(Some("layer 1 of 4")), (Some(0.0), "Downloading the image · layer 1 of 4".into()));
    // (A layer whose own part is not said, or not as numbers: counted from its start.)
    for rest in ["soon", "about 86 of 172 MB", "86 MB", "86 of 0 MB"] { assert_eq!(of(Some(&format!("layer 3 of 16, {rest}"))), (Some(2.0 / 16.0), "Downloading the image · layer 3 of 16".into()), "{rest}") }
    assert_eq!(of(Some("layer 4 of 4, 9 of 3 MB")), (Some(1.0), "Downloading the image · layer 4 of 4".into()));
    assert_eq!(of(Some("layer 9 of 4, x of 0 MB")), (Some(1.0), "Downloading the image · layer 9 of 4".into()));
    assert_eq!(of(Some("layer 2 of 0")), (None, "layer 2 of 0".into()));
    assert_eq!(of(Some("Unpacking 12 GB")), (None, "Unpacking 12 GB".into()));
    for none in [None, Some(""), Some(" ")] { assert_eq!(of(none), (None, "Preparing the image…".into())) }
}

#[test]
fn what_it_takes_on_the_disk_is_said_part_by_part() {
    let g = 1u64 << 30;
    for (bytes, words) in [(0, "0 GB"), (1, "under 0.1 GB"), (g / 2, "0.5 GB"), (g, "1 GB"), (g * 14 / 10, "1.4 GB"), (g * 996 / 100, "10 GB"), (g * 32 + g / 2, "33 GB"), (g * 61, "61 GB")] { assert_eq!(gb(bytes), words, "{bytes}") }
    let t: Takes = serde_json::from_value(serde_json::json!({ "linux": 32 * g, "x64": 0, "caches": g / 2, "downloads": 1 << 20, "jobs": 3 * g, "all": 35 * g + g / 2 })).unwrap();
    assert_eq!(t.parts(), [("Linux image", 32 * g), ("Caches and artifacts", g / 2), ("Running jobs", 3 * g)]);
    let all = Takes { linux: g, x64: g, macos: g, own_images: g, downloads: g, caches: g, jobs: g, all: 7 * g };
    assert_eq!(all.parts().iter().map(|(n, _)| *n).collect::<Vec<_>>(), ["Linux image", "x64 Linux image", "macOS image", "Your own images", "Downloads, until the image is made", "Caches and artifacts", "Running jobs"]);
}

const X64: &str = "No x64 jobs: GitHub's full image needs about 66 GB and a job 20 GB, with 10 GB kept free; 91 GB is free here. Free some room, lower --disk-gb, or use --image=slim (fewer tools, about 3 GB).";

#[test]
fn disk_notes_say_the_shortfall_against_the_disk_free_now() {
    let i = Issue::of(X64, Some(68));
    assert_eq!((i.title.as_str(), i.detail.as_str()), ("No x64 jobs", "Needs 28 GB more disk"));
    assert_eq!(i.fixes, vec![Page::Resources, Page::Images]);
    assert_eq!(Issue::of(X64, None).detail, "Needs 5 GB more disk");
    assert_eq!(Issue::of(X64, Some(200)).detail, "Not enough disk");
    assert_eq!(Issue::of(X64, Some(96)).detail, "Not enough disk");
    assert_eq!(Issue::of(X64, Some(95)).detail, "Needs 1 GB more disk");
    let mac = Issue::of("No macOS jobs: their image needs about 60 GB here while it is made, with 10 GB kept free, and 41 GB is free. Free some room, or --macos-jobs=0.", Some(41));
    assert_eq!((mac.title.as_str(), mac.detail.as_str(), mac.fixes.clone()), ("No macOS jobs", "Needs 29 GB more disk", vec![Page::Images]));
    // (A job's own disk alone, its image being there.)
    let job = Issue::of("No further jobs: a job's disk is 60 GB, with 10 GB kept free; 12 GB is free here. Free some room, or lower --disk-gb.", Some(12));
    assert_eq!((job.title.as_str(), job.detail.as_str(), job.fixes), ("No further jobs", "Needs 58 GB more disk", vec![Page::Resources, Page::Images]));
    let grown = Issue::of("No macOS jobs: the disk of one can grow to 100 GB, with 10 GB kept free; 41 GB is free here.", None);
    assert_eq!((grown.detail.as_str(), grown.fixes), ("Needs 69 GB more disk", vec![Page::Images]));
}

#[test]
fn other_notes_keep_their_first_clause_and_offer_no_page() {
    let memory = Issue::of("No further jobs while this Mac is short of memory.", None);
    assert_eq!((memory.title.as_str(), memory.detail.as_str(), memory.fixes.len()), ("No further jobs while this Mac is short of memory", "", 0));
    let failed = Issue::of("No Linux jobs: could not get superci-image 0.25.3 from ghcr.io. It is tried again in an hour.", None);
    assert_eq!((failed.detail.as_str(), failed.fixes.len()), ("Could not get superci-image 0.25.3 from ghcr.io", 0));
    assert_eq!(Issue::of("No jobs: first part; second part", None).detail, "First part");
    assert_eq!(Issue::of("No jobs: ", None).detail, "");
    let dns = Issue::of("No jobs: supercorp-ai/superci-image: io: failed to lookup address information: nodename nor servname provided, or not known.", None);
    assert_eq!((dns.title.as_str(), dns.detail.as_str()), ("No jobs", "Couldn't download its image"));
    for o in ["Network is unreachable", "DNS error", "Could not resolve host", "Connection refused", "timed out", "No route to host"] {
        assert_eq!(Issue::reason(o, None), "Couldn't download its image", "{o}");
    }
    // (A number not right before its words is not taken for it.)
    assert_eq!(Issue::reason("with 10 GB kept free; much GB is free", None), "With 10 GB kept free");
    assert_eq!(Issue::reason("with x GB kept free; 5 GB is free", None), "With x GB kept free");
    assert_eq!(Issue::reason("with 9 GB kept free; 5 GB is free; a job 2 GB", None), "Needs 6 GB more disk");
}

#[test]
fn pages_are_named_for_the_computer_and_say_what_they_fix() {
    assert_eq!(Page::ThisComputer.title("PC"), "This PC");
    assert_eq!(Page::ALL.map(|p| p.title("Mac")), ["This Mac", "Recent jobs", "Resources", "Images & cache", "Workspaces", "General"]);
    assert_eq!(Page::Resources.fixing("PC"), "Smaller job disks");
    assert_eq!(Page::Images.fixing("PC"), "Image settings");
    assert_eq!(Page::General.fixing("PC"), "General");
}

#[test]
fn the_app_restarts_for_a_newer_one_on_disk_and_is_offered_the_hosts_version() {
    use AppVersion::*;
    assert_eq!(AppVersion::of(Some("0.25.3"), Some("0.25.3"), Some("0.25.3")), Current);
    assert_eq!(AppVersion::of(Some("0.25.4"), Some("0.25.3"), Some("0.25.4")), Restart("0.25.4".into()));
    assert_eq!(AppVersion::of(Some("0.25.10"), Some("0.25.9"), Some("0.25.9")), Available("0.25.10".into()));
    assert_eq!(AppVersion::of(Some("0.25.3"), Some("0.25.4"), Some("0.25.3")), Current);
    assert_eq!(AppVersion::of(None, Some("0.25.3"), None), Current);
    assert_eq!(AppVersion::of(Some("0.26.0"), None, None), Current);
}

#[test]
fn app_and_host_versions_are_distinct() {
    assert_eq!(versions(Some("0.22.0"), Some("0.23.5")), "SuperCI 0.22.0 · Host 0.23.5");
    assert_eq!(versions(Some("0.23.5"), Some("0.23.5")), "SuperCI 0.23.5");
    assert_eq!(versions(Some("0.23.5"), None), "SuperCI 0.23.5");
    assert_eq!(versions(None, Some("0.27.0")), "SuperCI Development · Host 0.27.0");
}

#[test]
fn job_times_say_seconds_minutes_and_hours() {
    assert_eq!([0, 59, 60, 73, 3599, 3600, 4385].map(took), ["0s", "59s", "1m 00s", "1m 13s", "59m 59s", "1h 00m", "1h 13m"]);
    assert_eq!(since(990_000, 1_000_000), "10s");
    assert_eq!(since(1_005_000, 1_000_000), "0s");
    assert_eq!([-5, 0, 59, 60, 3599, 3600, 86399, 86400, 172800].map(recent::ago), ["now", "now", "now", "1 min ago", "59 min ago", "1 hr ago", "23 hr ago", "yesterday", "2 days ago"]);
}

#[test]
fn opening_starts_a_stopped_service_adopts_an_unmarked_one_once_and_leaves_the_rest() {
    use lifecycle::{launch, Launch::*};
    let (app, cli, none) = (HostService { service: true, by_app: true }, HostService { service: true, by_app: false }, HostService { service: false, by_app: false });
    assert_eq!(launch(true, Some(none), true), Start);
    assert_eq!(launch(true, Some(none), false), Start);
    assert_eq!(launch(true, Some(cli), false), Adopt);
    assert_eq!(launch(true, Some(cli), true), Nothing);
    assert_eq!(launch(true, Some(app), true), Nothing);
    assert_eq!(launch(true, Some(app), false), Nothing);
    assert_eq!(launch(false, Some(none), false), Nothing);
    assert_eq!(launch(true, None, false), Nothing);
}

#[test]
fn quitting_stops_only_the_apps_service_and_asks_while_jobs_run() {
    use lifecycle::{quit, Quit::*};
    let (app, cli) = (HostService { service: true, by_app: true }, HostService { service: true, by_app: false });
    assert_eq!(quit(Some(app), 0), Now { stop: true });
    assert_eq!(quit(Some(app), 1), Ask { running: 1 });
    assert_eq!(quit(Some(app), 3), Ask { running: 3 });
    assert_eq!(quit(Some(cli), 2), Now { stop: false });
    assert_eq!(quit(Some(HostService { service: false, by_app: false }), 0), Now { stop: false });
    assert_eq!(quit(Some(HostService { service: false, by_app: true }), 1), Now { stop: false });
    assert_eq!(quit(None, 1), Now { stop: false });
    let (t, d, b) = lifecycle::question(1, "PC");
    assert_eq!(t, "1 job is running on this PC");
    assert_eq!(d, "SuperCI stops when you quit. It can take no new jobs and quit when this one finishes, or stop it now: a stopped job fails.");
    assert_eq!(b, ["Quit When Finished", "Stop Jobs and Quit", "Cancel"]);
    let (t, d, _) = lifecycle::question(2, "computer");
    assert_eq!(t, "2 jobs are running on this computer");
    assert_eq!(d, "SuperCI stops when you quit. It can take no new jobs and quit when these finish, or stop them now: a stopped job fails.");
    assert_eq!([0, 1, 4].map(lifecycle::quitting), ["Quitting after 0 jobs", "Quitting after 1 job", "Quitting after 4 jobs"]);
    assert_eq!(serde_json::from_str::<HostService>(r#"{"service":true,"by_app":false}"#).unwrap(), cli);
    assert!(serde_json::from_str::<HostService>(r#"{"service":true}"#).is_err());
}

const LOG: &str = "/tmp/runner.log";
fn job(console: &str) -> Option<RecentJob> { RecentJob::parse(Path::new(LOG), console) }

#[test]
fn only_the_assigned_job_and_its_own_result_count() {
    let start = "2026-12-12 04:12:10Z: Running job: release-checks\r\n";
    let end = "2026-12-12 04:14:15Z: Job release-checks completed with result: Succeeded\r\n";
    let r = job(&format!("{start}{end}superci-init ended: exit status: 1\n")).unwrap();
    assert_eq!((r.name.as_str(), r.seconds, r.result), ("release-checks", Some(125), Outcome::Passed));
    assert_eq!(r.started, 1_797_048_730);
    assert_eq!(job(&format!("{start}{}", end.replace("Succeeded", "Failed"))).unwrap().result, Outcome::Failed);
    assert_eq!(job(&format!("{start}{}", end.replace("Succeeded", "Canceled"))).unwrap().result, Outcome::Cancelled);
    assert_eq!(job(&format!("{start}{}", end.replace("Succeeded", "Cancelled"))).unwrap().result, Outcome::Cancelled);
    assert_eq!(job(&format!("{start}{}", end.replace("Succeeded", "Skipped"))).unwrap().result, Outcome::Unknown);
    assert_eq!(job(&format!("{start}{}", end.replace("release-checks", "build"))).unwrap().result, Outcome::Unknown);
    // (An end before its start is not its end.)
    assert_eq!(job(&format!("{start}{}", end.replace("04:14:15", "04:12:09"))).unwrap().seconds, None);
    assert!(job("2026-12-12 04:12:07Z: Listening for Jobs\nRunner stopped.").is_none());
    assert!(job(end).is_none());
    assert!(job("2026-12-12 04:12:10Z: Running job: \n").is_none());
    for bad in ["2026-13-12 04:12:10Z", "2026-12-12T04:12:10Z", "2026-12-12 24:12:10Z", "2026-12-32 04:12:10Z", "2026-12-12 04:60:10Z", "2026-00-12 04:12:10Z", "2026-12-00 04:12:10Z", "2026-12-12 04:12:10+", "2026-12-12 04:12:61Z", "2026-1a-12 04:12:10Z", "2026/12/12 04:12:10Z", "2026-12-12 04-12:10Z", "2026-12-12 04:12-10Z"] {
        assert!(job(&format!("{bad}: Running job: x\n")).is_none(), "{bad}");
    }
    assert!(job("2026-12-12 04:12:10Z Running job: x\n").is_none());
    assert_eq!(job("2000-02-29 00:00:00Z: Running job: x\n").unwrap().started, 951_782_400);
    assert_eq!(job("1970-01-01 00:00:00Z: Running job: x\n").unwrap().started, 0);
    assert_eq!(job("2026-03-01 00:00:00Z: Running job: x\n").unwrap().started, 1_772_323_200);
}

#[test]
fn history_links_only_to_the_assigned_github_run() {
    let start = "SuperCI allocation 4 16384 20\n2026-12-12 04:12:10Z: Running job: build\n";
    let j = job(&format!("{start}SuperCI run acme/tools 42 VGVzdA==\n")).unwrap();
    assert_eq!(j.source.as_deref(), Some("acme/tools · Test"));
    assert_eq!(j.run.as_deref(), Some("https://github.com/acme/tools/actions/runs/42"));
    assert_eq!(j.allocation.as_deref(), Some("4 CPUs · 16 GB memory · 20 GB disk limit"));
    assert_eq!(job(&format!("{start}SuperCI run acme/tools 42\n")).unwrap().source.as_deref(), Some("acme/tools"));
    assert_eq!(job(&format!("{start}SuperCI run acme/tools 42 !!\n")).unwrap().source.as_deref(), Some("acme/tools"));
    for bad in ["acme/.. 12", "acme/. 12", "https://example.org 1", "acme/tools 0", "a/b/c 12", "a/b nope", "/b 1", "a/ 1", "a 1", "acme/tools"] {
        assert!(job(&format!("{start}SuperCI run {bad}")).unwrap().run.is_none(), "{bad}");
    }
    assert!(job("SuperCI allocation 4 16384\n2026-12-12 04:12:10Z: Running job: b\n").unwrap().allocation.is_none());
}

#[test]
fn only_known_private_standard_jobs_get_an_estimate() {
    let start = "SuperCI allocation 2 8192 20\n2026-12-12 04:12:10Z: Running job: build\n";
    let done = "2026-12-12 04:13:11Z: Job build completed with result: Succeeded\n";
    let run = "SuperCI run acme/tools 42 VGVzdA==";
    let est = |t: String| job(&t).unwrap().github_estimate();
    assert_eq!(est(format!("{start}{done}{run} true")), Some(0.01));
    assert_eq!(est(format!("{start}{}{run} true", done.replace("04:13:11", "04:12:10"))), Some(0.005));
    assert_eq!(est(format!("{start}{done}{run} false")), None);
    assert_eq!(est(format!("{start}{done}{run}")), None);
    assert_eq!(est(format!("{start}{run} true")), None);
    assert_eq!(est(format!("{}{done}{run} true", start.replace("2 8192", "4 16384"))), None);
    assert_eq!(est(format!("{}{done}{run} true", start.replace("2 8192", "2 4096"))), None);
    assert_eq!(est(format!("{}{done}{run} true", start.replace("2 8192", "1 8192"))), None);
}

#[test]
fn idle_menu_uses_the_most_recent_completion_and_skips_unfinished_jobs() {
    let start = "2026-12-12 04:12:10Z: Running job: build\n";
    let end = "2026-12-12 04:14:15Z: Job build completed with result: Succeeded\n";
    let build = job(&format!("{start}{end}")).unwrap();
    let later = job(&format!("{}{}", start.replace("12:10", "13:10"), end.replace("14:15", "13:15"))).unwrap();
    let unfinished = job(start).unwrap();
    assert!(RecentJob::last_finished(std::slice::from_ref(&unfinished)).is_none());
    let all = [later, unfinished, build];
    let last = RecentJob::last_finished(&all).unwrap();
    assert_eq!(last.seconds, Some(125));
    assert_eq!(last.menu_text(last.started + 185), "Last job · build · Passed 1 min ago");
    let long = job("2026-12-12 04:12:10Z: Running job: a-very-long-job-name-that-goes-on-and-on-and-on\n").unwrap();
    assert_eq!(long.menu_text(long.started), "Last job · a-very-long-job-name-that-goes-on-a… · Result unavailable now");
    let exact = job(&format!("2026-12-12 04:12:10Z: Running job: {}\n", "x".repeat(36))).unwrap();
    assert!(exact.menu_text(0).contains(&"x".repeat(36)));
}

fn temp(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("superci-app-model-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn history_reads_only_local_job_logs_and_orders_by_actual_start() {
    let d = temp("history");
    std::fs::write(d.join("early.log"), "2026-12-12 03:56:18Z: Running job: changes\r\n").unwrap();
    std::fs::write(d.join("unassigned.log"), "Process terminated before connecting.\n").unwrap();
    std::fs::write(d.join("late.log"), "2026-12-12 04:12:10Z: Running job: release-checks\r\n").unwrap();
    std::fs::write(d.join("ignore.txt"), "2026-12-12 05:12:10Z: Running job: ignore\n").unwrap();
    std::fs::create_dir(d.join("dir.log")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(d.join("early.log"), d.join("link.log")).unwrap();
    assert_eq!(RecentJob::read(&d).iter().map(|j| j.name.as_str()).collect::<Vec<_>>(), ["release-checks", "changes"]);
    assert!(RecentJob::read(&d.join("none")).is_empty());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn the_host_folder_is_where_it_last_served_when_it_joined_there() {
    let d = temp("folder");
    assert_eq!(superci_home(Some("/x"), Path::new("/home/a")), Path::new("/x"));
    assert_eq!(superci_home(Some(""), Path::new("/home/a")), Path::new("/home/a/.superci"));
    assert_eq!(superci_home(None, Path::new("/home/a")), Path::new("/home/a/.superci"));
    assert_eq!(host_folder(&d), d.join("host"));
    let other = d.join("elsewhere");
    std::fs::write(d.join("host-at"), format!("{}\n", other.display())).unwrap();
    assert_eq!(host_folder(&d), d.join("host"), "not joined there");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("host.json"), "{}").unwrap();
    assert_eq!(host_folder(&d), other);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn the_folder_says_its_status_join_and_pause() {
    let d = temp("status");
    let f = Folder(d.join("host"));
    assert_eq!(f.status(0), (None, false));
    assert!(!f.joined() && !f.paused() && f.joining(0).is_none());
    f.set_paused(false).unwrap();
    f.set_paused(true).unwrap();
    assert!(f.paused());
    f.set_paused(false).unwrap();
    assert!(!f.paused());
    std::fs::write(f.0.join("host.json"), "{}").unwrap();
    assert!(f.joined());
    std::fs::write(f.0.join("status.json"), r#"{"version":"0.27.0","state":"on","at_ms":100000,"joins":[{"plane":"https://p","host":"h1","runner":"r","state":"on"}],"running":[]}"#).unwrap();
    let (s, fresh) = f.status(119_999);
    assert!(fresh);
    assert_eq!(s.unwrap().joins.unwrap()[0].host, "h1");
    assert!(!f.status(120_000).1);
    std::fs::write(f.0.join("status.json"), "{").unwrap();
    assert_eq!(f.status(0), (None, false));
    std::fs::write(f.0.join("joining.json"), r#"{"state":"joining","code":"ABCD","at_ms":1000}"#).unwrap();
    assert_eq!(f.joining(600_999).unwrap().code.as_deref(), Some("ABCD"));
    assert!(f.joining(601_000).is_none());
    std::fs::write(f.0.join("joining.json"), r#"{"state":"refused","said":"no","at_ms":1000}"#).unwrap();
    assert!(f.joining(1000).is_none());
    // (A pause that cannot be lifted says why.)
    std::fs::remove_file(f.0.join("paused")).ok();
    std::fs::create_dir_all(f.0.join("paused/x")).unwrap();
    assert!(f.set_paused(false).is_err());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn kept_settings_are_written_whole_and_read_back() {
    let d = temp("kept");
    let file = d.join("app/settings.json");
    assert_eq!(Kept::read(&file), Kept::default());
    let mut k = Kept { adopted: Some(true), paused_to_quit: Some(false), ..Kept::default() };
    Settings::load(&k, MAC).save(&mut k);
    k.write(&file).unwrap();
    assert_eq!(Kept::read(&file), k);
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"totalCPUs\"") && text.contains("\"memoryGB\"") && text.contains("\"pausedToQuit\"") && text.contains("\"macosJobs\""));
    assert!(!file.with_extension("part").exists());
    std::fs::write(&file, "not json").unwrap();
    assert_eq!(Kept::read(&file), Kept::default());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn rollback_keeps_the_joined_host_and_restores_missing_programs() {
    assert!(!install_host(&[0, 23, 5], &[0, 23, 6], true));
    assert!(install_host(&[], &[0, 23, 6], true));
    assert!(install_host(&[0, 23, 5], &[0, 23, 6], false));
    assert!(!install_host(&[0, 23, 7], &[0, 23, 6], false));
    assert!(!install_host(&[0, 23, 6], &[0, 23, 6], false));
    assert_eq!(version_numbers("superci-host 0.22.0"), [0, 22, 0, 1]);
    assert_eq!(version_numbers("superci-host 0.22.0-rc.2\n"), [0, 22, 0, 0, 0, 2]);
    assert_eq!(version_numbers("0.25.10"), [0, 25, 10, 1]);
    assert_eq!(version_numbers("v1.x"), [1, 0, 1]);
    assert!(version_numbers("").is_empty() && version_numbers("  ").is_empty());
    assert!(version_numbers("superci-host 0.22.0-rc.1") < version_numbers("superci-host 0.22.0"));
    assert!(version_numbers("0.22.0-rc.1") < version_numbers("0.22.0-rc.2"));
    assert!(version_numbers("0.25.9") < version_numbers("0.25.10"));
}

#[test]
fn the_state_is_said_as_on_a_mac() {
    let st = |json: &str| serde_json::from_str::<Status>(json).unwrap();
    fn now(joined: bool, joining: bool, status: Option<&Status>, fresh: bool, quitting: bool) -> Now<'_> { Now { joined, joining, status, fresh, quitting } }
    let on = st(r#"{"state":"on","running":[]}"#);
    let busy = st(r#"{"state":"on","running":[{"name":"a","os":"linux","cpu":2,"memory_mb":8192},{"name":"b","os":"linux","cpu":2,"memory_mb":8192}]}"#);
    let paused = st(r#"{"state":"paused","running":[]}"#);
    let paused_busy = st(r#"{"state":"paused","running":[{"name":"a","os":"linux","cpu":2,"memory_mb":8192}]}"#);
    let off = st(r#"{"state":"off"}"#);
    let blocked = st(r#"{"state":"on","running":[],"room":{"jobs":2,"linux_jobs":0,"cpus":1,"memory_mb":1024,"job_cpus":4,"job_memory_mb":8192,"notes":["No jobs: ghcr.io: timed out."]}}"#);
    let noted = st(r#"{"state":"on","running":[],"room":{"jobs":2,"linux_jobs":2,"cpus":12,"memory_mb":16384,"job_cpus":4,"job_memory_mb":8192,"notes":["No x64 jobs: x."]}}"#);
    let quiet = st(r#"{"state":"on","running":[],"room":{"jobs":2,"cpus":12,"memory_mb":16384,"job_cpus":4,"job_memory_mb":8192,"notes":[]}}"#);
    let state = |n: Now| n.state();
    assert_eq!(state(now(false, false, Some(&on), true, false)), ("Not paired".into(), Tone::Neutral));
    assert_eq!(state(now(false, true, None, false, false)), ("Waiting for approval".into(), Tone::Neutral));
    assert_eq!(state(now(true, false, Some(&on), false, false)), ("Host stopped".into(), Tone::Warn));
    assert_eq!(state(now(true, false, None, true, false)), ("Host stopped".into(), Tone::Warn));
    assert_eq!(state(now(true, false, Some(&busy), true, true)), ("Quitting after 2 jobs".into(), Tone::Neutral));
    assert_eq!(state(now(true, false, Some(&paused), true, false)), ("Paused".into(), Tone::Neutral));
    assert_eq!(state(now(true, false, Some(&paused_busy), true, false)), ("Paused, finishing 1".into(), Tone::Neutral));
    assert_eq!(state(now(true, false, Some(&off), true, false)), ("Can't reach its control plane".into(), Tone::Warn));
    assert_eq!(state(now(true, false, Some(&busy), true, false)), ("Running".into(), Tone::Good));
    assert_eq!(state(now(true, false, Some(&blocked), true, false)), ("Can't take jobs".into(), Tone::Warn));
    assert_eq!(state(now(true, false, Some(&on), true, false)), ("Ready for jobs".into(), Tone::Good));
    assert_eq!(now(true, false, Some(&blocked), true, false).no_jobs(), "No room for a job now");
    assert_eq!(now(true, false, Some(&on), true, false).no_jobs(), "Idle · waiting for a compatible job");
    assert_eq!(now(true, false, Some(&paused), true, false).no_jobs(), "No jobs running");
    assert_eq!(now(true, false, None, true, false).no_jobs(), "No jobs running");
    // (Its host stopped: it waits for no job.)
    assert_eq!(now(true, false, Some(&on), false, false).no_jobs(), "No jobs running");
    // What its CI lacks, before what this computer does by itself; its image being made, no fault.
    let waits = said("Acme", serde_json::json!([lack("github")]), serde_json::json!({ "image": { "state": "making" } }));
    let skips = said("Acme", serde_json::json!([lack("arch")]), serde_json::json!({}));
    let second = said("Acme", serde_json::json!([lack("order")]), serde_json::json!({}));
    let making = said("Acme", serde_json::json!([]), serde_json::json!({ "image": { "state": "making" } }));
    assert_eq!((state(now(true, false, Some(&waits), true, false)), now(true, false, Some(&waits), true, false).no_jobs()), (("No jobs can come yet".into(), Tone::Warn), "None can come yet"));
    assert_eq!((state(now(true, false, Some(&making), true, false)), now(true, false, Some(&making), true, false).no_jobs()), (("Getting ready".into(), Tone::Neutral), "None yet: their image is being made"));
    for s in [&skips, &second] { assert_eq!(state(now(true, false, Some(s), true, false)), ("Ready for jobs".into(), Tone::Good)) }
    let look = |n: Now| n.look();
    assert_eq!([&waits, &skips, &second, &making].map(|s| look(now(true, false, Some(s), true, false))), [Look::Attention, Look::Attention, Look::Idle, Look::Idle]);
    let mut skips_busy = skips.clone();
    skips_busy.running = busy.running.clone();
    assert_eq!(look(now(true, false, Some(&skips_busy), true, false)), Look::Running);
    assert_eq!(look(now(false, true, None, false, false)), Look::Joining);
    assert_eq!(look(now(false, false, Some(&busy), true, false)), Look::Out);
    assert_eq!(look(now(true, false, Some(&paused), true, false)), Look::Paused);
    assert_eq!(look(now(true, false, Some(&noted), true, false)), Look::Attention);
    assert_eq!(look(now(true, false, Some(&quiet), true, false)), Look::Idle);
    assert_eq!(look(now(true, false, Some(&on), true, false)), Look::Idle);
    assert_eq!(look(now(true, false, Some(&busy), true, false)), Look::Running);
    assert_eq!(look(now(true, false, Some(&off), true, false)), Look::Attention);
    assert_eq!(look(now(true, false, Some(&on), false, false)), Look::Attention);
    assert_eq!(now(true, false, Some(&busy), true, false).count(), 2);
    assert_eq!(now(true, false, Some(&busy), false, false).count(), 0);
    assert_eq!(now(false, false, Some(&busy), true, false).count(), 0);
    assert_eq!([Look::Out, Look::Joining, Look::Idle, Look::Running, Look::Paused, Look::Attention].map(Look::icon),
        ["dev.superci.SuperCI-out-symbolic", "dev.superci.SuperCI-joining-symbolic", "dev.superci.SuperCI-idle-symbolic", "dev.superci.SuperCI-running-symbolic", "dev.superci.SuperCI-paused-symbolic", "dev.superci.SuperCI-attention-symbolic"]);
}

#[test]
fn the_pages_say_where_the_computer_stands_what_to_do_first_and_its_jobs() {
    use view::{view, Seen};
    fn seen<'a>(joined: bool, joining: Option<&'a Joining>, status: Option<&'a Status>, fresh: bool, paused: bool, quitting: bool) -> Seen<'a> {
        Seen { computer: "build-box", machine: Resources { cpus: 8, memory_gb: 32 }, joined, joining, status, fresh, paused, quitting, recent: &[], now_ms: 1_000_000 }
    }
    // Not paired: pair first; a code waiting, said with where it is approved.
    let v = view(&seen(false, None, None, false, false, false));
    assert_eq!((v.computer.as_str(), v.machine.as_str(), v.state.as_str(), v.tone, v.look, v.primary, v.count), ("build-box", "8 cores · 32 GB RAM", "Not paired", "neutral", "out", "pair", 0));
    assert!(v.pairing.is_none() && v.issues.is_empty() && v.jobs.is_empty() && v.allocated.is_empty() && v.cis.is_empty() && v.recent.is_empty());
    assert_eq!(v.no_jobs, "No jobs running");
    let j: Joining = serde_json::from_str(r#"{"state":"waiting","code":"ABCD-EFGH"}"#).unwrap();
    let v = view(&seen(false, Some(&j), None, false, false, false));
    assert_eq!((v.state.as_str(), v.look), ("Waiting for approval", "joining"));
    assert_eq!(v.pairing.unwrap(), view::Pairing { code: "ABCD-EFGH".into(), hint: "Approve on your dashboard: Providers → Your computers, or superci hosts approve.".into() });
    let no_code: Joining = serde_json::from_str(r#"{"state":"waiting"}"#).unwrap();
    assert_eq!(view(&seen(false, Some(&no_code), None, false, false, false)).pairing.unwrap().code, "…");
    // Joined, its host stopped: start it.
    let on = status("on", 2, &[], r#"[{"name":"j1","os":"linux","cpu":4,"memory_mb":8192,"repo":"acme/app","title":"build (1)","started_ms":940000,"steps":"/jobs/j1/steps"},{"name":"j2","os":"linux","cpu":2,"memory_mb":4096}]"#);
    let v = view(&seen(true, None, Some(&on), false, false, false));
    assert_eq!((v.state.as_str(), v.tone, v.primary, v.count), ("Host stopped", "warn", "start", 0));
    assert!(v.jobs.is_empty() && v.allocated.is_empty());
    // Running: pause; its jobs, each with its repository, size and time; what it keeps for jobs.
    let v = view(&seen(true, None, Some(&on), true, false, false));
    assert_eq!((v.state.as_str(), v.tone, v.look, v.primary, v.count), ("Running", "good", "running", "pause", 2));
    assert_eq!(v.jobs, [view::JobView { title: "build (1)".into(), detail: "acme/app · 4 CPUs · 8 GB · for 1m 00s".into(), steps: Some("/jobs/j1/steps".into()) }, view::JobView { title: "j2".into(), detail: "2 CPUs · 4 GB".into(), steps: None }]);
    let rows = |v: &view::View| v.allocated.iter().map(|r| (r.title.clone(), r.detail.clone())).collect::<Vec<_>>();
    let two = [("Room for more".to_string(), "2 of a private repository's jobs, or none of a public one's".to_string()), ("Left for them".into(), "12 cores · 16 GB memory".into())];
    assert_eq!(rows(&v), two);
    assert!(v.takes.is_empty() && v.image.is_none());
    // (Enough for one of a public repository's too.)
    let mut more = on.clone();
    more.room.as_mut().unwrap().job_memory_mb = 16384;
    assert_eq!(rows(&view(&seen(true, None, Some(&more), true, false, false)))[0].1, "2 of a private repository's jobs, or 1 of a public one's");
    // Paused: resume; quitting: keep running.
    assert_eq!(view(&seen(true, None, Some(&on), true, true, false)).primary, "resume");
    let v = view(&seen(true, None, Some(&on), true, false, true));
    assert_eq!((v.primary, v.state.as_str()), ("keep-running", "Quitting after 2 jobs"));
    // Something to look at: said, with the page that fixes it and the free disk.
    let mut full = status("on", 0, &["No jobs: this computer has 3 GB free on its disk, and a job needs 20 GB."], "[]");
    full.room.as_mut().unwrap().free_disk_gb = Some(3);
    let v = view(&seen(true, None, Some(&full), true, false, false));
    assert_eq!((v.state.as_str(), v.look, v.no_jobs.as_str()), ("Can't take jobs", "attention", "No room for a job now"));
    assert_eq!(v.issues.len(), 1);
    assert_eq!(v.issues[0].fixes.iter().map(|f| (f.page, f.label.as_str())).collect::<Vec<_>>(), Issue::of(&full.room.as_ref().unwrap().notes.as_ref().unwrap()[0], Some(3)).fixes.into_iter().map(|p| (view::page_name(p), p.fixing("computer"))).collect::<Vec<_>>().iter().map(|(a, b)| (*a, b.as_str())).collect::<Vec<_>>());
    assert_eq!(rows(&v)[2], ("Disk".into(), "3 GB free".into()));
    // What SuperCI takes on the disk, beside what is free, and of what.
    full.takes = Some(Takes { linux: 32 << 30, jobs: 5 << 30, all: 37 << 30, ..Takes::default() });
    let v = view(&seen(true, None, Some(&full), true, false, false));
    assert_eq!(rows(&v)[2], ("Disk".into(), "SuperCI takes 37 GB · 3 GB free".into()));
    assert_eq!(v.takes, [view::Row { title: "Linux image".into(), detail: "32 GB".into() }, view::Row { title: "Running jobs".into(), detail: "5 GB".into() }]);
    full.room.as_mut().unwrap().free_disk_gb = None;
    assert_eq!(rows(&view(&seen(true, None, Some(&full), true, false, false)))[2].1, "SuperCI takes 37 GB");
    full.takes = Some(Takes::default());
    assert_eq!(rows(&view(&seen(true, None, Some(&full), true, false, false))).len(), 2);
    // Its CIs, as its status says them: by their names, where they say one.
    let mut joined = status("on", 1, &[], "[]");
    let ci = |name: Option<&str>, state: &str| Ci { plane: "https://ci.example".into(), host: "h1".into(), runner: "computers".into(), state: state.into(), name: name.map(str::to_string), lacks: None };
    joined.joins = Some(vec![ci(None, "on"), ci(Some("Acme"), "off")]);
    let v = view(&seen(true, None, Some(&joined), true, false, false));
    let shown = |title: &str, state, tone| view::CiView { title: title.into(), plane: "https://ci.example".into(), state, tone };
    assert_eq!((v.cis, v.no_jobs.as_str(), v.look), (vec![shown("computers", "Paired", "good"), shown("Acme", "Can't reach it", "warn")], "Idle · waiting for a compatible job", "idle"));
}

#[test]
fn what_is_left_until_jobs_come_is_said_first_with_the_page_where_it_is_done() {
    use serde_json::json;
    use view::{view, Fix, IssueView, Seen};
    let shown = |s: &Status, fresh: bool| view(&Seen { computer: "build-box", machine: Resources { cpus: 8, memory_gb: 32 }, joined: true, joining: None, status: Some(s), fresh, paused: false, quitting: false, recent: &[], now_ms: 0 });
    let room = json!({ "jobs": 2, "linux_jobs": 0, "cpus": 8, "memory_mb": 16384, "job_cpus": 4, "job_memory_mb": 8192, "free_disk_gb": 50, "notes": ["No jobs: ghcr.io: timed out."] });
    let s = said("Acme", json!([lack("github"), lack("order")]), json!({ "room": room }));
    let v = shown(&s, true);
    assert_eq!((v.state.as_str(), v.tone, v.look, v.no_jobs.as_str()), ("No jobs can come yet", "warn", "attention", "None can come yet"));
    let fix = |label: &str, url: &str| vec![Fix { page: "", url: Some(url.into()), label: label.into() }];
    assert_eq!(v.issues, [
        IssueView { title: "Acme is not connected to GitHub yet".into(), detail: "No jobs can come until it is.".into(), quiet: false, fixes: fix("Connect GitHub", "https://ci.example/github") },
        IssueView { title: "GitHub comes first".into(), detail: "Jobs that GitHub can take go there before this PC.".into(), quiet: true, fixes: fix("Change the order", "https://ci.example/order") },
        IssueView { title: "No jobs".into(), detail: "Couldn't download its image".into(), quiet: false, fixes: vec![] },
    ]);
    assert_eq!(json!(v)["issues"][0]["fixes"], json!([{ "page": "", "url": "https://ci.example/github", "label": "Connect GitHub" }]));
    // (Nothing of a host that stopped; a button it has no page for is none of this app's.)
    assert!(shown(&s, false).issues.is_empty());
    let none = said("Acme", json!([{ "what": "arch", "title": "t", "detail": "d", "button": "Run x64 jobs too" }, { "what": "off", "title": "t", "detail": "d" }]), json!({}));
    assert!(shown(&none, true).issues.iter().all(|i| i.fixes.is_empty()));
    // What a job gets here is this app's own to change: its page. One that only the dashboard can (more than the PC has) has
    // its page, or none; and only pages of the web are opened.
    let size = |more: serde_json::Value| { let mut l = json!({ "what": "size", "title": "Jobs with runs-on: superci wait", "detail": "They ask for 2 CPUs and 8 GB of memory, and this PC gives a job at most 2 CPUs and 7 GB.", "button": "Give jobs more" }); for (k, v) in more.as_object().unwrap() { l[k] = v.clone() } shown(&said("Acme", json!([l]), json!({})), true).issues[0].clone() };
    assert_eq!((size(json!({})).fixes, size(json!({})).quiet), (vec![Fix { page: "resources", url: None, label: "Give jobs more".into() }], false));
    assert_eq!(size(json!({ "button": "Fix this", "page": "http://localhost:8976/?p=provider&id=machine" })).fixes, fix("Fix this", "http://localhost:8976/?p=provider&id=machine"));
    for no in [json!({ "button": null }), json!({ "page": "file:///C:/Windows/System32/calc.exe" }), json!({ "page": "superci://resources" })] { assert!(size(no.clone()).fixes.is_empty(), "{no}") }
    // Its image being made: how far.
    let v = shown(&said("Acme", json!([]), json!({ "image": { "state": "making", "said": "layer 3 of 16, 86 of 172 MB" } })), true);
    assert_eq!((v.state.as_str(), v.tone, v.look, v.no_jobs.as_str()), ("Getting ready", "neutral", "idle", "None yet: their image is being made"));
    assert_eq!(v.image, Some(view::Making { fraction: Some(2.5 / 16.0), words: "Downloading the image · layer 3 of 16".into() }));
}

#[test]
fn recent_jobs_say_their_outcome_when_how_long_where_and_cost() {
    use view::{view, Seen};
    let passed = job("SuperCI allocation 4 16384 20\n2026-12-12 04:12:10Z: Running job: build\nSuperCI run acme/tools 42 VGVzdA==\n2026-12-12 04:14:15Z: Job build completed with result: Succeeded\n").unwrap();
    let unknown = job("2026-12-12 04:12:10Z: Running job: lint\n").unwrap();
    let mut failed = unknown.clone();
    failed.result = Outcome::Failed;
    let mut cancelled = unknown.clone();
    cancelled.result = Outcome::Cancelled;
    let recent = [passed.clone(), unknown, failed, cancelled];
    let v = view(&Seen { computer: "c", machine: Resources { cpus: 1, memory_gb: 1 }, joined: true, joining: None, status: None, fresh: false, paused: false, quitting: false, recent: &recent, now_ms: 1_797_048_730_000 + 3_600_000 });
    assert_eq!(v.recent.iter().map(|r| r.outcome).collect::<Vec<_>>(), ["passed", "unknown", "failed", "cancelled"]);
    assert_eq!(v.recent[0].name, "build");
    assert!(v.recent[0].detail.starts_with(&format!("Passed · {} · 2m 05s · acme/tools · Test", recent::ago(3600))), "{}", v.recent[0].detail);
    assert_eq!(v.recent[0].log, LOG);
    assert_eq!((v.recent[0].run.clone(), v.recent[0].allocation.clone()), (passed.run.clone(), passed.allocation.clone()));
    assert_eq!(v.recent[1].detail, format!("{} · {}", Outcome::Unknown.word(), recent::ago(3600)));
    // (A private job of GitHub's private size: what it would cost there.)
    let mut private = passed.clone();
    if let Some(e) = private.github_estimate() { assert!(view(&Seen { recent: std::slice::from_ref(&private), computer: "c", machine: Resources { cpus: 1, memory_gb: 1 }, joined: true, joining: None, status: None, fresh: false, paused: false, quitting: false, now_ms: 0 }).recent[0].detail.ends_with(&format!("${e:.3} on GitHub"))) }
    private.seconds = None;
    assert!(!view(&Seen { recent: std::slice::from_ref(&private), computer: "c", machine: Resources { cpus: 1, memory_gb: 1 }, joined: true, joining: None, status: None, fresh: false, paused: false, quitting: false, now_ms: 0 }).recent[0].detail.contains("2m 05s"));
}

#[test]
fn pages_tones_and_looks_have_one_name_each() {
    use standing::{Look, Tone};
    use view::{look_name, page_name, tone_name};
    let pages = [Page::ThisComputer, Page::Recent, Page::Resources, Page::Images, Page::Workspaces, Page::General].map(page_name);
    assert_eq!(pages, ["this", "recent", "resources", "images", "workspaces", "general"]);
    assert_eq!([Tone::Neutral, Tone::Good, Tone::Warn].map(tone_name), ["neutral", "good", "warn"]);
    assert_eq!([Look::Out, Look::Joining, Look::Idle, Look::Running, Look::Paused, Look::Attention].map(look_name), ["out", "joining", "idle", "running", "paused", "attention"]);
    // (Each look's name is its icon's.)
    for l in [Look::Out, Look::Joining, Look::Idle, Look::Running, Look::Paused, Look::Attention] { assert_eq!(l.icon(), format!("dev.superci.SuperCI-{}-symbolic", look_name(l))) }
}

/// A stand-in superci-host: says what it was asked in `asked`, and answers as the real one does; `join` writes its code,
/// waits `join_s` and joins (or is refused, with `refuse` in its folder; no code said yet, with `no-code`).
#[cfg(unix)]
fn stand_in(dir: &Path, folder: &Path, version: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let p = dir.join("superci-host");
    let (d, f) = (dir.display(), folder.display());
    std::fs::write(&p, format!(r#"#!/bin/sh
echo "$*" >> "{d}/asked"
case "$1" in
  --version) echo "superci-host {version}";;
  service) case "$2" in
    retrieve) cat "{d}/service.json" 2>/dev/null || echo '{{"service":false,"by_app":false}}';;
    create) sleep "$(cat "{d}/serve_s" 2>/dev/null || echo 0)"; [ -f "{d}/no-serve" ] && {{ echo "no room"; exit 1; }}; echo '{{"service":true,"by_app":true}}' > "{d}/service.json"; echo Serving;;
    delete) rm -f "{d}/service.json"; echo Stopped;;
  esac;;
  delete) rm -f "{f}/host.json"; echo "This computer is out of the CI.";;
  join) [ -f "{d}/no-code" ] || printf '{{"state":"joining","plane":"https://ci.example","code":"WXYZ-1234","at_ms":%s000}}' "$(date +%s)" > "{f}/joining.json"
        sleep "$(cat "{d}/join_s" 2>/dev/null || echo 0)"
        [ -f "{d}/refuse" ] && {{ echo "Asking..."; echo "The control plane refused: expired."; exit 1; }}
        rm -f "{f}/joining.json"; echo '{{"joins":[]}}' > "{f}/host.json";;
esac
"#)).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    p
}

#[cfg(unix)]
fn app(name: &str) -> (api::App, std::path::PathBuf, std::path::PathBuf) {
    let dir = temp(name);
    let superci = dir.join("superci");
    let folder = superci.join("host");
    std::fs::create_dir_all(&folder).unwrap();
    let program = stand_in(&dir, &folder, "0.27.0");
    let host = host::Host { superci, kept_file: dir.join("config/app.json"), bundled: None, given: Some(program), mac: false };
    (api::App::new(host, "build-box", Resources { cpus: 8, memory_gb: 32 }, "0.27.0"), dir, folder)
}

fn call(a: &api::App, req: serde_json::Value) -> serde_json::Value { serde_json::from_str(&a.call(&req.to_string())).unwrap() }

#[cfg(unix)]
fn asked(dir: &Path) -> String { std::fs::read_to_string(dir.join("asked")).unwrap_or_default() }

#[cfg(unix)]
fn serving(folder: &Path, running: &str) {
    std::fs::write(folder.join("status.json"), format!(r#"{{"state":"on","at_ms":{},"version":"0.27.0","running":{running}}}"#, api::now_ms())).unwrap();
}

#[cfg(unix)]
#[test]
fn the_windows_app_asks_its_native_library_in_json_and_the_host_follows() {
    use serde_json::json;
    let (a, dir, folder) = app("api");
    // Not paired: nothing started as it opens; its pages say so.
    assert_eq!(call(&a, json!({ "op": "opened" })), json!({ "said": null }));
    assert!(!asked(&dir).contains("service create"));
    let v = call(&a, json!({ "op": "view" }));
    assert_eq!((v["state"].as_str(), v["primary"].as_str(), v["computer"].as_str()), (Some("Not paired"), Some("pair"), Some("build-box")));
    // Joined, no service: started as it opens, as the app's, with the settings kept.
    std::fs::write(folder.join("host.json"), "{}").unwrap();
    assert_eq!(call(&a, json!({ "op": "opened" })), json!({ "said": null }));
    let said = asked(&dir);
    assert!(said.contains("service create --github-sizing=true") && said.contains("--by-app") && !said.contains("--macos-jobs"), "{said}");
    assert_eq!(a.host.kept().adopted, Some(true));
    // Settings: as kept, within the computer; saved and served; refused when they don't fit.
    let s = call(&a, json!({ "op": "settings" }));
    assert_eq!(s["machine"], json!({ "cpus": 8, "memory_gb": 32 }));
    assert_eq!((s["settings"]["total"]["cpus"].as_u64(), s["settings"]["jobs"].as_u64()), (Some(4), Some(2)));
    assert_eq!((s["job_disks"].as_str(), s["github_sizes"].as_str(), s["image"].as_str()), (Some(JOB_DISKS), Some(GITHUB_SIZES), Some(image_words(std::env::consts::ARCH).as_str())));
    let mut changed = s["settings"].clone();
    // (How many fit with those, before they are saved: 2 take all the cores, so nothing else keeps more out; the disk free
    // now, once its host says it.)
    assert_eq!(call(&a, json!({ "op": "fits", "settings": changed })), json!({ "private": "2 jobs", "public": "1 job", "held": null, "make": null }));
    // (Too little for a private repository's job: a button, which makes room for one, and leaves the rest.)
    let mut little = changed.clone();
    little["memory_gb"] = json!(7);
    assert_eq!(call(&a, json!({ "op": "fits", "settings": little })), json!({ "private": "None", "public": "None", "held": "A job from a private repository needs 8 GB of memory. You allow 7 GB per job.", "make": { "public": false, "label": "Allow 8 GB of memory per job" } }));
    let roomy = call(&a, json!({ "op": "make_room", "settings": little, "public": false }));
    little["memory_gb"] = json!(8);
    assert_eq!(roomy, json!({ "settings": little }));
    little["memory_gb"] = json!(16);
    assert_eq!(call(&a, json!({ "op": "make_room", "settings": roomy["settings"], "public": true })), json!({ "settings": little }));
    assert!(call(&a, json!({ "op": "make_room" }))["error"].as_str().unwrap().starts_with("settings: "));
    std::fs::write(folder.join("status.json"), format!(r#"{{"state":"on","at_ms":{},"room":{{"jobs":0,"cpus":4,"memory_mb":16384,"job_cpus":4,"job_memory_mb":16384,"free_disk_gb":75}}}}"#, api::now_ms())).unwrap();
    assert_eq!(call(&a, json!({ "op": "fits", "settings": changed })), json!({ "private": "1 job", "public": "1 job", "held": "75 GB is free on this disk. That fits 1 job: each needs 60 GB, and 10 GB stays free.", "make": null }));
    std::fs::remove_file(folder.join("status.json")).unwrap();
    assert!(call(&a, json!({ "op": "fits" }))["error"].as_str().unwrap().starts_with("settings: "));
    changed["jobs"] = json!(3);
    assert_eq!(call(&a, json!({ "op": "save", "settings": changed })), json!({ "ok": true, "said": "Serving" }));
    assert_eq!(a.host.kept().jobs, Some(3));
    assert!(asked(&dir).contains("--shared-jobs=3"));
    changed["cpus"] = json!(99);
    let no = call(&a, json!({ "op": "save", "settings": changed }));
    assert_eq!(no["ok"], false);
    assert!(no["said"].as_str().unwrap().starts_with("Each job's cores"));
    assert!(call(&a, json!({ "op": "save", "settings": { "jobs": 1 } }))["error"].as_str().unwrap().starts_with("settings: "));
    // Start, pause and resume.
    std::fs::write(dir.join("no-serve"), "").unwrap();
    assert_eq!(call(&a, json!({ "op": "start" })), json!({ "ok": false, "said": "no room" }));
    std::fs::remove_file(dir.join("no-serve")).unwrap();
    assert_eq!(call(&a, json!({ "op": "start" })), json!({ "ok": true, "said": "Serving" }));
    assert_eq!(call(&a, json!({ "op": "pause" })), json!({ "paused": true }));
    assert!(folder.join("paused").exists());
    assert_eq!(call(&a, json!({ "op": "pause" })), json!({ "paused": false }));
    // About: both versions, the host's log.
    serving(&folder, "[]");
    let about = call(&a, json!({ "op": "about" }));
    assert_eq!(about["versions"], versions(Some("0.27.0"), Some("0.27.0")));
    assert_eq!((about["update"].clone(), about["log"].as_str().unwrap().ends_with("host.log")), (json!(null), true));
    // Unknown calls and text that is not JSON are said.
    assert_eq!(call(&a, json!({ "op": "fly" })), json!({ "error": "no such call: \"fly\"" }));
    assert!(a.call("{").contains("\"error\":\"not JSON"));
    assert_eq!(call(&a, json!({ "op": "link", "uri": "superci://join?plane=https%3A%2F%2Fci.example" })), json!({ "plane": "https://ci.example", "page": null }));
    assert_eq!(call(&a, json!({ "op": "link", "uri": "superci://resources/" })), json!({ "plane": null, "page": "resources" }));
    assert_eq!(call(&a, json!({ "op": "link" })), json!({ "plane": null, "page": null }));
    assert_eq!(call(&a, json!({ "op": "update_now" })), json!({}));
    assert!(a.host.superci.join("app-update-once").exists());
    std::fs::remove_dir_all(&a.host.superci).unwrap();
    std::fs::write(&a.host.superci, "").unwrap();
    assert!(call(&a, json!({ "op": "update_now" }))["error"].is_string());
    std::fs::remove_file(&a.host.superci).unwrap();
    // (Its folder there, its file not writable: a folder in its place.)
    std::fs::create_dir_all(a.host.superci.join("app-update-once")).unwrap();
    assert!(call(&a, json!({ "op": "update_now" }))["error"].is_string());
    std::fs::remove_dir_all(&a.host.superci).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    // Leaving: every CI.
    assert_eq!(call(&a, json!({ "op": "leave" })), json!({ "ok": true, "said": "This computer is out of the CI." }));
    assert!(!folder.join("host.json").exists());
}

#[cfg(unix)]
#[test]
fn quitting_with_jobs_running_asks_then_waits_for_them_or_stops_them() {
    use serde_json::json;
    let (a, dir, folder) = app("api-quit");
    std::fs::write(folder.join("host.json"), "{}").unwrap();
    std::fs::write(dir.join("service.json"), r#"{"service":true,"by_app":true}"#).unwrap();
    serving(&folder, r#"[{"name":"j1","os":"linux","cpu":2,"memory_mb":8192},{"name":"j2","os":"linux","cpu":2,"memory_mb":8192}]"#);
    let q = call(&a, json!({ "op": "quit" }));
    assert_eq!(q["ask"]["title"], "2 jobs are running on this computer");
    assert_eq!(q["ask"]["buttons"], json!(["Quit When Finished", "Stop Jobs and Quit", "Cancel"]));
    // Waits: paused for quitting only; quits once no job runs, its service stopped and the pause taken back.
    assert_eq!(call(&a, json!({ "op": "wait_to_quit" })), json!({}));
    assert!(a.quitting() && folder.join("paused").exists() && a.host.kept().paused_to_quit == Some(true));
    assert_eq!(call(&a, json!({ "op": "view" }))["state"], "Quitting after 2 jobs");
    assert_eq!(call(&a, json!({ "op": "tick" })), json!({ "quit": false }));
    serving(&folder, "[]");
    assert_eq!(call(&a, json!({ "op": "tick" })), json!({ "quit": true }));
    assert!(!a.quitting() && !folder.join("paused").exists() && a.host.kept().paused_to_quit.is_none());
    assert!(asked(&dir).ends_with("service delete\n"), "{}", asked(&dir));
    // Keeps running after all: the pause made to quit taken back; one the person made stays.
    std::fs::write(dir.join("service.json"), r#"{"service":true,"by_app":true}"#).unwrap();
    serving(&folder, r#"[{"name":"j1","os":"linux","cpu":2,"memory_mb":8192}]"#);
    call(&a, json!({ "op": "wait_to_quit" }));
    assert_eq!(call(&a, json!({ "op": "keep_running" })), json!({}));
    assert!(!a.quitting() && !folder.join("paused").exists());
    std::fs::write(folder.join("paused"), "").unwrap();
    call(&a, json!({ "op": "wait_to_quit" }));
    assert_eq!(a.host.kept().paused_to_quit, None);
    call(&a, json!({ "op": "keep_running" }));
    assert!(folder.join("paused").exists());
    // Or stops them now.
    assert_eq!(call(&a, json!({ "op": "stop_and_quit" })), json!({ "quit": true }));
    assert!(asked(&dir).ends_with("service delete --end-jobs\n"));
    // With no service of the app's, it quits at once and stops nothing; with one and no jobs, it stops it.
    serving(&folder, "[]");
    assert_eq!(call(&a, json!({ "op": "quit" })), json!({ "quit": true }));
    assert!(asked(&dir).ends_with("service retrieve\n"));
    std::fs::write(dir.join("service.json"), r#"{"service":true,"by_app":true}"#).unwrap();
    assert_eq!(call(&a, json!({ "op": "quit" })), json!({ "quit": true }));
    assert!(asked(&dir).ends_with("service delete\n"));
}

/// What a person pastes for a control plane's address, however it was copied (issue 344); and which CI a join ended in,
/// by what this computer is called there, when its own address is another than what was pasted.
#[test]
fn an_address_is_taken_as_it_was_copied_and_the_ci_joined_is_known_by_this_computer() {
    for yes in ["https://ci.acme.dev", " https://ci.acme.dev/a/?p=planes#x ", "ci.acme.dev/a", "ci.acme.dev:8443", "localhost:8976/?p=planes", "http://127.0.0.1:8976", "http://localhost"] { assert!(api::is_address(yes), "{yes:?}") }
    for no in ["", "https://", "http://ci.acme.dev", "ftp://ci.acme.dev", "acmeci", "my control plane.", "http://localhost.acme.dev"] { assert!(!api::is_address(no), "{no:?}") }
    assert_eq!(["Approve it.\nThis computer is h1 in office.\n", "This computer is h1 in office already.", "ok", ""].map(api::joined_as), ["h1", "h1", "", ""]);
    let s: Status = serde_json::from_str(r#"{"state":"on","joins":[{"plane":"https://ci.acme.dev/ci/a","host":"h0","runner":"r","state":"on","name":"A"},{"plane":"https://ci.acme.dev/ci/b","host":"h1","runner":"r","state":"on","name":"B"}]}"#).unwrap();
    let title = |plane: &str, host: &str| api::JustIn::of(Some(&s), plane, host).title;
    assert_eq!([title("https://ci.acme.dev/b/?p=planes", "h1"), title("https://ci.acme.dev/ci/a/", ""), title("https://ci.acme.dev/b", "")], [Some("B".into()), Some("A".into()), None]);
}

#[cfg(unix)]
#[test]
fn pairing_says_its_code_until_approved_then_serves_or_says_why_not() {
    use serde_json::json;
    let (a, dir, folder) = app("api-pair");
    let when = |ok: &dyn Fn(&serde_json::Value) -> bool| {
        for _ in 0..100 { let p = call(&a, json!({ "op": "pairing" })); if ok(&p) { return p } std::thread::sleep(std::time::Duration::from_millis(50)) }
        panic!("never so")
    };
    let until = |state: &str| when(&|p| p["state"] == state);
    assert_eq!(call(&a, json!({ "op": "pairing" })), json!({ "state": "none" }));
    assert_eq!(call(&a, json!({ "op": "pair", "plane": "http://ci.example" })), json!({ "ok": false, "said": "The control plane's address starts with https://." }));
    std::fs::write(dir.join("join_s"), "1").unwrap();
    assert_eq!(call(&a, json!({ "op": "pair", "plane": " https://ci.example ", "name": "box" })), json!({ "ok": true, "said": "" }));
    // (Its code once the host has it: "…" until then.)
    assert!(["…", "WXYZ-1234"].contains(&until("waiting")["code"].as_str().unwrap()));
    let p = when(&|p| p["code"] == "WXYZ-1234");
    assert_eq!(p["state"], "waiting");
    assert!((590..=600).contains(&p["left_s"].as_u64().unwrap()), "{p}");
    assert!(asked(&dir).contains("join --plane=https://ci.example --name=box"));
    let _ = call(&a, json!({ "op": "cancel_pair" }));
    // (No code yet: all its time left.)
    let _ = std::fs::remove_file(folder.join("joining.json"));
    std::fs::write(dir.join("no-code"), "").unwrap();
    std::fs::write(dir.join("join_s"), "30").unwrap();
    call(&a, json!({ "op": "pair", "plane": "https://ci.example", "name": "box" }));
    assert_eq!(until("waiting"), json!({ "state": "waiting", "code": "…", "left_s": 600 }));
    let _ = call(&a, json!({ "op": "cancel_pair" }));
    std::fs::remove_file(dir.join("no-code")).unwrap();
    std::fs::write(dir.join("join_s"), "1").unwrap();
    call(&a, json!({ "op": "pair", "plane": "https://ci.example", "name": "box" }));
    // In, and its CI not heard of yet: asked for some seconds.
    assert_eq!(until("paired"), json!({ "state": "paired", "asking": true }));
    assert!(folder.join("host.json").exists() && asked(&dir).contains("service create"));
    // (How it ended stays said until the next.) What is left there first, once it says so; or nothing is.
    let says = |ci: serde_json::Value, more: &str| std::fs::write(folder.join("status.json"), format!(r#"{{"state":"on","at_ms":{},"running":[]{more},"joins":[{{"plane":"https://ci2.example","host":"h0","runner":"computers","state":"on"}},{ci}]}}"#, api::now_ms())).unwrap();
    let ci = |lacks: serde_json::Value| json!({ "plane": "https://ci.example/", "host": "h1", "runner": "computers", "state": "on", "name": "Acme", "lacks": lacks });
    says(ci(json!([lack("order"), lack("github")])), "");
    let left = json!({ "title": "Acme is not connected to GitHub yet", "detail": "No jobs can come until it is.", "quiet": false, "fixes": [{ "page": "", "url": "https://ci.example/github", "label": "Connect GitHub" }] });
    assert_eq!(call(&a, json!({ "op": "pairing" })), json!({ "state": "paired", "title": "Acme", "left": left, "making": false }));
    says(ci(json!([])), r#","image":{"state":"making"}"#);
    assert_eq!(call(&a, json!({ "op": "pairing" })), json!({ "state": "paired", "title": "Acme", "left": null, "making": true }));
    // One from before never says: paired is all there is to say, after a while.
    says(json!({ "plane": "https://ci.example", "host": "h1", "runner": "computers", "state": "on" }), "");
    assert_eq!(call(&a, json!({ "op": "pairing" })), json!({ "state": "paired", "asking": true }));
    let end = std::time::Instant::now() + std::time::Duration::from_millis(api::SAYS_MS + 3000);
    let last = loop { says(json!({ "plane": "https://ci.example", "host": "h1", "runner": "computers", "state": "on" }), ""); let p = call(&a, json!({ "op": "pairing" })); if p["asking"].is_null() || std::time::Instant::now() > end { break p } std::thread::sleep(std::time::Duration::from_millis(100)) };
    assert_eq!(last, json!({ "state": "paired", "title": null, "left": null, "making": false }));
    let _ = std::fs::remove_file(folder.join("status.json"));
    // Asked again while it is being served, which takes a while on some computers: in, by each answer.
    std::fs::write(dir.join("join_s"), "0").unwrap();
    std::fs::write(dir.join("serve_s"), "2").unwrap();
    call(&a, json!({ "op": "pair", "plane": "https://ci.example", "name": "box" }));
    let begun = std::time::Instant::now();
    let answers: Vec<serde_json::Value> = std::thread::scope(|s| {
        let asks: Vec<_> = (0..12).map(|i| { let a = &a; s.spawn(move || { std::thread::sleep(std::time::Duration::from_millis(150 * i)); call(a, json!({ "op": "pairing" })) }) }).collect();
        asks.into_iter().map(|t| t.join().unwrap()).collect()
    });
    assert!(answers.iter().all(|p| ["waiting", "paired"].contains(&p["state"].as_str().unwrap())) && answers.last().unwrap()["state"] == "paired" && begun.elapsed().as_millis() >= 2000, "{answers:?}");
    std::fs::remove_file(dir.join("serve_s")).unwrap();
    // Refused: its last words.
    std::fs::write(dir.join("refuse"), "").unwrap();
    std::fs::write(dir.join("join_s"), "0").unwrap();
    call(&a, json!({ "op": "pair", "plane": "https://ci.example" }));
    assert_eq!(until("failed"), json!({ "state": "failed", "said": "The control plane refused: expired." }));
    // Served already (by another serve): not served again. Its serve failing: why.
    std::fs::remove_file(dir.join("refuse")).unwrap();
    serving(&folder, "[]");
    let before = asked(&dir).matches("service create").count();
    call(&a, json!({ "op": "pair", "plane": "https://ci.example" }));
    until("paired");
    assert_eq!(asked(&dir).matches("service create").count(), before);
    std::fs::remove_file(folder.join("status.json")).unwrap();
    std::fs::write(dir.join("no-serve"), "").unwrap();
    call(&a, json!({ "op": "pair", "plane": "https://ci.example" }));
    assert_eq!(until("failed"), json!({ "state": "failed", "said": "no room" }));
    // Cancelled: its join ended.
    std::fs::write(dir.join("join_s"), "30").unwrap();
    call(&a, json!({ "op": "pair", "plane": "https://ci.example" }));
    until("waiting");
    assert_eq!(call(&a, json!({ "op": "cancel_pair" })), json!({}));
    assert_eq!(call(&a, json!({ "op": "pairing" })), json!({ "state": "none" }));
}

#[cfg(unix)]
#[test]
fn the_app_runs_its_own_copy_of_the_host_it_brings_and_finds_its_folders_as_windows_says() {
    let dir = temp("api-copy");
    let app_dir = dir.join("app");
    std::fs::create_dir_all(&app_dir).unwrap();
    let inside = stand_in(&app_dir, &dir.join("folder"), "0.27.0");
    std::fs::rename(&inside, app_dir.join("superci-host.exe")).unwrap();
    let env = |k: &str| match k { "USERPROFILE" => Some(dir.join("me").display().to_string()), "APPDATA" => Some(dir.join("roaming").display().to_string()), _ => None };
    let a = api::App::windows(env, &app_dir, "box", Resources { cpus: 2, memory_gb: 4 }, "0.27.0");
    assert_eq!(a.host.superci, dir.join("me/.superci"));
    assert_eq!(a.host.kept_file, dir.join("roaming/SuperCI/app.json"));
    assert_eq!((a.host.bundled.clone(), a.host.given.clone(), a.host.mac, a.word), (Some(app_dir.join("superci-host.exe")), None, false, "PC"));
    // Its copy in SuperCI's folder, made once, and again for a newer one until it joins.
    let copy = dir.join(format!("me/.superci/bin/superci-host{}", std::env::consts::EXE_SUFFIX));
    assert_eq!(a.host.program(), Some(copy.clone()));
    assert!(copy.is_file());
    assert_eq!(a.host.run(&["--version"]), (true, "superci-host 0.27.0".into()));
    let made = |version: &str| { let d = temp("api-copy-other"); std::fs::rename(stand_in(&d, &d.join("folder"), version), &copy).unwrap(); };
    let runs = || a.host.run(&["--version"]).1;
    made("0.28.0");
    assert_eq!(runs(), "superci-host 0.28.0");
    made("0.26.0");
    assert_eq!(runs(), "superci-host 0.27.0");
    made("0.26.0");
    std::fs::create_dir_all(dir.join("me/.superci/host")).unwrap();
    std::fs::write(dir.join("me/.superci/host/host.json"), r#"{"joins":[{"plane":"https://ci.example","host":"h","runner":"r","key":"k"}]}"#).unwrap();
    assert_eq!(runs(), "superci-host 0.26.0");
    // Given one: that one as it is; SUPERCI_HOME: that folder; no APPDATA: the roaming folder in the person's.
    let env = |k: &str| match k { "USERPROFILE" => Some("/u".into()), "SUPERCI_HOME" => Some("/s".into()), "SUPERCI_HOST_PROGRAM" => Some("/p/host.exe".into()), _ => None };
    let b = api::App::windows(env, &dir.join("nowhere"), "box", Resources { cpus: 2, memory_gb: 4 }, "0.27.0");
    assert_eq!((b.host.superci.clone(), b.host.kept_file.clone(), b.host.bundled.clone()), (Path::new("/s").into(), Path::new("/u/AppData/Roaming/SuperCI/app.json").into(), None));
    assert_eq!(b.host.program(), Some(Path::new("/p/host.exe").into()));
    let (ok, said) = b.host.run(&["service", "retrieve"]);
    assert!(!ok && !said.is_empty());
    assert!(b.host.service().is_none());
    assert!(b.host.join("https://x", "").is_err());
    // A HOME of theirs elsewhere: superci-host keeps its things there, so the app looks there; an empty one is none.
    for (home, want) in [("/h", "/h/.superci"), ("", "/u/.superci")] {
        let env = |k: &str| match k { "USERPROFILE" => Some("/u".into()), "HOME" => Some(home.into()), _ => None };
        let h = api::App::windows(env, &dir.join("nowhere"), "box", Resources { cpus: 2, memory_gb: 4 }, "0.27.0");
        assert_eq!((h.host.superci, h.host.kept_file), (Path::new(want).into(), Path::new("/u/AppData/Roaming/SuperCI/app.json").into()));
    }
    // None brought, none given: said.
    let c = api::App::windows(|_| None, &dir.join("nowhere"), "box", Resources { cpus: 2, memory_gb: 4 }, "0.27.0");
    assert_eq!(c.host.run(&["service", "retrieve"]), (false, "superci-host is missing from this app.".into()));
    assert_eq!(c.host.join("https://x", "").unwrap_err().to_string(), "superci-host is missing from this app.");
}

#[test]
fn join_links_name_their_control_plane() {
    assert_eq!(join_link("superci://join?plane=https%3A%2F%2Fp.example.com").as_deref(), Some("https://p.example.com"));
    assert_eq!(join_link(" superci://join?x=1&plane=https://q ").as_deref(), Some("https://q"));
    assert_eq!(join_link("superci://join?plane=a%2"), Some("a%2".into()));
    assert_eq!(join_link("superci://join?plane=a%zz%41"), Some("a%zzA".into()));
    assert_eq!(join_link("superci://join?plane=%E2%86%92"), Some("→".into()));
    // As Windows, and a browser, may hand it on.
    assert_eq!(join_link("superci://join/?plane=https%3A%2F%2Fp.example.com").as_deref(), Some("https://p.example.com"));
    assert_eq!(join_link("SuperCI://JOIN?plane=https://q").as_deref(), Some("https://q"));
    assert_eq!(join_link("superci://join/more?plane=https://q"), None);
    assert_eq!(join_link("superci://join"), None);
    assert_eq!(join_link("superci://join?plane="), None);
    assert_eq!(join_link("superci://other?plane=https://q"), None);
    assert_eq!(join_link("superci://join?x=1"), None);
    // The dashboard's other one: the page where what a job gets is set.
    for uri in ["superci://resources", "superci://resources/", " SuperCI://Resources "] { assert_eq!((page_link(uri), join_link(uri)), (Some(Page::Resources), None), "{uri}") }
    for uri in ["superci://join?plane=https://q", "superci://resources/more", "superci://x64", "https://resources", ""] { assert_eq!(page_link(uri), None, "{uri}") }
}

#[test]
fn logs_are_read_again_only_once_they_change_and_the_latest_started_comes_first() {
    let dir = temp("logs");
    let log = |name: &str, at: &str, job: &str| std::fs::write(dir.join(name), format!("{at}Z: Running job: {job}\n")).unwrap();
    log("a.log", "2026-12-12 04:12:10", "build");
    log("b.log", "2026-12-12 05:12:10", "test");
    std::fs::write(dir.join("notes.txt"), "2026-12-12 06:12:10Z: Running job: no\n").unwrap();
    std::fs::create_dir(dir.join("c.log")).unwrap();
    let mut logs = recent::Logs::default();
    let names = |l: &mut recent::Logs| l.read(&dir).into_iter().map(|j| j.name).collect::<Vec<_>>();
    assert_eq!(names(&mut logs), ["test", "build"]);
    // (Kept as read: a log changed in place with its time and size the same is not read again.)
    let t = std::fs::metadata(dir.join("a.log")).unwrap().modified().unwrap();
    std::fs::write(dir.join("a.log"), "2026-12-12 04:12:10Z: Running job: BUILD\n").unwrap();
    std::fs::File::options().write(true).open(dir.join("a.log")).unwrap().set_modified(t).unwrap();
    assert_eq!(names(&mut logs), ["test", "build"]);
    // Changed: read again. Gone: gone. One that says no job: none.
    log("a.log", "2026-12-12 06:12:10", "deploy");
    std::fs::remove_file(dir.join("b.log")).unwrap();
    std::fs::write(dir.join("d.log"), "Listening for Jobs\n").unwrap();
    assert_eq!(names(&mut logs), ["deploy"]);
    // (The same start: by their logs' names.)
    log("e.log", "2026-12-12 06:12:10", "lint");
    assert_eq!(names(&mut logs), ["deploy", "lint"]);
    assert_eq!(RecentJob::read(&dir.join("none")), []);
}

#[cfg(unix)]
#[test]
fn the_windows_apps_calls_may_come_at_once_from_many_threads() {
    use serde_json::json;
    let (a, dir, folder) = app("api-threads");
    std::fs::write(folder.join("host.json"), "{}").unwrap();
    std::fs::create_dir_all(folder.join("logs")).unwrap();
    std::fs::write(folder.join("logs/a.log"), "2026-12-12 04:12:10Z: Running job: build\n").unwrap();
    serving(&folder, r#"[{"name":"j1","os":"linux","cpu":2,"memory_mb":8192}]"#);
    std::fs::write(dir.join("join_s"), "0").unwrap();
    let a = std::sync::Arc::new(a);
    let threads: Vec<_> = (0..16).map(|i| {
        let a = a.clone();
        std::thread::spawn(move || for n in 0..20 {
            let op = ["view", "pause", "pairing", "settings", "about", "tick"][(i + n) % 6];
            let answer = call(&a, json!({ "op": op }));
            assert!(answer.get("error").is_none(), "{op}: {answer}");
            if op == "view" { assert_eq!(answer["recent"][0]["name"], "build"); assert_eq!(answer["count"], 1) }
        })
    }).collect();
    for t in threads { t.join().unwrap() }
}

#[cfg(unix)]
#[test]
fn the_app_says_what_went_wrong_where_its_files_or_host_fail_it() {
    use serde_json::json;
    let (a, dir, folder) = app("api-wrong");
    // A stale status: no job counted as running, so quitting does not ask; not quitting, a tick quits nothing.
    std::fs::write(folder.join("status.json"), r#"{"state":"on","at_ms":1,"version":"0.27.0","running":[{"name":"j1","os":"linux","cpu":2,"memory_mb":8192}]}"#).unwrap();
    assert_eq!(call(&a, json!({ "op": "quit" })), json!({ "quit": true }));
    assert_eq!(call(&a, json!({ "op": "tick" })), json!({ "quit": false }));
    // Its host newer than the app: the app's update said.
    std::fs::write(folder.join("status.json"), format!(r#"{{"state":"on","at_ms":{},"version":"0.28.0","running":[]}}"#, api::now_ms())).unwrap();
    assert_eq!(call(&a, json!({ "op": "about" }))["update"], "0.28.0");
    // Settings saved before it joins: kept, nothing served.
    let s = call(&a, json!({ "op": "settings" }))["settings"].clone();
    assert_eq!(call(&a, json!({ "op": "save", "settings": s })), json!({ "ok": true, "said": "" }));
    assert!(!asked(&dir).contains("service create"));
    // Settings that cannot be written: said.
    let blocked = api::App::new(host::Host { kept_file: dir.join("no-room/app.json"), ..a.host.clone() }, "b", Resources { cpus: 8, memory_gb: 32 }, "0.27.0");
    std::fs::write(dir.join("no-room"), "a file").unwrap();
    assert!(call(&blocked, json!({ "op": "save", "settings": s }))["error"].is_string());
    // A pause that cannot be written (its folder a file): said.
    let (b, _, bfolder) = app("api-wrong-pause");
    std::fs::remove_dir_all(&bfolder).unwrap();
    std::fs::write(&bfolder, "a file").unwrap();
    assert!(call(&b, json!({ "op": "pause" }))["error"].is_string());
    // Its host's program missing: pairing says why.
    let gone = api::App::new(host::Host { given: Some(dir.join("missing")), ..a.host.clone() }, "b", Resources { cpus: 8, memory_gb: 32 }, "0.27.0");
    let p = call(&gone, json!({ "op": "pair", "plane": "https://ci.example" }));
    assert_eq!(p["ok"], false);
    assert!(!p["said"].as_str().unwrap().is_empty());
    // A join file that is not JSON: no join waiting.
    std::fs::write(folder.join("joining.json"), "{").unwrap();
    assert!(a.host.folder().joining(api::now_ms()).is_none());
}

#[cfg(unix)]
#[test]
fn the_host_follows_a_command_line_service_and_a_pause_made_only_to_quit() {
    let (a, dir, folder) = app("host-cli");
    std::fs::write(folder.join("host.json"), "{}").unwrap();
    // A service the command line made: served with the app's settings, still not the app's.
    std::fs::write(dir.join("service.json"), r#"{"service":true,"by_app":false}"#).unwrap();
    let s = Settings::load(&a.host.kept(), Resources { cpus: 8, memory_gb: 32 });
    assert_eq!(a.host.serve(&s), (true, "Serving".into()));
    assert!(asked(&dir).lines().last().unwrap().starts_with("service create") && !asked(&dir).contains("--by-app"), "{}", asked(&dir));
    // The app's own: served as the app's.
    std::fs::write(dir.join("service.json"), r#"{"service":true,"by_app":true}"#).unwrap();
    assert_eq!(a.host.serve(&s), (true, "Serving".into()));
    assert!(asked(&dir).lines().last().unwrap().ends_with("--by-app"), "{}", asked(&dir));
    // A pause of the person's own: kept as it opens. A command line's service, taken as the app's once already: left so.
    std::fs::write(dir.join("service.json"), r#"{"service":true,"by_app":false}"#).unwrap();
    std::fs::write(folder.join("paused"), "").unwrap();
    let mut k = a.host.kept();
    k.adopted = Some(true);
    k.write(&a.host.kept_file).unwrap();
    let before = asked(&dir).matches("service create").count();
    assert_eq!(a.host.opened(Resources { cpus: 8, memory_gb: 32 }), None);
    assert!(folder.join("paused").exists() && asked(&dir).matches("service create").count() == before, "{}", asked(&dir));
    // (Not yet taken: taken now, once.)
    let mut k = a.host.kept();
    k.adopted = Some(false);
    k.write(&a.host.kept_file).unwrap();
    assert_eq!(a.host.opened(Resources { cpus: 8, memory_gb: 32 }), None);
    assert_eq!(asked(&dir).matches("service create").count(), before + 1);
    std::fs::remove_file(folder.join("paused")).unwrap();
    // A pause made only to quit, left by an app that ended: taken back as it opens; a serve that fails: said.
    let mut k = a.host.kept();
    k.paused_to_quit = Some(true);
    k.write(&a.host.kept_file).unwrap();
    std::fs::write(folder.join("paused"), "").unwrap();
    std::fs::remove_file(dir.join("service.json")).unwrap();
    std::fs::write(dir.join("no-serve"), "").unwrap();
    assert_eq!(a.host.opened(Resources { cpus: 8, memory_gb: 32 }), Some("Not started: no room".into()));
    assert!(!folder.join("paused").exists() && a.host.kept().paused_to_quit.is_none());
    // Its copy not made (SuperCI's folder a file): the app's own run.
    let c = temp("host-copy-blocked");
    let inside = stand_in(&c, &c.join("folder"), "0.27.0");
    std::fs::write(c.join("superci"), "a file").unwrap();
    let h = host::Host { superci: c.join("superci"), kept_file: c.join("app.json"), bundled: Some(inside.clone()), given: None, mac: false };
    assert_eq!(h.program(), Some(inside));
    // Settings with no folder to go in: not written.
    assert!(a.host.kept().write(Path::new("/")).is_err());
}

#[test]
fn links_numbers_clocks_and_repositories_are_read_only_when_whole() {
    // A %-escape that is not two hex digits stays as it is.
    assert_eq!(join_link("superci://join?plane=https://a%aé").as_deref(), Some("https://a%aé"));
    assert_eq!(join_link("superci://join?plane=https://a%zz").as_deref(), Some("https://a%zz"));
    // Jobs' consoles: whole clocks only, their repository's owner as GitHub writes one.
    let log = |first: &str| format!("{first}\n2026-12-12 04:12:10Z: Running job: build\n2026-12-12 04:13:10Z: Job build completed with result: Succeeded\n");
    let ok = recent::RecentJob::parse(Path::new("a.log"), &log("SuperCI run my_org-x/app 1")).unwrap();
    assert_eq!((ok.seconds, ok.source.as_deref()), (Some(60), Some("my_org-x/app")));
    for bad in ["2026-12-12 04:12:10", "2026-12/12 04:12:10Z", "2026-12-12 04:12:1xZ", "2x26-12-12 04:12:10Z", "2026-1x-12 04:12:10Z", "2026-12-1x 04:12:10Z", "2026-12-12 0x:12:10Z", "2026-12-12 04:1x:10Z"] {
        assert!(recent::RecentJob::parse(Path::new("a.log"), &format!("{bad}: Running job: build\n")).is_none(), "{bad}");
    }
    assert!(recent::RecentJob::parse(Path::new("a.log"), "").is_none());
    // (The last second of a day read, a leap second's too; none past it.)
    let at = |start: &str| recent::RecentJob::parse(Path::new("a.log"), &format!("{start}: Running job: build\n2027-01-01 00:00:01Z: Job build completed with result: Succeeded\n")).and_then(|j| j.seconds);
    assert_eq!((at("2026-12-31 23:59:59Z"), at("2026-12-31 23:59:60Z")), (Some(2), Some(1)));
    for past in ["2026-12-31 24:00:00Z", "2026-12-31 23:60:00Z", "2026-12-31 23:59:61Z"] { assert_eq!(at(past), None, "{past}") }
}

#[test]
fn a_job_at_githubs_private_size_says_what_github_would_have_charged_and_a_note_about_disk_its_fixes() {
    use view::{view, Seen};
    let log = "SuperCI allocation 2 8192 14\nSuperCI run acme/app 1 VGVzdA== true\n2026-12-12 04:12:10Z: Running job: build\n2026-12-12 04:14:10Z: Job build completed with result: Succeeded\n";
    let j = recent::RecentJob::parse(Path::new("a.log"), log).unwrap();
    let mut full = status("on", 0, &["No jobs: this computer has 3 GB free on its disk, and a job needs 20 GB. 3 GB is free."], "[]");
    full.room.as_mut().unwrap().free_disk_gb = Some(3);
    let v = view(&Seen { computer: "b", machine: Resources { cpus: 8, memory_gb: 32 }, joined: true, joining: None, status: Some(&full), fresh: true, paused: false, quitting: false, recent: std::slice::from_ref(&j), now_ms: 1_800_000_000_000 });
    assert!(v.recent[0].detail.ends_with(" · $0.010 on GitHub"), "{}", v.recent[0].detail);
    assert_eq!(v.issues[0].fixes.iter().map(|f| f.page).collect::<Vec<_>>(), ["resources", "images"]);
}

#[test]
fn a_number_is_read_only_where_its_words_follow_it() {
    // ("with 2 cores" is not "with 10 GB kept free": the next "with" is.)
    assert_eq!(Issue::reason("No jobs: a job 20 GB, with 2 cores, with 10 GB kept free; 25 GB is free here.", None), "Needs 5 GB more disk");
}

/// A job's log as its host keeps it: its console and, beside it, its steps' lines.
fn kept_log(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("superci-app-log-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("job.steps")).unwrap();
    std::fs::write(dir.join("job.log"), "superci-init [0.5s] up\nListening for Jobs\n").unwrap();
    let parts = ["\u{feff}2026-12-22T16:20:10.48Z Runner\n2026-12-22T16:20:10.49Z \n2026-12-22T16:20:10.50Z\n",
        "2026-12-22T16:20:11.1Z ##[group]Run make\n2026-12-22T16:20:11.2Z \u{1b}[36;1mmake\u{1b}[0m\n2026-12-22T16:20:11.3Z ##[endgroup]\n2026-12-22T16:20:11.4Z [command]/usr/bin/make\n2026-12-22T16:20:11.5Z ##[warning]old\n2026-12-22T16:20:11.6Z ##[notice]new\nno time\n2026-12-22T16:20:12.1Z ##[error]Exit 2\n"];
    std::fs::write(dir.join("job.steps/log.txt"), parts.concat()).unwrap();
    let (a, b) = (parts[0].len(), parts[0].len() + parts[1].len());
    std::fs::write(dir.join("job.steps/steps.json"), format!(r#"{{"steps":[{{"name":"Set up job","state":"success","ms":420,"from":0,"to":{a}}},{{"name":"Run make","state":"failure","ms":72400,"from":{a},"to":{b}}},{{"name":"Lint","state":"skipped","ms":null}}],"cut":true}}"#)).unwrap();
    dir
}

#[test]
fn a_jobs_log_is_its_steps_with_their_lines_and_what_its_machine_said() {
    use crate::log::{lines, steps, time, Source, Step};
    let dir = kept_log("steps");
    let ended = Source::ended(&dir.join("job.log"));
    let (all, cut) = steps(&ended);
    assert!(cut);
    assert_eq!(all.iter().map(|s| (s.name.as_str(), s.state.as_str(), time(s))).collect::<Vec<_>>(), [("Set up job", "success", "0.4s".to_string()), ("Run make", "failure", crate::took(72)), ("Lint", "skipped", String::new()), ("Machine", "console", String::new())]);
    let text = |l: &crate::log::Line| l.text.iter().map(|p| p.text.as_str()).collect::<String>();
    let (first, _) = lines(&ended, &all[0], "", 100);
    assert_eq!(first.iter().map(|l| (l.n, l.time.as_str(), text(l))).collect::<Vec<_>>(), [(1, "16:20:10", "Runner".to_string()), (2, "16:20:10", String::new()), (3, "16:20:10", String::new())]);
    // Each line by what it is (the end of a group is no line), in its colours.
    let (make, left) = lines(&ended, &all[1], "", 100);
    assert_eq!(make.iter().map(|l| (l.n, l.kind, text(l))).collect::<Vec<_>>(), [(1, "group", "Run make".to_string()), (2, "", "make".into()), (3, "command", "/usr/bin/make".into()), (4, "warning", "old".into()), (5, "notice", "new".into()), (6, "", "no time".into()), (7, "error", "Exit 2".into())]);
    assert_eq!((left, make[1].text[0].color, make[1].text[0].bold, make[5].time.as_str()), (0, "cyan", true, ""));
    // Its last lines alone, and those with a word in them, each by its own number.
    let (last, left) = lines(&ended, &all[1], "", 2);
    assert_eq!((left, last[0].n, last[1].n), (5, 6, 7));
    assert_eq!(lines(&ended, &all[1], " MAKE ", 100).0.iter().map(|l| l.n).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(text(&lines(&ended, &all[3], "", 100).0[1]), "Listening for Jobs");
    // (A step's time: in tenths under a second, then in whole ones.)
    let took = |ms: u64| time(&Step { name: String::new(), state: "success".into(), ms: Some(ms), from: 0, to: 0 });
    assert_eq!([took(949), took(950)], ["0.9s".to_string(), crate::took(1)]);
    // Running: its folder's, with no machine's words yet; nothing kept: nothing.
    assert_eq!(steps(&Source::running(&dir.join("job.steps"))).0.len(), 3);
    let none = Source::running(&dir.join("none"));
    assert!(steps(&none).0.is_empty() && lines(&none, &Step { name: String::new(), state: "success".into(), ms: Some(3), from: 9, to: 2 }, "", 9).0.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_lines_colours_are_the_terminals_eight_and_every_other_control_is_left_out() {
    use crate::log::{lines, Source, Step};
    let dir = kept_log("colours");
    let of = |raw: &str| {
        std::fs::write(dir.join("job.log"), raw).unwrap();
        let step = Step { name: String::new(), state: "console".into(), ms: None, from: 0, to: raw.len() as u64 };
        lines(&Source::ended(&dir.join("job.log")), &step, "", 9).0[0].text.iter().map(|p| (p.text.clone(), p.color, p.bold)).collect::<Vec<_>>()
    };
    let t = |s: &str, c: &'static str, b: bool| (s.to_string(), c, b);
    assert_eq!(of("a\u{1b}[31mb\u{1b}[1mc\u{1b}[22;92md\u{1b}[39me\u{1b}[mf"), [t("a", "", false), t("b", "red", false), t("c", "red", true), t("d", "green", false), t("e", "", false), t("f", "", false)]);
    // (Everything as it was: said by 0, or by nothing.)
    assert_eq!(of("\u{1b}[1;31mb\u{1b}[0mc"), [t("b", "red", true), t("c", "", false)]);
    // (One of 256, or its own colour: the line's.)
    assert_eq!(of("\u{1b}[38;5;31mx\u{1b}[38;2;31;32;33my\u{1b}[48;5;1;34mz"), [t("x", "", false), t("y", "", false), t("z", "blue", false)]);
    assert_eq!(of("\u{1b}[2Ka\tb\u{7}\u{1b}c\u{1b}[4m!"), [t("a\tbc", "", false), t("!", "", false)]);
    for cut in ["\u{1b}[3", "\u{1b}["] { assert_eq!(of(cut), []) }
    for almost in ["2026-12-22T16:20:10Z", "2026-12-22T16:20:10.123456789012345678901234567890Z x", "2026-12-22 16:20:10.1Z x", "2026/12/22T16:20:10.1Z x", "2026-12-22T16:20:10.1é x", "2026-12-22T16:20:10.1éZ x", "2026-12-22T16:20:10.1éZ", "2026-12-22T16:20:10.123456789012345678901234567890Z", "2026-12-22TZ and more", "20x6-12-22T16:20:10.1Z x"] { assert_eq!(of(almost)[0].0, almost) }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_windows_app_is_told_a_jobs_steps_and_one_steps_lines() {
    let (dir, home) = (kept_log("api"), temp("joblog"));
    let host = host::Host { superci: home.join("superci"), kept_file: home.join("app.json"), bundled: None, given: None, mac: false };
    let a = api::App::new(host, "build-box", Resources { cpus: 8, memory_gb: 32 }, "0.27.0");
    let ask = |r: serde_json::Value| call(&a, r);
    let log = dir.join("job.log").display().to_string();
    let v = ask(serde_json::json!({ "op": "log", "log": log }));
    assert_eq!((v["cut"].as_bool(), v["steps"][0]["time"].as_str(), v["steps"][2]["size"].as_u64(), v["steps"][3]["state"].as_str()), (Some(true), Some("0.4s"), Some(0), Some("console")));
    let v = ask(serde_json::json!({ "op": "log_lines", "log": log, "step": 1, "find": "exit", "most": 5 }));
    assert_eq!((v["left"].as_u64(), v["lines"].as_array().unwrap().len(), v["lines"][0]["kind"].as_str(), v["lines"][0]["text"][0]["text"].as_str()), (Some(0), 1, Some("error"), Some("Exit 2")));
    let steps = dir.join("job.steps").display().to_string();
    assert_eq!(ask(serde_json::json!({ "op": "log", "steps": steps }))["steps"].as_array().unwrap().len(), 3);
    assert_eq!(ask(serde_json::json!({ "op": "log_lines", "steps": steps, "step": 0 }))["lines"].as_array().unwrap().len(), 3);
    for step in [serde_json::json!(9), serde_json::Value::Null] { assert_eq!(ask(serde_json::json!({ "op": "log_lines", "steps": steps, "step": step }))["error"], "no such step") }
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(home).unwrap();
}

#[test]
fn a_job_whose_image_is_being_made_says_which_line_it_is_on() {
    let of = |own: &str| serde_json::from_str::<Job>(&format!(r#"{{"name":"a","os":"linux","cpu":2,"memory_mb":8192{own}}}"#)).unwrap().making();
    assert_eq!(of(r#","own_image":{"state":"making","image":"api","progress":{"image":"tools","line":2,"of":4,"said":"RUN make"}}"#).as_deref(), Some("Making tools · line 2 of 4"));
    assert_eq!(of(r#","own_image":{"state":"making","image":"api","progress":{"image":"","line":0,"of":0}}"#).as_deref(), Some("Making api"));
    assert_eq!(of(r#","own_image":{"state":"making"}"#).as_deref(), Some("Making its image"));
    assert_eq!(of(r#","own_image":{"state":"making","image":"ios","progress":{"image":"macos-26","line":0,"of":0,"said":"Downloading macOS from Apple: 16% of 19 GB."}}"#).as_deref(), Some("Making macos-26 · Downloading macOS from Apple: 16% of 19 GB"));
    assert_eq!((of(""), of(r#","own_image":{"state":"running","image":"api"}"#)), (None, None));
}
