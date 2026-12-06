//! Real VMs on a job's network (Linux with KVM): Cloud Hypervisor booting superci-init from a virtio-fs root, its
//! network device served by superci-net over vhost-user, the job this test's own binary run again inside (`in_the_vm`).
//! Needs `SUPERCI_VM_KIT`: a folder with `cloud-hypervisor`, `vmlinux` and `virtiofsd` (CI's vm-kit step).
//!
//! Measured runs measure the VM's init too: its probes write where `SUPERCOV_RUST_EVIDENCE_DIR*` say as it runs, so
//! the root has those folders at their own paths, the values reach init on the kernel's command line, and what the VM
//! wrote is moved to the real folders when it ends (each under a process id of its own: every VM's init is pid 1).
#![cfg(target_os = "linux")]
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use superci_net::{own_addresses, pair, vhost, Settings, Stack};

/// The kit's folder, or none (then the test is skipped, unless this run skips nothing).
fn kit() -> Option<PathBuf> {
    let kit = std::env::var("SUPERCI_VM_KIT").ok().map(PathBuf::from).filter(|k| ["cloud-hypervisor", "vmlinux", "virtiofsd"].iter().all(|f| k.join(f).exists()));
    if kit.is_none() && std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no VM kit here (SUPERCI_VM_KIT), and this run skips nothing") }
    kit
}

/// A VM's root: superci-init as `/init`, this test's binary as `/check`, the libraries both load, and the measured
/// run's evidence folders.
fn root(dir: &Path) -> PathBuf {
    let root = dir.join("root");
    let put = |from: &Path, at: &Path| {
        let to = root.join(at.strip_prefix("/").unwrap_or(at));
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from, &to).unwrap();
    };
    let init = PathBuf::from(env!("CARGO_BIN_EXE_superci-init"));
    let check = std::env::current_exe().unwrap();
    put(&init, Path::new("/init"));
    put(&check, Path::new("/check"));
    for program in [&init, &check] {
        let ldd = Command::new("ldd").arg(program).output().unwrap();
        for lib in String::from_utf8_lossy(&ldd.stdout).split_whitespace().filter(|w| w.starts_with('/')) { put(Path::new(lib), Path::new(lib)) }
    }
    for d in ["dev", "proc", "sys", "run", "tmp", "etc"] { std::fs::create_dir_all(root.join(d)).unwrap() }
    for (_, at) in evidence() { std::fs::create_dir_all(root.join(at.trim_start_matches('/'))).unwrap() }
    root
}

/// The measured run's evidence folders (none when not measured).
fn evidence() -> Vec<(String, String)> {
    std::env::vars().filter(|(k, _)| k.starts_with("SUPERCOV_RUST_EVIDENCE_DIR")).collect()
}

/// What the VM wrote for the measured run, moved to where the run reads it: `<token>-<pid>.<kind>` each under a pid
/// above any Linux gives out (4194304), so that no two VMs' and no process here share one.
fn carry_evidence(root: &Path) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    for (_, at) in evidence() {
        for f in std::fs::read_dir(root.join(at.trim_start_matches('/'))).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let Some((token, rest)) = name.split_once('-') else { continue };
            let kind = rest.split_once('.').map_or("", |(_, k)| k);
            let pid = 500_000_000 + std::process::id() * 100 + NEXT.fetch_add(1, Ordering::Relaxed);
            std::fs::rename(f.path(), Path::new(&at).join(format!("{token}-{pid}.{kind}"))).unwrap();
        }
    }
}

