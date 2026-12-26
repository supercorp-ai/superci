//! A Linux VM on this computer: SuperCI's init booted from an initramfs, its disks given, its network SuperCI's own
//! (superci-net: the internet and nothing else), its console kept in a file. On Linux with KVM, Cloud Hypervisor runs
//! it (its network device over vhost-user); on a Mac, Apple's Virtualization framework, in this process (its network
//! device a socket pair). What it needs is the kit, in one folder (`--kit`, or `SUPERCI_HOST_KIT`): `superci-init` and
//! `mke2fs` (static Linux programs), and on Linux `cloud-hypervisor`; and its kernel, GitHub's own, kept beside the
//! image's disk it boots (`kernel`).
use crate::faults::Step;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(target_os = "linux")]
const FILES: [&str; 3] = ["cloud-hypervisor", "superci-init", "mke2fs"];
#[cfg(windows)]
const FILES: [&str; 3] = ["openvmm.exe", "superci-init", "mke2fs"];
#[cfg(not(any(target_os = "linux", windows)))]
const FILES: [&str; 2] = ["superci-init", "mke2fs"];

/// The kit's folder.
pub struct Kit(PathBuf);

/// What this program carries for a job's VM: the VM's first program, mke2fs and its licenses (empty in a build made
/// without them: then what makes them is said).
const PROGRAMS: &str = "VM programs (./build.sh makes them)";
#[cfg(not(windows))]
const CARRIED: &[(&str, &[u8], &str)] = &[("superci-init", include_bytes!(env!("VM_INIT")), PROGRAMS), ("mke2fs", include_bytes!(env!("VM_MKE2FS")), PROGRAMS), ("mke2fs.LICENSES", include_bytes!(env!("VM_MKE2FS_LICENSES")), PROGRAMS)];
/// (On Windows OpenVMM too, which runs its VMs on the Windows Hypervisor Platform.)
#[cfg(windows)]
const CARRIED: &[(&str, &[u8], &str)] = &[("openvmm.exe", include_bytes!(env!("VM_OPENVMM")), "OpenVMM (the publish workflow builds it)"), ("superci-init", include_bytes!(env!("VM_INIT")), PROGRAMS), ("mke2fs", include_bytes!(env!("VM_MKE2FS")), PROGRAMS), ("mke2fs.LICENSES", include_bytes!(env!("VM_MKE2FS_LICENSES")), PROGRAMS)];

/// What a kit gets from where it is published, each pinned by its SHA-256: Cloud Hypervisor 55.0 (static). (A Mac's
/// framework is the Mac's own.)
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const FETCHED: &[(&str, &str, &str)] = &[
    ("cloud-hypervisor", "https://github.com/cloud-hypervisor/cloud-hypervisor/releases/download/v55.0/cloud-hypervisor-static", "ce7133bf535ed5a4e2a63ea1f26025445a5b1241f73ddfb81ff2fbcb2e803a59"),
];
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const FETCHED: &[(&str, &str, &str)] = &[
    ("cloud-hypervisor", "https://github.com/cloud-hypervisor/cloud-hypervisor/releases/download/v55.0/cloud-hypervisor-static-aarch64", "446de7552dacc83bc86d1137e7ffa7c2d204cdda4850eac4f2d2666d63c0f697"),
];
#[cfg(not(target_os = "linux"))]
const FETCHED: &[(&str, &str, &str)] = &[];

