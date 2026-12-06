//! A real VM on a job's network (Linux with KVM): Cloud Hypervisor booting SuperCI's init and a test job, its network
//! device served by superci-net over vhost-user. Needs `SUPERCI_VM_KIT` (a folder with `cloud-hypervisor` and
//! `vmlinux`, set up by CI's vm-kit step) and `./build.sh`'s `superci-init` and `superci-vm-check` (x86_64, musl).
#![cfg(target_os = "linux")]
use std::io::{BufRead, BufReader};
use std::net::{IpAddr, SocketAddr, SocketAddrV4, TcpListener, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use superci_net::{own_addresses, pair, vhost, Settings, Stack};

/// What the test needs, or none (then the test is skipped, unless this run skips nothing).
fn kit() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let root = std::env::var("SUPERCI_BUILT").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    let built = root.join("target/x86_64-unknown-linux-musl/release");
    let kit = std::env::var("SUPERCI_VM_KIT").ok().map(PathBuf::from).filter(|k| k.join("cloud-hypervisor").exists() && built.join("superci-init").exists());
    if kit.is_none() && std::env::var_os("SUPERCI_NO_SKIPS").is_some() { panic!("the VM kit (SUPERCI_VM_KIT) or ./build.sh's superci-init is not here, and this run skips nothing") }
    kit.map(|k| (k, built.join("superci-init"), built.join("superci-vm-check")))
}

/// A newc initrd: `/init`, `/check` and the folders the init mounts on.
fn initrd(init: &Path, check: &Path) -> Vec<u8> {
    let mut ino = 100;
    let mut entry = |name: &str, mode: u32, data: &[u8], rdev: (u32, u32)| {
        ino += 1;
        let n = [name.as_bytes(), &[0]].concat();
        let fields = [ino, mode, 0, 0, 1, 0, data.len() as u32, 0, 0, rdev.0, rdev.1, n.len() as u32, 0];
        let mut b = [b"070701".to_vec(), fields.iter().flat_map(|v| format!("{v:08X}").into_bytes()).collect(), n].concat();
        b.resize(b.len().next_multiple_of(4), 0);
        b.extend_from_slice(data);
        b.resize(b.len().next_multiple_of(4), 0);
        b
    };
    let read = |p: &Path| std::fs::read(p).unwrap();
    let none = (0, 0);
    let mut out = [
        entry("dev", 0o40755, b"", none), entry("dev/console", 0o20600, b"", (5, 1)), entry("proc", 0o40755, b"", none), entry("sys", 0o40755, b"", none),
        entry("init", 0o100755, &read(init), none), entry("check", 0o100755, &read(check), none), entry("TRAILER!!!", 0, b"", none),
    ].concat();
    out.resize(out.len().next_multiple_of(512), 0);
    out
}

#[test]
fn a_vm_on_cloud_hypervisor_gets_its_config_the_internet_and_nothing_else_through_vhost_user() {
    let Some((kit, init, check)) = kit() else { return };
    let dir = tempfile_dir();
    std::fs::write(dir.join("initrd"), initrd(&init, &check)).unwrap();

    // The computer's address, a server on it the job is let through to (64 MB), and a resolver.
    let here = own_addresses().into_iter().find(|a| !a.is_loopback()).expect("an address besides loopback");
    let server = TcpListener::bind((IpAddr::V4(here), 0)).unwrap();
    let SocketAddr::V4(server_at) = server.local_addr().unwrap() else { unreachable!() };
    std::thread::spawn(move || for c in server.incoming().flatten() {
        let mut c = c;
        let b = vec![7u8; 1 << 20];
        for _ in 0..64 { if std::io::Write::write_all(&mut c, &b).is_err() { break } }
    });
    let resolver = UdpSocket::bind("127.0.0.1:0").unwrap();
    let resolver_at = resolver.local_addr().unwrap();
    std::thread::spawn(move || {
        let mut b = [0; 512];
        while let Ok((n, from)) = resolver.recv_from(&mut b) { let _ = resolver.send_to(&[b"answer to ", &b[..n]].concat(), from); }
    });
    let config = serde_json::json!({ "run": ["/check", server_at.to_string()] }).to_string().into_bytes();
    let settings = Settings { config, resolvers: vec![resolver_at], own: vec![here], allow: vec![server_at] };

    let (vm_end, stack_end) = pair().unwrap();
    let stack = Stack::start(stack_end, settings);
    let socket = dir.join("net.sock");
    let served = vhost::serve(&socket, vm_end).unwrap();
    let start = Instant::now();
    let mut ch = Command::new(kit.join("cloud-hypervisor"))
        .args(["--kernel", &kit.join("vmlinux").to_string_lossy(), "--initramfs", &dir.join("initrd").to_string_lossy()])
        .args(["--cmdline", "console=ttyS0 quiet panic=-1", "--cpus", "boot=2", "--memory", "size=512M,shared=on"])
        .args(["--net", &format!("vhost_user=true,socket={},num_queues=2,queue_size=256", socket.display()), "--serial", "tty", "--console", "off"])
        .stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    // (Ended at a minute whatever it does.)
    let pid = ch.id() as i32;
    let watch = std::thread::spawn(move || { let t = Instant::now(); while t.elapsed() < Duration::from_secs(60) { std::thread::sleep(Duration::from_millis(100)); if unsafe { libc::kill(pid, 0) } != 0 { return } } unsafe { libc::kill(pid, libc::SIGKILL) }; });
    let lines: Vec<String> = BufReader::new(ch.stdout.take().unwrap()).lines().map_while(Result::ok).inspect(|l| eprintln!("vm: {l}")).collect();
    let status = ch.wait().unwrap();
    watch.join().unwrap();
    eprintln!("cloud-hypervisor ended {status} after {:.2} s", start.elapsed().as_secs_f64());
    served.join().unwrap();
    stack.stop();

    let said = |what: &str| lines.iter().any(|l| l.contains(what));
    assert!(said("network: 10.0.2.15/24 through 10.0.2.2"), "{lines:#?}");
    assert!(said("running /check"));
    assert!(said("check: config again: HTTP/1.1 410 Gone"));
    assert!(said("check: 192.168.1.1:80 refused") && said("check: 10.255.0.1:80 refused"));
    assert!(said(&format!("check: {} refused", SocketAddrV4::new(here, server_at.port() ^ 1))));
    assert!(said("check: dns: answer to superci.dev from 10.0.2.2:53"));
    assert!(said("check: download 64 MB"));
    assert!(said("ended: exit status: 0") && said("power off"));
    assert!(start.elapsed() < Duration::from_secs(60));
}

#[test]
fn a_socket_where_none_can_be_is_said() {
    let (vm_end, _stack_end) = pair().unwrap();
    assert!(vhost::serve(Path::new("/nonexistent/folder/net.sock"), vm_end).is_err());
}

fn tempfile_dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("superci-vm-{}-{}", std::process::id(), Instant::now().elapsed().as_nanos()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
