//! A job in a VM of its own on "this computer" when it is a Mac: Apple's Virtualization framework boots GitHub's own
//! kernel (fetched from Ubuntu), the image's disk is made in a builder VM, and a job's script runs as root on it with
//! the internet and nothing else.
//!
//! Needs what superci-host carries for its VMs (`target/vm/aarch64`: `superci-init`, `mke2fs`), and a Mac with Apple
//! silicon: CI's own Mac, the Mac workflow.
#![cfg(target_os = "macos")]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use superci_testkit::serve;

/// Whether superci-host was built with its VMs' programs here; when not, a run that skips nothing fails.
fn carried() -> bool {
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vm/aarch64");
    let all = ["superci-init", "mke2fs"].iter().all(|f| made.join(f).exists());
    if !all && std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no VM programs here (target/vm/aarch64), and this run skips nothing") }
    all
}

fn temp(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("superci-host-mac-{what}-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// superci-host signed as a release signs it (the framework starts no VM for a program without the entitlement).
fn signed() -> PathBuf {
    let at = temp("program").join("superci-host");
    std::fs::copy(env!("CARGO_BIN_EXE_superci-host"), &at).unwrap();
    let entitlements = Path::new(env!("CARGO_MANIFEST_DIR")).join("virtualization.entitlements");
    let done = Command::new("codesign").args(["--force", "-s", "-", "--entitlements"]).arg(&entitlements).arg(&at).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    at
}

/// `superci-host serve` on "this computer", asking every 50 ms, its lines read as they come.
fn serving(program: &Path, plane: &str, folder: &Path) -> (Child, Receiver<String>) {
    let mut c = Command::new(program);
    c.args(["serve", &format!("--plane={plane}"), "--name=office-mac", &format!("--folder={}", folder.display())]).args(["--jobs=1", "--cpus=2", "--memory-gb=4", "--disk-gb=4", "--disk-grow-gb=12", "--image=ghcr.io/actions/actions-runner:latest"])
        // (SuperCI's folder its own too: this computer's says which folder its app and commands are about.)
        .env("SUPERCI_HOME", folder.join("home")).env("SUPERCI_HOST_EVERY_MS", "50").env_remove("SUPERCI_HOST_VM").env_remove("SUPERCI_HOST_KIT").stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    for out in [Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>, Box::new(child.stderr.take().unwrap())] {
        let tx = tx.clone();
        std::thread::spawn(move || for line in BufReader::new(out).lines().map_while(Result::ok) { let _ = tx.send(line); });
    }
    (child, rx)
}

/// The next line with `what` in it, within `most`; all it said before, when none.
fn line_with(rx: &Receiver<String>, what: &str, most: Duration) -> String {
    let end = Instant::now() + most;
    let mut seen = vec![];
    while let Ok(l) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) { if l.contains(what) { return l } seen.push(l) }
    panic!("no line with {what}; said {seen:?}")
}

/// Waits (within `most`) until `ok`; else says `what`, and `seen` then.
fn until(most: Duration, what: &str, mut ok: impl FnMut() -> bool, seen: impl Fn() -> String) {
    let end = Instant::now() + most;
    while !ok() { assert!(Instant::now() < end, "{what}; {}", seen()); std::thread::sleep(Duration::from_millis(200)) }
}

#[test]
fn a_macs_job_runs_its_machines_script_as_root_in_a_linux_vm_of_its_own_and_ends_with_it() {
    if !carried() { return }
    let program = signed();
    let served = serve(|c| {
        c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("computers"), superci_core::plane::Pool { off: true, ..superci_core::plane::Pool::of("cloudflare") }];
    });
    served.connect_github();
    let folder = temp("folder");
    let (mut service, rx) = serving(&program, &served.url, &folder);
    let code = line_with(&rx, "Approve this computer", Duration::from_secs(30)).split_whitespace().find(|w| w.len() == 10 && w.as_bytes()[4] == b'-').unwrap().trim_end_matches(':').to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let approved = agent.post(&format!("{}/hosts/approve", served.url)).header("authorization", &format!("Bearer {}", served.key)).send(serde_json::json!({ "code": code, "runner": "computers" }).to_string()).unwrap();
    assert_eq!(approved.status(), 200);
    // Its kit is what it carries (nothing fetched: GitHub's kernel is the disk's, from Ubuntu), and the image's disk is
    // made in a builder VM, booting that kernel.
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| line_with(&rx, "The job image's disk", Duration::from_secs(420))));
    let builder = || std::fs::read_dir(folder.join("disks")).into_iter().flatten().flatten().map(|e| std::fs::read_to_string(e.path().join("console.log")).unwrap_or_default()).collect::<Vec<_>>().join("\n");
    assert_eq!(made.as_deref().unwrap_or("none"), "The job image's disk is made.", "the builder said: {}", builder());
    let kit = folder.join("kit").join(env!("CARGO_PKG_VERSION"));
    let files: Vec<String> = std::fs::read_dir(&kit).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert!(["superci-init", "mke2fs", "mke2fs.LICENSES"].iter().all(|f| files.contains(&f.to_string())) && !files.contains(&"cloud-hypervisor".to_string()), "its kit: {files:?}");
    let kernels: Vec<PathBuf> = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".kernel")).collect();
    assert!(kernels.len() == 1 && kernels[0].join("vmlinuz").is_file() && kernels[0].join("modules/overlay.ko.zst").is_file(), "{kernels:?}");
    until(Duration::from_secs(20), "no room said", || served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["jobs"] == 1), || format!("{:?}", served.store.under("host:")));

    // A job (arm64, as this computer: a job of the other architecture is not offered it): its VM boots the image under
    // a disk of its own and runs the machine's script as root there.
    let (_, q) = served.github.queue("build", "superci/arch=arm64", served.now_ms());
    served.webhook(q);
    let name = line_with(&rx, "started.", Duration::from_secs(90)).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    // (Its folder: its computer's id in its CI, then its name.)
    let dir = std::fs::read_dir(folder.join("jobs")).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().ends_with(&format!("-{name}"))).unwrap();
    let console = || std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
    // (What the VM keeps of its 4 GB as it runs: its init says what the job uses, and its balloon takes back the rest.)
    let kept_file = dir.join("memory_mb");
    let watched = std::thread::spawn(move || {
        let mut least = u64::MAX;
        let end = Instant::now() + Duration::from_secs(240);
        while kept_file.parent().is_some_and(Path::exists) && Instant::now() < end {
            if let Some(mb) = std::fs::read_to_string(&kept_file).ok().and_then(|s| s.trim().parse::<u64>().ok()) { least = least.min(mb) }
            std::thread::sleep(Duration::from_millis(50));
        }
        least
    });
    until(Duration::from_secs(120), "the job's script did not start", || console().contains("root: /dev/vda under /dev/vdb"), console);
    until(Duration::from_secs(120), "the job's script said nothing", || console().lines().any(|l| l.starts_with("overlay ")), console);
    // (Counted at 4 GB, its disk may grow to 12: that is what the job sees.)
    let disk = console().lines().find(|l| l.starts_with("overlay ")).unwrap().to_string();
    assert!(disk.split_whitespace().nth(1).and_then(|s| s.trim_end_matches('G').parse::<f64>().ok()).is_some_and(|gb| (11.0..=12.0).contains(&gb)), "{disk}");
    assert!(served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["job_disk_gb"] == 4 && h["room"]["disk_most_gb"] == 12), "{:?}", served.store.under("host:"));
    // (The test kit's runner config is no runner GitHub knows: the runner ends at once, then the script, and the VM.)
    let ended = line_with(&rx, "Job ", Duration::from_secs(120));
    assert!(ended == format!("Job {name} ended.") || ended == format!("Job {name} stopped."), "{ended}: {}", console());
    until(Duration::from_secs(10), "its folder is kept", || !dir.exists(), String::new);
    let least = watched.join().unwrap();
    assert!(least < 4096, "its VM kept all its memory as it ran (least said: {least})");
    // Its console kept once its VM and folder are gone: its runner started as the runner's user, the VM's name known
    // (GitHub's runner image gives root no sudo).
    let kept = std::fs::read_to_string(kept_log(&folder, &name)).unwrap_or_default();
    assert!(kept.contains("] ended: ") && !kept.contains("sudoers") && !kept.contains("unable to resolve host"), "{kept}");
    let _ = service.kill();
    let _ = service.wait();
    let _ = std::fs::remove_dir_all(&folder);
}

/// A job's console kept once it ended: `logs/<its computer's id in its CI>-<its name>.log`.
fn kept_log(folder: &std::path::Path, name: &str) -> std::path::PathBuf {
    std::fs::read_dir(folder.join("logs")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|f| f.to_string_lossy().ends_with(&format!("-{name}.log")))).unwrap_or_default()
}
