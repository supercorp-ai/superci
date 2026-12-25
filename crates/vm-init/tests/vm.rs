//! Real VMs on a job's network (Linux with KVM): Cloud Hypervisor booting GitHub's kernel and superci-init from a root
//! disk (ext4, which that kernel has built in: made from a folder for each VM), its network device served by
//! superci-net over vhost-user, the job this test's own binary run again inside (`in_the_vm`).
//! Needs `SUPERCI_VM_KIT`: a folder with `cloud-hypervisor`, the kernel `vmlinuz`, the modules superci-init loads first
//! (`modules/`), its vsock modules (`link-modules/`) and the kernel's packages (`ubuntu/`) (CI's vm-kit step).
//!
//! Measured runs measure the VM's init too: its probes write where `SUPERCOV_RUST_EVIDENCE_DIR*` say as it runs, so
//! the root has those folders at their own paths, the values reach init on the kernel's command line, and what the VM
//! wrote is read off its root disk when it ends and moved to the real folders (each under a process id of its own:
//! every VM's init is pid 1).
#![cfg(target_os = "linux")]
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, SocketAddrV4, TcpListener, TcpStream, UdpSocket};
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use superci_net::{own_addresses, pair, vhost, Framed, Settings, Stack};

/// The kit's folder, or none (then the test is skipped, unless this run skips nothing).
fn kit() -> Option<PathBuf> {
    let kit = std::env::var("SUPERCI_VM_KIT").ok().map(PathBuf::from).filter(|k| ["cloud-hypervisor", "vmlinuz", "modules", "ubuntu", "link-modules"].iter().all(|f| k.join(f).exists()));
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

/// What a VM is given besides its root: its disks (each writable or not), and values for its init (on the kernel's
/// command line); `bare`: its root without the kit's modules; `rosetta`: a stand-in for a Mac's Rosetta shared with it
/// as a Mac shares Rosetta (`rosetta()`), with the kernel's virtiofs module, and its binfmt_misc where said.
#[derive(Default, Clone)]
struct Given { disks: Vec<(PathBuf, bool)>, env: Vec<String>, most_s: u64, bare: bool, rosetta: Option<(PathBuf, bool)>, vsock: Option<PathBuf> }

/// A stand-in for a Mac's Rosetta: a folder with the host tests' stand-in (`crates/host/tests/fixtures/rosetta-stand-in.c`,
/// built static and marked as neither Rosetta's entry nor the twins' matches) and Ubuntu's virtiofsd beside it, which
/// shares it. None where there is no virtiofsd (then skipped, unless this run skips nothing).
fn rosetta() -> Option<PathBuf> {
    let Some(virtiofsd) = ["/usr/libexec/virtiofsd", "/usr/lib/qemu/virtiofsd", "/usr/bin/virtiofsd"].into_iter().find(|p| Path::new(p).exists()) else {
        if std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no virtiofsd here, and this run skips nothing") }
        return None;
    };
    let dir = folder("rosetta-stand-in");
    let built = Command::new("cc").args(["-static", "-O2", "-o"]).arg(dir.join("rosetta")).arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../host/tests/fixtures/rosetta-stand-in.c")).status();
    assert!(built.is_ok_and(|s| s.success()), "the Rosetta stand-in was not built");
    let mut bytes = std::fs::read(dir.join("rosetta")).unwrap();
    bytes[8] = 2;
    std::fs::write(dir.join("rosetta"), bytes).unwrap();
    std::os::unix::fs::symlink(virtiofsd, dir.join("virtiofsd")).unwrap();
    Some(dir)
}

/// e2fsprogs' own program `name` (the computer's).
fn e2fs(name: &str) -> Command {
    let mut c = Command::new(name);
    c.env("PATH", "/usr/sbin:/sbin:/usr/bin:/bin");
    c
}

/// A VM booted from `root` (a disk made of it, after the disks given: the kit's modules in `/modules`) on the network
/// device at `net` (none: without one), until it ends (a minute at most): what its console said.
fn boot(kit: &Path, dir: &Path, root: &Path, net: Option<&Path>, given: &Given) -> Vec<String> {
    let modules = root.join("modules");
    if !given.bare {
        std::fs::create_dir_all(&modules).unwrap();
        for m in std::fs::read_dir(kit.join("modules")).unwrap().flatten() { std::fs::copy(m.path(), modules.join(m.file_name())).unwrap(); }
    }
    // (A link over a vsock: the kit's vsock modules under `/modules/link`, its port said on the command line.)
    if given.vsock.is_some() {
        std::fs::create_dir_all(modules.join("link")).unwrap();
        for m in std::fs::read_dir(kit.join("link-modules")).unwrap().flatten() { std::fs::copy(m.path(), modules.join("link").join(m.file_name())).unwrap(); }
    }
    if let Some((_, binfmt)) = &given.rosetta {
        std::fs::create_dir_all(&modules).unwrap();
        for m in ["virtiofs.ko.zst", "binfmt_misc.ko.zst"].iter().take(if *binfmt { 2 } else { 1 }) { std::fs::copy(kit.join("rosetta-modules").join(m), modules.join(m)).unwrap(); }
    }
    // (Its size: the files', and a GB besides for what the VM writes; sparse.)
    fn size(p: &Path) -> u64 { std::fs::symlink_metadata(p).map_or(0, |m| if m.is_dir() { std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| size(&e.path())).sum() } else { m.len() }) }
    let disk = dir.join("root.raw");
    let _ = std::fs::remove_file(&disk);
    // (Without a journal: what the VM syncs is where debugfs reads it, which replays no journal.)
    let made = e2fs("mke2fs").args(["-q", "-F", "-t", "ext4", "-O", "^has_journal", "-d"]).arg(root).arg(&disk).arg(format!("{}M", (size(root) >> 20) + 1024)).output().unwrap();
    assert!(made.status.success(), "the root's disk: {}", String::from_utf8_lossy(&made.stderr));
    let root_at = format!("/dev/vd{}", (b'a' + given.disks.len() as u8) as char);
    let t = Instant::now();
    // (The measured run's values, for init: the kernel gives it what it does not know as its environment.)
    let measured: String = evidence().iter().chain(&[("SUPERCOV_CONTAINER".to_string(), "1".to_string())]).filter(|_| !evidence().is_empty())
        .map(|(k, v)| format!(" {k}={v}")).chain(given.env.iter().map(|e| format!(" {e}"))).chain(given.vsock.iter().map(|_| format!(" superci.link=vsock:{LINK_PORT}"))).collect();
    // Supercov switches the mutant in the process running the code. Init is in the guest.
    // Forward only that switch and its hit limit, and use the shared root for the result.
    let mut measured = measured;
    for key in ["SUPERCOV_ACTIVE_MUTANT", "SUPERCOV_MUTANT_HIT_LIMIT"] {
        if let Ok(value) = std::env::var(key) {
            assert!(!value.contains(char::is_whitespace));
            measured.push_str(&format!(" {key}={value}"));
        }
    }
    let results = std::env::var_os("SUPERCOV_STRONG_RESULTS");
    if results.is_some() { measured.push_str(" SUPERCOV_STRONG_RESULTS=/.mutant"); }
    // (KVM in the VM too, where this computer's lets it: as GitHub's runners have it, and superci-host gives it.)
    let nested = ["/sys/module/kvm_intel/parameters/nested", "/sys/module/kvm_amd/parameters/nested"].iter().any(|f| std::fs::read_to_string(f).is_ok_and(|v| matches!(v.trim(), "Y" | "1")));
    let mut ch = Command::new(kit.join("cloud-hypervisor"));
    ch.args(["--kernel", &kit.join("vmlinuz").to_string_lossy()])
        .args(["--cmdline", &format!("console=ttyS0 quiet panic=-1 root={root_at} rootfstype=ext4 rw init=/init{measured}")])
        .args(["--cpus", &format!("boot=2{}", if nested { ",nested=on" } else { "" }), "--memory", "size=1024M,shared=on"])
        .args(["--serial", "tty", "--console", "off"]);
    if let Some(net) = net { ch.args(["--net", &format!("vhost_user=true,socket={},num_queues=2,queue_size=256", net.display())]); }
    if let Some(vsock) = &given.vsock { ch.args(["--vsock", &format!("cid=3,socket={}", vsock.display())]); }
    // (Its Rosetta's folder shared by virtiofsd, its socket there before the VM asks for it.)
    let fs = dir.join("fs.sock");
    let mut virtiofsd = given.rosetta.as_ref().map(|(at, _)| {
        let mut d = Command::new(at.join("virtiofsd")).arg(format!("--socket-path={}", fs.display())).arg(format!("--shared-dir={}", at.display()))
            .args(["--sandbox=none", "--cache=never"]).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
        let mut said = BufReader::new(d.stderr.take().unwrap()).lines();
        assert!(said.by_ref().map_while(Result::ok).any(|l| l.contains("Waiting for vhost-user socket")), "virtiofsd did not start");
        std::thread::spawn(move || said.for_each(drop));
        ch.args(["--fs", &format!("tag=rosetta,socket={}", fs.display())]);
        d
    });
    let disks = given.disks.iter().cloned().chain([(disk.clone(), true)]);
    ch.arg("--disk").args(disks.map(|(d, rw)| format!("path={},image_type=raw,readonly={}", d.display(), if rw { "off" } else { "on" })));
    let mut ch = ch.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // (What Cloud Hypervisor itself says, among the console's lines: why a VM did not start.)
    let errors = BufReader::new(ch.stderr.take().unwrap());
    let errors = std::thread::spawn(move || errors.lines().map_while(Result::ok).map(|l| format!("cloud-hypervisor: {l}")).collect::<Vec<_>>());
    let pid = ch.id() as i32;
    let most = if given.most_s == 0 { 60 } else { given.most_s };
    let watch = std::thread::spawn(move || {
        let t = Instant::now();
        // SAFETY: signals to the VM's process, which this test started.
        while t.elapsed() < Duration::from_secs(most) { std::thread::sleep(Duration::from_millis(100)); if unsafe { libc::kill(pid, 0) } != 0 { return } }
        unsafe { libc::kill(pid, libc::SIGKILL) };
    });
    let mut lines: Vec<String> = BufReader::new(ch.stdout.take().unwrap()).lines().map_while(Result::ok).inspect(|l| eprintln!("vm: {l}")).collect();
    lines.extend(errors.join().unwrap());
    eprintln!("cloud-hypervisor ended {} after {:.2} s", ch.wait().unwrap(), t.elapsed().as_secs_f64());
    watch.join().unwrap();
    // (What the VM wrote for the measured run, read off its disk into the root's folders: each evidence folder, and the
    // mutant's results.)
    let off = dir.join("off");
    for (_, at) in evidence() {
        let _ = std::fs::remove_dir_all(&off);
        std::fs::create_dir_all(&off).unwrap();
        e2fs("debugfs").args(["-R", &format!("rdump {at} {}", off.display())]).arg(&disk).output().unwrap();
        let name = Path::new(&at).file_name().unwrap();
        for f in std::fs::read_dir(off.join(name)).into_iter().flatten().flatten() { std::fs::rename(f.path(), root.join(at.trim_start_matches('/')).join(f.file_name())).unwrap() }
    }
    for suffix in [".reached", ".timeouts.jsonl"] {
        e2fs("debugfs").args(["-R", &format!("dump /.mutant{suffix} {}", root.join(format!(".mutant{suffix}")).display())]).arg(&disk).output().unwrap();
    }
    let _ = std::fs::remove_file(&disk);
    if let Some(results) = results {
        for suffix in [".reached", ".timeouts.jsonl"] {
            let from = root.join(format!(".mutant{suffix}"));
            if let Ok(bytes) = std::fs::read(&from) {
                let mut to = results.clone();
                to.push(suffix);
                std::fs::OpenOptions::new().create(true).append(true).open(to).unwrap().write_all(&bytes).unwrap();
                std::fs::remove_file(from).unwrap();
            }
        }
    }
    if let Some(d) = &mut virtiofsd { let _ = d.kill(); let _ = d.wait(); }
    carry_evidence(root);
    lines
}

