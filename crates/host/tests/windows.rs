//! A job in a VM of its own on a Windows computer: `superci-host serve` makes the disk of an image in a builder VM
//! (OpenVMM on the Windows Hypervisor Platform, GitHub's kernel from Ubuntu, the image pulled over superci-net carried on
//! a Hyper-V socket), runs a job's script as root in it, keeps the job running while the service is ended and started
//! again (taken on, not started anew), and ends its VM when told.
//!
//! Needs OpenVMM (`SUPERCI_OPENVMM`: its openvmm.exe) and the programs `./build.sh` makes for the VM (`target/vm/x86_64`:
//! `superci-init`, `mke2fs`), made on Linux and put there (CI's Windows job).
#![cfg(windows)]
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The kit: OpenVMM, superci-init and mke2fs.
fn kit() -> Option<PathBuf> {
    let vmm = std::env::var_os("SUPERCI_OPENVMM").map(PathBuf::from).filter(|p| p.is_file());
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vm/x86_64");
    let Some(vmm) = vmm.filter(|_| made.join("superci-init").exists() && made.join("mke2fs").exists()) else {
        if std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no VM kit here (SUPERCI_OPENVMM, target/vm), and this run skips nothing") }
        return None;
    };
    let kit = temp("kit");
    std::fs::copy(vmm, kit.join("openvmm.exe")).unwrap();
    for f in ["superci-init", "mke2fs"] { std::fs::copy(made.join(f), kit.join(f)).unwrap(); }
    Some(kit)
}

