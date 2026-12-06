//! A job in a VM of its own on "this computer" (Linux with KVM): `superci-host serve` makes the disk of an image
//! (GitHub's runner image, smaller than the full one it runs by default), runs a job's script as root in it, keeps the
//! job running while the service is ended and started again (taken on, not started anew), and ends its VM when the
//! job ends.
//!
//! Needs `SUPERCI_VM_KIT` (CI's vm-kit step: `cloud-hypervisor` and `vmlinux`) and the programs `./build.sh` makes
//! for the VM (`target/vm/x86_64`: `superci-init`, `mke2fs`).
#![cfg(target_os = "linux")]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use superci_testkit::{serve, Served};

/// The kit: Cloud Hypervisor and its kernel from CI's, superci-init and mke2fs as `./build.sh` made them.
fn kit() -> Option<PathBuf> {
    let ch = std::env::var("SUPERCI_VM_KIT").ok().map(PathBuf::from).filter(|k| k.join("cloud-hypervisor").exists() && k.join("vmlinux").exists());
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vm/x86_64");
    let Some(ch) = ch.filter(|_| made.join("superci-init").exists() && made.join("mke2fs").exists()) else {
        if std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no VM kit here (SUPERCI_VM_KIT, target/vm), and this run skips nothing") }
        return None;
    };
    let kit = temp("kit");
    for (from, name) in [(&ch, "cloud-hypervisor"), (&ch, "vmlinux"), (&made, "superci-init"), (&made, "mke2fs")] { std::os::unix::fs::symlink(from.join(name).canonicalize().unwrap(), kit.join(name)).unwrap() }
    Some(kit)
}

fn temp(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("superci-host-vm-{what}-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `superci-host serve` on "this computer", asking every 50 ms, its lines read as they come.
fn serving(served: &Served, folder: &Path, kit: &Path) -> (Child, Receiver<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.args(["serve", &format!("--plane={}", served.url), "--name=office-linux", &format!("--folder={}", folder.display()), &format!("--kit={}", kit.display()), "--jobs=1", "--cpus=2", "--memory-gb=4", "--disk-gb=4", "--image=ghcr.io/actions/actions-runner:latest"])
        .env("SUPERCI_HOST_EVERY_MS", "50").env_remove("SUPERCI_HOST_VM").stdout(Stdio::piped()).stderr(Stdio::piped());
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

fn alive(pid: i32) -> bool { Path::new(&format!("/proc/{pid}")).exists() && !std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default().contains(") Z ") }

#[test]
fn a_job_runs_as_root_in_the_runner_image_outlives_its_service_and_ends_with_its_job() {
    let Some(kit) = kit() else { return };
    let served = serve(|c| {
        c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("computers"), superci_core::plane::Pool { off: true, ..superci_core::plane::Pool::of("cloudflare") }];
    });
    served.connect_github();
    let folder = temp("folder");
    let (mut service, rx) = serving(&served, &folder, &kit);
    let code = line_with(&rx, "Approve this computer", Duration::from_secs(30)).split_whitespace().find(|w| w.len() == 10 && w.as_bytes()[4] == b'-').unwrap().trim_end_matches(':').to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let approved = agent.post(&format!("{}/hosts/approve", served.url)).header("authorization", &format!("Bearer {}", served.key)).send(serde_json::json!({ "code": code, "runner": "computers" }).to_string()).unwrap();
    assert_eq!(approved.status(), 200);
    // The image's disk, made once (GitHub's runner image, pulled and unpacked in a builder VM): no room said till then.
    line_with(&rx, "Making the job image's disk", Duration::from_secs(30));
    assert!(served.store.under("host:").first().is_none_or(|(_, h)| h["room"]["jobs"] == 0), "room before its disk is made");
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| line_with(&rx, "The job image's disk", Duration::from_secs(420))));
    // (Else what its builder VM said.)
    let builder = || std::fs::read_dir(folder.join("disks")).into_iter().flatten().flatten().map(|e| {
        let files: Vec<String> = std::fs::read_dir(e.path()).into_iter().flatten().flatten().map(|f| format!("{} {}", f.file_name().to_string_lossy(), f.metadata().map_or(0, |m| m.len()))).collect();
        format!("{}: {files:?}\n{}", e.file_name().to_string_lossy(), ["console.log", "cloud-hypervisor.log"].map(|f| std::fs::read_to_string(e.path().join(f)).unwrap_or_default()).join("\n"))
    }).collect::<Vec<_>>().join("\n");
    assert_eq!(made.as_deref().unwrap_or("none"), "The job image's disk is made.", "the builder said: {}", builder());
    let disks: Vec<_> = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    assert!(disks.len() == 1 && disks[0].ends_with(".ext4"), "{disks:?}");
    until(Duration::from_secs(20), "no room said", || served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["jobs"] == 1), || format!("{:?}", served.store.under("host:")));

    // A job: its VM boots the image under a disk of its own and runs the machine's script as root there.
    let (id, q) = served.github.queue("build", "superci", served.now_ms());
    served.webhook(q);
    let name = line_with(&rx, "started.", Duration::from_secs(90)).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    let dir = folder.join("jobs").join(&name);
    let console = || std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
    until(Duration::from_secs(120), "the job's script did not start", || console().contains("root: /dev/vda under /dev/vdb"), console);
    // (Its script's first words: the root's size, from `df -h /`, the overlay of the image and its own disk.)
    until(Duration::from_secs(120), "the job's script said nothing", || console().lines().any(|l| l.starts_with("overlay ")), console);
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let pid = state["pid"].as_i64().unwrap() as i32;

    // The service ended (as an update ends it): the job's VM runs on, and the service started again takes it on.
    let _ = service.kill();
    let _ = service.wait();
    std::thread::sleep(Duration::from_secs(2));
    assert!(alive(pid), "the job's process ended with its service");
    let said = console().len();
    let (mut service, rx) = serving(&served, &folder, &kit);
    assert_eq!(line_with(&rx, "taken on.", Duration::from_secs(30)), format!("Job {name} runs still: taken on."));
    assert!(alive(pid) && console().len() >= said);

    // The job ends: its VM is ended, its folder (its own disk) gone.
    served.webhook(served.github.start(id));
    served.webhook(served.github.finish(id, "success", "done", served.now_ms()));
    assert_eq!(line_with(&rx, "stopped.", Duration::from_secs(60)), format!("Job {name} stopped."));
    until(Duration::from_secs(10), "its process runs on", || !alive(pid), String::new);
    assert!(!dir.exists(), "its folder is kept");
    let _ = service.kill();
    let _ = service.wait();
}