/// A job's network: the stack, and the VM's end of it served over vhost-user at `dir/net.sock` (once per VM).
struct Network { stack: Stack, vm_end: UnixDatagram, socket: PathBuf }

impl Network {
    fn new(dir: &Path, settings: Settings) -> Network {
        let (vm_end, stack_end) = pair().unwrap();
        Network { stack: Stack::start(stack_end, settings), vm_end, socket: dir.join("net.sock") }
    }

    fn boot(&self, kit: &Path, dir: &Path, root: &Path) -> Vec<String> { self.boot_given(kit, dir, root, &Given::default()) }

    fn boot_given(&self, kit: &Path, dir: &Path, root: &Path, given: &Given) -> Vec<String> {
        let served = vhost::serve(&self.socket, self.vm_end.try_clone().unwrap()).unwrap();
        let lines = boot(kit, dir, root, Some(&self.socket), given);
        // (Its device's thread ends once the VM let go of it; a VM that never took it leaves it waiting: left.)
        let t = Instant::now();
        while !served.is_finished() && t.elapsed() < Duration::from_secs(5) { std::thread::sleep(Duration::from_millis(20)) }
        if served.is_finished() { served.join().unwrap(); }
        lines
    }
}

/// The port a VM's link over a vsock reaches its computer at.
const LINK_PORT: u32 = 5000;

/// A job's network over a vsock (as a Windows computer's VM's: frames after their length), its VM's computer end at
/// `dir/vsock.sock` (Cloud Hypervisor's, as OpenVMM's: a VM's connection to the computer's port P arrives at the Unix
/// socket `vsock.sock_P`): a stack for each VM that connects. The stacks, as they start.
fn linked(dir: &Path, settings: Settings) -> (PathBuf, std::sync::mpsc::Receiver<Stack>) {
    let socket = dir.join("vsock.sock");
    let listener = std::os::unix::net::UnixListener::bind(format!("{}_{LINK_PORT}", socket.display())).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || for s in listener.incoming().flatten() {
        let closer = s.try_clone().unwrap();
        let link = Framed::new(s.try_clone().unwrap(), s, move || { let _ = closer.shutdown(std::net::Shutdown::Both); });
        if tx.send(Stack::start(link, settings.clone())).is_err() { break }
    });
    (socket, rx)
}

fn folder(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("superci-vm-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Whether the console said `what`: on one line, or on one the kernel's own messages broke into as they were written
/// to the same console (`[    1.991048] …` to the end of its line: superci-init's own begin `[0.5s]`).
fn said(lines: &[String], what: &str) -> bool { mended(lines).contains(what) }

/// A VM's console whole: each line the kernel's own messages broke into joined again (a "[ …" fragment dropped up to its
/// newline).
fn mended(lines: &[String]) -> String {
    let all = lines.join("\n");
    let (mut mended, mut rest) = (String::new(), all.as_str());
    while let Some(at) = rest.find("[ ") {
        mended.push_str(&rest[..at]);
        rest = rest[at..].split_once('\n').map_or("", |(_, r)| r);
    }
    mended.push_str(rest);
    mended
}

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
    let network = Network::new(&dir, Settings { config: config.to_string().into_bytes(), resolvers: vec![resolver_at], own: vec![here], allow: vec![server_at], ..Settings::default() });

    let start = Instant::now();
    let lines = network.boot(&kit, &dir, &root);
    assert!(said(&lines, "modules: overlay") && said(&lines, "network: 10.0.2.15/24 through 10.0.2.2"), "{lines:#?}");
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

/// A VM with no network device, as a Windows computer's: its frames carried over a vsock to the computer, each after
/// its length, where superci-net takes them as from a device. The same network: its config, the internet it is let
/// through to and nothing else.
#[test]
fn a_job_in_a_vm_linked_over_a_vsock_gets_its_config_the_internet_and_nothing_else() {
    let Some(kit) = kit() else { return };
    let dir = folder("linked");
    let root = root(&dir);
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
    let (socket, stacks) = linked(&dir, Settings { config: config.to_string().into_bytes(), resolvers: vec![resolver_at], own: vec![here], allow: vec![server_at], ..Settings::default() });
    let start = Instant::now();
    let lines = boot(&kit, &dir, &root, None, &Given { vsock: Some(socket), ..Given::default() });
    assert!(said(&lines, "link: modules: vsock") && said(&lines, &format!("eth0 carried over vsock port {LINK_PORT}")), "{lines:#?}");
    assert!(said(&lines, "network: 10.0.2.15/24 through 10.0.2.2") && said(&lines, "running /check"), "{lines:#?}");
    assert!(said(&lines, "check: config again: HTTP/1.1 410 Gone"));
    assert!(said(&lines, "check: 192.168.1.1:80 refused") && said(&lines, "check: 10.255.0.1:80 refused"));
    assert!(said(&lines, &format!("check: {} refused", SocketAddrV4::new(here, server_at.port() ^ 1))));
    assert!(said(&lines, "check: dns: answer to superci.dev from 10.0.2.2:53"));
    assert!(said(&lines, "check: download 64 MB"));
    assert!(said(&lines, "ended: exit status: 0") && said(&lines, "power off"));
    assert!(start.elapsed() < Duration::from_secs(30), "{:?}", start.elapsed());
    stacks.try_iter().for_each(|s| s.stop());
}

/// A link asked for on a port the computer does not listen on: said, and the VM goes on without a network.
#[test]
fn a_link_to_a_port_nobody_listens_on_is_said_and_the_vm_ends_without_a_job() {
    let Some(kit) = kit() else { return };
    let dir = folder("unlinked");
    let root = root(&dir);
    let lines = boot(&kit, &dir, &root, None, &Given { vsock: Some(dir.join("vsock.sock")), ..Given::default() });
    assert!(said(&lines, &format!("no vsock to the computer's port {LINK_PORT}")) && said(&lines, "no job: no config") && said(&lines, "power off"), "{lines:#?}");
}

#[test]
fn superci_init_run_elsewhere_than_a_jobs_vm_says_what_it_is_for() {
    // (Not PID 1, and asked for neither of what systemd runs it again for.)
    let out = Command::new(env!("CARGO_BIN_EXE_superci-init")).arg("help").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stderr), "superci-init: PID 1 in a job's VM, or `job` or `memory` there\n");
}

#[test]
fn a_vm_without_a_network_says_so_and_ends_without_a_job() {
    let Some(kit) = kit() else { return };
    let dir = folder("alone");
    let root = root(&dir);
    // (Nor any module to load first: none said.)
    let lines = boot(&kit, &dir, &root, None, &Given { bare: true, ..Given::default() });
    assert!(said(&lines, "network: not set") && said(&lines, "no job: no config") && said(&lines, "power off") && !said(&lines, "modules:"), "{lines:#?}");
}

/// The modules superci-init loads first (GitHub's kernel's overlayfs), each said: one loaded already as loaded, one
/// that is no module with why.
#[test]
fn the_modules_superci_init_loads_first_are_said_each() {
    let Some(kit) = kit() else { return };
    let dir = folder("modules");
    let root = root(&dir);
    std::fs::create_dir_all(root.join("modules")).unwrap();
    std::fs::copy(kit.join("modules/overlay.ko.zst"), root.join("modules/overlay2.ko.zst")).unwrap();
    std::fs::write(root.join("modules/zz.ko"), b"no module").unwrap();
    let lines = boot(&kit, &dir, &root, None, &Given::default());
    assert!(said(&lines, "modules: overlay, overlay2, zz not loaded (Exec format error") && said(&lines, "power off"), "{lines:#?}");
}