/// What a kit is made of: what this program carries (a debug build may be given a folder of others instead, for its
/// tests: `SUPERCI_HOST_CARRIED`, a file missing there carried empty), and what it fetches (`SUPERCI_HOST_FETCHED`:
/// lines of `name url sha256`).
#[allow(clippy::type_complexity)]
fn parts() -> (Vec<(&'static str, std::borrow::Cow<'static, [u8]>, &'static str)>, Vec<(String, String, String)>) {
    let carried: Vec<_> = CARRIED.iter().map(|&(n, b, w)| (n, std::borrow::Cow::Borrowed(b), w)).collect();
    let fetched: Vec<_> = FETCHED.iter().map(|&(n, u, s)| (n.to_string(), u.to_string(), s.to_string())).collect();
    #[cfg(debug_assertions)]
    let carried = match std::env::var_os("SUPERCI_HOST_CARRIED") {
        Some(dir) => carried.into_iter().map(|(n, _, w)| (n, std::fs::read(Path::new(&dir).join(n)).unwrap_or_default().into(), w)).collect(),
        None => carried,
    };
    #[cfg(debug_assertions)]
    let fetched = match std::env::var("SUPERCI_HOST_FETCHED") {
        Ok(said) => said.lines().map(|l| { let mut w = l.split_whitespace().map(str::to_string); (w.next().unwrap_or_default(), w.next().unwrap_or_default(), w.next().unwrap_or_default()) }).collect(),
        Err(_) => fetched,
    };
    (carried, fetched)
}

/// `p` made one that runs.
#[track_caller]
fn executable(p: &Path) -> Result<(), String> { crate::os::executable(p).step().map_err(|e| e.to_string()) }

impl Kit {
    /// The folder of this version's kit in a computer's folder (its own per version: a job keeps the kit it started
    /// with while a newer version runs).
    pub fn dir(folder: &Path) -> PathBuf { folder.join("kit").join(env!("CARGO_PKG_VERSION")) }

    /// This version's kit, made in `dir` where it is not yet: what this program carries written out, the rest fetched
    /// and checked by its SHA-256.
    pub fn make(dir: &Path) -> Result<Kit, String> {
        use sha2::{Digest, Sha256};
        std::fs::create_dir_all(dir).step().map_err(|e| format!("{}: {e}", dir.display()))?;
        let (carried, fetched) = parts();
        carried.iter().try_for_each(|(name, bytes, what)| {
            if bytes.is_empty() { return Err(format!("this build of superci-host carries no {what}")) }
            let at = dir.join(name);
            if std::fs::read(&at).ok().as_deref() != Some(&**bytes) { std::fs::write(&at, bytes).step().map_err(|e| e.to_string())?; executable(&at)?; }
            Ok(())
        })?;
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(300))).build().into();
        fetched.iter().try_for_each(|(name, url, sha)| {
            let at = dir.join(name);
            let sum = |p: &Path| std::fs::read(p).map(|b| format!("{:x}", Sha256::digest(&b))).unwrap_or_default();
            if sum(&at) == *sha { return Ok(()) }
            let part = at.with_extension("part");
            let mut body = agent.get(url).call().step().map_err(|e| format!("{url}: {e}"))?;
            let mut out = std::fs::File::create(&part).step().map_err(|e| e.to_string())?;
            std::io::copy(&mut body.body_mut().with_config().limit(1 << 30).reader(), &mut out).step().map_err(|e| format!("{url}: {e}"))?;
            if sum(&part) != *sha { let _ = std::fs::remove_file(&part); return Err(format!("{url} is not the one pinned")) }
            std::fs::rename(&part, &at).step().map_err(|e| e.to_string())?;
            executable(&at)
        })?;
        Kit::find(Some(&dir.to_string_lossy()))
    }

    /// The kit at `given`, else `SUPERCI_HOST_KIT`; why not, when it is not whole.
    pub fn find(given: Option<&str>) -> Result<Kit, String> {
        // (None is needed where a test's program stands in for the VMs: see `stood_in`.)
        #[cfg(debug_assertions)]
        if std::env::var_os("SUPERCI_HOST_BOOT").is_some() { return Ok(Kit(PathBuf::new())) }
        let dir = given.map(str::to_string).or_else(|| std::env::var("SUPERCI_HOST_KIT").ok()).filter(|d| !d.is_empty()).ok_or("no VM kit: set --kit or SUPERCI_HOST_KIT")?;
        let dir = PathBuf::from(dir);
        match FILES.iter().find(|f| !dir.join(f).is_file()) {
            Some(missing) => Err(format!("the VM kit at {} has no {missing}", dir.display())),
            None => Ok(Kit(dir)),
        }
    }

    /// The initramfs: `/init` (superci-init), `/mke2fs`, the folders the init mounts on, and the modules it loads first
    /// (`/modules`, the kernel's: `kernel`'s `modules/`), made once into `dir`.
    fn initrd(&self, dir: &Path, kernel: &Path) -> std::io::Result<PathBuf> {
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
        let (init, mke2fs) = (std::fs::read(self.0.join("superci-init")).step()?, std::fs::read(self.0.join("mke2fs")).step()?);
        let none = (0, 0);
        // (Its modules alone: not the record of which were taken.)
        let mut modules: Vec<(String, Vec<u8>)> = std::fs::read_dir(kernel.join("modules")).step()?.flatten().filter(|m| m.file_name().to_string_lossy().ends_with(".ko.zst"))
            .map(|m| Ok((format!("modules/{}", m.file_name().to_string_lossy()), std::fs::read(m.path()).step()?))).collect::<std::io::Result<_>>()?;
        modules.sort();
        // (And those its network is carried by, where its computer gives no network device (Windows): under `link/`.)
        let mut link: Vec<(String, Vec<u8>)> = std::fs::read_dir(kernel.join("modules").join("link")).into_iter().flatten().flatten().filter(|m| m.file_name().to_string_lossy().ends_with(".ko.zst"))
            .map(|m| Ok((format!("modules/link/{}", m.file_name().to_string_lossy()), std::fs::read(m.path()).step()?))).collect::<std::io::Result<_>>()?;
        link.sort();
        let mut out = [
            entry("dev", 0o40755, b"", none), entry("dev/console", 0o20600, b"", (5, 1)), entry("proc", 0o40755, b"", none), entry("sys", 0o40755, b"", none),
            entry("init", 0o100755, &init, none), entry("mke2fs", 0o100755, &mke2fs, none), entry("modules", 0o40755, b"", none),
        ].concat();
        out.extend(modules.iter().flat_map(|(name, m)| entry(name, 0o100644, m, none)));
        if !link.is_empty() { out.extend(entry("modules/link", 0o40755, b"", none)) }
        out.extend(link.iter().flat_map(|(name, m)| entry(name, 0o100644, m, none)));
        out.extend(entry("TRAILER!!!", 0, b"", none));
        out.resize(out.len().next_multiple_of(512), 0);
        std::fs::File::create(&at).step()?.write_all(&out).step()?;
        Ok(at)
    }
}

