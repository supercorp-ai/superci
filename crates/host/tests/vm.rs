//! A job in a VM of its own on "this computer" (Linux with KVM): `superci-host serve` makes the disk of an image
//! (GitHub's runner image, smaller than the full one it runs by default), runs a job's script as root in it, keeps the
//! job running while the service is ended and started again (taken on, not started anew), and ends its VM when told.
//!
//! Needs the programs `./build.sh` makes for the VM (`target/vm/x86_64`: `superci-init`, `mke2fs`, in the checkout
//! `SUPERCI_BUILT` names where set), which the program carries: the first test's computer gets the rest of its kit
//! itself, and GitHub's kernel from Ubuntu; the others' are CI's (`SUPERCI_VM_KIT`: its Cloud Hypervisor, and the
//! kernel's packages served from its `ubuntu/` as Ubuntu's archive).
#![cfg(target_os = "linux")]
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};
use superci_testkit::serve;

/// The kit: Cloud Hypervisor from CI's, superci-init and mke2fs as `./build.sh` made them.
fn kit() -> Option<PathBuf> {
    let ch = std::env::var("SUPERCI_VM_KIT").ok().map(PathBuf::from).filter(|k| k.join("cloud-hypervisor").exists() && k.join("ubuntu").exists());
    // (A coverage tool builds from a copy of the sources: `SUPERCI_BUILT` names the checkout `./build.sh` built in.)
    let root = std::env::var("SUPERCI_BUILT").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let made = root.join("target/vm/x86_64");
    let Some(ch) = ch.filter(|_| made.join("superci-init").exists() && made.join("mke2fs").exists()) else {
        if std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no VM kit here (SUPERCI_VM_KIT, target/vm), and this run skips nothing") }
        return None;
    };
    let kit = temp("kit");
    for (from, name) in [(&ch, "cloud-hypervisor"), (&made, "superci-init"), (&made, "mke2fs")] { std::os::unix::fs::symlink(from.join(name).canonicalize().unwrap(), kit.join(name)).unwrap() }
    Some(kit)
}

/// Ubuntu's archive as CI's kit has it (`SUPERCI_VM_KIT`'s `ubuntu/`: GitHub's kernel's packages), served on this
/// computer: its address.
fn ubuntu() -> String {
    static AT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    AT.get_or_init(|| {
        use std::io::{Read, Write};
        let dir = PathBuf::from(std::env::var("SUPERCI_VM_KIT").unwrap()).join("ubuntu");
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || for mut c in l.incoming().flatten() {
            let dir = dir.clone();
            std::thread::spawn(move || {
                let mut head = [0u8; 4096];
                let n = c.read(&mut head).unwrap_or(0);
                let path = String::from_utf8_lossy(&head[..n]).split_whitespace().nth(1).unwrap_or_default().trim_start_matches('/').to_string();
                match std::fs::File::open(dir.join(&path)).ok().filter(|_| !path.contains('/')) {
                    Some(mut f) => { let _ = write!(c, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", f.metadata().unwrap().len()); let _ = std::io::copy(&mut f, &mut c); }
                    None => { let _ = c.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"); }
                }
            });
        });
        at
    }).clone()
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

fn serving_image(plane: &str, folder: &Path, kit: Option<&Path>, disk_gb: u32, image: &str) -> (Child, Receiver<String>) { serving_with(plane, folder, kit, disk_gb, image, &[], &[]) }

/// The same, with these arguments and this environment besides.
fn serving_with(plane: &str, folder: &Path, kit: Option<&Path>, disk_gb: u32, image: &str, args: &[&str], envs: &[(&str, &str)]) -> (Child, Receiver<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.args(["serve", &format!("--plane={plane}"), "--name=office-linux", &format!("--folder={}", folder.display())]).args(kit.map(|k| format!("--kit={}", k.display()))).args(["--jobs=1", "--cpus=2", "--memory-gb=4", &format!("--disk-gb={disk_gb}"), &format!("--image={image}")]).args(args)
        .env("SUPERCI_HOST_EVERY_MS", "50").env_remove("SUPERCI_HOST_VM").env_remove("SUPERCI_HOST_KIT").stdout(Stdio::piped()).stderr(Stdio::piped());
    // (Given CI's kit: GitHub's kernel from its packages there too. Else all fetched, the kernel from Ubuntu itself.)
    if kit.is_some() { c.env("SUPERCI_HOST_UBUNTU", ubuntu()); }
    c.envs(envs.iter().copied());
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
    // (The disk, and GitHub's kernel beside it: from Ubuntu, unpacked.)
    let mut disks: Vec<_> = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
    disks.sort();
    assert!(disks.len() == 2 && disks[0].ends_with(".ext4") && disks[1] == format!("{}.kernel", disks[0]), "{disks:?}");
    assert!(["vmlinuz", "modules/overlay.ko.zst"].iter().all(|f| folder.join("disks").join(&disks[1]).join(f).is_file()));
    let kit = folder.join("kit").join(env!("CARGO_PKG_VERSION"));
    assert!(["cloud-hypervisor", "superci-init", "mke2fs", "mke2fs.LICENSES"].iter().all(|f| kit.join(f).is_file()), "its kit: {:?}", std::fs::read_dir(&kit).map(|d| d.flatten().map(|e| e.file_name()).collect::<Vec<_>>()));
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
    let (mut service, rx) = serving_with(&served.url, &folder, None, 4, "ghcr.io/actions/actions-runner:latest", &[], &[("SUPERCI_HOST_IMAGE_CHECK_MS", "300")]);
    assert_eq!(line_with(&rx, "The job image's disk", Duration::from_secs(120)), "The job image's disk is made.");
    line_with(&rx, "Making the job image's disk", Duration::from_secs(30));
    assert_eq!(line_with(&rx, "The job image's disk", Duration::from_secs(120)), "The job image's disk is made.");
    // (Nothing of what it was made of is kept, so nothing is fetched again. What cannot be made: its kernel, kept with less
    // than this version boots, and its packages with nowhere to go.)
    let kernel = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.path()).find(|p| p.is_dir()).unwrap();
    std::fs::write(folder.join("blobs"), "").unwrap();
    std::fs::remove_file(kernel.join("modules/optional")).unwrap();
    // (One looked for just before is made still: the next is not.)
    while line_with(&rx, "The job image's disk", Duration::from_secs(120)) == "The job image's disk is made." {}
    // (Looked for again: the one that could not be made was let go of, and the one in use kept.)
    line_with(&rx, "Making the job image's disk", Duration::from_secs(30));
    // (The disk in use and its kernel.)
    assert_eq!(std::fs::read_dir(folder.join("disks")).unwrap().count(), 2);
    until(Duration::from_secs(20), "its room went", || served.store.under("host:").first().is_some_and(|(_, h)| h["room"]["jobs"] == 1), || format!("{:?}", served.store.under("host:")));
    let _ = service.kill();
    let _ = service.wait();
}

/// A control plane that offers this computer one job (`work`), once, when it says it has room, and asks for it to be
/// stopped once `stop` is set.
fn offering(work: serde_json::Value) -> (String, std::sync::Arc<std::sync::atomic::AtomicBool>, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicBool, Ordering};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let told = stop.clone();
    // (What its computer said of itself: its notes, each once.)
    let notes = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let noted = notes.clone();
    std::thread::spawn(move || {
        // (An x64 job: offered once too as soon as there is room for a job, before its disk is made, and refused.)
        let (mut offered, mut early) = (false, false);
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
            for n in asked["room"]["notes"].as_array().into_iter().flatten().filter_map(|n| n.as_str()) {
                let mut noted = noted.lock().unwrap();
                if !noted.iter().any(|m| m == n) { noted.push(n.to_string()) }
            }
            // (That x64 jobs are to come, said until they can.)
            if asked["room"]["x64_soon"] == true { assert!(asked["room"].get("x64").is_none()); noted.lock().unwrap().push("x64 jobs soon".into()) }
            let said = if told.load(Ordering::SeqCst) { serde_json::json!({ "stop": [work["name"]] }) }
                else if !offered && asked["room"]["jobs"].as_u64().unwrap_or(0) >= 1 && (work["work"]["arch"] != "x64" || asked["room"]["x64"] == true) { offered = true; serde_json::json!({ "work": [work.clone()] }) }
                else if !early && work["work"]["arch"] == "x64" && asked["room"]["jobs"].as_u64().unwrap_or(0) >= 1 { early = true; serde_json::json!({ "work": [work.clone()] }) }
                else { serde_json::json!({}) };
            let said = said.to_string();
            let _ = c.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}", said.len()).as_bytes());
        }
    });
    (url, stop, notes)
}

