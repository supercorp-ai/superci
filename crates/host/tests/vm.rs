//! A job in a VM of its own on "this computer" (Linux with KVM): `superci-host serve` makes the disk of an image
//! (GitHub's runner image, smaller than the full one it runs by default), runs a job's script as root in it, keeps the
//! job running while the service is ended and started again (taken on, not started anew), and ends its VM when told.
//!
//! Needs the programs `./build.sh` makes for the VM (`target/vm/x86_64`: `superci-init`, `mke2fs`, in the checkout
//! `SUPERCI_BUILT` names where set), which the program carries: the first test's computer gets the rest of its kit
//! itself; the second's is CI's (`SUPERCI_VM_KIT`).
#![cfg(target_os = "linux")]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use superci_testkit::serve;

/// The kit: Cloud Hypervisor and its kernel from CI's, superci-init and mke2fs as `./build.sh` made them.
fn kit() -> Option<PathBuf> {
    let ch = std::env::var("SUPERCI_VM_KIT").ok().map(PathBuf::from).filter(|k| k.join("cloud-hypervisor").exists() && k.join("vmlinux").exists());
    // (A coverage tool builds from a copy of the sources: `SUPERCI_BUILT` names the checkout `./build.sh` built in.)
    let root = std::env::var("SUPERCI_BUILT").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let made = root.join("target/vm/x86_64");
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
fn serving(plane: &str, folder: &Path, kit: Option<&Path>) -> (Child, Receiver<String>) { serving_image(plane, folder, kit, 4, "ghcr.io/actions/actions-runner:latest") }

/// The same, each job's disk `disk_gb`.
fn serving_disks(plane: &str, folder: &Path, kit: Option<&Path>, disk_gb: u32) -> (Child, Receiver<String>) {
    serving_image(plane, folder, kit, disk_gb, "ghcr.io/actions/actions-runner:latest")
}

fn serving_image(plane: &str, folder: &Path, kit: Option<&Path>, disk_gb: u32, image: &str) -> (Child, Receiver<String>) { serving_with(plane, folder, kit, disk_gb, image, &[]) }

/// The same, with this environment besides.
fn serving_with(plane: &str, folder: &Path, kit: Option<&Path>, disk_gb: u32, image: &str, envs: &[(&str, &str)]) -> (Child, Receiver<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.args(["serve", &format!("--plane={plane}"), "--name=office-linux", &format!("--folder={}", folder.display())]).args(kit.map(|k| format!("--kit={}", k.display()))).args(["--jobs=1", "--cpus=2", "--memory-gb=4", &format!("--disk-gb={disk_gb}"), &format!("--image={image}")])
        .env("SUPERCI_HOST_EVERY_MS", "50").env_remove("SUPERCI_HOST_VM").env_remove("SUPERCI_HOST_KIT").envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped());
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
fn a_job_runs_its_machines_script_as_root_in_the_runner_image_and_ends_with_its_vm() {
    // (Its kit: the programs it carries, Cloud Hypervisor and its kernel fetched.)
    if kit().is_none() { return }
    let served = serve(|c| {
        c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("computers"), superci_core::plane::Pool { off: true, ..superci_core::plane::Pool::of("cloudflare") }];
    });
    served.connect_github();
    let folder = temp("folder");
    let (mut service, rx) = serving(&served.url, &folder, None);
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
    let kit = folder.join("kit").join(env!("CARGO_PKG_VERSION"));
    assert!(["cloud-hypervisor", "vmlinux", "superci-init", "mke2fs", "mke2fs.LICENSES"].iter().all(|f| kit.join(f).is_file()), "its kit: {:?}", std::fs::read_dir(&kit).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>()));
    until(Duration::from_secs(20), "no room said", || served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["jobs"] == 1), || format!("{:?}", served.store.under("host:")));

    // A job: its VM boots the image under a disk of its own and runs the machine's script as root there.
    let (id, q) = served.github.queue("build", "superci", served.now_ms());
    served.webhook(q);
    let name = line_with(&rx, "started.", Duration::from_secs(90)).trim_start_matches("Job ").trim_end_matches(" started.").to_string();
    // (Its folder: its computer's id in its CI, then its name.)
    let dir = std::fs::read_dir(folder.join("jobs")).unwrap().flatten().map(|e| e.path()).find(|p| p.file_name().unwrap().to_string_lossy().ends_with(&format!("-{name}"))).unwrap();
    let console = || std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
    until(Duration::from_secs(120), "the job's script did not start", || console().contains("root: /dev/vda under /dev/vdb"), console);
    // (Its script's first words: the root's size, from `df -h /`, the overlay of the image and its own disk.)
    until(Duration::from_secs(120), "the job's script said nothing", || console().lines().any(|l| l.starts_with("overlay ")), console);
    // (The test kit's runner config is no runner GitHub knows: the runner ends at once, then the machine's script, and
    // the VM with it.)
    let _ = id;
    let ended = line_with(&rx, "Job ", Duration::from_secs(120));
    assert!(ended == format!("Job {name} ended.") || ended == format!("Job {name} stopped."), "{ended}: {}", console());
    until(Duration::from_secs(10), "its folder is kept", || !dir.exists(), String::new);
    // Its console kept once its VM and folder are gone: its runner started as the runner's user, the VM's name known
    // (GitHub's runner image gives root no sudo).
    let kept = std::fs::read_to_string(kept_log(&folder, &name)).unwrap_or_default();
    assert!(kept.contains("] ended: ") && !kept.contains("sudoers") && !kept.contains("unable to resolve host"), "{kept}");
    let _ = service.kill();
    let _ = service.wait();

    // A newer image looked for now and then: the same one found made, kept; one that cannot be made leaves the one in
    // use, and jobs still start.
    let (mut service, rx) = serving_with(&served.url, &folder, None, 4, "ghcr.io/actions/actions-runner:latest", &[("SUPERCI_HOST_IMAGE_CHECK_MS", "300")]);
    assert_eq!(line_with(&rx, "The job image's disk", Duration::from_secs(120)), "The job image's disk is made.");
    line_with(&rx, "Making the job image's disk", Duration::from_secs(30));
    assert_eq!(line_with(&rx, "The job image's disk", Duration::from_secs(120)), "The job image's disk is made.");
    std::fs::remove_dir_all(folder.join("blobs")).unwrap();
    std::fs::write(folder.join("blobs"), "").unwrap();
    // (One looked for just before is made still: the next is not.)
    while line_with(&rx, "The job image's disk", Duration::from_secs(120)) == "The job image's disk is made." {}
    assert_eq!(std::fs::read_dir(folder.join("disks")).unwrap().count(), 1);
    until(Duration::from_secs(20), "its room went", || served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["jobs"] == 1), || format!("{:?}", served.store.under("host:")));
    let _ = service.kill();
    let _ = service.wait();
}