/// A VM to run: its size, its kernel (the folder `kernel::unpack` keeps), disks (a file each, read-only or not), what
/// its init reads at the metadata address, the ports of that address forwarded to this computer, its folder (sockets,
/// console), and how long it may run.
pub struct Boot { pub cpus: u32, pub memory_mb: u64, pub kernel: PathBuf, pub disks: Vec<(PathBuf, bool)>, pub config: Vec<u8>, pub forward: Vec<(u16, SocketAddr)>, pub dir: PathBuf, pub most: Duration,
    /// x64 programs run by Rosetta (a Mac's x64 jobs): its share given to the VM, tag `rosetta`.
    pub rosetta: bool }

/// How much of its memory a VM keeps (MB), from what its job uses now (its init says it each second): that, half
/// again and 2 GB more besides, at most all it was given. It grows back at once; it gives memory back 1 GB a second at
/// most, so a job between two steps keeps its file cache a while. (Where a computer can take memory back: a Mac's
/// balloon. The job still sees all it was given.)
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn kept_mb(used_mb: u64, kept_now_mb: u64, given_mb: u64) -> u64 {
    let want = used_mb.saturating_add(used_mb / 2).saturating_add(2048).min(given_mb);
    if want >= kept_now_mb { want } else { kept_now_mb.saturating_sub(1024).max(want) }
}

/// The file in a VM's folder that says how much of its memory it keeps now (MB), for the computer's room.
pub const KEPT_FILE: &str = "memory_mb";
/// The file in a VM's folder that says the most of its memory its job has used (MB), for the job's record.
pub const PEAK_FILE: &str = "peak_mb";

#[test]
fn a_vm_keeps_what_its_job_uses_and_headroom_growing_at_once_and_shrinking_slowly() {
    assert_eq!(kept_mb(1000, 16384, 16384), 15360, "shrinking: 1 GB a second");
    assert_eq!(kept_mb(1000, 4000, 16384), 3548, "down to what it uses, half again and 2 GB");
    assert_eq!(kept_mb(9000, 4000, 16384), 15548, "growing at once");
    assert_eq!(kept_mb(12000, 4000, 16384), 16384, "never more than it was given");
}

/// How a VM ended: Cloud Hypervisor's exit, whether it ran past its time (then ended), and what its console said.
pub struct Ended { pub status: String, pub over: bool, pub console: String }

/// Runs a VM until it powers off (or its time is up).
pub fn run(kit: &Kit, boot: Boot) -> Result<Ended, String> {
    if let Some(ended) = stood_in(&boot.dir, &boot.config, &boot.disks.iter().map(|d| d.0.as_path()).collect::<Vec<_>>(), &boot.forward, boot.most, boot.rosetta) { return ended }
    boots(kit, boot)
}

/// A program standing in for VMs (`SUPERCI_HOST_BOOT`, in a debug build: a test's), of any system: run with the VM's
/// folder, where `given.json` has what the VM would be given (`given`: what it reads at the metadata address; `disks`;
/// `forward`: that address's ports, and where each goes). What it writes is its console; its end, the VM's.
#[cfg(debug_assertions)]
pub fn stood_in(dir: &Path, given: &[u8], disks: &[&Path], forward: &[(u16, SocketAddr)], most: Duration, rosetta: bool) -> Option<Result<Ended, String>> {
    let program = std::env::var_os("SUPERCI_HOST_BOOT").filter(|p| !p.is_empty())?;
    let forward: serde_json::Map<String, serde_json::Value> = forward.iter().map(|(p, at)| (p.to_string(), at.to_string().into())).collect();
    let given = serde_json::json!({ "given": String::from_utf8_lossy(given), "disks": disks, "forward": forward, "rosetta": rosetta });
    let console = dir.join("console.log");
    Some((|| {
        let said = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(dir.join("given.json"), given.to_string())).and_then(|()| std::fs::File::create(&console)).step()?;
        let mut child = std::process::Command::new(program).arg(dir).stdout(said).spawn()?;
        let began = std::time::Instant::now();
        let over = loop {
            if child.try_wait().is_ok_and(|e| e.is_some()) { break false }
            if began.elapsed() >= most { let _ = child.kill(); break true }
            std::thread::sleep(Duration::from_millis(20));
        };
        let end = child.wait().step()?;
        Ok(Ended { status: if end.success() { "ended".into() } else { end.to_string() }, over, console: std::fs::read_to_string(&console).unwrap_or_default() })
    })().map_err(|e: std::io::Error| e.to_string()))
}
#[cfg(not(debug_assertions))]
pub fn stood_in(_: &Path, _: &[u8], _: &[&Path], _: &[(u16, SocketAddr)], _: Duration, _: bool) -> Option<Result<Ended, String>> { None }