/// A VM booted from `root` on the network device at `net` (none: without one), until it ends (a minute at most):
/// what its console said.
fn boot(kit: &Path, dir: &Path, root: &Path, net: Option<&Path>) -> Vec<String> {
    let fs = dir.join("fs.sock");
    let _ = std::fs::remove_file(&fs);
    let virtiofsd = Command::new(kit.join("virtiofsd"))
        .args(["--sandbox=none", "--cache=auto", "--rlimit-nofile=0", "--log-level=error", "--socket-path"]).arg(&fs).arg("--shared-dir").arg(root)
        .spawn().unwrap();
    let t = Instant::now();
    while !fs.exists() { assert!(t.elapsed() < Duration::from_secs(10), "virtiofsd's socket"); std::thread::sleep(Duration::from_millis(20)) }
    // (The measured run's values, for init: the kernel gives it what it does not know as its environment.)
    let measured: String = evidence().iter().chain(&[("SUPERCOV_CONTAINER".to_string(), "1".to_string())]).filter(|_| !evidence().is_empty())
        .map(|(k, v)| format!(" {k}={v}")).collect();
    let mut ch = Command::new(kit.join("cloud-hypervisor"));
    ch.args(["--kernel", &kit.join("vmlinux").to_string_lossy()])
        .args(["--cmdline", &format!("console=ttyS0 quiet panic=-1 root=superci rootfstype=virtiofs rw init=/init{measured}")])
        .args(["--cpus", "boot=2", "--memory", "size=512M,shared=on", "--fs", &format!("tag=superci,socket={},num_queues=1,queue_size=512", fs.display())])
        .args(["--serial", "tty", "--console", "off"]);
    if let Some(net) = net { ch.args(["--net", &format!("vhost_user=true,socket={},num_queues=2,queue_size=256", net.display())]); }
    let mut ch = ch.stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let pid = ch.id() as i32;
    let watch = std::thread::spawn(move || {
        let t = Instant::now();
        // SAFETY: signals to the VM's process, which this test started.
        while t.elapsed() < Duration::from_secs(60) { std::thread::sleep(Duration::from_millis(100)); if unsafe { libc::kill(pid, 0) } != 0 { return } }
        unsafe { libc::kill(pid, libc::SIGKILL) };
    });
    let lines: Vec<String> = BufReader::new(ch.stdout.take().unwrap()).lines().map_while(Result::ok).inspect(|l| eprintln!("vm: {l}")).collect();
    eprintln!("cloud-hypervisor ended {} after {:.2} s", ch.wait().unwrap(), t.elapsed().as_secs_f64());
    watch.join().unwrap();
    stop(virtiofsd);
    carry_evidence(root);
    lines
}

fn stop(mut c: Child) {
    let _ = c.kill();
    let _ = c.wait();
}

/// A job's network: the stack, and the VM's end of it served over vhost-user at `dir/net.sock` (once per VM).
struct Network { stack: Stack, vm_end: UnixDatagram, socket: PathBuf }

impl Network {
    fn new(dir: &Path, settings: Settings) -> Network {
        let (vm_end, stack_end) = pair().unwrap();
        Network { stack: Stack::start(stack_end, settings), vm_end, socket: dir.join("net.sock") }
    }

    fn boot(&self, kit: &Path, dir: &Path, root: &Path) -> Vec<String> {
        let served = vhost::serve(&self.socket, self.vm_end.try_clone().unwrap()).unwrap();
        let lines = boot(kit, dir, root, Some(&self.socket));
        served.join().unwrap();
        lines
    }
}

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("superci-vm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn said(lines: &[String], what: &str) -> bool { lines.iter().any(|l| l.contains(what)) }

#[test]
fn a_job_in_a_vm_gets_its_config_once_the_internet_and_nothing_else() {
    let Some(kit) = kit() else { return };
    let dir = folder("job");
    let root = root(&dir);

    // The computer's address, a server on it the job is let through to (64 MB), and a resolver.
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).expect("an address besides loopback");
    let server = TcpListener::bind((IpAddr::V4(here), 0)).unwrap();
    let SocketAddr::V4(server_at) = server.local_addr().unwrap() else { unreachable!() };
    std::thread::spawn(move || for mut c in server.incoming().flatten() {
        let b = vec![7u8; 1 << 20];
        for _ in 0..64 { if c.write_all(&b).is_err() { break } }
    });
    let resolver = UdpSocket::bind("127.0.0.1:0").unwrap();
    let resolver_at = resolver.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut b = [0; 512];
        while let Ok((n, from)) = resolver.recv_from(&mut b) { let _ = resolver.send_to(&[b"answer to ", &b[..n]].concat(), from); }
    });
    let config = serde_json::json!({
        "run": ["/check", "--exact", "in_the_vm", "--ignored", "--nocapture", "--test-threads=1"],
        "env": { "SUPERCI_VM_SERVER": server_at.to_string() },
    });
    let network = Network::new(&dir, Settings { config: config.to_string().into_bytes(), resolvers: vec![resolver_at], own: vec![here], allow: vec![server_at], forward: vec![] });

    let start = Instant::now();
    let lines = network.boot(&kit, &dir, &root);
    assert!(said(&lines, "network: 10.0.2.15/24 through 10.0.2.2"), "{lines:#?}");
    assert!(said(&lines, "running /check"));
    assert!(said(&lines, "check: config again: HTTP/1.1 410 Gone"));
    assert!(said(&lines, "check: 192.168.1.1:80 refused") && said(&lines, "check: 10.255.0.1:80 refused"));
    assert!(said(&lines, &format!("check: {} refused", SocketAddrV4::new(here, server_at.port() ^ 1))));
    assert!(said(&lines, "check: dns: answer to superci.dev from 10.0.2.2:53"));
    assert!(said(&lines, "check: download 64 MB"));
    assert!(said(&lines, "ended: exit status: 0") && said(&lines, "power off"));
    assert!(start.elapsed() < Duration::from_secs(30), "{:?}", start.elapsed());

    // Another VM on the same network gets no config: it is given once.
    let lines = network.boot(&kit, &dir, &root);
    assert!(said(&lines, "network: 10.0.2.15/24 through 10.0.2.2") && said(&lines, "no job: no config") && said(&lines, "power off"), "{lines:#?}");
    network.stack.stop();
}