#[test]
fn a_job_outlives_its_service_ended_and_is_taken_on_by_the_next_then_stopped_when_told() {
    let Some(kit) = kit() else { return };
    let (plane, stop, _) = offering(serde_json::json!({ "name": "a", "work": { "script": "runuser -u runner -- /home/runner/bin/Runner.Listener --version && echo the job runs && echo '2026-12-11 21:43:13Z: Running job: sweeps (4)' && sleep 600", "title": "test (2)", "max_minutes": 10 }, "cpu": 2, "ram_gb": 2, "disk_gb": 4 }));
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
    let (plane, _, _) = offering(serde_json::json!({ "name": "b", "work": { "script": "echo the job runs; sleep 600", "max_minutes": 10 }, "cpu": 2, "ram_gb": 2, "disk_gb": 4 }));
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
    // A job waits, and why is said: in the computer's own words.
    let (id, q) = served.github.queue("build", "superci", served.now_ms());
    served.webhook(q);
    until(Duration::from_secs(30), "the job is not said to wait", || served.store.under(&format!("job:{id}")).iter().any(|(k, j)| *k == format!("job:{id}") && j["error"].as_str().is_some_and(|e| e.starts_with("waiting: ") && e.contains(": No further jobs: a job's disk is 16000 GB, with 10 GB kept free"))), || format!("{:?}", served.store.under(&format!("job:{id}"))));
    let _ = service.kill();
    let _ = service.wait();
}

/// `superci-host job` in its folder (`job.json`: a disk of 1 MB for its image, its own 1 GB, its longest time none),
/// with these values, ended after 30 s if it has not ended: all it said.
fn a_job(kit: &Path, envs: &[(&str, &str)]) -> String { a_job_of(kit, envs, false) }