/// A folder standing in for a Mac's Rosetta (`rosetta`, and the `virtiofsd` that shares it), in a debug build
/// `SUPERCI_HOST_ROSETTA`: a test's x64 computer taken for a Mac with Apple silicon runs its x64 jobs' VMs with it.
#[cfg(all(target_os = "linux", debug_assertions))]
fn rosetta_stand_in() -> Option<PathBuf> { std::env::var_os("SUPERCI_HOST_ROSETTA").map(PathBuf::from).filter(|d| d.join("rosetta").is_file()) }
#[cfg(all(target_os = "linux", not(debug_assertions)))]
fn rosetta_stand_in() -> Option<PathBuf> { None }

#[cfg(target_os = "linux")]
fn boots(kit: &Kit, boot: Boot) -> Result<Ended, String> {
    use std::os::unix::fs::DirBuilderExt;
    use std::process::{Command, Stdio};
    use std::time::Instant;
    use superci_net::{pair, vhost, Settings, Stack};
    // (x64 jobs by Rosetta are a Mac's: a Linux computer runs its own architecture's. A test's stand-in for it aside.)
    let rosetta = match boot.rosetta { false => None, true => Some(rosetta_stand_in().ok_or("Rosetta runs on a Mac only")?) };
    std::fs::create_dir_all(&boot.dir).step().map_err(|e| e.to_string())?;
    let initrd = kit.initrd(&boot.dir, &boot.kernel).step().map_err(|e| format!("its initramfs: {e}"))?;
    let console = boot.dir.join("console.log");
    let (vm_end, stack_end) = pair().step().map_err(|e| e.to_string())?;
    let stack = Stack::start(stack_end, Settings { forward: boot.forward.clone(), ..Settings::new(boot.config.clone()) });
    // (A socket's path is 107 bytes at most: in a folder of its own under /tmp, only this user's.)
    let private = std::env::temp_dir().join(format!("superci-vm-{}", random_hex()));
    std::fs::DirBuilder::new().mode(0o700).create(&private).step().map_err(|e| format!("{}: {e}", private.display()))?;
    let socket = private.join("net.sock");
    let served = vhost::serve(&socket, vm_end).map_err(|e| format!("its network: {e}"));
    let served = match served { Ok(s) => s, Err(e) => { let _ = std::fs::remove_dir_all(&private); return Err(e) } };
    // (The stand-in's folder shared as a Mac shares Rosetta's: by virtiofs, tag `rosetta`, its server beside the VM.)
    let fs = private.join("fs.sock");
    let mut virtiofsd = match &rosetta {
        None => None,
        Some(dir) => {
            let d = Command::new(dir.join("virtiofsd")).arg(format!("--socket-path={}", fs.display())).arg(format!("--shared-dir={}", dir.display()))
                .args(["--sandbox=none", "--cache=never", "--rlimit-nofile=0"]).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().step().map_err(|e| format!("virtiofsd: {e}"));
            let mut d = match d { Ok(d) => d, Err(e) => { let _ = std::fs::remove_dir_all(&private); return Err(e) } };
            // (Its socket there before the VM asks for it: once it says it waits on it. What it says read to its end, so
            // it never fills the pipe.)
            let (tx, rx) = std::sync::mpsc::channel();
            let said = std::io::BufRead::lines(std::io::BufReader::new(d.stderr.take().expect("piped")));
            std::thread::spawn(move || said.map_while(Result::ok).for_each(|l| { let _ = tx.send(l); }));
            let _ = rx.iter().find(|l| l.contains("Waiting for vhost-user socket"));
            Some(d)
        }
    };
    let disks: Vec<String> = boot.disks.iter().map(|(p, ro)| format!("path={},image_type=raw{}", p.display(), if *ro { ",readonly=on" } else { "" })).collect();
    let mut ch = Command::new(kit.0.join("cloud-hypervisor"));
    // (KVM in the VM too, where this computer's KVM lets VMs have their own: as GitHub's runners have it.)
    let nested = if nested_kvm() { ",nested=on" } else { "" };
    ch.args(["--kernel", &boot.kernel.join("vmlinuz").to_string_lossy(), "--initramfs", &initrd.to_string_lossy(), "--cmdline", "console=ttyS0 quiet panic=-1"])
        .args(["--cpus", &format!("boot={}{nested}", boot.cpus), "--memory", &format!("size={}M,shared=on", boot.memory_mb)])
        .args(["--net", &format!("vhost_user=true,socket={},num_queues=2,queue_size=256", socket.display())])
        .args(["--serial", &format!("file={}", console.display()), "--console", "off"]);
    ch.arg("--disk").args(&disks);
    if virtiofsd.is_some() { ch.args(["--fs", &format!("tag=rosetta,socket={}", fs.display())]); }
    // (What it says, in a file: a pipe read only at its end could fill and stop it.)
    let said = boot.dir.join("cloud-hypervisor.log");
    let log = std::fs::File::create(&said).step().map_err(|e| e.to_string())?;
    // (Its input the job's process's: a job's lock, held while its VM runs too; see `Vms::job_process`.)
    let mut child = ch.stdin(Stdio::inherit()).stdout(Stdio::null()).stderr(log).spawn().step().map_err(|e| format!("cloud-hypervisor: {e}"))?;
    let started = Instant::now();
    let over = loop {
        if child.try_wait().map_or(true, |s| s.is_some()) { break false }
        if started.elapsed() >= boot.most { let _ = child.kill(); break true }
        std::thread::sleep(Duration::from_millis(100));
    };
    let out = child.wait().step().map_err(|e| e.to_string())?;
    // (Its network's thread ends once the VM let go of it; a VM that never took it leaves it waiting, for this
    // process's end.)
    if served.is_finished() { let _ = served.join(); }
    if let Some(d) = &mut virtiofsd { let _ = d.kill(); let _ = d.wait(); }
    stack.stop();
    let _ = std::fs::remove_dir_all(&private);
    let status = match out.success() { true => "ended".to_string(), false => format!("{out} ({})", std::fs::read_to_string(&said).unwrap_or_default().trim()) };
    Ok(Ended { status, over, console: std::fs::read_to_string(&console).unwrap_or_default() })
}