/// A control plane that offers this computer one job (`work`), once, when it says it has room, and asks for it to be
/// stopped once `stop` is set.
fn offering(work: serde_json::Value) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>) {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let told = stop.clone();
    std::thread::spawn(move || {
        let mut offered = false;
        for mut c in listener.incoming().flatten() {
            let (mut got, mut buf) = (vec![], [0u8; 4096]);
            let asked = loop {
                let Ok(n @ 1..) = c.read(&mut buf) else { break String::new() };
                got.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&got).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                    if body.len() >= len { break body.to_string() }
                }
            };
            let asked: serde_json::Value = serde_json::from_str(&asked).unwrap_or_default();
            let said = if told.load(Ordering::SeqCst) { serde_json::json!({ "stop": [work["name"]] }) }
                else if !offered && asked["room"]["jobs"].as_u64().unwrap_or(0) >= 1 { offered = true; serde_json::json!({ "work": [work.clone()] }) }
                else { serde_json::json!({}) };
            let said = said.to_string();
            let _ = c.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}", said.len()).as_bytes());
        }
    });
    (url, stop)
}

#[test]
fn a_job_outlives_its_service_ended_and_is_taken_on_by_the_next_then_stopped_when_told() {
    let Some(kit) = kit() else { return };
    let (plane, stop) = offering(serde_json::json!({ "name": "a", "work": { "script": "runuser -u runner -- /home/runner/bin/Runner.Listener --version && echo the job runs && echo '2026-12-11 21:43:13Z: Running job: sweeps (4)' && sleep 600", "title": "test (2)", "max_minutes": 10 }, "cpu": 2, "ram_gb": 2, "disk_gb": 4 }));
    let folder = temp("outlives");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (mut service, rx) = serving_image(&plane, &folder, Some(&kit), 4, "slim");
    assert_eq!(line_with(&rx, "The job image's disk", Duration::from_secs(420)), "The job image's disk is made.");
    assert_eq!(line_with(&rx, "Job a", Duration::from_secs(30)), "Job a started.");
    let dir = folder.join("jobs/habc-a");
    let console = || std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
    until(Duration::from_secs(120), "the job did not start", || console().contains("the job runs"), console);
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let pid = state["pid"].as_i64().unwrap() as i32;

    // The service ended (as an update ends it): the job's VM runs on, and the service started again takes it on.
    let _ = service.kill();
    let _ = service.wait();
    std::thread::sleep(Duration::from_secs(2));
    assert!(alive(pid), "the job's process ended with its service: {}", console());
    let (mut service, rx) = serving_image(&plane, &folder, Some(&kit), 4, "slim");
    assert_eq!(line_with(&rx, "taken on.", Duration::from_secs(30)), "Job a runs still: taken on.");
    assert!(alive(pid));

    // GitHub gave it another job with the same label. The app should show that job even after adoption.
    let status = || std::fs::read_to_string(folder.join("status.json")).unwrap_or_default();
    until(Duration::from_secs(10), "the assigned job was not shown", || serde_json::from_str::<serde_json::Value>(&status()).unwrap_or_default()["running"][0]["title"] == "sweeps (4)", status);

    // Told to stop: its VM ended, its folder (its own disk) gone.
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(line_with(&rx, "stopped.", Duration::from_secs(30)), "Job a stopped.");
    until(Duration::from_secs(10), "its process runs on", || !alive(pid), String::new);
    assert!(!dir.exists(), "its folder is kept");
    let _ = service.kill();
    let _ = service.wait();
}