fn temp(what: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sh-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// `superci-host serve` on this computer, asking every 50 ms, its lines read as they come.
fn serving(plane: &str, folder: &Path, kit: &Path) -> (Child, Receiver<String>) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
    c.args(["serve", &format!("--plane={plane}"), "--name=office-windows", &format!("--folder={}", folder.display()), &format!("--kit={}", kit.display())])
        .args(["--jobs=1", "--cpus=2", "--memory-gb=4", "--disk-gb=4", "--image=slim"])
        .env("SUPERCI_HOST_EVERY_MS", "50").env_remove("SUPERCI_HOST_VM").env_remove("SUPERCI_HOST_KIT").stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    for out in [Box::new(child.stdout.take().unwrap()) as Box<dyn Read + Send>, Box::new(child.stderr.take().unwrap())] {
        let tx = tx.clone();
        std::thread::spawn(move || for line in BufReader::new(out).lines().map_while(Result::ok) { eprintln!("serve: {line}"); let _ = tx.send(line); });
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

/// Whether a process runs, by its id.
fn alive(pid: i32) -> bool {
    let out = Command::new("tasklist").args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// Whether an OpenVMM runs on this computer.
fn vms() -> usize {
    let out = Command::new("tasklist").args(["/FI", "IMAGENAME eq openvmm.exe", "/NH", "/FO", "CSV"]).output().unwrap();
    String::from_utf8_lossy(&out.stdout).matches("openvmm.exe").count()
}

/// A control plane that offers this computer one job (`work`), once, when it says it has room, and asks for it to be
/// stopped once `stop` is set.
fn offering(work: serde_json::Value) -> (String, Arc<AtomicBool>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stop = Arc::new(AtomicBool::new(false));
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
fn a_job_runs_in_its_vm_outlives_its_service_and_is_taken_on_then_stopped_when_told() {
    let Some(kit) = kit() else { return };
    let script = "echo the job runs as $(id -un) && df -h / | tail -1 && getent hosts github.com >/dev/null && echo dns works && sleep 600";
    let (plane, stop) = offering(serde_json::json!({ "name": "a", "cpu": 2, "ram_gb": 2, "disk_gb": 4, "work": { "script": script, "title": "build (windows)", "repo": "acmeci/app", "max_minutes": 30 } }));
    let folder = temp("folder");
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let (mut service, rx) = serving(&plane, &folder, &kit);
    // The image's disk, made in a builder VM: its layers pulled through the job network.
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| line_with(&rx, "The job image's disk", Duration::from_secs(600))));
    let builder = || std::fs::read_dir(folder.join("disks")).into_iter().flatten().flatten().map(|e| {
        format!("{}:\n{}", e.file_name().to_string_lossy(), ["console.log", "openvmm.log"].map(|f| std::fs::read_to_string(e.path().join(f)).unwrap_or_default()).join("\n"))
    }).collect::<Vec<_>>().join("\n");
    assert_eq!(made.as_deref().unwrap_or("none"), "The job image's disk is made.", "the builder said: {}", builder());
    // (Its disk sparse: what is not written takes no room.)
    let disk = std::fs::read_dir(folder.join("disks")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "ext4")).unwrap();
    let flag = Command::new("fsutil").args(["sparse", "queryflag"]).arg(&disk).output().unwrap();
    assert!(String::from_utf8_lossy(&flag.stdout).contains("is set as sparse"), "{}", String::from_utf8_lossy(&flag.stdout));

    // A job: its VM boots the image under a disk of its own and runs its script as root there, with the internet.
    assert_eq!(line_with(&rx, "Job a", Duration::from_secs(60)), "Job a started.");
    let dir = folder.join("jobs/habc-a");
    let console = || std::fs::read_to_string(dir.join("console.log")).unwrap_or_default();
    // (Not run: everything the job's folder and the host's logs say.)
    let said = || [dir.clone(), folder.join("logs")].iter().flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| format!("--- {}:\n{}", e.path().display(), std::fs::read(e.path()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_else(|e| e.to_string())))
        .collect::<Vec<_>>().join("\n");
    until(Duration::from_secs(180), "the job did not run", || console().contains("dns works"), said);
    assert!(console().contains("the job runs as root"), "{}", console());
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let pid = state["pid"].as_i64().unwrap() as i32;
    assert_eq!(vms(), 1);

    // The service ended (as an update ends it): the job's VM runs on, and the service started again takes it on.
    let _ = service.kill();
    let _ = service.wait();
    std::thread::sleep(Duration::from_secs(2));
    assert!(alive(pid) && vms() == 1, "the job's process ended with its service: {}", console());
    let (mut service, rx) = serving(&plane, &folder, &kit);
    assert_eq!(line_with(&rx, "taken on.", Duration::from_secs(60)), "Job a runs still: taken on.");

    // Told to stop: its process ended, its VM with it (its job object), its folder (its own disk) gone.
    stop.store(true, Ordering::SeqCst);
    assert_eq!(line_with(&rx, "stopped.", Duration::from_secs(30)), "Job a stopped.");
    until(Duration::from_secs(10), "its process runs on", || !alive(pid), String::new);
    until(Duration::from_secs(10), "its VM runs on", || vms() == 0, String::new);
    until(Duration::from_secs(10), "its folder is kept", || !dir.exists(), String::new);
    let _ = service.kill();
    let _ = service.wait();
}

/// What `superci-host` says, run with these words and this environment.
fn said(args: &[&str], envs: &[(&str, &str)]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_superci-host")).args(args).envs(envs.iter().copied()).output().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// Whether Task Scheduler has SuperCI's task.
fn task() -> bool { Command::new("schtasks").args(["/Query", "/TN", "SuperCI\\superci-host"]).output().unwrap().status.success() }

/// (A person has one task of SuperCI's: the tests that make it, one after the other.)
static ONE_TASK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The serves of a folder that run on this computer now, each with its process's id and as it was started: Windows' own
/// word, not SuperCI's.
fn serves(folder: &Path) -> Vec<(i32, String)> {
    let out = Command::new("powershell").args(["-NoProfile", "-Command", "Get-CimInstance Win32_Process -Filter \"Name='superci-host.exe'\" | ForEach-Object { \"$($_.ProcessId) $($_.CommandLine)\" }"]).output().unwrap();
    let of = format!("--folder={}", folder.display());
    String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.contains("serve") && l.contains(&of)).filter_map(|l| { let (pid, how) = l.split_once(' ')?; Some((pid.parse().ok()?, how.to_string())) }).collect()
}

/// Its service is made again each time its app's settings are saved, and as its app opens: by the copy of the program in
/// SuperCI's folder, wherever that is (`SUPERCI_HOME`: another disk), or by one from elsewhere, newer than the copy that
/// runs. One serve runs then, as it was said last; and none once it is deleted.
#[test]
fn its_service_made_again_serves_as_said_last_and_none_is_left_once_it_is_deleted() {
    let _one = ONE_TASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (plane, _stop) = offering(serde_json::json!({ "name": "never" }));
    let home = temp("service-again");
    let folder = home.join("host");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let f = format!("--folder={}", folder.display());
    let run = |by: &Path, args: &[&str]| {
        let o = Command::new(by).args(args).arg(&f).env("SUPERCI_HOME", &home).env("SUPERCI_HOST_EVERY_MS", "200").output().unwrap();
        assert!(o.status.success(), "{args:?} by {}: {}{}", by.display(), String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    };
    let log = || std::fs::read_to_string(folder.join("serve.log")).unwrap_or_default();
    let (elsewhere, copy) = (PathBuf::from(env!("CARGO_BIN_EXE_superci-host")), home.join("bin/superci-host.exe"));
    for (n, (by, jobs)) in [(&elsewhere, "--jobs=1"), (&copy, "--jobs=2"), (&copy, "--jobs=1"), (&elsewhere, "--jobs=2")].into_iter().enumerate() {
        run(by, &["service", "create", jobs, "--by-app"]);
        until(Duration::from_secs(30), &format!("made for time {}: not one serve, with {jobs}, that serves", n + 1), || { let s = serves(&folder); s.len() == 1 && s[0].1.contains(jobs) && log().matches("This computer is habc").count() == n + 1 }, || format!("{:#?}\n{}", serves(&folder), log()));
        assert!(serves(&folder)[0].1.contains("bin\\superci-host.exe") || serves(&folder)[0].1.contains("bin/superci-host.exe"), "not the copy: {:?}", serves(&folder));
    }
    run(&copy, &["service", "delete"]);
    until(Duration::from_secs(10), "a serve is left", || serves(&folder).is_empty(), || format!("{:#?}\n{}", serves(&folder), log()));
    assert!(!task());
}

/// Its serve is started again when it ends (a crash; somebody ended it in Task Manager), by its task, within a minute or
/// so. And after an update, which starts the new version apart from the task (that ends then): the task starts one of its
/// own, the other gives way to it, and one serves, looked after as before.
#[test]
fn its_service_is_started_again_when_its_serve_ends_and_after_an_update() {
    let _one = ONE_TASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (plane, _stop) = offering(serde_json::json!({ "name": "never" }));
    let home = temp("service-ended");
    let folder = home.join("host");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let f = format!("--folder={}", folder.display());
    let envs = [("SUPERCI_HOME", home.to_str().unwrap())];
    let log = || std::fs::read_to_string(folder.join("serve.log")).unwrap_or_default();
    let served = || log().matches("This computer is habc").count();
    let seen = || format!("{:#?}\n{}", serves(&folder), log());
    let end = |pid: i32| { let _ = Command::new("taskkill").args(["/F", "/PID", &pid.to_string()]).output(); };
    let (ok, out) = said(&["service", "create", &f, "--jobs=1", "--by-app"], &envs);
    assert!(ok, "{out}");
    until(Duration::from_secs(30), "it does not serve", || served() == 1 && serves(&folder).len() == 1, seen);
    // (By what its log says, not by its process's number: Windows gives a number again at once, the one that ended's to
    // the one that follows it.)
    end(serves(&folder)[0].0);
    until(Duration::from_secs(10), "it did not end", || serves(&folder).is_empty() || served() == 2, seen);
    until(Duration::from_secs(100), "it was not started again", || served() == 2 && serves(&folder).len() == 1, seen);
    // An update: the new version, started apart with the same words, waits until the one in the task has ended.
    let second = serves(&folder)[0].0;
    let mut apart = Command::new(home.join("bin/superci-host.exe")).args(["serve", &f, "--jobs=1", &format!("--log={}", folder.join("serve.log").display())]).env("SUPERCI_HOST_EVERY_MS", "200").spawn().unwrap();
    until(Duration::from_secs(20), "the new version does not wait", || log().contains("this one waits for it to end") || served() > 2, seen);
    end(second);
    until(Duration::from_secs(20), "the new version does not serve", || served() >= 3, seen);
    until(Duration::from_secs(100), "the task's own did not take over", || apart.try_wait().unwrap().is_some() && served() == 4 && serves(&folder).len() == 1, seen);
    assert_ne!(serves(&folder)[0].0, apart.id() as i32);
    let (ok, out) = said(&["service", "delete", &f], &envs);
    assert!(ok, "{out}");
    until(Duration::from_secs(10), "a serve is left", || serves(&folder).is_empty(), seen);
    assert!(!task());
}

#[test]
fn its_service_is_a_task_run_at_sign_in_with_its_own_log_and_ends_with_its_serve_when_deleted() {
    let _one = ONE_TASK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let (plane, _stop) = offering(serde_json::json!({ "name": "never" }));
    let home = temp("service-home");
    let folder = home.join("host");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("host.json"), serde_json::json!({ "joins": [{ "plane": plane, "host": "habc", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
    let envs = [("SUPERCI_HOME", home.to_str().unwrap()), ("SUPERCI_HOST_EVERY_MS", "200")];
    let f = format!("--folder={}", folder.display());
    let (ok, out) = said(&["service", "create", &f, "--jobs=1", "--by-app"], &envs);
    assert!(ok, "{out}");
    assert!(task(), "no task: {out}");
    // (A copy of the program in SuperCI's folder runs it: this one is outside the person's home.)
    assert!(home.join("bin/superci-host.exe").is_file());
    // Its serve runs, writing to its log, and says it is the app's.
    until(Duration::from_secs(60), "its serve did not start", || std::fs::read_to_string(folder.join("serve.log")).unwrap_or_default().contains("This computer is habc"), || std::fs::read_to_string(folder.join("serve.log")).unwrap_or_default());
    let pid: i32 = std::fs::read_dir(folder.join("serves")).unwrap().flatten().find_map(|e| e.file_name().to_string_lossy().parse().ok()).unwrap();
    assert!(alive(pid));
    let (_, out) = said(&["service", "retrieve", &f], &envs);
    assert_eq!(serde_json::from_str::<serde_json::Value>(out.trim()).unwrap(), serde_json::json!({ "service": true, "by_app": true }), "{out}");
    // Deleted: out of Task Scheduler, its serve ended.
    let (ok, out) = said(&["service", "delete", &f], &envs);
    assert!(ok && out.contains("Stopped"), "{out}");
    assert!(!task());
    until(Duration::from_secs(10), "its serve runs on", || !alive(pid), String::new);
    let (_, out) = said(&["service", "retrieve", &f], &envs);
    assert_eq!(serde_json::from_str::<serde_json::Value>(out.trim()).unwrap()["service"], false);
}
