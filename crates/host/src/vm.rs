//! A VM on this computer (Linux with KVM): Cloud Hypervisor booting SuperCI's init from an initramfs, its disks
//! given, its network SuperCI's own (superci-net over vhost-user: the internet and nothing else), its console kept in
//! a file. What it needs is the kit: `cloud-hypervisor`, the kernel `vmlinux`, `superci-init` and `mke2fs` (static
//! Linux programs), in one folder (`--kit`, or `SUPERCI_HOST_KIT`).
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use superci_net::{pair, vhost, Settings, Stack};

const FILES: [&str; 4] = ["cloud-hypervisor", "vmlinux", "superci-init", "mke2fs"];

/// The kit's folder.
pub struct Kit(PathBuf);

impl Kit {
    /// The kit at `given`, else `SUPERCI_HOST_KIT`; why not, when it is not whole.
    pub fn find(given: Option<&str>) -> Result<Kit, String> {
        let dir = given.map(str::to_string).or_else(|| std::env::var("SUPERCI_HOST_KIT").ok()).filter(|d| !d.is_empty()).ok_or("no VM kit: set --kit or SUPERCI_HOST_KIT")?;
        let dir = PathBuf::from(dir);
        match FILES.iter().find(|f| !dir.join(f).is_file()) {
            Some(missing) => Err(format!("the VM kit at {} has no {missing}", dir.display())),
            None => Ok(Kit(dir)),
        }
    }

    /// The initramfs: `/init` (superci-init), `/mke2fs` and the folders the init mounts on, made once into `dir`.
    fn initrd(&self, dir: &Path) -> std::io::Result<PathBuf> {
        let at = dir.join("initrd");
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
        let (init, mke2fs) = (std::fs::read(self.0.join("superci-init"))?, std::fs::read(self.0.join("mke2fs"))?);
        let none = (0, 0);
        let mut out = [
            entry("dev", 0o40755, b"", none), entry("dev/console", 0o20600, b"", (5, 1)), entry("proc", 0o40755, b"", none), entry("sys", 0o40755, b"", none),
            entry("init", 0o100755, &init, none), entry("mke2fs", 0o100755, &mke2fs, none), entry("TRAILER!!!", 0, b"", none),
        ].concat();
        out.resize(out.len().next_multiple_of(512), 0);
        std::fs::File::create(&at)?.write_all(&out)?;
        Ok(at)
    }
}

/// A VM to run: its size, disks (a file each, read-only or not), what its init reads at the metadata address, the
/// ports of that address forwarded to this computer, its folder (sockets, console), and how long it may run.
pub struct Boot { pub cpus: u32, pub memory_mb: u64, pub disks: Vec<(PathBuf, bool)>, pub config: Vec<u8>, pub forward: Vec<(u16, SocketAddr)>, pub dir: PathBuf, pub most: Duration }

/// How a VM ended: Cloud Hypervisor's exit, whether it ran past its time (then ended), and what its console said.
pub struct Ended { pub status: String, pub over: bool, pub console: String }

/// Runs a VM until it powers off (or its time is up).
pub fn run(kit: &Kit, boot: Boot) -> Result<Ended, String> {
    std::fs::create_dir_all(&boot.dir).map_err(|e| e.to_string())?;
    let initrd = kit.initrd(&boot.dir).map_err(|e| format!("its initramfs: {e}"))?;
    let console = boot.dir.join("console.log");
    let (vm_end, stack_end) = pair().map_err(|e| e.to_string())?;
    let stack = Stack::start(stack_end, Settings { forward: boot.forward.clone(), ..Settings::new(boot.config.clone()) });
    let socket = boot.dir.join("net.sock");
    let served = vhost::serve(&socket, vm_end).map_err(|e| format!("its network: {e}"))?;
    let disks: Vec<String> = boot.disks.iter().map(|(p, ro)| format!("path={}{}", p.display(), if *ro { ",readonly=on" } else { "" })).collect();
    let mut ch = Command::new(kit.0.join("cloud-hypervisor"));
    ch.args(["--kernel", &kit.0.join("vmlinux").to_string_lossy(), "--initramfs", &initrd.to_string_lossy(), "--cmdline", "console=ttyS0 quiet panic=-1"])
        .args(["--cpus", &format!("boot={}", boot.cpus), "--memory", &format!("size={}M,shared=on", boot.memory_mb)])
        .args(["--net", &format!("vhost_user=true,socket={},num_queues=2,queue_size=256", socket.display())])
        .args(["--serial", &format!("file={}", console.display()), "--console", "off"]);
    if !disks.is_empty() { ch.arg("--disk").args(&disks); }
    let mut child = ch.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cloud-hypervisor: {e}"))?;
    let started = Instant::now();
    let over = loop {
        if child.try_wait().map_or(true, |s| s.is_some()) { break false }
        if started.elapsed() >= boot.most { let _ = child.kill(); break true }
        std::thread::sleep(Duration::from_millis(100));
    };
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = served.join();
    stack.stop();
    let _ = std::fs::remove_file(&socket);
    let status = match out.status.success() { true => "ended".to_string(), false => format!("{} ({})", out.status, String::from_utf8_lossy(&out.stderr).trim()) };
    Ok(Ended { status, over, console: std::fs::read_to_string(&console).unwrap_or_default() })
}