#[test]
fn a_computer_deleted_mid_job_after_its_service_crashed_is_left_as_before() {
    let Some(kit) = kit() else { return };
    let (plane, _) = offering(serde_json::json!({ "name": "b", "work": { "script": "echo the job runs; sleep 600", "max_minutes": 10 }, "cpu": 2, "ram_gb": 2, "disk_gb": 4 }));
    let folder = temp("deleted");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (mut service, rx) = serving(&plane, &folder, Some(&kit));
    assert_eq!(line_with(&rx, "The job image's disk", Duration::from_secs(420)), "The job image's disk is made.");
    assert_eq!(line_with(&rx, "Job b", Duration::from_secs(30)), "Job b started.");
    let dir = folder.join("jobs/habc-b");
    let console = || std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
    until(Duration::from_secs(120), "the job did not start", || console().contains("the job runs"), console);
    let pid = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap()["pid"].as_i64().unwrap() as i32;
    // Its service crashes mid-job; then the computer is deleted.
    let _ = service.kill();
    let _ = service.wait();
    let home = temp("home");
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["delete", &format!("--folder={}", folder.display())]).env("HOME", &home).output().unwrap();
    assert!(o.status.code() == Some(2) && String::from_utf8_lossy(&o.stderr).contains("Add --confirm."), "{o:?}");
    assert!(folder.exists() && alive(pid));
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["delete", "--confirm", &format!("--folder={}", folder.display())]).env("HOME", &home).output().unwrap();
    let said = String::from_utf8_lossy(&o.stdout).to_string();
    assert!(o.status.success() && said.contains("Job b ended.") && said.contains(&format!("This computer is out of the CI at {plane}.")) && said.contains("Nothing of superci-host is left here but the program"), "{o:?}");
    // As before: no folder, no job's process (nor its VM's).
    until(Duration::from_secs(10), "its job's process runs on", || !alive(pid), String::new);
    assert!(!folder.exists());
    let ours = || std::fs::read_dir("/proc").unwrap().flatten().filter_map(|e| std::fs::read_to_string(e.path().join("cmdline")).ok()).filter(|c| c.contains(&folder.display().to_string())).count();
    until(Duration::from_secs(10), "a process of the folder runs on", || ours() == 0, || format!("{}", ours()));
}

#[test]
fn a_computer_with_too_little_free_disk_for_a_jobs_disk_takes_none_and_says_why() {
    let Some(kit) = kit() else { return };
    let served = serve(|c| {
        c.records = serde_json::from_str(r#"{"accounts":[{"name":"computers","provider":"machine"}],"runners":[{"name":"computers","account":"computers"}]}"#).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("computers"), superci_core::plane::Pool { off: true, ..superci_core::plane::Pool::of("cloudflare") }];
    });
    served.connect_github();
    let folder = temp("short");
    // (A job's disk larger than any disk here: the image's disk is not even made, saying why.)
    let (mut service, rx) = serving_disks(&served.url, &folder, Some(&kit), 16_000);
    let code = line_with(&rx, "Approve this computer", Duration::from_secs(30)).split_whitespace().find(|w| w.len() == 10 && w.as_bytes()[4] == b'-').unwrap().trim_end_matches(':').to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    assert_eq!(agent.post(&format!("{}/hosts/approve", served.url)).header("authorization", &format!("Bearer {}", served.key)).send(serde_json::json!({ "code": code, "runner": "computers" }).to_string()).unwrap().status(), 200);
    let said = line_with(&rx, "The job image's disk was not made", Duration::from_secs(120));
    assert!(said.contains("and a job 16000 GB, with 10 GB kept free") && said.contains("--image=slim"), "{said}");
    until(Duration::from_secs(20), "its reason not on the plane", || served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["jobs"] == 0 && h["room"]["notes"].to_string().contains("16000 GB")), || format!("{:?}", served.store.under("host:")));
    let _ = service.kill();
    let _ = service.wait();
    // Made with a job's disk that fits, then served again with the larger: the made disk stays, and no job has room.
    let (mut service, rx) = serving_disks(&served.url, &folder, Some(&kit), 4);
    line_with(&rx, "The job image's disk is made.", Duration::from_secs(420));
    let _ = service.kill();
    let _ = service.wait();
    let (mut service, rx) = serving_disks(&served.url, &folder, Some(&kit), 16_000);
    let said = line_with(&rx, "No room for a job", Duration::from_secs(30));
    assert!(said.contains("GB free here, and a job's disk is 16000 GB with 10 GB kept free (--disk-gb)."), "{said}");
    until(Duration::from_secs(20), "its free disk not said", || served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["jobs"] == 0 && h["room"]["free_disk_gb"].as_u64().is_some_and(|f| f < 16_000)), || format!("{:?}", served.store.under("host:")));
    // A job waits, and why is said: no computer with room.
    let (id, q) = served.github.queue("build", "superci", served.now_ms());
    served.webhook(q);
    until(Duration::from_secs(30), "the job is not said to wait", || served.store.under(&format!("job:{id}")).iter().any(|(k, j)| *k == format!("job:{id}") && j["error"] == "waiting: computers has no computer with room for it now"), || format!("{:?}", served.store.under(&format!("job:{id}"))));
    let _ = service.kill();
    let _ = service.wait();
}