/// Runs a VM until it powers off (or its time is up), on this thread, which must be the program's first: the
/// framework's VMs are run by the main run loop. (The program is signed with the virtualization entitlement.)
#[cfg(target_os = "macos")]
fn boots(kit: &Kit, boot: Boot) -> Result<Ended, String> {
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2_foundation::{NSArray, NSDate, NSError, NSFileHandle, NSRunLoop, NSString, NSURL};
    use objc2_virtualization::*;
    use std::os::fd::AsRawFd;
    use std::time::Instant;
    use superci_net::{pair, Settings, Stack};
    std::fs::create_dir_all(&boot.dir).step().map_err(|e| e.to_string())?;
    let initrd = kit.initrd(&boot.dir, &boot.kernel).step().map_err(|e| format!("its initramfs: {e}"))?;
    let console = boot.dir.join("console.log");
    let out = std::fs::File::create(&console).step().map_err(|e| e.to_string())?;
    let (vm_end, stack_end) = pair().step().map_err(|e| e.to_string())?;
    let stack = Stack::start(stack_end, Settings { forward: boot.forward.clone(), ..Settings::new(boot.config.clone()) });
    let url = |p: &Path| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
    let failed: std::rc::Rc<std::cell::RefCell<Option<String>>> = Default::default();
    let (over, state) = unsafe {
        let loader = VZLinuxBootLoader::initWithKernelURL(VZLinuxBootLoader::alloc(), &url(&boot.kernel.join("vmlinuz")));
        loader.setInitialRamdiskURL(Some(&url(&initrd)));
        loader.setCommandLine(&NSString::from_str("console=hvc0 quiet panic=-1"));
        let config = VZVirtualMachineConfiguration::new();
        config.setBootLoader(Some(&loader));
        config.setCPUCount(boot.cpus as usize);
        config.setMemorySize(boot.memory_mb << 20);
        // (KVM in the VM too, where this Mac lets its VMs have their own (M3 and later): as GitHub's runners have it.)
        if VZGenericPlatformConfiguration::isNestedVirtualizationSupported() {
            let platform = VZGenericPlatformConfiguration::new();
            platform.setNestedVirtualizationEnabled(true);
            config.setPlatform(&platform);
        }
        let serial = VZVirtioConsoleDeviceSerialPortConfiguration::new();
        let write = NSFileHandle::initWithFileDescriptor_closeOnDealloc(NSFileHandle::alloc(), out.as_raw_fd(), false);
        serial.setAttachment(Some(&VZFileHandleSerialPortAttachment::initWithFileHandleForReading_fileHandleForWriting(VZFileHandleSerialPortAttachment::alloc(), None, Some(&write))));
        // (A second console: what its init says the job uses of its memory, a line a second; and a balloon, to take
        // back what it does not.)
        let (memory_read, memory_write) = std::io::pipe().step().map_err(|e| e.to_string())?;
        let used = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let said = used.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(memory_read).lines().map_while(Result::ok) {
                if let Ok(mb) = line.trim().parse::<u64>() { said.store(mb.max(1), std::sync::atomic::Ordering::Relaxed) }
            }
        });
        let reports = VZVirtioConsoleDeviceSerialPortConfiguration::new();
        let write_memory = NSFileHandle::initWithFileDescriptor_closeOnDealloc(NSFileHandle::alloc(), memory_write.as_raw_fd(), false);
        reports.setAttachment(Some(&VZFileHandleSerialPortAttachment::initWithFileHandleForReading_fileHandleForWriting(VZFileHandleSerialPortAttachment::alloc(), None, Some(&write_memory))));
        config.setSerialPorts(&NSArray::from_slice(&[&**serial, &**reports]));
        let balloon = VZVirtioTraditionalMemoryBalloonDeviceConfiguration::new();
        config.setMemoryBalloonDevices(&NSArray::from_slice(&[&**balloon]));
        let nic = VZVirtioNetworkDeviceConfiguration::new();
        let link = NSFileHandle::initWithFileDescriptor_closeOnDealloc(NSFileHandle::alloc(), vm_end.as_raw_fd(), false);
        nic.setAttachment(Some(&VZFileHandleNetworkDeviceAttachment::initWithFileHandle(VZFileHandleNetworkDeviceAttachment::alloc(), &link)));
        nic.setMACAddress(&VZMACAddress::randomLocallyAdministeredAddress());
        config.setNetworkDevices(&NSArray::from_slice(&[&**nic]));
        config.setEntropyDevices(&NSArray::from_slice(&[&**VZVirtioEntropyDeviceConfiguration::new()]));
        let mut disks = vec![];
        for (path, read_only) in &boot.disks {
            // (Cached, not the framework's own choice: with that, a Linux job read a block of its image disk now and
            // then as other than it is (ext4: "iget: checksum invalid" on a file whole on the disk; the build or apt
            // that read it failed). Lima and UTM chose the same against the same corruption. Written through as before.)
            let a = VZDiskImageStorageDeviceAttachment::initWithURL_readOnly_cachingMode_synchronizationMode_error(VZDiskImageStorageDeviceAttachment::alloc(), &url(path), *read_only, VZDiskImageCachingMode::Cached, VZDiskImageSynchronizationMode::Full).map_err(|e| format!("{}: {}", path.display(), e.localizedDescription())).step()?;
            disks.push(VZVirtioBlockDeviceConfiguration::initWithAttachment(VZVirtioBlockDeviceConfiguration::alloc(), &a));
        }
        let disks: Vec<&VZStorageDeviceConfiguration> = disks.iter().map(|d| &***d).collect();
        config.setStorageDevices(&NSArray::from_slice(&disks));
        // (Rosetta's share, for an x64 job's programs: superci-init registers it for them.)
        if boot.rosetta {
            let share = VZLinuxRosettaDirectoryShare::initWithError(VZLinuxRosettaDirectoryShare::alloc()).map_err(|e| format!("Rosetta: {}", e.localizedDescription())).step()?;
            let fs = VZVirtioFileSystemDeviceConfiguration::initWithTag(VZVirtioFileSystemDeviceConfiguration::alloc(), &NSString::from_str("rosetta"));
            fs.setShare(Some(&share));
            config.setDirectorySharingDevices(&NSArray::from_slice(&[&**fs]));
        }
        config.validateWithError().map_err(|e| format!("its configuration: {}", e.localizedDescription())).step()?;
        let vm: Retained<VZVirtualMachine> = VZVirtualMachine::initWithConfiguration(VZVirtualMachine::alloc(), &config);
        // (Stopped until its start completes: only then is a stop its end.)
        let (said, begun) = (failed.clone(), std::rc::Rc::new(std::cell::Cell::new(false)));
        let began = begun.clone();
        vm.startWithCompletionHandler(&block2::RcBlock::new(move |e: *mut NSError| { began.set(true); if let Some(e) = e.as_ref() { *said.borrow_mut() = Some(e.localizedDescription().to_string()) } }));
        let started = Instant::now();
        let mut over = false;
        let (mut kept, mut sized, mut peak) = (boot.memory_mb, Instant::now(), 0);
        let (kept_file, peak_file) = (boot.dir.join(KEPT_FILE), boot.dir.join(PEAK_FILE));
        loop {
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.1));
            let state = vm.state();
            // (Each second while it runs, once its init has said what the job uses: as much memory as that needs.)
            let in_use = used.load(std::sync::atomic::Ordering::Relaxed);
            if state == VZVirtualMachineState::Running && in_use > 0 && sized.elapsed() >= Duration::from_secs(1) {
                sized = Instant::now();
                if in_use > peak { peak = in_use; let _ = std::fs::write(&peak_file, peak.to_string()); }
                let next = kept_mb(in_use, kept, boot.memory_mb);
                if let Some(device) = vm.memoryBalloonDevices().firstObject().and_then(|d| d.downcast::<VZVirtioTraditionalMemoryBalloonDevice>().ok()) {
                    if next != kept { device.setTargetVirtualMachineMemorySize(next << 20) }
                    if next != kept || !kept_file.exists() { let _ = std::fs::write(&kept_file, next.to_string()); }
                    kept = next;
                }
            }
            if begun.get() && (state == VZVirtualMachineState::Stopped || state == VZVirtualMachineState::Error) || failed.borrow().is_some() { break (over, state) }
            if !over && started.elapsed() >= boot.most {
                over = true;
                vm.stopWithCompletionHandler(&block2::RcBlock::new(|_: *mut NSError| {}));
            }
        }
    };
    stack.stop();
    drop(vm_end);
    let status = match failed.borrow().clone() { Some(e) => format!("did not start ({e})"), None if state == VZVirtualMachineState::Error => "failed".to_string(), None => "ended".to_string() };
    Ok(Ended { status, over, console: std::fs::read_to_string(&console).unwrap_or_default() })
}