/// The same, an x64 job (a Mac's, by Rosetta) where `x64`.
fn a_job_of(kit: &Path, envs: &[(&str, &str)], x64: bool) -> String {
    let dir = temp("job");
    let image = dir.join("image.raw");
    std::fs::File::create(&image).unwrap().set_len(1 << 20).unwrap();
    // (Its kernel beside it, as a disk made has it.)
    std::fs::create_dir_all(dir.join("image.raw.kernel/modules")).unwrap();
    let ci = PathBuf::from(std::env::var("SUPERCI_VM_KIT").unwrap());
    std::fs::copy(ci.join("vmlinuz"), dir.join("image.raw.kernel/vmlinuz")).unwrap();
    std::fs::copy(ci.join("modules/overlay.ko.zst"), dir.join("image.raw.kernel/modules/overlay.ko.zst")).unwrap();
    // (An x64 job's: virtiofs too, for its Rosetta's share; binfmt_misc not, so Rosetta cannot be registered. Its time
    // a minute, so it comes up so far: its disk, no image's, ends it.)
    if x64 { std::fs::copy(ci.join("rosetta-modules/virtiofs.ko.zst"), dir.join("image.raw.kernel/modules/virtiofs.ko.zst")).unwrap(); }
    // (With its cache node and Docker Hub mirror, as the service gives them.)
    std::fs::write(dir.join("job.json"), serde_json::json!({ "disk": image, "disk_gb": 1, "max_minutes": u64::from(x64), "script": "true", "cpu": 1, "memory_mb": 256,
        "plane": "http://127.0.0.1:9", "cache": dir.join("cache"), "cache_gb": 1, "registry": dir.join("registry"), "x64": x64 }).to_string()).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["job", &format!("--dir={}", dir.display()), &format!("--kit={}", kit.display())])
        .env_remove("SUPERCI_HOST_ROSETTA").envs(envs.iter().copied()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(30);
    while c.try_wait().unwrap().is_none() && Instant::now() < end { std::thread::sleep(Duration::from_millis(50)) }
    let _ = c.kill();
    let out = c.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr) + &std::fs::read_to_string(dir.join("console.log")).unwrap_or_default()
}

#[test]
fn a_jobs_vm_past_its_longest_time_is_ended_and_each_step_of_starting_one_failing_is_said() {
    let Some(kit) = kit() else { return };
    // Its time over as it starts: its VM ended, so said.
    let said = a_job(&kit, &[]);
    assert!(said.contains("The job's VM its longest time passed."), "{said}");
    // (So on a computer whose KVM gives its VMs none of their own: the VM without it.)
    let no = temp("nested").join("nested");
    std::fs::write(&no, "N\n").unwrap();
    let said = a_job(&kit, &[("SUPERCI_HOST_NESTED", no.to_str().unwrap())]);
    assert!(said.contains("The job's VM its longest time passed."), "{said}");
    // An x64 job (a Mac's, by Rosetta): refused where there is no Rosetta, and where its share's server does not start.
    let said = a_job_of(&kit, &[], true);
    assert!(said.contains("Rosetta runs on a Mac only"), "{said}");
    let lone = temp("no-virtiofsd");
    std::fs::write(lone.join("rosetta"), "").unwrap();
    let said = a_job_of(&kit, &[("SUPERCI_HOST_ROSETTA", lone.to_str().unwrap())], true);
    assert!(said.contains("virtiofsd: "), "{said}");
    // Its Rosetta shared, binfmt_misc not in its kernel: not registered, said.
    if let Some(rosetta) = rosetta() {
        let said = a_job_of(&kit, &[("SUPERCI_HOST_ROSETTA", rosetta.to_str().unwrap())], true);
        assert!(said.contains("rosetta: not registered: "), "{said}");
    }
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

/// A tar.gz of `files` (path, contents), made by the system's tar: its bytes and digest.
fn targz(files: &[(&str, &str)]) -> (Vec<u8>, String) {
    let dir = temp("targz");
    for (p, c) in files { let at = dir.join("in").join(p); std::fs::create_dir_all(at.parent().unwrap()).unwrap(); std::fs::write(at, c).unwrap() }
    let out = dir.join("out.tar.gz");
    assert!(Command::new("tar").args(["-czf", out.to_str().unwrap(), "-C", dir.join("in").to_str().unwrap(), "."]).status().unwrap().success());
    let bytes = std::fs::read(&out).unwrap();
    let sum = String::from_utf8(Command::new("sha256sum").arg(&out).output().unwrap().stdout).unwrap();
    (bytes, format!("sha256:{}", sum.split_whitespace().next().unwrap()))
}

/// A stand-in for a registry and GitHub's API at once: each path's status and body, changed as a test goes.
fn stand_in(routes: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (u16, Vec<u8>)>>>) -> String {
    use std::io::Write;
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || for c in l.incoming().flatten() {
        let routes = routes.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut first = String::new();
            let _ = r.read_line(&mut first);
            loop { let mut h = String::new(); if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() { break } }
            let path = first.split_whitespace().nth(1).unwrap_or_default().to_string();
            let (status, body) = routes.lock().unwrap().get(&path).cloned().unwrap_or((404, br#"{"message":"Not Found"}"#.to_vec()));
            let mut c = c;
            let _ = c.write_all(&[format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes(), body].concat());
        });
    });
    url
}