/// `superci-host job` in its folder (`job.json`: a disk of 1 MB for its image, its own 1 GB, its longest time none),
/// with these values, ended after 30 s if it has not ended: all it said.
fn a_job(kit: &Path, envs: &[(&str, &str)]) -> String {
    let dir = temp("job");
    let image = dir.join("image.raw");
    std::fs::File::create(&image).unwrap().set_len(1 << 20).unwrap();
    // (With its cache node and Docker Hub mirror, as the service gives them.)
    std::fs::write(dir.join("job.json"), serde_json::json!({ "disk": image, "disk_gb": 1, "max_minutes": 0, "script": "true", "cpu": 1, "memory_mb": 256,
        "plane": "http://127.0.0.1:9", "cache": dir.join("cache"), "cache_gb": 1, "registry": dir.join("registry") }).to_string()).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["job", &format!("--dir={}", dir.display()), &format!("--kit={}", kit.display())])
        .envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while c.try_wait().unwrap().is_none() && Instant::now() < end { std::thread::sleep(Duration::from_millis(50)) }
    let _ = c.kill();
    let out = c.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

#[test]
fn a_jobs_vm_past_its_longest_time_is_ended_and_each_step_of_starting_one_failing_is_said() {
    let Some(kit) = kit() else { return };
    // Its time over as it starts: its VM ended, so said.
    let said = a_job(&kit, &[]);
    assert!(said.contains("The job's VM its longest time passed."), "{said}");
    // A folder with no job in it: said.
    let out = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["job", &format!("--dir={}", temp("nojob").display()), &format!("--kit={}", kit.display())]).output().unwrap();
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stderr).contains("no job.json"), "{out:?}");
    // A folder for its network's socket too long for one: said, and that folder gone.
    let long = temp(&"t".repeat(120));
    let said = a_job(&kit, &[("TMPDIR", long.to_str().unwrap())]);
    assert!(said.contains("its network: ") && std::fs::read_dir(&long).unwrap().count() == 0, "{said}");
    // Each step that can fail, failing in turn (four at once): said, never a panic.
    let list = temp("steps").join("steps");
    a_job(&kit, &[("SUPERCI_HOST_FAULTS", list.to_str().unwrap())]);
    let steps: Vec<String> = std::fs::read_to_string(&list).unwrap_or_default().lines().map(str::to_string).collect();
    assert!(steps.len() > 5, "{steps:?}");
    std::thread::scope(|s| for chunk in steps.chunks(steps.len().div_ceil(4)) {
        let kit = &kit;
        s.spawn(move || for step in chunk {
            let file = temp("step").join("steps");
            let said = a_job(kit, &[("SUPERCI_HOST_FAULTS", file.to_str().unwrap()), ("SUPERCI_HOST_FAULT", step)]);
            assert!(std::fs::read_to_string(&file).unwrap_or_default().lines().any(|l| l == format!("failed {step}")) && said.contains("failed, as the test asked") && !said.contains("panicked"), "{step}: {said}");
        });
    });
}

/// A job's console kept once it ended: `logs/<its computer's id in its CI>-<its name>.log`.
fn kept_log(folder: &std::path::Path, name: &str) -> std::path::PathBuf {
    std::fs::read_dir(folder.join("logs")).into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|f| f.to_string_lossy().ends_with(&format!("-{name}.log")))).unwrap_or_default()
}