/// Rosetta shared with a VM whose kernel has no binfmt_misc: not registered, said, and the VM goes on as one without it.
#[test]
fn rosetta_without_binfmt_misc_is_said_not_registered() {
    let (Some(kit), Some(rosetta)) = (kit(), rosetta()) else { return };
    let dir = folder("rosetta-no-binfmt");
    let root = root(&dir);
    let lines = boot(&kit, &dir, &root, None, &Given { rosetta: Some((rosetta, false)), ..Given::default() });
    assert!(said(&lines, "rosetta: not registered: ") && said(&lines, "no job: no config") && said(&lines, "power off"), "{lines:#?}");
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

/// mke2fs as `./build.sh` made it (static): what init formats disks with, at `/mke2fs` in a root that makes them.
fn mke2fs() -> Option<PathBuf> {
    // (A coverage tool builds from a copy of the sources: `SUPERCI_BUILT` names the checkout `./build.sh` built in.)
    let built = std::env::var("SUPERCI_BUILT").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let made = built.join("target/vm/x86_64/mke2fs");
    if !made.exists() && std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no mke2fs here (target/vm), and this run skips nothing") }
    made.exists().then_some(made)
}

/// A disk of `mb` MB (sparse) in `dir`.
fn disk(dir: &Path, name: &str, mb: u64) -> PathBuf {
    let d = dir.join(name);
    std::fs::File::create(&d).unwrap().set_len(mb << 20).unwrap();
    d
}

/// A layer as a registry has it (a gzipped tar), its entries as said: `(path, kind, what)`, kind `f` a file holding
/// `what`, `x` one that runs, `d` a folder, `l` a hard link to `what`, `s` a symbolic link to `what`. Names are written as they are, `..` too (as a
/// layer made to escape would have them).
fn layer(entries: &[(&str, char, &[u8])]) -> Vec<u8> {
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()));
    for (path, kind, what) in entries {
        let mut h = tar::Header::new_gnu();
        let gnu = h.as_gnu_mut().unwrap();
        gnu.name[..path.len()].copy_from_slice(path.as_bytes());
        if matches!(kind, 'l' | 's') { gnu.linkname[..what.len()].copy_from_slice(what) }
        h.set_entry_type(match kind { 'd' => tar::EntryType::Directory, 'l' => tar::EntryType::Link, 's' => tar::EntryType::Symlink, _ => tar::EntryType::Regular });
        h.set_mode(if matches!(kind, 'd' | 'x') { 0o755 } else { 0o644 });
        h.set_uid(0);
        h.set_gid(0);
        let data: &[u8] = if *kind == 'f' || *kind == 'x' { what } else { b"" };
        h.set_size(data.len() as u64);
        h.set_cksum();
        tar.append(&h, data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

/// A Debian package (an `ar` archive) of these members: `debian-binary`, then its files' `data.tar.gz` as Ubuntu's
/// kernel packages have theirs (plain there).
fn deb(members: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut a = b"!<arch>\n".to_vec();
    for (name, b) in members {
        a.extend(format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`\n", 0, 0, 0, 100644, b.len()).into_bytes());
        a.extend_from_slice(b);
        if b.len() % 2 == 1 { a.push(b'\n') }
    }
    a
}

/// A server on the computer's own address the job's network lets through to: each path's answer, `/closed` closing
/// before it says anything, any other path not found. Its address.
fn layers(here: std::net::Ipv4Addr, served: Vec<(&'static str, Vec<u8>)>) -> SocketAddrV4 {
    let server = TcpListener::bind((IpAddr::V4(here), 0)).unwrap();
    let SocketAddr::V4(at) = server.local_addr().unwrap() else { unreachable!() };
    // (`/cut-once…` is cut halfway the first time it is asked for, `/cut-always…` every time, `/cut-404…` cut and then
    // not found, `/cut-shorter…` halfway, then a quarter of the way, then whole: a connection that drops.)
    let mut asked: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    std::thread::spawn(move || for mut c in server.incoming().flatten() {
        let mut line = String::new();
        let _ = BufReader::new(c.try_clone().unwrap()).read_line(&mut line);
        let path = line.split_whitespace().nth(1).unwrap_or_default().to_string();
        if path == "/closed" { continue }
        let n = { let n = asked.entry(path.clone()).or_default(); *n += 1; *n };
        let cut = path.starts_with("/cut-always") || (n == 1 && (path.starts_with("/cut-once") || path.starts_with("/cut-404") || path.starts_with("/cut-shorter")));
        let quarter = n == 2 && path.starts_with("/cut-shorter");
        let _ = match served.iter().find(|(p, _)| *p == path).filter(|_| !(n > 1 && path.starts_with("/cut-404"))) {
            Some((_, body)) => write!(c, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len()).and_then(|_| c.write_all(if cut { &body[..body.len() / 2] } else if quarter { &body[..body.len() / 4] } else { body })),
            None => c.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n"),
        };
    });
    at
}

/// What debugfs says of a disk's files (read without mounting it): `debugfs -R COMMAND`.
fn debugfs(disk: &Path, command: &str) -> String {
    // (Its journal replayed first: a VM powered off with a disk still mounted has its last writes there, synced but
    // not yet in place, and debugfs reads around the journal: a job's own disk read so was at times empty.)
    let _ = Command::new("e2fsck").env("PATH", "/usr/sbin:/sbin:/usr/bin:/bin").args(["-p"]).arg(disk).output();
    let out = Command::new("debugfs").env("PATH", "/usr/sbin:/sbin:/usr/bin:/bin").args(["-R", command]).arg(disk).output().expect("debugfs (e2fsprogs)");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A folder's names on a disk, each with `/` after it when a folder.
fn names(disk: &Path, folder: &str) -> Vec<String> {
    let mut names: Vec<String> = debugfs(disk, &format!("ls -p {folder}")).lines().filter_map(|l| {
        let f: Vec<&str> = l.split('/').collect();
        (f.len() > 5 && f[5] != "." && f[5] != "..").then(|| format!("{}{}", f[5], if u32::from_str_radix(f[2], 8).is_ok_and(|mode| mode & libc::S_IFMT == libc::S_IFDIR) { "/" } else { "" }))
    }).collect();
    names.sort();
    names
}

/// The layers an image is made of in `an_images_disk_is_made_from_its_layers_and_a_job_runs_on_it`: files, folders
/// and links, a later layer's whiteouts taking out what an earlier put there, a file becoming a folder and the
/// reverse, what would reach outside the image left out, and a part (`home/runner/`) of the last taken alone.
fn image_layers(tool: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("/1.tar.gz", layer(&[
            ("etc/", 'd', b""), ("etc/passwd", 'f', b"root:x:0:0:root:/root:/bin/sh\n"), ("etc/group", 'f', b"root:x:0:\n"),
            ("etc/pam.d/runuser", 'f', b"session required pam_unix.so\n"),
            ("etc/shadow", 'f', b"root:*:19000:0:99999:7:::\n"), ("etc/sudoers.d/", 'd', b""), ("sbin/", 'd', b""), ("sbin/tool", 'x', tool),
            ("a/", 'd', b""), ("a/keep", 'f', b"keep"), ("a/gone", 'f', b"gone"), ("a/sub/", 'd', b""), ("a/sub/x", 'f', b"x"),
            ("o/", 'd', b""), ("o/old", 'f', b"old"), ("f", 'f', b"a file"), ("g/", 'd', b""), ("g/x", 'f', b"x"),
            ("h", 'l', b"a/keep"), ("../escape", 'f', b"out"), ("l", 'l', b"../outside"),
            ("opt/", 'd', b""), ("opt/hostedtoolcache/", 'd', b""), ("opt/hostedtoolcache/go/", 'd', b""), ("opt/hostedtoolcache/go/1.0/", 'd', b""), ("opt/hostedtoolcache/go/1.0/go", 'x', b"go"),
        ])),
        ("/2.tar.gz", layer(&[
            ("a/", 'd', b""), ("a/.wh.gone", 'f', b""), ("a/.wh.sub", 'f', b""), ("o/.wh..wh..opq", 'f', b""), ("o/new", 'f', b"new"),
            ("f/", 'd', b""), ("f/in", 'f', b"in"), ("g", 'f', b"now a file"),
        ])),
        ("/3.tar.gz", layer(&[
            ("home/runner/x", 'f', b"x"), ("other/y", 'f', b"y"), ("home/runner/l", 'l', b"other/y"), ("home/runner/k", 'l', b"home/runner/x"),
        ])),
    ]
}

/// The config of a VM that makes an image's disk from `image_layers` (`/dev/vda`) and runs a job on it (its own disk
/// `/dev/vdb`): the image's tool.
fn image_config(at: SocketAddrV4) -> String {
    let url = |n: u32| format!("http://{at}/{n}.tar.gz");
    serde_json::json!({
        "build": { "disk": "/dev/vda", "layers": [{ "url": url(1) }, { "url": url(2) }, { "url": url(3), "only": "home/runner/" }] },
        "root": { "base": "/dev/vda", "own": "/dev/vdb" },
        "run": ["/sbin/tool", "-V"],
    }).to_string()
}

/// A root for VMs that make disks: `root`'s, with mke2fs at `/mke2fs`.
fn disk_root(dir: &Path, mke2fs: &Path) -> PathBuf {
    let root = root(dir);
    std::fs::copy(mke2fs, root.join("mke2fs")).unwrap();
    root
}

#[test]
fn an_images_disk_is_made_from_its_layers_and_a_job_runs_on_it() {
    let (Some(kit), Some(mke2fs)) = (kit(), mke2fs()) else { return };
    let dir = folder("image");
    let root = disk_root(&dir, &mke2fs);
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).expect("an address besides loopback");
    let at = layers(here, image_layers(&std::fs::read(&mke2fs).unwrap()));
    let (image, own) = (disk(&dir, "image.raw", 128), disk(&dir, "own.raw", 128));
    let network = Network::new(&dir, Settings { config: image_config(at).into_bytes(), own: vec![here], allow: vec![at], ..Settings::default() });
    let lines = network.boot_given(&kit, &dir, &root, &Given { disks: vec![(image.clone(), true), (own.clone(), true)], env: vec![], most_s: 0, bare: false, rosetta: None, vsock: None });
    network.stack.stop();
    for s in ["layer 3 of 3 unpacked", "build: /dev/vda made, 31 files", "root: /dev/vda under /dev/vdb", "running /sbin/tool", "ended: exit status: 0", "power off"] {
        assert!(said(&lines, s), "{s}: {lines:#?}");
    }

    // The image: its layers in order, a runner account added (sudo without a password, as GitHub's has it).
    assert_eq!(names(&image, "/"), ["a/", "etc/", "f/", "g", "h", "home/", "lost+found/", "o/", "opt/", "sbin/"]);
    assert_eq!(names(&image, "/a"), ["keep"]);
    assert_eq!(names(&image, "/o"), ["new"]);
    assert_eq!(names(&image, "/f"), ["in"]);
    assert_eq!(debugfs(&image, "cat /g"), "now a file");
    assert_eq!(debugfs(&image, "cat /h"), "keep");
    assert!(debugfs(&image, "stat /h").contains("Links: 2"));
    assert_eq!(names(&image, "/home/runner"), ["k", "x"]);
    assert_eq!(debugfs(&image, "cat /etc/passwd"), "root:x:0:0:root:/root:/bin/sh\nrunner:x:1001:1001:runner:/home/runner:/bin/bash\n");
    assert_eq!(debugfs(&image, "cat /etc/group"), "root:x:0:\nrunner:x:1001:\n");
    assert!(debugfs(&image, "cat /etc/shadow").ends_with("runner:*:19000:0:99999:7:::\n"));
    assert_eq!(debugfs(&image, "cat /etc/sudoers.d/runner"), "runner ALL=(ALL) NOPASSWD:ALL\n");
    // The job's own disk: what it wrote (a system's own files, made as the job started), and Docker's and containerd's folders.
    assert_eq!(names(&own, "/"), ["containerd/", "data/", "docker/", "lost+found/", "tmp/", "work/", "workspace/"]);
    let stat = debugfs(&own, "stat /tmp");
    let mode = stat.split_once("Mode:").and_then(|(_, rest)| rest.split_whitespace().next());
    assert_eq!(mode.map(|s| s.trim_start_matches('0')), Some("1777"), "{stat}");
    assert_eq!(debugfs(&own, "cat /data/etc/pam.d/runuser"), "session required pam_unix.so\n\nsession optional pam_env.so\n");
    assert!(names(&own, "/data/etc").contains(&"resolv.conf".to_string()));
    // The tool cache and each tool's folder the runner's (uid 1001), as on GitHub's runners, where setup-go and the like
    // keep a version they download; what is in a tool's folder left as the image has it (nothing of it copied up).
    let owner = |at: &str| { let stat = debugfs(&own, &format!("stat {at}")); stat.split_once("User:").and_then(|(_, r)| r.split_whitespace().next().map(str::to_string)).unwrap_or(stat) };
    assert_eq!((owner("/data/opt/hostedtoolcache"), owner("/data/opt/hostedtoolcache/go")), ("1001".to_string(), "1001".to_string()));
    assert_eq!(names(&own, "/data/opt/hostedtoolcache/go"), Vec::<String>::new());
}

/// Minimal and custom images keep their own layout, including an executable in an existing workspace.
#[test]
fn jobs_run_in_images_without_pam_and_with_custom_runner_homes() {
    let Some(tool) = mke2fs() else { return };
    let tool = std::fs::read(tool).unwrap();
    for (name, path) in [("no-home", "sbin/tool"), ("home-file", "home/runner"), ("existing-workspace", "home/runner/work/tool")] {
        let served = vec![("/1.tar.gz", layer(&[(path, 'x', &tool)]))];
        let Some((lines, _)) = make(name, served, |at| {
            let mut c = build(at, &["/1.tar.gz"]);
            c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb" });
            c["run"] = serde_json::json!([format!("/{path}"), "-V"]);
            c
        }, vec![]) else { return };
        assert!(said(&lines, "ended: exit status: 0"), "{name}: {lines:#?}");
    }
}

/// A VM making a disk from `layers` (served as `/1.tar.gz`, … in order, or at the paths `urls` say), or doing what
/// `config` says: what its console said, and the disk.
fn make(name: &str, served: Vec<(&'static str, Vec<u8>)>, config: impl Fn(SocketAddrV4) -> serde_json::Value, env: Vec<String>) -> Option<(Vec<String>, PathBuf)> {
    let (kit, mke2fs) = (kit()?, mke2fs()?);
    let dir = folder(name);
    let root = disk_root(&dir, &mke2fs);
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).expect("an address besides loopback");
    let at = layers(here, served);
    let (image, own) = (disk(&dir, "image.raw", 256), disk(&dir, "own.raw", 64));
    let config = config(at).to_string();
    let mut disks = vec![(image.clone(), true), (own, true)];
    // (A third where it asks for one: what another image's lines changed, in `data/`, as such a disk has it.)
    if config.contains("/dev/vdc") {
        let (made, files) = (disk(&dir, "made.raw", 64), dir.join("made"));
        std::fs::create_dir_all(files.join("data")).unwrap();
        std::fs::write(files.join("data/made"), "made").unwrap();
        assert!(e2fs("mke2fs").args(["-q", "-F", "-t", "ext4", "-d"]).arg(&files).arg(&made).status().unwrap().success());
        disks.push((made, false));
    }
    let network = Network::new(&dir, Settings { config: config.into_bytes(), own: vec![here], allow: vec![at], ..Settings::default() });
    let lines = network.boot_given(&kit, &dir, &root, &Given { disks, env, most_s: 0, bare: false, rosetta: None, vsock: None });
    network.stack.stop();
    assert!(said(&lines, "power off"), "{lines:#?}");
    Some((lines, image))
}

fn build(at: SocketAddrV4, paths: &[&str]) -> serde_json::Value {
    serde_json::json!({ "build": { "disk": "/dev/vda", "layers": paths.iter().map(|p| serde_json::json!({ "url": format!("http://{at}{p}") })).collect::<Vec<_>>() } })
}

/// A small image with an apt stand-in, so the builder's chroot, resolver, and package arguments are checked.
#[test]
fn the_builder_installs_packages_with_the_images_apt_and_puts_its_resolver_back() {
    if kit().is_none() || mke2fs().is_none() { return }
    let mut files = std::collections::BTreeMap::new();
    for program in ["sh", "mktemp", "mv", "rm", "chmod", "mkdir", "date", "timeout"] {
        let path = format!("/bin/{program}");
        files.insert(format!("bin/{program}"), std::fs::read(&path).unwrap());
        let libraries = Command::new("ldd").arg(&path).output().unwrap();
        for lib in String::from_utf8_lossy(&libraries.stdout).split_whitespace().filter(|w| w.starts_with('/')) {
            files.insert(lib.trim_start_matches('/').to_string(), std::fs::read(lib).unwrap());
        }
    }
    let apt = br#"#!/bin/sh
IFS= read -r dns < /etc/resolv.conf
[ "$dns" = 'nameserver 10.0.2.2' ] || exit 6
case "$*" in
    *"update -qq") exit 0 ;;
    *"libicu78") echo installed > /installed ;;
    *"install -y --no-install-recommends kmod") echo kmod > /installed ;;
    *) exit 7 ;;
esac
"#;
    let mut entries: Vec<(&str, char, &[u8])> = files.iter().map(|(name, bytes)| (name.as_str(), 'x', bytes.as_slice())).collect();
    entries.extend([("bin/apt-get", 'x', apt.as_slice()), ("etc/resolv.conf", 'f', b"original resolver\n".as_slice()), ("tmp/", 'd', b"".as_slice())]);
    let image = layer(&entries);
    let build_with = |name, bytes, package: &str, env| make(name, vec![("/1.tar.gz", bytes)], |at| {
        let mut config = build(at, &["/1.tar.gz"]);
        config["build"]["packages"] = serde_json::json!([package]);
        config
    }, env).unwrap();

    let (lines, disk) = build_with("apt-ok", image.clone(), "libicu78", vec!["SUPERCI_INIT_FAULTS=1".into()]);
    assert!(said(&lines, "build: /dev/vda made"), "{lines:#?}");
    assert_eq!(debugfs(&disk, "cat /installed"), "installed\n");
    assert_eq!(debugfs(&disk, "cat /etc/resolv.conf"), "original resolver\n");
    // The last two recorded steps bind-mount and release /dev for the package install.
    let steps: Vec<String> = mended(&lines).lines().filter_map(|l| l.split_once("superci-init step ").map(|(_, step)| step.to_string())).collect();
    let [.., bind, unmount] = steps.as_slice() else { panic!("{lines:#?}") };
    for (name, step, expected) in [
        ("apt-bind", bind, "/dev not mounted at /image/dev"),
        ("apt-unmount", unmount, "the image's /dev was not unmounted"),
    ] {
        let (lines, _) = build_with(name, image.clone(), "libicu78", vec![format!("SUPERCI_INIT_FAULT={step}")]);
        assert!(said(&lines, expected), "{lines:#?}");
    }

    let (lines, disk) = build_with("apt-fails", image, "other", vec![]);
    assert!(said(&lines, "apt: exit status: 7"), "{lines:#?}");
    assert_eq!(debugfs(&disk, "cat /etc/resolv.conf"), "original resolver\n");

    let (lines, _) = build_with("apt-no-shell", layer(&[]), "libicu78", vec![]);
    assert!(said(&lines, "apt: No such file or directory"), "{lines:#?}");

    // Kernel modules put there without depmod to index them: Ubuntu's kmod installed with the image's apt (here a
    // stand-in that installs nothing: said not indexed, the disk made all the same).
    let mut with_modules = entries.clone();
    with_modules.extend([("usr/", 'd', b"".as_slice()), ("usr/lib/", 'd', b"".as_slice()), ("usr/lib/modules/", 'd', b"".as_slice()), ("usr/lib/modules/1.0/", 'd', b"".as_slice())]);
    let (lines, disk) = make("apt-kmod", vec![("/1.tar.gz", layer(&with_modules))], |at| build(at, &["/1.tar.gz"]), vec![]).unwrap();
    assert!(said(&lines, "modules of 1.0: not indexed (the image has no depmod)") && said(&lines, "build: /dev/vda made"), "{lines:#?}");
    assert_eq!(debugfs(&disk, "cat /installed"), "kmod\n");
    // Ubuntu's archive not answering: kmod not installed, said, the modules unindexed, the disk made all the same.
    let failing = String::from_utf8_lossy(apt).replace("echo kmod > /installed", "exit 8");
    let without: Vec<(&str, char, &[u8])> = with_modules.iter().map(|e| if e.0 == "bin/apt-get" { ("bin/apt-get", 'x', failing.as_bytes()) } else { *e }).collect();
    let (lines, _) = make("apt-kmod-fails", vec![("/1.tar.gz", layer(&without))], |at| build(at, &["/1.tar.gz"]), vec![]).unwrap();
    assert!(said(&lines, "kmod not installed: apt: exit status: 8") && said(&lines, "modules of 1.0: not indexed (the image has no depmod)") && said(&lines, "build: /dev/vda made"), "{lines:#?}");
    // AppArmor's profiles compiled when the disk is made, by the image's own parser: one that fails or cannot run is
    // said, the disk made all the same.
    for (name, parser, mode, expected) in [
        ("apparmor-fails", b"#!/bin/sh\necho no features here >&2\nexit 9\n".as_slice(), 'x', "apparmor: not cached (exit status: 9): no features here"),
        ("apparmor-not-run", b"not a program".as_slice(), 'f', "apparmor: not cached: Permission denied"),
    ] {
        let mut with_parser = entries.clone();
        with_parser.extend([("usr/", 'd', b"".as_slice()), ("usr/sbin/", 'd', b"".as_slice()), ("usr/sbin/apparmor_parser", mode, parser), ("etc/apparmor.d/", 'd', b"".as_slice())]);
        let (lines, _) = make(name, vec![("/1.tar.gz", layer(&with_parser))], |at| build(at, &["/1.tar.gz"]), vec![]).unwrap();
        assert!(said(&lines, expected) && said(&lines, "build: /dev/vda made"), "{lines:#?}");
    }
}

/// A layer whose connection drops (as a job VM's network can under load) is asked for again and read on from where it
/// was; one that keeps dropping, or is gone when asked again, is said.
#[test]
fn a_layer_whose_connection_drops_is_asked_for_again() {
    let body = layer(&[("etc/hostname", 'f', b"asked again\n")]);
    let served = || vec![("/cut-once.tar.gz", body.clone()), ("/cut-always.tar.gz", body.clone()), ("/cut-404.tar.gz", body.clone()), ("/cut-shorter.tar.gz", body.clone())];
    let Some((lines, image)) = make("cut-once", served(), |at| build(at, &["/cut-once.tar.gz"]), vec![]) else { return };
    assert!(said(&lines, "/cut-once.tar.gz: it ended short: asked again, from byte") && said(&lines, "build: /dev/vda made, 1 files"), "{lines:#?}");
    assert_eq!(debugfs(&image, "cat /etc/hostname"), "asked again\n");
    // An answer again shorter than what was read already: asked once more, and read on from the whole one.
    let (lines, image) = make("cut-shorter", served(), |at| build(at, &["/cut-shorter.tar.gz"]), vec![]).unwrap();
    assert!(lines.iter().filter(|l| l.contains("/cut-shorter.tar.gz: it ended short: asked again")).count() == 2 && said(&lines, "build: /dev/vda made, 1 files"), "{lines:#?}");
    assert_eq!(debugfs(&image, "cat /etc/hostname"), "asked again\n");
    for (path, says) in [("/cut-always.tar.gz", "it ended short (asked 4 times)"), ("/cut-404.tar.gz", "/cut-404.tar.gz: HTTP/1.1 404 Not Found")] {
        let (lines, _) = make(&path[1..9], served(), |at| build(at, &[path]), vec![]).unwrap();
        assert!(said(&lines, says) && !said(&lines, "build: /dev/vda made"), "{path}: {lines:#?}");
    }
}

#[test]
fn a_runner_account_is_added_where_an_image_has_none_and_only_there() {
    let etc = |files: &[(&'static str, &'static [u8])]| vec![("/1.tar.gz", layer(&files.iter().map(|(p, w)| (*p, 'f', *w)).collect::<Vec<_>>()))];
    let passwd: &[u8] = b"root:x:0:0:root:/root:/bin/sh\n";
    // Its group and shadow have one already; no sudo.
    let Some((lines, image)) = make("runner-some", etc(&[("etc/passwd", passwd), ("etc/group", b"runner:x:1001:\n"), ("etc/shadow", b"runner:*:1:0:99999:7:::\n")]), |at| build(at, &["/1.tar.gz"]), vec![]) else { return };
    assert!(said(&lines, "build: /dev/vda made, 3 files"), "{lines:#?}");
    assert!(debugfs(&image, "cat /etc/passwd").ends_with("runner:x:1001:1001:runner:/home/runner:/bin/bash\n"));
    assert_eq!(debugfs(&image, "cat /etc/group"), "runner:x:1001:\n");
    assert_eq!(debugfs(&image, "cat /etc/shadow"), "runner:*:1:0:99999:7:::\n");
    assert_eq!(names(&image, "/etc"), ["group", "passwd", "shadow"]);
    // No shadow: none made.
    let (lines, image) = make("runner-noshadow", etc(&[("etc/passwd", passwd), ("etc/group", b"root:x:0:\n")]), |at| build(at, &["/1.tar.gz"]), vec![]).unwrap();
    assert!(said(&lines, "build: /dev/vda made, 2 files"), "{lines:#?}");
    assert_eq!(names(&image, "/etc"), ["group", "passwd"]);
    // An account already: nothing changed.
    let (lines, image) = make("runner-has", etc(&[("etc/passwd", b"runner:x:1:1::/:/bin/sh\n")]), |at| build(at, &["/1.tar.gz"]), vec![]).unwrap();
    assert!(said(&lines, "build: /dev/vda made, 1 files"), "{lines:#?}");
    assert_eq!(debugfs(&image, "cat /etc/passwd"), "runner:x:1:1::/:/bin/sh\n");
    // No accounts at all, a layer with nothing in it, and one emptying a folder no layer made: an empty disk.
    let (lines, image) = make("runner-none", vec![("/1.tar.gz", layer(&[])), ("/2.tar.gz", layer(&[("n/.wh..wh..opq", 'f', b"")]))], |at| build(at, &["/1.tar.gz", "/2.tar.gz"]), vec![]).unwrap();
    assert!(said(&lines, "build: /dev/vda made, 0 files"), "{lines:#?}");
    assert_eq!(names(&image, "/"), ["lost+found/"]);
    // A group file missing where it is to be added to: the disk is not made, and why said.
    let (lines, _) = make("runner-nogroup", etc(&[("etc/passwd", passwd)]), |at| build(at, &["/1.tar.gz"]), vec![]).unwrap();
    assert!(said(&lines, "build: group: No such file or directory"), "{lines:#?}");
}

#[test]
fn a_disk_not_made_or_a_root_not_switched_to_is_said_and_the_vm_ends() {
    let junk = |p: &'static str| vec![(p, b"not gzip".to_vec())];
    type Config = Box<dyn Fn(SocketAddrV4) -> serde_json::Value + Send>;
    type Served = Vec<(&'static str, Vec<u8>)>;
    let cases: Vec<(&str, Served, Config, &str)> = vec![
        ("disk-not-a-disk", vec![], Box::new(|_| serde_json::json!({ "build": { "disk": "/dev/null", "layers": [] } })), "build: /dev/null not formatted"),
        ("not-http", vec![], Box::new(|_| serde_json::json!({ "build": { "disk": "/dev/vda", "layers": [{ "url": "ftp://x/1" }] } })), "build: ftp://x/1: not http://"),
        ("refused", vec![], Box::new(|at: SocketAddrV4| serde_json::json!({ "build": { "disk": "/dev/vda", "layers": [{ "url": format!("http://{}:{}/1", at.ip(), at.port() ^ 1) }] } })), "Connection refused"),
        ("closed", vec![], Box::new(|at| build(at, &["/closed"])), "/closed: failed to fill whole buffer"),
        ("missing", vec![], Box::new(|at| build(at, &["/missing"])), "/missing: HTTP/1.1 404 Not Found"),
        // (A job whose disk was not made is not run.)
        ("not-run", vec![], Box::new(|at| { let mut c = build(at, &["/missing"]); c["run"] = serde_json::json!(["/init"]); c }), "no job: its disk was not made"),
        ("junk", junk("/1.tar.gz"), Box::new(|at| build(at, &["/1.tar.gz"])), "/1.tar.gz: failed to read entire block"),
        ("deb-without-files", vec![("/1.deb", deb(&[("debian-binary", b"2.0\n".to_vec())]))], Box::new(|at| build(at, &["/1.deb"])), "/1.deb: a Debian package without data.tar"),
        ("link", vec![("/1.tar.gz", layer(&[("k", 'l', b"missing")]))], Box::new(|at| build(at, &["/1.tar.gz"])), "/1.tar.gz: k to missing: No such file or directory"),
        ("under-a-file", vec![("/1.tar.gz", layer(&[("p", 'f', b"p"), ("p/x", 'f', b"x")]))], Box::new(|at| build(at, &["/1.tar.gz"])), "/1.tar.gz: p/x: failed to unpack `/image/p/x`: failed to unpack `p/x` into `/image/p/x`: Not a directory"),
        // (A disk that never appears, waited for as a SCSI disk is; one there that is no disk, refused.)
        ("no-base", vec![], Box::new(|_| serde_json::json!({ "root": { "base": "/dev/vdz", "own": "/dev/vdb" } })), "root: /dev/vdz did not appear"),
        ("base-not-a-disk", vec![], Box::new(|_| serde_json::json!({ "root": { "base": "/dev/null", "own": "/dev/null" } })), "root: /dev/null not mounted at /lower"),
        ("no-own", vec![("/1.tar.gz", layer(&[("x", 'f', b"x")]))], Box::new(|at| { let mut c = build(at, &["/1.tar.gz"]); c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdz" }); c }), "root: /dev/vdz did not appear"),
        ("own-not-a-disk", vec![("/1.tar.gz", layer(&[("x", 'f', b"x")]))], Box::new(|at| { let mut c = build(at, &["/1.tar.gz"]); c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/null" }); c }), "root: /dev/null not formatted"),
        ("no-build-disk", vec![("/1.tar.gz", layer(&[("x", 'f', b"x")]))], Box::new(|at| { let mut c = build(at, &["/1.tar.gz"]); c["build"]["disk"] = serde_json::json!("/dev/vdz"); c }), "/dev/vdz did not appear"),
        ("half", vec![], Box::new(|_| serde_json::json!({ "root": { "base": "/dev/vda" } })), r#"no job: {"root""#),
        // (An image made on another's: its own disk, or the one its job runs on it with, not there or no disk.)
        ("no-layer", vec![("/1.tar.gz", layer(&[("x", 'f', b"x")]))], Box::new(|at| { let mut c = build(at, &["/1.tar.gz"]); c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb", "layer": "/dev/vdz" }); c }), "root: /dev/vdz did not appear"),
        ("layer-not-a-disk", vec![("/1.tar.gz", layer(&[("x", 'f', b"x")]))], Box::new(|at| { let mut c = build(at, &["/1.tar.gz"]); c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb", "layer": "/dev/null" }); c }), "root: /dev/null not mounted at /layer"),
        ("image-not-a-disk", vec![("/1.tar.gz", layer(&[("x", 'f', b"x")]))], Box::new(|at| { let mut c = build(at, &["/1.tar.gz"]); c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/null", "image": "new" }); c }), "root: /dev/null not formatted"),
    ];
    if kit().is_none() || mke2fs().is_none() { return }
    by_four(cases, |(name, served, config, says)| {
        let (lines, _) = make(name, served, config, vec![]).unwrap();
        assert!(said(&lines, says), "{says}: {lines:#?}");
    });
}

/// Kernel modules a layer puts in the image (a Debian package's files, as GitHub's kernel's packages are) are indexed
/// by the image's own depmod (GitHub's runner's own, `a_job_on_an_image_with_systemd_runs_as_githubs_runner_boots`):
/// those with an index already kept as they are; an image without depmod said, its disk made all the same; a depmod
/// that fails or cannot run, said, and the disk not made.
#[test]
fn kernel_modules_a_layer_puts_in_the_image_are_indexed_by_its_own_depmod() {
    let Some(mke2fs) = mke2fs() else { return };
    let tool = std::fs::read(&mke2fs).unwrap();
    let image = move |depmod: Option<&[u8]>| {
        let mut files: Vec<(&str, char, &[u8])> = vec![("etc/", 'd', b""), ("etc/passwd", 'f', b"root:x:0:0:root:/root:/bin/sh\n"), ("etc/group", 'f', b"root:x:0:\n"), ("usr/", 'd', b""), ("usr/lib/", 'd', b""), ("usr/lib/modules/", 'd', b""),
            ("usr/lib/modules/1.0/", 'd', b""), ("usr/lib/modules/1.0/m.ko", 'f', b"m"), ("usr/lib/modules/2.0/", 'd', b""), ("usr/lib/modules/2.0/modules.dep", 'f', b""),
            // (A link to a folder where the package has a folder, as a merged /usr's /lib: kept, its files put through it;
            // a link to nothing there: the package's folder in its place.)
            ("lib", 's', b"usr/lib"), ("lib/", 'd', b""), ("lib/firmware", 'f', b"f"), ("odd", 's', b"nowhere"), ("odd/", 'd', b""), ("odd/file", 'f', b"o")];
        if let Some(d) = depmod { files.extend([("usr/sbin/", 'd', &b""[..]), ("usr/sbin/depmod", 'x', d)]) }
        vec![("/1.deb", deb(&[("debian-binary", b"2.0\n".to_vec()), ("data.tar.gz", layer(&files))]))]
    };
    let cases: Vec<(&str, Option<Vec<u8>>, &str)> = vec![
        ("modules-unindexed", None, "modules of 1.0: not indexed (the image has no depmod)"),
        ("modules-failing", Some(tool), "build: depmod 1.0: "),
        // (Why it did not run as the C library says it: one tries a shell for what is not a program, and there is none.)
        ("modules-not-run", Some(b"not a program".to_vec()), "build: depmod: "),
    ];
    if kit().is_none() { return }
    by_four(cases, move |(name, depmod, says)| {
        let (lines, _) = make(name, image(depmod.as_deref()), |at| build(at, &["/1.deb"]), vec![]).unwrap();
        assert!(said(&lines, says) && !said(&lines, "modules of 2.0"), "{says}: {lines:#?}");
        assert_eq!(said(&lines, "build: /dev/vda made"), name == "modules-unindexed", "{lines:#?}");
    });
}

/// `each` of `items`, four at a time.
fn by_four<T: Send + 'static>(items: Vec<T>, each: impl Fn(T) + Send + Sync + 'static) {
    let (items, each) = (std::sync::Arc::new(std::sync::Mutex::new(items)), std::sync::Arc::new(each));
    let threads: Vec<_> = (0..4).map(|_| {
        let (items, each) = (items.clone(), each.clone());
        std::thread::spawn(move || loop {
            let next = items.lock().unwrap().pop();
            match next { Some(item) => each(item), None => break }
        })
    }).collect();
    for t in threads { t.join().unwrap() }
}

/// Each step making an image's disk and switching to it that can fail, failing in turn: what failed is said, and the
/// VM ends all the same.
#[test]
fn each_step_of_making_a_disk_and_switching_to_it_failing_is_said() {
    each_step_failing_is_said("steps", |tool| image_layers(tool), |at| serde_json::from_str(&image_config(at)).unwrap());
}

/// The same where an image is made on another's: its own disk, on that one's and a disk made earlier between the two.
#[test]
fn each_step_of_switching_to_an_image_being_made_failing_is_said() {
    each_step_failing_is_said("image-steps", |tool| image_layers(tool).into_iter().take(1).collect(), |at| {
        let mut c = build(at, &["/1.tar.gz"]);
        c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb", "layer": "/dev/vdc", "image": "new" });
        c["run"] = serde_json::json!(["/sbin/tool", "-V"]);
        c
    });
}

/// Each step a VM given `config` takes that can fail, failing in turn, said by its place.
fn each_step_failing_is_said(name: &'static str, served: fn(&[u8]) -> Vec<(&'static str, Vec<u8>)>, config: fn(SocketAddrV4) -> serde_json::Value) {
    let Some(mke2fs) = mke2fs() else { return };
    let tool = std::fs::read(&mke2fs).unwrap();
    let Some((lines, _)) = make(name, served(&tool), config, vec!["SUPERCI_INIT_FAULTS=1".into()]) else { return };
    // (Read from the console mended: a step's line the kernel broke into is not passed over.)
    let steps: Vec<String> = mended(&lines).lines().filter_map(|l| l.split_once("superci-init step ").map(|(_, s)| s.trim().to_string())).collect();
    assert!(steps.len() > 20 && said(&lines, "ended: exit status: 0"), "{lines:#?}");
    by_four(steps.into_iter().enumerate().collect(), move |(n, step)| {
        let (lines, _) = make(&format!("{name}-{n}"), served(&tool), config, vec![format!("SUPERCI_INIT_FAULT={step}")]).unwrap();
        assert!(said(&lines, &format!("{step} failed, as the test asked")), "{step}: {lines:#?}");
    });
}

/// A layer put under a folder of its own (GitHub's CodeQL, in the tool cache) with the empty files that say it is
/// whole; a folder or file that would leave the image refused, and one that cannot be made said: no disk then.
#[test]
fn a_layer_goes_under_the_folder_it_says_with_the_files_it_says() {
    let served = || vec![
        ("/1.tar.gz", layer(&[("etc/passwd", 'f', b"runner:x:1:1::/:/bin/sh\n")])),
        ("/2.tar.gz", layer(&[("codeql/", 'd', b""), ("codeql/codeql", 'f', b"codeql")])),
    ];
    let under = |at: SocketAddrV4, into: &str, touch: &[&str]| {
        let mut c = build(at, &["/1.tar.gz", "/2.tar.gz"]);
        c["build"]["layers"][1]["into"] = into.into();
        c["build"]["layers"][1]["touch"] = serde_json::json!(touch);
        c
    };
    let x64 = "opt/hostedtoolcache/CodeQL/2.27.6/x64";
    let Some((lines, image)) = make("under", served(), |at| under(at, x64, &[&format!("{x64}/pinned-version"), &format!("{x64}.complete")]), vec![]) else { return };
    assert!(said(&lines, "build: /dev/vda made, 3 files"), "{lines:#?}");
    assert_eq!(names(&image, "/opt/hostedtoolcache/CodeQL/2.27.6"), ["x64.complete", "x64/"]);
    assert_eq!(names(&image, &format!("/{x64}")), ["codeql/", "pinned-version"]);
    assert_eq!(debugfs(&image, &format!("cat /{x64}/codeql/codeql")), "codeql");
    for (name, into, touch, says) in [
        ("under-out", "../x", vec![], "build: ../x: not inside the image"),
        ("under-file", "etc/passwd/x", vec![], "Not a directory"),
        ("touch-out", "t", vec!["/x"], "build: /x: not inside the image"),
        ("touch-none", "t", vec!["no/such/x"], "build: no/such/x: No such file or directory"),
    ] {
        let (lines, _) = make(name, served(), |at| under(at, into, &touch), vec![]).unwrap();
        assert!(said(&lines, says) && !said(&lines, "build: /dev/vda made"), "{name}: {lines:#?}");
    }
}

/// An Ubuntu 26.04 image with systemd, Docker, a sysctl of GitHub's and a unit not enabled, made with Docker (CI's) from
/// Ubuntu's own: its files as one layer. None where there is no Docker (then skipped, unless this run skips nothing).
/// (Docker without its own network: the Linux VMs' kernel, Cloud Hypervisor's, has no NAT for it.)
fn systemd_image() -> Option<Vec<u8>> {
    static MADE: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    MADE.get_or_init(|| {
        if !Command::new("docker").arg("info").output().is_ok_and(|o| o.status.success()) {
            if std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("no Docker here, and this run skips nothing") }
            return None;
        }
        let dir = folder("systemd-image");
        let base = format!("{}/ubuntu:26.04", std::env::var("IMAGES").unwrap_or_else(|_| "mirror.gcr.io/library".into()));
        std::fs::write(dir.join("Dockerfile"), format!(r#"FROM {base}
RUN for i in 1 2 3 4 5 6; do apt-get -o Acquire::Retries=5 update && break; [ $i = 6 ] && exit 1; sleep 20; done && DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::Retries=5 install -y --no-install-recommends systemd systemd-sysv dbus udev docker.io sudo kmod iptables apparmor && rm -rf /var/lib/apt/lists/*
RUN useradd -m -u 1001 runner && printf 'vm.max_map_count=1048576\n' > /etc/sysctl.d/99-github.conf \
 && printf '[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/bin/sh -c "echo started > /run/hello"\n' > /etc/systemd/system/hello.service
"#)).unwrap();
        let tag = format!("superci-test-systemd:{}", std::process::id());
        // (What Docker said kept: apt's own words where it failed.)
        let built = Command::new("docker").args(["build", "--progress=plain", "-t", &tag]).arg(&dir).output().unwrap();
        assert!(built.status.success(), "the test's systemd image was not built: {}", String::from_utf8_lossy(&built.stderr));
        let id = String::from_utf8(Command::new("docker").args(["create", &tag]).output().unwrap().stdout).unwrap().trim().to_string();
        let at = dir.join("layer.tar");
        assert!(Command::new("docker").args(["export", "-o", at.to_str().unwrap(), &id]).status().unwrap().success());
        let _ = Command::new("docker").args(["rm", &id]).output();
        // (Without Docker's mark of a container, which no machine's image has: systemd would take the VM for one.)
        assert!(Command::new("tar").args(["--delete", "-f", at.to_str().unwrap(), ".dockerenv"]).status().unwrap().success());
        let tar = std::fs::read(&at).unwrap();
        let mut gz = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        Some(gz.finish().unwrap())
    }).clone()
}

/// GitHub's kernel's two packages from the kit (`ubuntu/`), served as an image's last layers are: the kernel's, its
/// modules'; and the kernel's version.
fn kernel_layers(kit: &Path) -> (Vec<(&'static str, Vec<u8>)>, String) {
    let file = |what: &str| std::fs::read_dir(kit.join("ubuntu")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).find(|f| f.starts_with(what)).unwrap();
    let modules = file("linux-modules-");
    let version = modules.trim_start_matches("linux-modules-").split('_').next().unwrap().to_string();
    let read = |f: String| std::fs::read(kit.join("ubuntu").join(f)).unwrap();
    (vec![("/kernel.deb", read(file("linux-image-"))), ("/modules.deb", read(modules))], version)
}

/// A Mac's x64 job (Rosetta, here a stand-in that runs each x64 program natively) on an image with systemd: its disk
/// made with the image's tools run by Rosetta (/proc in its root, AppArmor's rule for Rosetta's file written into it);
/// the job's root with all done for Rosetta (Rosetta registered again from the root, no /dev/mem, PHP's OPcache's shm
/// model, Docker's runc hook, AppArmor's rule, the twins' entry where its twins layer put a handler) and every service
/// allowed memory both written and run; Rosetta's and the twins' entries put back when the job takes them away.
#[test]
fn an_x64_job_by_rosetta_gets_its_root_and_services_made_for_rosetta() {
    let (Some(kit), Some(mke2fs), Some(image), Some(rosetta)) = (kit(), mke2fs(), systemd_image(), rosetta()) else { return };
    let dir = folder("rosetta-job");
    let root = disk_root(&dir, &mke2fs);
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).expect("an address besides loopback");
    let (kernel, _) = kernel_layers(&kit);
    let extras = layer(&[("etc/", 'd', b""), ("etc/php/", 'd', b""), ("etc/php/8.5/", 'd', b""), ("etc/php/8.5/cli/", 'd', b""), ("etc/php/8.5/cli/conf.d/", 'd', b""),
        (".twin/", 'd', b""), (".twin/handler", 'x', b"#!/bin/sh\nexit 0\n")]);
    let at = layers(here, [vec![("/1.tar.gz", image), ("/2.tar.gz", extras)], kernel].concat());
    let (base, own) = (disk(&dir, "image.raw", 4096), disk(&dir, "own.raw", 2048));
    let url = |p: &str| serde_json::json!({ "url": format!("http://{at}{p}") });
    let job = "echo \"rosetta=$(grep -c /run/rosetta/rosetta /proc/sys/fs/binfmt_misc/rosetta) twin=$(grep -c /.twin/handler /proc/sys/fs/binfmt_misc/twin) \
        php=$(cat /etc/php/8.5/cli/conf.d/99-rosetta.ini) runc=$([ -x /usr/local/sbin/runc ] && echo hook) apparmor=$(grep -c /run/rosetta/ /etc/apparmor.d/abstractions/base.d/rosetta) \
        mem=$([ -e /dev/mem ] && echo there || echo gone) services=$(systemctl show -p MemoryDenyWriteExecute --value systemd-journald) natively=$([ -d /run/rosetta-stand-in ] && echo yes)\"
        b=/proc/sys/fs/binfmt_misc; back() { for i in $(seq 50); do eval \"$1\" && return; sleep 0.1; done; echo \"not back: $1\"; }
        echo -1 > $b/status; back '[ -e $b/rosetta ] && [ -e $b/twin ]'
        echo 0 > $b/twin; back 'grep -q ^enabled $b/twin'
        echo 0 > $b/status; back 'grep -q ^enabled $b/status'
        echo \"kept: rosetta=$(grep -c /run/rosetta/rosetta $b/rosetta) twin=$(grep -c ^enabled $b/twin) status=$(cat $b/status)\"";
    let config = serde_json::json!({
        "build": { "disk": "/dev/vda", "layers": [url("/1.tar.gz"), url("/2.tar.gz"), url("/kernel.deb"), url("/modules.deb")] },
        "root": { "base": "/dev/vda", "own": "/dev/vdb" },
        "run": ["/bin/bash", "-c", job],
        "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
        "boot": "systemd",
    });
    let network = Network::new(&dir, Settings { config: config.to_string().into_bytes(), own: vec![here], allow: vec![at], ..Settings::default() });
    let lines = network.boot_given(&kit, &dir, &root, &Given { disks: vec![(base, true), (own, true)], most_s: 240, rosetta: Some((rosetta, true)), ..Given::default() });
    network.stack.stop();
    for s in ["rosetta: registered", "rosetta in the root: registered", "twins: registered", "systemd from here on",
        "rosetta=1 twin=1 php=opcache.preferred_memory_model=shm runc=hook apparmor=1 mem=gone services=no natively=yes",
        // (Taken away, turned off, all of binfmt_misc turned off, as a privileged container booting systemd does: each
        // put back for the job.)
        "kept: rosetta=1 twin=1 status=enabled", "ended: exit status: 0", "power off"] {
        assert!(said(&lines, s), "{s}: {lines:#?}");
    }
}

/// The job's script for a systemd boot: what a job relies on at GitHub, each said on a line of its own.
const SYSTEMD_JOB: &str = r#"for i in $(seq 1 300); do docker info >/dev/null 2>&1 && break; sleep 0.1; done
echo "pid1=$(cat /proc/1/comm) kernel=$(uname -r) kvm=$([ -c /dev/kvm ] && echo yes || echo no)"
systemd-analyze critical-chain --no-pager superci-job.service 2>&1 | sed -n '4,12s/^/chain /p'
systemd-analyze blame --no-pager 2>&1 | head -8 | sed 's/^/blame /'
echo "apparmor=$(cat /sys/module/apparmor/parameters/enabled) profiles=$(grep -c . /sys/kernel/security/apparmor/profiles)"
modprobe br_netfilter && echo "modprobe=$(lsmod | grep -c '^br_netfilter ')"
echo "docker=$(docker info --format '{{.CgroupDriver}} {{.RegistryConfig.Mirrors}}')"
systemctl start hello && echo "hello=$(cat /run/hello)"
echo "nofile=$(ulimit -n) maps=$(sysctl -n vm.max_map_count)"
echo "active=$(systemctl is-active dbus systemd-journald systemd-logind docker | tr '\n' ,)"
echo "failed=$(systemctl --failed --no-legend --plain | awk '{print $1}' | tr '\n' ,)"
echo "masked=$(systemctl show -p LoadState --value serial-getty@ttyS0.service systemd-networkd.service | grep . | tr '\n' ,)"
systemctl is-active -q docker || journalctl -b --no-pager -u docker -u containerd | tail -n 30
journalctl -b -q --no-pager -n 1 >/dev/null && echo journal=yes
mkdir /c && cp -L --parents /bin/true $(ldd /bin/true | grep -o '/[^ ]*') /c && tar -C /c -c . | docker import - t >/dev/null && docker run --rm t /bin/true && echo container=ran
echo "nat=$(iptables -t nat -S DOCKER >/dev/null 2>&1 && echo docker)"
exit 3"#;

/// A job on an image with systemd, asked to boot it: systemd becomes PID 1 and the job its unit, with what GitHub's
/// runner has when a job starts (GitHub's kernel, its modules found by modprobe, KVM where the computer's lets it,
/// AppArmor's profiles loaded, Docker with the computer's mirror and systemd's cgroups, its own bridge and NAT, a unit
/// started on asking, the image's sysctls, GitHub's limits, D-Bus, journald, logind, no unit failed, masked what is the
/// cloud's); a container runs on Docker's network; the job's exit is said and the VM powers off; the job starts soon
/// after systemd does.
#[test]
fn a_job_on_an_image_with_systemd_runs_as_githubs_runner_boots() {
    let (Some(kit), Some(mke2fs), Some(image)) = (kit(), mke2fs(), systemd_image()) else { return };
    let dir = folder("systemd");
    let root = disk_root(&dir, &mke2fs);
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).expect("an address besides loopback");
    let (kernel, version) = kernel_layers(&kit);
    let at = layers(here, [vec![("/1.tar.gz", image)], kernel].concat());
    let (base, own) = (disk(&dir, "image.raw", 4096), disk(&dir, "own.raw", 2048));
    let url = |p: &str| serde_json::json!({ "url": format!("http://{at}{p}") });
    let config = serde_json::json!({
        "build": { "disk": "/dev/vda", "layers": [url("/1.tar.gz"), url("/kernel.deb"), url("/modules.deb")] },
        "root": { "base": "/dev/vda", "own": "/dev/vdb" },
        "run": ["/bin/bash", "-c", SYSTEMD_JOB],
        "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
        "boot": "systemd",
        "docker": { "registry-mirrors": ["http://169.254.169.254:83"], "insecure-registries": ["169.254.169.254:83"] },
    });
    let network = Network::new(&dir, Settings { config: config.to_string().into_bytes(), own: vec![here], allow: vec![at], ..Settings::default() });
    let lines = network.boot_given(&kit, &dir, &root, &Given { disks: vec![(base, true), (own, true)], env: vec![], most_s: 240, bare: false, rosetta: None, vsock: None });
    network.stack.stop();
    let nested = ["/sys/module/kvm_intel/parameters/nested", "/sys/module/kvm_amd/parameters/nested"].iter().any(|f| std::fs::read_to_string(f).is_ok_and(|v| matches!(v.trim(), "Y" | "1")));
    let first = format!("pid1=systemd kernel={version} kvm={}", if nested { "yes" } else { "no" });
    for s in ["modules: overlay", &format!("modules of {version}: indexed"), "apparmor: profiles cached", "systemd from here on", "running /bin/bash", &first, "apparmor=Y profiles=", "modprobe=1",
        "docker=systemd [http://169.254.169.254:83/]", "hello=started", "nofile=65536 maps=1048576", "active=active,active,active,active,", "failed=\n", "masked=masked,masked,",
        "journal=yes", "container=ran", "nat=docker", "ended: exit status: 3", "power off"] {
        assert!(said(&lines, s), "{s}: {lines:#?}");
    }
    assert!(!said(&lines, "profiles=0"), "{lines:#?}");
    // (Soon after systemd starts: its own start, without the cloud's, before the job's. Its sysinit comes first, as on
    // GitHub's runner: udev's walk of the devices and AppArmor's profiles, compiled at each boot here (no cache in this
    // image), seconds in a measured run on a busy runner; a wait for what never comes (a network, a device) far more.
    // What took the time is said: `chain`, `blame`.)
    // (From superci-init's own words on: systemd may have written its terminal's codes before them on that line.)
    let at_line = |what: &str| mended(&lines).lines().find(|l| l.contains(what)).and_then(|l| l.split_once("superci-init [")?.1.split_once("s]")?.0.parse::<f64>().ok()).unwrap();
    let (handed, ran) = (at_line("systemd from here on"), at_line("running /bin/bash"));
    // (Less AppArmor's compiling, which is work, not a wait: as long as its CPUs take, more on a runner busy with other
    // VMs. What it took is `blame`'s, "13.903s" or "853ms".)
    let compiling = mended(&lines).lines().find_map(|l| {
        let (took, _) = l.split_once("blame ")?.1.trim_start().split_once(" apparmor.service")?;
        took.strip_suffix("ms").map_or_else(|| took.strip_suffix('s')?.parse::<f64>().ok(), |ms| ms.parse::<f64>().ok().map(|ms| ms / 1000.0))
    }).unwrap_or(0.0);
    assert!(ran - handed - compiling < 10.0, "the job started {:.2} s after systemd did, {compiling:.2} s of it AppArmor's compiling: {lines:#?}", ran - handed);
}

/// An image made on another's, as a computer makes one of a repository's folder: a VM on the first's disk (only read)
/// with a disk for what its lines change, no journal on it, Docker not started and a folder of that disk at hand
/// (`/run/superci/disk`, to hold it still by); another VM goes on from it, what the first left in the folder for temporary files still there;
/// then a job runs on the two (both only read) with a disk of its own and its own Docker.
#[test]
fn an_image_made_on_anothers_is_a_disk_of_its_own_and_a_job_runs_on_the_two() {
    let (Some(kit), Some(mke2fs), Some(image)) = (kit(), mke2fs(), systemd_image()) else { return };
    let dir = folder("on-anothers");
    let root = disk_root(&dir, &mke2fs);
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).expect("an address besides loopback");
    let at = layers(here, [vec![("/1.tar.gz", image)], kernel_layers(&kit).0].concat());
    let (base, made, own) = (disk(&dir, "image.raw", 4096), disk(&dir, "made.raw", 2048), disk(&dir, "own.raw", 2048));
    let vm = |root_said: serde_json::Value, build: bool, script: &str, disks: Vec<(PathBuf, bool)>| {
        let url = |p: &str| serde_json::json!({ "url": format!("http://{at}{p}") });
        let mut config = serde_json::json!({
            "root": root_said,
            "run": ["/bin/bash", "-c", script],
            "env": { "PATH": "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", "HOME": "/root" },
            "boot": "systemd",
        });
        if build { config["build"] = serde_json::json!({ "disk": "/dev/vda", "layers": [url("/1.tar.gz"), url("/kernel.deb"), url("/modules.deb")] }) }
        let network = Network::new(&dir, Settings { config: config.to_string().into_bytes(), own: vec![here], allow: vec![at], ..Settings::default() });
        // (The first makes its base too, AppArmor's profiles compiled by one CPU: minutes on a machine with much to do.)
        let lines = network.boot_given(&kit, &dir, &root, &Given { disks, most_s: if build { 480 } else { 240 }, ..Given::default() });
        network.stack.stop();
        assert!(said(&lines, "ended: exit status: 0") && said(&lines, "power off"), "{lines:#?}");
        lines
    };
    // Its first lines: a file, one gone, one changed, and what the next needs in the folder for temporary files.
    let lines = vm(serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb", "image": "new" }), true, "echo one > /made-one; rm /etc/hello-gone 2>/dev/null; rm /etc/sysctl.d/99-github.conf; echo changed >> /etc/issue; echo kept > /tmp/next; \
        echo \"docker=$(systemctl show -p LoadState --value docker.service docker.socket containerd.service tmp.mount | grep . | tr '\\n' ,) disk=$(findmnt -n -o SOURCE /run/superci/disk) mnt=$([ -d /mnt ] && echo yes) work=$(findmnt -n -o SOURCE /home/runner/work || echo none)\"", vec![(base.clone(), true), (made.clone(), true)]);
    // (No work folder of the job's own disk put there: the image would have it. A measured run on GitHub's runner makes
    // the folder itself, for its evidence below it.)
    for s in ["root: /dev/vda under /dev/vdb", "docker=masked,masked,masked,masked, disk=/dev/vdb[/tmp] mnt=yes work=none"] { assert!(said(&lines, s), "{s}: {lines:#?}"); }
    // The next, on the same disk: all of that there.
    let lines = vm(serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb", "image": "more" }), false, "echo \"one=$(cat /made-one) next=$(cat /tmp/next) pam=$(grep -c pam_env.so /etc/pam.d/runuser)\"; echo two > /made-two", vec![(base.clone(), false), (made.clone(), true)]);
    assert!(said(&lines, "one=one next=kept pam=1"), "{lines:#?}");
    let features = e2fs("dumpe2fs").arg("-h").arg(&made).output().unwrap();
    assert!(String::from_utf8_lossy(&features.stdout).lines().any(|l| l.starts_with("Filesystem features:") && !l.contains("has_journal")), "{features:?}");
    // A job on the two: what both lines left, what they took away gone, its own Docker, and the disks as they were.
    let lines = vm(serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb", "layer": "/dev/vdc" }), false, "echo \"made=$(cat /made-one /made-two | tr '\\n' ,) gone=$([ -e /etc/sysctl.d/99-github.conf ] && echo there || echo gone) issue=$(tail -1 /etc/issue) tmp=$(ls /tmp | grep -c next) disk=$([ -e /run/superci/disk ] && echo there || echo none) work=$([ -d /home/runner/work ] && echo yes) docker=$(systemctl show -p LoadState --value docker.service)\"; echo three > /made-three; rm /made-one", vec![(base, false), (own.clone(), true), (made.clone(), false)]);
    for s in ["root: /dev/vda and /dev/vdc under /dev/vdb", "made=one,two, gone=gone issue=changed tmp=0 disk=none work=yes docker=loaded"] { assert!(said(&lines, s), "{s}: {lines:#?}"); }
    assert_eq!((debugfs(&made, "cat /data/made-one"), debugfs(&made, "cat /data/made-three"), debugfs(&own, "cat /data/made-three")), ("one\n".into(), String::new(), "three\n".into()));
}

/// Asked to boot with systemd where the image has none: said, and the job runs as without it.
#[test]
fn a_job_asked_to_boot_with_systemd_on_an_image_without_it_runs_all_the_same() {
    let Some((lines, _)) = make("no-systemd", vec![("/1.tar.gz", layer(&[("etc/passwd", 'f', b"runner:x:1:1::/:/bin/sh\n")]))], |at| {
        let mut c = build(at, &["/1.tar.gz"]);
        c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb" });
        c["run"] = serde_json::json!(["/nothing"]);
        c["boot"] = "systemd".into();
        c
    }, vec![]) else { return };
    assert!(said(&lines, "systemd: the image has none; the job runs without it") && said(&lines, "running /nothing") && said(&lines, "not started"), "{lines:#?}");
}

/// A small image with a program where systemd would be, for the steps before systemd starts: each failing in turn is
/// said and the job runs without it; systemd that cannot be started (not a program) is said, the job runs all the same.
#[test]
fn each_step_of_handing_over_to_systemd_failing_is_said_and_the_job_runs_without_it() {
    let Some(mke2fs) = mke2fs() else { return };
    let tool = std::fs::read(&mke2fs).unwrap();
    let served = move |systemd: char| vec![("/1.tar.gz", layer(&[
        ("etc/", 'd', b""), ("etc/passwd", 'f', b"root:x:0:0:root:/root:/bin/sh\n"), ("etc/group", 'f', b"root:x:0:\n"), ("etc/docker/", 'd', b""), ("etc/docker/daemon.json", 'f', br#"{"log-driver":"local"}"#),
        ("sbin/", 'd', b""), ("sbin/tool", 'x', &tool), ("lib/", 'd', b""), ("lib/systemd/", 'd', b""), ("lib/systemd/systemd", systemd, &tool),
    ]))];
    let config = |at: SocketAddrV4| {
        let mut c = build(at, &["/1.tar.gz"]);
        c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb" });
        c["run"] = serde_json::json!(["/sbin/tool", "-V"]);
        c["boot"] = "systemd".into();
        c["docker"] = serde_json::json!({ "registry-mirrors": ["http://169.254.169.254:83"] });
        c
    };
    // Not a program: not started, said; the job runs. (No Docker settings given: the image's kept as they are.)
    let Some((lines, _)) = make("systemd-not-a-program", served('f'), |at| { let mut c = config(at); c.as_object_mut().unwrap().remove("docker"); c }, vec![]) else { return };
    assert!(said(&lines, "systemd: not started: Permission denied (os error 13); the job runs without it") && said(&lines, "ended: exit status: 0"), "{lines:#?}");
    // (Started: the program in its place ends at once, so the VM with it, and the steps before are said.)
    let dir = folder("systemd-steps");
    let (kit, root) = (kit().unwrap(), disk_root(&dir, &mke2fs));
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).unwrap();
    let at = layers(here, served('x'));
    let network = Network::new(&dir, Settings { config: config(at).to_string().into_bytes(), own: vec![here], allow: vec![at], ..Settings::default() });
    let lines = network.boot_given(&kit, &dir, &root, &Given { disks: vec![(disk(&dir, "image.raw", 64), true), (disk(&dir, "own.raw", 64), true)], env: vec!["SUPERCI_INIT_FAULTS=1".into()], most_s: 30, bare: false, rosetta: None, vsock: None });
    network.stack.stop();
    assert!(said(&lines, "systemd from here on") && !said(&lines, "running /sbin/tool"), "{lines:#?}");
    // (Up to systemd's start: the program in its place ending, the VM may start again.)
    let mended = mended(&lines);
    let all: Vec<String> = mended[..mended.find("systemd from here on").unwrap()].lines().filter_map(|l| l.split_once("superci-init step ").map(|(_, s)| s.trim().to_string())).collect();
    // (Those of handing over: after the root's, before systemd.)
    let first = all.iter().position(|s| { let n: u32 = s.split(':').nth(1).and_then(|n| n.parse().ok()).unwrap_or(0); s.starts_with("crates/vm-init/src/main.rs") && n > handover_from() }).unwrap();
    let steps = all[first..].to_vec();
    assert!(steps.len() >= 8, "{steps:?}");
    by_four(steps, move |step| {
        let Some((lines, _)) = make(&format!("systemd-{}", step.replace(['/', ':'], "-")), served('x'), config, vec![format!("SUPERCI_INIT_FAULT={step}")]) else { return };
        assert!(said(&lines, &format!("{step} failed, as the test asked; the job runs without it")) && said(&lines, "ended: exit status: 0"), "{step}: {lines:#?}");
    });
}

/// An x64 job by Rosetta on a small image with little Rosetta's steps change (no PHP, runc or twins; AppArmor's
/// abstractions, for its rule): its root made all the same, Rosetta registered again from it; each step only Rosetta has, failing in turn: said where
/// it is passed on, and the boot goes on without it.
#[test]
fn an_x64_jobs_steps_on_an_image_without_what_they_change_each_failing_is_said() {
    let (Some(_), Some(mke2fs), Some(rosetta)) = (kit(), mke2fs(), rosetta()) else { return };
    let tool = std::fs::read(&mke2fs).unwrap();
    // (With AppArmor's abstractions, or, `bare`, without: Rosetta's rule written only where they are.)
    let served_as = move |bare: bool| {
        let mut files: Vec<(&str, char, &[u8])> = vec![("etc/", 'd', b""), ("etc/passwd", 'f', b"root:x:0:0:root:/root:/bin/sh\n"), ("etc/group", 'f', b"root:x:0:\n"),
            ("sbin/", 'd', b""), ("sbin/tool", 'x', &tool), ("lib/", 'd', b""), ("lib/systemd/", 'd', b""), ("lib/systemd/systemd", 'x', &tool)];
        if !bare { files.extend([("etc/apparmor.d/", 'd', &b""[..]), ("etc/apparmor.d/abstractions/", 'd', &b""[..])]) }
        vec![("/1.tar.gz", layer(&files))]
    };
    let config = |at: SocketAddrV4| {
        let mut c = build(at, &["/1.tar.gz"]);
        c["root"] = serde_json::json!({ "base": "/dev/vda", "own": "/dev/vdb" });
        c["run"] = serde_json::json!(["/sbin/tool", "-V"]);
        c["boot"] = "systemd".into();
        c
    };
    let steps = |lines: &[String]| -> Vec<String> { mended(lines).lines().filter_map(|l| l.split_once("superci-init step ").map(|(_, s)| s.trim().to_string())).collect() };
    // (The program in systemd's place ending at once, the VM may start again: its console up to systemd's start.)
    let run = move |name: &str, env: Vec<String>, rosetta: Option<PathBuf>, bare: bool| -> Vec<String> {
        let dir = folder(name);
        let (kit, root) = (kit().unwrap(), disk_root(&dir, &mke2fs));
        let here = own_addresses().into_iter().find(|a| !a.is_loopback()).unwrap();
        let at = layers(here, served_as(bare));
        let network = Network::new(&dir, Settings { config: config(at).to_string().into_bytes(), own: vec![here], allow: vec![at], ..Settings::default() });
        let lines = network.boot_given(&kit, &dir, &root, &Given { disks: vec![(disk(&dir, "image.raw", 64), true), (disk(&dir, "own.raw", 64), true)], env, most_s: 30, bare: false, rosetta: rosetta.map(|r| (r, true)), vsock: None });
        network.stack.stop();
        let mended = mended(&lines);
        mended[..mended.find("systemd from here on").map_or(mended.len(), |n| n + 20)].lines().map(str::to_string).collect()
    };
    let plain = run("rosetta-none", vec!["SUPERCI_INIT_FAULTS=1".into()], None, false);
    let lines = run("rosetta-small", vec!["SUPERCI_INIT_FAULTS=1".into()], Some(rosetta.clone()), false);
    // (Without AppArmor's abstractions: no rule written, the root made all the same.)
    let bare = run("rosetta-bare", vec![], Some(rosetta.clone()), true);
    assert!(said(&bare, "rosetta in the root: registered") && said(&bare, "systemd from here on"), "{bare:#?}");
    assert!(said(&lines, "rosetta: registered") && said(&lines, "rosetta in the root: registered") && !said(&lines, "twins:") && said(&lines, "systemd from here on"), "{lines:#?}");
    // (Rosetta's own: the steps said with it and not without.)
    let (without, with) = (steps(&plain), steps(&lines));
    let mut own: Vec<String> = with.into_iter().filter(|s| !without.contains(s)).collect();
    assert!(own.len() >= 3, "{own:?}");
    // (Its share mounted in the root, and Rosetta registered from it, named here too: a step's line on the console may be one another line broke.)
    let source = include_str!("../src/main.rs");
    let in_root = source.lines().enumerate().find_map(|(n, l)| Some(format!("crates/vm-init/src/main.rs:{}:{}", n + 1, l.find("mount(\"rosetta\", \"/run/rosetta\"")? + 1))).unwrap();
    let kept = source.lines().enumerate().find_map(|(n, l)| Some(format!("crates/vm-init/src/main.rs:{}:{}", n + 1, l.find("crate::linux::kept(&entry)")? + 1))).unwrap();
    for step in [&in_root, &kept] { if !own.contains(step) { own.push(step.clone()) } }
    let run = std::sync::Arc::new(run);
    by_four(own, move |step| {
        let lines = run(&format!("rosetta-{}", step.replace(['/', ':'], "-")), vec![format!("SUPERCI_INIT_FAULT={step}")], Some(rosetta.clone()), false);
        // (Said where it is passed on; a mount left out by choice (`let _`) says nothing: the boot goes on all the same.)
        assert!(said(&lines, "systemd from here on") || said(&lines, &format!("{step} failed, as the test asked")), "{step}: {lines:#?}");
        // (Its share not in the root: Rosetta is not registered again from it.)
        assert!(step != in_root || !said(&lines, "rosetta in the root:"), "{step}: {lines:#?}");
        assert!(step != kept || said(&lines, "rosetta in the root: not registered: "), "{step}: {lines:#?}");
    });
}

/// The line where superci-init's handing over to systemd starts (`mod boot`): its steps are those after it.
fn handover_from() -> u32 {
    include_str!("../src/main.rs").lines().position(|l| l.starts_with("mod boot")).unwrap() as u32
}