/// GitHub's CodeQL, where the image says GitHub's has it: fetched from GitHub by the computer itself (no image carries
/// it), checked by the digest GitHub says, and put in the disk's tool cache as GitHub's image keeps it; each way that
/// can fail said, and no disk made.
#[test]
fn a_disk_gets_githubs_codeql_from_github_itself_into_its_tool_cache() {
    let Some(kit) = kit() else { return };
    let routes: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (u16, Vec<u8>)>>> = Default::default();
    let url = stand_in(routes.clone());
    let (layer, layer_digest) = targz(&[("etc/passwd", "root:x:0:0:root:/root:/bin/bash\n"), ("etc/group", "root:x:0:\n")]);
    let (bundle, bundle_digest) = targz(&[("codeql/codeql", "#!/bin/sh\necho codeql\n")]);
    let manifest = |codeql: &str| serde_json::json!({ "schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "layers": [{ "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": layer_digest, "size": layer.len() }],
        "annotations": { "dev.superci.codeql": codeql } }).to_string().into_bytes();
    let release = |digest: Option<&str>, at: &str| serde_json::json!({ "assets": [{ "name": "codeql-bundle-linux64.tar.gz", "digest": digest, "browser_download_url": format!("{url}{at}") }] }).to_string().into_bytes();
    let (man, tag) = ("/v2/actions/actions-runner/manifests/latest".to_string(), "/repos/github/codeql-action/releases/tags/codeql-bundle-v2.27.6".to_string());
    {
        let mut r = routes.lock().unwrap();
        r.insert(format!("/v2/actions/actions-runner/blobs/{layer_digest}"), (200, layer.clone()));
        r.insert("/bundle".into(), (200, bundle.clone()));
        r.insert("/broken".into(), (500, vec![]));
    }
    let folder = temp("codeql");
    let making = |github: &str, ubuntu: &str| {
        let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
        c.args(["disk", &format!("--folder={}", folder.display()), "--image=ghcr.io/actions/actions-runner:latest", &format!("--kit={}", kit.display()), "--job-disk-gb=1"])
            .env("SUPERCI_HOST_REGISTRY", &url).env("SUPERCI_HOST_GITHUB", github).env("SUPERCI_HOST_UBUNTU", ubuntu).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    };
    let ended = |o: std::process::Output| (o.status.success(), String::from_utf8_lossy(&o.stdout).trim().to_string(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)));
    let disk = |github: &str| ended(making(github, &ubuntu()).output().unwrap());
    let set = |m: &str, rel: Option<(u16, Vec<u8>)>| {
        let mut r = routes.lock().unwrap();
        r.insert(man.clone(), (200, manifest(m)));
        match rel { Some(v) => { r.insert(tag.clone(), v); } None => { r.remove(&tag); } }
    };
    for (codeql, rel, github, says) in [
        ("2.27.6/arm64", None, url.as_str(), "no CodeQL bundle for 2.27.6/arm64"),
        ("x64", None, url.as_str(), "no CodeQL bundle for x64"),
        ("/x64", None, url.as_str(), "no CodeQL bundle for /x64"),
        ("a;b/x64", None, url.as_str(), "no CodeQL bundle for a;b/x64"),
        ("2.27.6-rc/x64", None, url.as_str(), "CodeQL 2.27.6-rc: GitHub has no bundle for it"),
        ("2.27.6/x64", None, "http://127.0.0.1:9", "CodeQL 2.27.6: "),
        ("2.27.6/x64", Some((200, b"not json".to_vec())), url.as_str(), "CodeQL 2.27.6: "),
        ("2.27.6/x64", None, url.as_str(), "CodeQL 2.27.6: GitHub has no bundle for it"),
        ("2.27.6/x64", Some((200, release(None, "/bundle"))), url.as_str(), "GitHub says no digest for its bundle"),
        ("2.27.6/x64", Some((200, release(Some(&bundle_digest), "/broken"))), url.as_str(), "CodeQL 2.27.6: 500"),
        ("2.27.6/x64", Some((200, serde_json::json!({ "assets": [{ "name": "codeql-bundle-linux64.tar.gz", "digest": bundle_digest, "browser_download_url": "http://127.0.0.1:9/x" }] }).to_string().into_bytes())), url.as_str(), "CodeQL 2.27.6: "),
        ("2.27.6/x64", Some((200, release(Some(&format!("sha256:{}", "0".repeat(64))), "/bundle"))), url.as_str(), &format!("CodeQL 2.27.6 came as {bundle_digest}")),
    ] {
        set(codeql, rel);
        let (made, _, said) = disk(github);
        assert!(!made && said.contains(says), "{codeql}: {said}");
        assert!(std::fs::read_dir(folder.join("disks")).map_or(true, |d| d.count() == 0), "{said}");
    }
    // Fetched, checked and put in the tool cache, with the files that say it is whole: by a try whose kernel did not come,
    // and not again by the one that makes the disk.
    set("2.27.6/x64", Some((200, release(Some(&bundle_digest), "/bundle"))));
    let (made, _, said) = ended(making(&url, "http://127.0.0.1:9").output().unwrap());
    assert!(!made && said.contains("Getting CodeQL 2.27.6 from GitHub."), "{said}");
    routes.lock().unwrap().remove("/bundle");
    let (made, path, said) = disk(&url);
    assert!(made && !said.contains("Getting CodeQL") && said.contains("in a VM."), "{said}");
    let ls = |p: &str| String::from_utf8_lossy(&Command::new("debugfs").args(["-R", &format!("ls -p {p}"), &path]).output().unwrap().stdout).to_string();
    assert!(ls("/opt/hostedtoolcache/CodeQL/2.27.6/x64/codeql").contains("/codeql/"), "{}", ls("/opt/hostedtoolcache/CodeQL/2.27.6/x64/codeql"));
    let cached = ls("/opt/hostedtoolcache/CodeQL/2.27.6");
    assert!(cached.contains("/x64.complete/") && ls("/opt/hostedtoolcache/CodeQL/2.27.6/x64").contains("/pinned-version/"), "{cached}");
    // Made again: nothing is fetched. By two at once: the second waits for the first, and takes the disk it made.
    let (made, _, said) = disk(&url);
    assert!(made && !said.contains("Getting CodeQL") && !said.contains("in a VM."), "{said}");
    routes.lock().unwrap().insert("/bundle".into(), (200, bundle));
    let (away, blobs) = (folder.join("made.ext4"), folder.join("blobs"));
    let first = std::fs::OpenOptions::new().create(true).append(true).read(true).open(folder.join("disks.lock")).unwrap();
    first.lock().unwrap();
    std::fs::rename(&path, &away).unwrap();
    let second = making(&url, &ubuntu()).spawn().unwrap();
    // (All it needs is there, so it is about to make the disk itself.)
    let kernels = |ends: &str| std::fs::read_dir(&blobs).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(ends)).count();
    until(Duration::from_secs(60), "all fetched", || kernels(".lock") >= 1 && kernels(".part") == 0 && blobs_whole(&blobs, &[&layer_digest, &bundle_digest]), || format!("{:?}", std::fs::read_dir(&blobs).into_iter().flatten().flatten().map(|e| e.file_name()).collect::<Vec<_>>()));
    std::thread::sleep(Duration::from_millis(500));
    let was = std::fs::metadata(&away).unwrap().modified().unwrap();
    std::fs::rename(&away, &path).unwrap();
    drop(first);
    let (made, at, said) = ended(second.wait_with_output().unwrap());
    assert!(made && at == path && std::fs::metadata(&path).unwrap().modified().unwrap() == was, "{said}");
}