#[test]
fn a_vm_without_a_network_says_so_and_ends_without_a_job() {
    let Some(kit) = kit() else { return };
    let dir = folder("alone");
    let root = root(&dir);
    let lines = boot(&kit, &dir, &root, None);
    assert!(said(&lines, "network: not set") && said(&lines, "no job: no config") && said(&lines, "power off"), "{lines:#?}");
}

#[test]
fn a_config_with_nothing_to_run_or_a_job_that_cannot_start_ends_the_vm() {
    let Some(kit) = kit() else { return };
    for (name, config, says) in [("empty", r#"{"run":[]}"#, r#"no job: {"run":[]}"#), ("nowhere", r#"{"run":["/nowhere"]}"#, "not started: No such file")] {
        let dir = folder(name);
        let root = root(&dir);
        let network = Network::new(&dir, Settings::new(config.as_bytes().to_vec()));
        let lines = network.boot(&kit, &dir, &root);
        assert!(said(&lines, says) && said(&lines, "power off"), "{lines:#?}");
        network.stack.stop();
    }
}

/// The job: run by `a_job_in_a_vm_gets_its_config_once_the_internet_and_nothing_else` in its VM (this binary as
/// `/check`), a `check:` line for each thing a job may or may not reach.
#[test]
#[ignore = "run in a VM"]
fn in_the_vm() {
    let server: SocketAddr = std::env::var("SUPERCI_VM_SERVER").unwrap().parse().unwrap();
    let again = TcpStream::connect("169.254.169.254:80").and_then(|mut s| {
        s.write_all(b"GET /superci/config HTTP/1.1\r\n\r\n")?;
        let mut b = String::new();
        s.read_to_string(&mut b)?;
        Ok(b.lines().next().unwrap_or_default().to_string())
    });
    println!("check: config again: {}", again.unwrap_or_else(|e| e.to_string()));
    let elsewhere = SocketAddr::new(server.ip(), server.port() ^ 1);
    for to in ["192.168.1.1:80".parse().unwrap(), "10.255.0.1:80".parse().unwrap(), elsewhere] {
        let r = TcpStream::connect_timeout(&to, Duration::from_secs(3));
        println!("check: {to} {}", if r.is_ok() { "open" } else { "refused" });
    }
    let dns = UdpSocket::bind("0.0.0.0:0").and_then(|s| {
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.send_to(b"superci.dev", "10.0.2.2:53")?;
        let mut b = [0; 512];
        let (n, from) = s.recv_from(&mut b)?;
        Ok(format!("{} from {from}", String::from_utf8_lossy(&b[..n])))
    });
    println!("check: dns: {}", dns.unwrap_or_else(|e| e.to_string()));
    let start = Instant::now();
    let got = TcpStream::connect_timeout(&server, Duration::from_secs(3)).map(|mut s| {
        let mut b = vec![0; 1 << 20];
        let mut n = 0;
        while let Ok(k @ 1..) = s.read(&mut b) { n += k }
        n
    });
    let secs = start.elapsed().as_secs_f64();
    match got {
        Ok(n) => println!("check: download {} MB in {secs:.2} s = {:.0} MB/s", n >> 20, (n >> 20) as f64 / secs),
        Err(e) => println!("check: download failed: {e}"),
    }
}
