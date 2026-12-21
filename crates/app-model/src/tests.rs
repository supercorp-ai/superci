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
    let mut s = settings(16, 7, 8, MAC.half(), 120);
    assert!(has(&s, "--github-sizing=true") && has(&s, "--shared-jobs=16") && has(&s, "--jobs=1"));
    s.macos_jobs = 2;
    assert!(has(&s, "--macos-jobs=1"));
    s.total_disk_gb = 99;
    assert!(has(&s, "--macos-jobs=0"));
    s.total_disk_gb = 120;
    s.macos_jobs = 0;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 0);
    assert_eq!(s.capacity(Some(151)).github_jobs(false), 3);
    s.total = MAC;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 0);
    assert_eq!(s.capacity(Some(151)).github_jobs(false), 6);
    s.memory_gb = 16;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 3);
    assert_eq!(s.capacity(Some(29)).github_jobs(false), 0);
    s.cpus = 3;
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 0);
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
fn allow_public_jobs_raises_only_the_limits_that_need_it() {
    let mut s = settings(16, 7, 8, MAC.half(), 60);
    let before = s.clone();
    s.allow_public_job(Resources { cpus: 8, memory_gb: 8 });
    assert_eq!(s, before);
    s.allow_public_job(Resources { cpus: 3, memory_gb: 64 });
    assert_eq!(s, before);
    s.allow_public_job(MAC);
    assert_eq!(s.total, Resources { cpus: 7, memory_gb: 16 });
    assert_eq!((s.cpus, s.memory_gb), (7, 16));
    assert_eq!(s.capacity(Some(151)).github_jobs(true), 1);
    assert_eq!((s.total_disk_gb, s.disk_gb), (60, 20));
    assert!(has(&s, "--jobs=1"));
    let mut small = settings(1, 1, 2, Resources { cpus: 2, memory_gb: 4 }, 60);
    small.allow_public_job(Resources { cpus: 4, memory_gb: 16 });
    assert_eq!((small.total, small.cpus, small.memory_gb), (Resources { cpus: 4, memory_gb: 16 }, 4, 16));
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
    assert_eq!(s.capacity(Some(151)).jobs(), 3);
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
    assert_eq!((d.total, d.jobs, d.cpus, d.memory_gb, d.disk_gb, d.macos_jobs, d.slim, d.x64_jobs), (MAC.half(), 2, 4, 12, 60, 1, false, false));
    assert_eq!(d.total_disk_gb, 2 * 60 + 40);
    let big = Kept { total_disk_gb: Some(20000), disk_gb: Some(5000), ..Kept::default() };
    assert_eq!((Settings::load(&big, MAC).total_disk_gb, Settings::load(&big, MAC).disk_gb), (16000, 1000));
    assert_eq!(Resources { cpus: 1, memory_gb: 1 }.half(), Resources { cpus: 1, memory_gb: 2 });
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
    let said = |n: Now| n.state();
    assert_eq!(said(now(false, false, Some(&on), true, false)), ("Not paired".into(), Tone::Neutral));
    assert_eq!(said(now(false, true, None, false, false)), ("Waiting for approval".into(), Tone::Neutral));
    assert_eq!(said(now(true, false, Some(&on), false, false)), ("Host stopped".into(), Tone::Warn));
    assert_eq!(said(now(true, false, None, true, false)), ("Host stopped".into(), Tone::Warn));
    assert_eq!(said(now(true, false, Some(&busy), true, true)), ("Quitting after 2 jobs".into(), Tone::Neutral));
    assert_eq!(said(now(true, false, Some(&paused), true, false)), ("Paused".into(), Tone::Neutral));
    assert_eq!(said(now(true, false, Some(&paused_busy), true, false)), ("Paused, finishing 1".into(), Tone::Neutral));
    assert_eq!(said(now(true, false, Some(&off), true, false)), ("Can't reach its control plane".into(), Tone::Warn));
    assert_eq!(said(now(true, false, Some(&busy), true, false)), ("Running".into(), Tone::Good));
    assert_eq!(said(now(true, false, Some(&blocked), true, false)), ("Can't take jobs".into(), Tone::Warn));
    assert_eq!(said(now(true, false, Some(&on), true, false)), ("Ready for jobs".into(), Tone::Good));
    assert_eq!(now(true, false, Some(&blocked), true, false).no_jobs(), "No room for a job now");
    assert_eq!(now(true, false, Some(&on), true, false).no_jobs(), "Idle · waiting for a compatible job");
    assert_eq!(now(true, false, Some(&paused), true, false).no_jobs(), "No jobs running");
    assert_eq!(now(true, false, None, true, false).no_jobs(), "No jobs running");
    let look = |n: Now| n.look();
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
    let on = status("on", 2, &[], r#"[{"name":"j1","os":"linux","cpu":4,"memory_mb":8192,"repo":"acme/app","title":"build (1)","started_ms":940000},{"name":"j2","os":"linux","cpu":2,"memory_mb":4096}]"#);
    let v = view(&seen(true, None, Some(&on), false, false, false));
    assert_eq!((v.state.as_str(), v.tone, v.primary, v.count), ("Host stopped", "warn", "start", 0));
    assert!(v.jobs.is_empty() && v.allocated.is_empty());
    // Running: pause; its jobs, each with its repository, size and time; what it keeps for jobs.
    let v = view(&seen(true, None, Some(&on), true, false, false));
    assert_eq!((v.state.as_str(), v.tone, v.look, v.primary, v.count), ("Running", "good", "running", "pause", 2));
    assert_eq!(v.jobs, [view::Row { title: "build (1)".into(), detail: "acme/app · 4 CPUs · 8 GB · for 1m 00s".into() }, view::Row { title: "j2".into(), detail: "2 CPUs · 4 GB".into() }]);
    assert_eq!(v.allocated.iter().map(|r| r.title.as_str()).collect::<Vec<_>>(), ["Jobs now", "For jobs"]);
    assert_eq!(v.allocated[1].detail, "12 cores · 16 GB memory");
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
    assert!(v.allocated[1].detail.ends_with(" · 3 GB disk free"), "{}", v.allocated[1].detail);
    // Its CIs, as its status says them.
    let mut joined = status("on", 1, &[], "[]");
    joined.joins = Some(vec![Ci { plane: "https://ci.example".into(), host: "h1".into(), runner: "computers".into(), state: "on".into() }]);
    let v = view(&seen(true, None, Some(&joined), true, false, false));
    assert_eq!((v.cis.len(), v.no_jobs.as_str(), v.look), (1, "Idle · waiting for a compatible job", "idle"));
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