/// Whether these layers are in the folder of what an image is made of.
fn blobs_whole(blobs: &Path, digests: &[&str]) -> bool { digests.iter().all(|d| blobs.join(d.replace(':', "-")).exists()) }

/// Ubuntu 26.04 with systemd and Docker, made with Docker (CI's) from Ubuntu's own, as one layer: its bytes and digest. (Docker
/// without its own network: the Linux VMs' kernel, Cloud Hypervisor's, has no NAT for it.)
/// None where there is no Docker (then skipped, unless this run skips nothing).
fn systemd_layer() -> Option<(Vec<u8>, String)> {
    if !Command::new("docker").arg("info").output().is_ok_and(|o| o.status.success()) {
        if std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no Docker here, and this run skips nothing") }
        return None;
    }
    let dir = temp("systemd-image");
    let base = format!("{}/ubuntu:26.04", std::env::var("IMAGES").unwrap_or_else(|_| "mirror.gcr.io/library".into()));
    std::fs::write(dir.join("Dockerfile"), format!(r#"FROM {base}
RUN for i in 1 2 3 4 5 6; do apt-get -o Acquire::Retries=5 update && break; [ $i = 6 ] && exit 1; sleep 20; done && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=5 install -y --no-install-recommends systemd systemd-sysv dbus docker.io sudo && rm -rf /var/lib/apt/lists/* && mkdir -p /etc/docker && echo '{{"iptables":false,"ip6tables":false,"bridge":"none"}}' > /etc/docker/daemon.json && useradd -m -u 1001 runner && printf '[Service]\nType=oneshot\nExecStart=/bin/sleep infinity\n[Install]\nWantedBy=multi-user.target\n' > /etc/systemd/system/primer.service && ln -s /etc/systemd/system/primer.service /etc/systemd/system/multi-user.target.wants/primer.service
"#)).unwrap();
    let tag = format!("superci-test-host-systemd:{}", std::process::id());
    // (What Docker said kept: apt's own words where it failed.)
    let built = Command::new("docker").args(["build", "--progress=plain", "-t", &tag]).arg(&dir).output().unwrap();
    assert!(built.status.success(), "the test's systemd image was not built: {}", String::from_utf8_lossy(&built.stderr));
    let id = String::from_utf8(Command::new("docker").args(["create", &tag]).output().unwrap().stdout).unwrap().trim().to_string();
    let tar = dir.join("layer.tar");
    assert!(Command::new("docker").args(["export", "-o", tar.to_str().unwrap(), &id]).status().unwrap().success());
    let _ = Command::new("docker").args(["rm", &id]).output();
    // (Without Docker's mark of a container, which no machine's image has: systemd would take the VM for one.)
    assert!(Command::new("tar").args(["--delete", "-f", tar.to_str().unwrap(), ".dockerenv"]).status().unwrap().success());
    assert!(Command::new("gzip").args(["-1", "-n", tar.to_str().unwrap()]).status().unwrap().success());
    let gz = dir.join("layer.tar.gz");
    let sum = String::from_utf8(Command::new("sha256sum").arg(&gz).output().unwrap().stdout).unwrap();
    Some((std::fs::read(&gz).unwrap(), format!("sha256:{}", sum.split_whitespace().next().unwrap())))
}

/// An image that says its jobs boot with its own systemd (`dev.superci.boot=systemd`, as SuperCI's copy of GitHub's
/// image says): its disk says so in its name, apart from the same image's disk without it, and a job on it boots with
/// systemd as PID 1 and Docker started by it with the computer's mirror; one without the label runs as before.
#[test]
fn an_image_that_boots_with_systemd_gets_a_disk_of_its_own_and_its_jobs_boot_so() {
    let (Some(kit), Some((layer, digest))) = (kit(), systemd_layer()) else { return };
    let routes: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (u16, Vec<u8>)>>> = Default::default();
    let url = stand_in(routes.clone());
    let manifest = |boot: Option<&str>| serde_json::json!({ "schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "layers": [{ "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": digest, "size": layer.len() }],
        "annotations": boot.map(|b| serde_json::json!({ "dev.superci.boot": b })).unwrap_or_default() }).to_string().into_bytes();
    routes.lock().unwrap().insert(format!("/v2/actions/actions-runner/blobs/{digest}"), (200, layer.clone()));
    let folder = temp("systemd");
    let disk = |boot: Option<&str>| {
        routes.lock().unwrap().insert("/v2/actions/actions-runner/manifests/latest".into(), (200, manifest(boot)));
        let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["disk", &format!("--folder={}", folder.display()), "--image=ghcr.io/actions/actions-runner:latest", &format!("--kit={}", kit.display()), "--job-disk-gb=4"])
            .env("SUPERCI_HOST_REGISTRY", &url).env("SUPERCI_HOST_UBUNTU", ubuntu()).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    };
    let job = |disk: &str| {
        let dir = temp("systemd-job");
        std::fs::write(dir.join("job.json"), serde_json::json!({ "disk": disk, "disk_gb": 4, "max_minutes": 2, "cpu": 2, "memory_mb": 1024,
            "script": "[ -d /run/systemd/system ] && for i in $(seq 1 300); do docker info >/dev/null 2>&1 && break; sleep 0.1; done; echo \"pid1=$(cat /proc/1/comm) mirror=$(docker info --format '{{.RegistryConfig.Mirrors}}' 2>&1) primer=$(systemctl show -p LoadState --value primer.service 2>&1)\"",
            "plane": "http://127.0.0.1:9", "cache": dir.join("cache"), "cache_gb": 1, "registry": dir.join("registry") }).to_string()).unwrap();
        let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["job", &format!("--dir={}", dir.display()), &format!("--kit={}", kit.display())]).output().unwrap();
        let console = std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
        assert!(o.status.success() && console.contains("ended: exit status: 0"), "{o:?}\n{console}");
        console
    };
    // (A newer disk made, the one before is tidied away: each made, then its job run.)
    let booted = disk(Some("systemd"));
    assert!(booted.ends_with(".systemd.ext4"), "{booted}");
    let console = job(&booted);
    assert!(console.contains("systemd from here on") && console.contains("pid1=systemd mirror=[http://169.254.169.254:83/] primer=masked"), "{console}");
    // Another value, not a boot superci-init knows, or none: the disk without it, its jobs as before.
    let plain = disk(Some("upstart"));
    assert!(plain.ends_with(".ext4") && !plain.ends_with(".systemd.ext4") && disk(None) == plain, "{plain}");
    let console = job(&plain);
    assert!(!console.contains("systemd from here on") && console.contains("pid1=") && !console.contains("pid1=systemd"), "{console}");
}

/// A stand-in for a Mac's Rosetta (`SUPERCI_HOST_ROSETTA`): its folder, with the stand-in built static and marked as
/// neither Rosetta's entry nor the twins' matches (`fixtures/rosetta-stand-in.c`), and Ubuntu's virtiofsd beside it.
/// None where there is no virtiofsd (then skipped, unless this run skips nothing).
fn rosetta() -> Option<PathBuf> {
    let Some(virtiofsd) = ["/usr/libexec/virtiofsd", "/usr/lib/qemu/virtiofsd", "/usr/bin/virtiofsd"].into_iter().find(|p| Path::new(p).exists()) else {
        if std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no virtiofsd here, and this run skips nothing") }
        return None;
    };
    let dir = temp("rosetta");
    let built = Command::new("cc").args(["-static", "-O2", "-o"]).arg(dir.join("rosetta")).arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rosetta-stand-in.c")).status();
    assert!(built.is_ok_and(|s| s.success()), "the Rosetta stand-in was not built");
    let mut bytes = std::fs::read(dir.join("rosetta")).unwrap();
    bytes[8] = 2;
    std::fs::write(dir.join("rosetta"), bytes).unwrap();
    std::os::unix::fs::symlink(virtiofsd, dir.join("virtiofsd")).unwrap();
    Some(dir)
}

/// A Mac with Apple silicon's x64 jobs, on this x64 computer taken for one (`SUPERCI_HOST_OS=macos`,
/// `SUPERCI_HOST_ARCH=arm64`), its Rosetta a stand-in (`SUPERCI_HOST_ROSETTA`: a program run for every x64 program as
/// Rosetta is, which runs it natively, shared by virtiofsd): the x64 jobs' disk is made after the job image's, of the
/// image's amd64 build with its twins over it, in a folder of its own; an x64 job offered once it is made runs on it,
/// with each thing done for Rosetta in its VM: Rosetta registered in the root, PHP's OPcache's shm model, Docker's runc
/// hook, AppArmor's rule, no /dev/mem, the twins' entry, and services allowed memory both written and run.
#[test]
fn a_macs_x64_jobs_get_a_disk_of_their_own_with_its_twins_and_run_by_rosetta() {
    let (Some(kit), Some((layer, digest)), Some(rosetta)) = (kit(), systemd_layer(), rosetta()) else { return };
    // The image (amd64 in its index, booting with systemd: Docker's runc in it) with PHP's and AppArmor's folders, and
    // its twins (their handler), made by its CI and named by its amd64 build's digest.
    let layer_of = |files: &[(&str, &str, u32)]| {
        let dir = temp("layer");
        for (p, c, mode) in files {
            let at = dir.join("in").join(p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(&at, c).unwrap();
            std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(*mode)).unwrap();
        }
        let out = dir.join("layer.tar.gz");
        let tops: Vec<String> = files.iter().map(|(p, _, _)| p.split('/').next().unwrap().to_string()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        assert!(Command::new("tar").args(["--owner=0", "--group=0", "--numeric-owner", "-czf", out.to_str().unwrap(), "-C", dir.join("in").to_str().unwrap()]).args(&tops).status().unwrap().success());
        let sum = String::from_utf8(Command::new("sha256sum").arg(&out).output().unwrap().stdout).unwrap();
        (std::fs::read(&out).unwrap(), format!("sha256:{}", sum.split_whitespace().next().unwrap()))
    };
    let (extras, extras_digest) = layer_of(&[("etc/php/8.5/cli/conf.d/10-opcache.ini", "zend_extension=opcache.so\n", 0o644), ("etc/apparmor.d/abstractions/base", "", 0o644)]);
    let (twins, twins_digest) = layer_of(&[(".twin/handler", "#!/bin/sh\nexit 0\n", 0o755)]);
    let manifest = |layers: &[(&str, usize)], boot: bool| serde_json::json!({ "schemaVersion": 2, "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "layers": layers.iter().map(|(d, n)| serde_json::json!({ "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip", "digest": d, "size": n })).collect::<Vec<_>>(),
        "annotations": if boot { serde_json::json!({ "dev.superci.boot": "systemd" }) } else { serde_json::json!({}) } }).to_string().into_bytes();
    let amd64 = manifest(&[(&digest, layer.len()), (&extras_digest, extras.len())], true);
    let amd64_digest = format!("sha256:{}", String::from_utf8(Command::new("sha256sum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().and_then(|mut c| {
        use std::io::Write;
        c.stdin.take().unwrap().write_all(&amd64)?;
        c.wait_with_output()
    }).unwrap().stdout).unwrap().split_whitespace().next().unwrap());
    let index = serde_json::json!({ "schemaVersion": 2, "mediaType": "application/vnd.oci.image.index.v1+json", "manifests": [
        { "mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": "sha256:0000000000000000000000000000000000000000000000000000000000000000", "size": 1, "platform": { "os": "linux", "architecture": "arm64" } },
        { "mediaType": "application/vnd.oci.image.manifest.v1+json", "digest": amd64_digest, "size": amd64.len(), "platform": { "os": "linux", "architecture": "amd64" } }] }).to_string().into_bytes();
    let routes: std::sync::Arc<std::sync::Mutex<std::collections::HashMap<String, (u16, Vec<u8>)>>> = Default::default();
    {
        let mut r = routes.lock().unwrap();
        let at = "/v2/actions/actions-runner";
        r.insert(format!("{at}/manifests/latest"), (200, index));
        r.insert(format!("{at}/manifests/{amd64_digest}"), (200, amd64));
        // (Its layer's size not said: asked for whole.)
        r.insert(format!("{at}/manifests/twins-{}", amd64_digest.trim_start_matches("sha256:")), (200, manifest(&[(&twins_digest, 0)], false)));
        for (d, b) in [(&digest, layer), (&extras_digest, extras), (&twins_digest, twins)] { r.insert(format!("{at}/blobs/{d}"), (200, b)); }
    }
    let registry = stand_in(routes);
    let script = "for i in $(seq 1 300); do [ -e /proc/sys/fs/binfmt_misc/twin ] && break; sleep 0.1; done; \
        echo \"pid1=$(cat /proc/1/comm) rosetta=$(grep -c /run/rosetta/rosetta /proc/sys/fs/binfmt_misc/rosetta) twin=$(grep -c /.twin/handler /proc/sys/fs/binfmt_misc/twin) \
        php=$(cat /etc/php/8.5/cli/conf.d/99-rosetta.ini) runc=$([ -x /usr/local/sbin/runc ] && echo hook) apparmor=$(grep -c /run/rosetta/ /etc/apparmor.d/abstractions/base.d/rosetta) \
        mem=$([ -e /dev/mem ] && echo there || echo gone) services=$(grep -c MemoryDenyWriteExecute=no /run/systemd/system/service.d/rosetta.conf) \
        natively=$(ls /run/rosetta-stand-in | wc -l | tr -d ' ' | sed 's/^0$/none/;s/^[1-9][0-9]*$/yes/')\"";
    let folder = temp("x64");
    let free = folder.join("free-gb");
    std::fs::write(&free, "200").unwrap();
    let joined = |plane: &str| std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let serving_also = |plane: &str, args: &[&str], envs: &[(&str, &str)]| serving_with(plane, &folder, Some(&kit), 4, "ghcr.io/actions/actions-runner:latest", &[&["--macos-jobs=0"][..], args].concat(),
        &[&[("SUPERCI_HOST_OS", "macos"), ("SUPERCI_HOST_ARCH", "arm64"), ("SUPERCI_HOST_REGISTRY", &registry), ("SUPERCI_HOST_ROSETTA", rosetta.to_str().unwrap()), ("SUPERCI_HOST_FREE", free.to_str().unwrap())][..], envs].concat());
    let serving = |plane: &str, args: &[&str]| serving_also(plane, args, &[]);
    let builders = |at: &Path| std::fs::read_dir(at).into_iter().flatten().flatten().map(|e| ["console.log", "cloud-hypervisor.log"].map(|f| std::fs::read_to_string(e.path().join(f)).unwrap_or_default()).join("\n")).collect::<Vec<_>>().join("\n");
    // The job image's disk first (here by a service taking no x64 jobs yet: an x64 job offered is refused).
    let (first, _, _) = offering(serde_json::json!({ "name": "early", "work": { "script": "true", "title": "x64 (0)", "max_minutes": 1, "arch": "x64" }, "cpu": 2, "ram_gb": 2, "disk_gb": 4 }));
    joined(&first);
    let (mut service, rx) = serving(&first, &[]);
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| line_with(&rx, "The job image's disk", Duration::from_secs(420))));
    assert_eq!(made.as_deref().unwrap_or("none"), "The job image's disk is made.", "{}", builders(&folder.join("disks")));
    let _ = service.kill();
    let _ = service.wait();
    // Taking x64 jobs, too little room for their disk: not made, said; made once there is more.
    std::fs::write(&free, "11").unwrap();
    let (plane, _stop, notes) = offering(serde_json::json!({ "name": "x", "work": { "script": script, "title": "x64 (1)", "max_minutes": 5, "arch": "x64" }, "cpu": 2, "ram_gb": 2, "disk_gb": 4 }));
    joined(&plane);
    let (mut service, rx) = serving(&plane, &["--x64-jobs=true"]);
    assert_eq!(line_with(&rx, "The job image's disk", Duration::from_secs(60)), "The job image's disk is made.");
    let short = line_with(&rx, "The x64 jobs' image's disk", Duration::from_secs(60));
    assert!(short.starts_with("The x64 jobs' image's disk was not made: ") && short.contains("Free some room"), "{short}");
    // (Its CI told why it takes no x64 jobs; then more room.)
    until(Duration::from_secs(30), "its CI not told why no x64 jobs", || notes.lock().unwrap().iter().any(|n| n.starts_with("No x64 jobs: ") && n.contains("Free some room")), || format!("{:?}", notes.lock().unwrap()));
    std::fs::write(&free, "200").unwrap();
    // (An x64 job offered before it is made: refused, its CI told why (made again, or not made for want of room).)
    let refused = line_with(&rx, "Job x", Duration::from_secs(30));
    assert!(refused == "Job x not started: its x64 image is still being made." || (refused.starts_with("Job x not started: ") && refused.contains("Free some room")), "{refused}");
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| line_with(&rx, "The x64 jobs' image's disk", Duration::from_secs(420))));
    assert_eq!(made.as_deref().unwrap_or("none"), "The x64 jobs' image's disk is made.", "{}", builders(&folder.join("x64/disks")));
    assert!(notes.lock().unwrap().iter().any(|n| n == "x64 jobs soon"), "while it was made: {:?}", notes.lock().unwrap());
    // (Its own folder: its disk (booting with systemd), its kernel beside it.)
    let disks: Vec<String> = std::fs::read_dir(folder.join("x64/disks")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".ext4")).collect();
    assert!(disks.len() == 1 && disks[0].ends_with(".systemd.ext4"), "{disks:?}");
    assert_eq!(line_with(&rx, "Job x", Duration::from_secs(30)), "Job x started.");
    // (Its console in its folder while it runs; once it ended, as the computer kept it: a job of a few seconds may end,
    // its folder taken away, between two looks.)
    let console = || std::fs::read_to_string(folder.join("jobs/habc-x/console.log")).or_else(|_| std::fs::read_to_string(kept_log(&folder, "x"))).unwrap_or_default();
    // (Not said in time: what the computer said since, and what its job's process and VM said, so a VM that never
    // started or ended at once says why.)
    let left = || {
        let said: Vec<String> = rx.try_iter().collect();
        let job = folder.join("jobs/habc-x");
        let files = ["job.log", "cloud-hypervisor.log"].map(|f| format!("{f}: {}", std::fs::read_to_string(job.join(f)).unwrap_or_default()));
        format!("console: {}\nthe computer said: {said:?}\n{}", console(), files.join("\n"))
    };
    until(Duration::from_secs(180), "the x64 job did not say", || console().contains("natively="), left);
    assert!(["rosetta: registered", "rosetta in the root: registered", "twins: registered"].iter().all(|l| console().contains(l)), "{}", console());
    assert!(console().contains("pid1=systemd rosetta=1 twin=1 php=opcache.preferred_memory_model=shm runc=hook apparmor=1 mem=gone services=1 natively=yes"), "{}", console());
    let _ = service.kill();
    let _ = service.wait();
    // A newer image looked for now and then (here the same one, found made): the x64 jobs' disk looked for with it, and
    // kept as it is, its twins in its name, though there is no room for another (its own room no longer counted as
    // wanted, the disk no longer taken away and made again at each start).
    let x64_disk = folder.join("x64/disks").join(&disks[0]);
    let made_at = std::fs::metadata(&x64_disk).unwrap().modified().unwrap();
    std::fs::write(&free, "11").unwrap();
    let (mut service, rx) = serving_also(&plane, &["--x64-jobs=true"], &[("SUPERCI_HOST_IMAGE_CHECK_MS", "3000")]);
    for _ in 0..2 { assert_eq!(line_with(&rx, "The x64 jobs' image's disk", Duration::from_secs(120)), "The x64 jobs' image's disk is made.") }
    assert_eq!(std::fs::metadata(&x64_disk).map(|m| m.modified().unwrap()).ok(), Some(made_at), "the x64 disk was made again");
    let _ = service.kill();
    let _ = service.wait();
}