/// The port of this computer a Windows VM's network reaches it at, over its Hyper-V socket (see superci-init's `link`).
#[cfg(windows)]
const LINK_PORT: u32 = 5000;

/// A VM's `n`th disk as its guest names it: virtio's (`/dev/vda`, …); on Windows, Hyper-V's SCSI disks (`/dev/sda`, …:
/// OpenVMM on the Windows Hypervisor Platform gives a second virtio disk the first's device id).
pub fn disk_device(n: u8) -> String {
    #[cfg(windows)]
    { format!("/dev/sd{}", (b'a' + n) as char) }
    #[cfg(not(windows))]
    { format!("/dev/vd{}", (b'a' + n) as char) }
}

/// Runs a VM until it powers off (or its time is up): OpenVMM on the Windows Hypervisor Platform, its disks Hyper-V's SCSI,
/// its network superci-net's over a Hyper-V socket (OpenVMM gives no network device a program of this computer can
/// serve: the VM's init makes eth0 a TAP and carries its frames over the socket, each after its length; a VM's
/// connection to this computer's port P arrives at the Unix socket `<vsock>_P`). OpenVMM is in a job object that ends
/// it with this process, so a job's process ended ends its VM.
#[cfg(windows)]
fn boots(kit: &Kit, boot: Boot) -> Result<Ended, String> {
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Instant;
    use superci_net::{Framed, Settings, Stack};
    if boot.rosetta { return Err("Rosetta runs on a Mac only".into()) }
    std::fs::create_dir_all(&boot.dir).step().map_err(|e| e.to_string())?;
    let initrd = kit.initrd(&boot.dir, &boot.kernel).step().map_err(|e| format!("its initramfs: {e}"))?;
    let console = boot.dir.join("console.log");
    // (A socket's path is 107 bytes at most: in a folder of its own in this user's temporary folder.)
    let private = std::env::temp_dir().join(format!("superci-vm-{}", random_hex()));
    std::fs::create_dir_all(&private).step().map_err(|e| format!("{}: {e}", private.display()))?;
    let vsock = private.join("vsock");
    let at = PathBuf::from(format!("{}_{LINK_PORT}", vsock.display()));
    let listener = uds_windows::UnixListener::bind(&at).step().map_err(|e| format!("its network: {e}"));
    let listener = match listener { Ok(l) => l, Err(e) => { let _ = std::fs::remove_dir_all(&private); return Err(e) } };
    // (Its network once the VM connects: the first connection, the VM's init's. Asked to end, it takes none.)
    let settings = Settings { forward: boot.forward.clone(), ..Settings::new(boot.config.clone()) };
    let (stacks, stack) = std::sync::mpsc::channel();
    let done = Arc::new(AtomicBool::new(false));
    let ending = done.clone();
    let accepting = std::thread::spawn(move || {
        let Ok((s, _)) = listener.accept() else { return };
        if ending.load(Ordering::Relaxed) { return }
        let (Ok(reader), Ok(closer)) = (s.try_clone(), s.try_clone()) else { return };
        let link = Framed::new(reader, s, move || { let _ = closer.shutdown(std::net::Shutdown::Both); });
        let _ = stacks.send(Stack::start(link, settings));
    });
    let disks: Vec<String> = boot.disks.iter().map(|(p, ro)| format!("file:{}{}", p.display(), if *ro { ",ro" } else { "" })).collect();
    let mut vm = Command::new(kit.0.join("openvmm.exe"));
    vm.args(["--kernel", &boot.kernel.join("vmlinuz").to_string_lossy(), "--initrd", &initrd.to_string_lossy()])
        .args(["-c", &format!("console=ttyS0 quiet panic=-1 superci.link=vsock:{LINK_PORT}")])
        .args(["-m", &format!("{}MB", boot.memory_mb), "-p", &boot.cpus.to_string(), "--hv"])
        .args(["--vmbus-vsock-path", &vsock.to_string_lossy()])
        .args(["--com1", &format!("file={}", console.display())])
        // (One process per VM, no worker of its own: the process the host keeps, its job object and its memory are the
        // VM's whole.)
        .arg("--single-process");
    // (SCSI disks, in their order: LUN 0, 1, … are sda, sdb, … in the guest.)
    for d in &disks { vm.args(["--disk", d]); }
    // (What it says, in a file, read as it is written: once it says the guest halted it has ended, though it waits on.)
    let said = boot.dir.join("openvmm.log");
    let log = std::fs::File::create(&said).step().map_err(|e| e.to_string())?;
    let started = Instant::now();
    // (Its input held open: it ends when that ends.)
    let mut child = match vm.stdin(Stdio::piped()).stdout(log.try_clone().step().map_err(|e| e.to_string())?).stderr(log).spawn().step() {
        Ok(c) => c,
        Err(e) => { done.store(true, Ordering::Relaxed); let _ = uds_windows::UnixStream::connect(&at); let _ = accepting.join(); let _ = std::fs::remove_dir_all(&private); return Err(format!("OpenVMM: {e}")) }
    };
    let _held = job_object(&child);
    let over = loop {
        if child.try_wait().map_or(true, |s| s.is_some()) { break false }
        if std::fs::read_to_string(&said).is_ok_and(|t| t.contains("guest halted")) { break false }
        if started.elapsed() >= boot.most { break true }
        std::thread::sleep(Duration::from_millis(100));
    };
    let _ = child.kill();
    let out = child.wait().step().map_err(|e| e.to_string())?;
    // (Its network's thread let go of, whether the VM connected or not.)
    done.store(true, Ordering::Relaxed);
    let _ = uds_windows::UnixStream::connect(&at);
    let _ = accepting.join();
    if let Ok(stack) = stack.try_recv() { stack.stop() }
    let _ = std::fs::remove_dir_all(&private);
    let text = std::fs::read_to_string(&said).unwrap_or_default();
    let halted = text.contains("guest halted");
    let status = if halted || over { "ended".to_string() } else { format!("{out} ({})", text.trim()) };
    Ok(Ended { status, over, console: std::fs::read_to_string(&console).unwrap_or_default() })
}

/// A job object that ends `child` when this process ends, however it ends: held as long as it is to.
#[cfg(windows)]
fn job_object(child: &std::process::Child) -> Option<JobObject> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::JobObjects::*;
    // SAFETY: a job object made, set to end its processes as its last handle closes, and the child put in it.
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() { return None }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let set = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as *const _, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        if set == 0 || AssignProcessToJobObject(job, child.as_raw_handle()) == 0 { windows_sys::Win32::Foundation::CloseHandle(job); return None }
        Some(JobObject(job))
    }
}

#[cfg(windows)]
struct JobObject(windows_sys::Win32::Foundation::HANDLE);
#[cfg(windows)]
impl Drop for JobObject {
    // SAFETY: its own handle, closed once.
    fn drop(&mut self) { unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0); } }
}

/// Whether its Linux jobs (of its own architecture) can start VMs of their own: a Linux computer's KVM that allows
/// nesting, a Mac with nested virtualisation (M3 and later, macOS 15 and later).
pub fn nested_virt() -> bool {
    #[cfg(target_os = "linux")]
    { nested_kvm() }
    #[cfg(target_os = "macos")]
    // SAFETY: a class method that only answers.
    { unsafe { objc2_virtualization::VZGenericPlatformConfiguration::isNestedVirtualizationSupported() } }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    { false }
}

/// Whether this computer's KVM lets its VMs have KVM of their own (its module's `nested`, Intel's or AMD's). (In a
/// debug build, `SUPERCI_HOST_NESTED` names the file to read in its place.)
#[cfg(target_os = "linux")]
fn nested_kvm() -> bool {
    let files = ["/sys/module/kvm_intel/parameters/nested", "/sys/module/kvm_amd/parameters/nested"].map(PathBuf::from);
    #[cfg(debug_assertions)]
    let files = std::env::var_os("SUPERCI_HOST_NESTED").map_or(files.clone(), |f| [PathBuf::from(&f), PathBuf::from(f)]);
    files.iter().any(|f| std::fs::read_to_string(f).is_ok_and(|v| matches!(v.trim(), "Y" | "1")))
}

/// Eight random hex digits (for a folder's name).
#[cfg(target_os = "linux")]
fn random_hex() -> String {
    use std::io::Read;
    let mut b = [0u8; 4];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    b.iter().map(|x| format!("{x:02x}")).collect()
}
/// Eight random hex digits (for a folder's name): from the system's random hasher's keys, new for each.
#[cfg(windows)]
fn random_hex() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u32(std::process::id());
    format!("{:08x}", h.finish() as u32)
}
