//! SuperCI's init: PID 1 in a job's VM (Linux). Mounts what a system needs, sets the VM's address as SuperCI's
//! network gives it (10.0.2.15/24 through 10.0.2.2, which also resolves), reads the job's config once from the
//! metadata address, runs what it says, then powers the VM off: the VM ends when the job does.
//!
//! The config: `{"run": [program, args...], "env": {"NAME": "value"}}`; the job gets that environment alone. Besides:
//! - `"root": {"base": "/dev/vda", "own": "/dev/vdb"}`: the job runs in an image: its disk (`base`, read-only) under
//!   a disk of the job's own (`own`, formatted now), one root through overlayfs, switched to before the job starts.
//!   `"layer": "/dev/vdb"`: an image made on that one, a disk with what its lines changed (`data/`), between the two.
//!   `"image": "new"` (or `"more"`, on a disk that has some of it): `own` is such an image's disk, being made: kept as
//!   it is after the VM, and a folder of it is at `/run/superci/disk`, for who makes the image to hold the disk still by.
//! - `"build": {"disk": "/dev/vda", "layers": [{"url": …, "only": "home/runner/"}]}`: the VM makes an image's disk:
//!   `disk` formatted, each layer (a tar, gzipped or not, or a Debian package's files, read over HTTP from the
//!   computer, `only` the files under a folder when said) unpacked on it in order as root, OCI's whiteouts applied.
//!   Optional `packages` are installed with the image's apt; kernel modules a layer put there are indexed by the image's
//!   own depmod. Then the job, if any, runs as before.
//!
//! - `"boot": "systemd"`: on a root with systemd (GitHub's image), the job runs as the image's own machine boots: the
//!   VM's settings written in, then systemd started as PID 1 (`boot`), the job a unit of it (`superci-init job`), so
//!   what GitHub's runner has running when a job starts (Docker, D-Bus, a login session) runs here too.
//!   `"docker": {…}`: Docker's settings for it (the computer's mirror), written before Docker starts.
//!
//! `mke2fs` is beside it, at `/mke2fs` (a static build of e2fsprogs'); the kernel's modules it needs before the
//! image's root is up (overlayfs: GitHub's kernel, Ubuntu's, builds it as a module) at `/modules`, loaded first.

#[cfg(target_os = "linux")]
mod faults;
mod link;

fn main() {
    // (PID 1 is the VM's first program; any other is this program run again by systemd, for the job or the memory
    // reports: `boot`.)
    #[cfg(target_os = "linux")]
    match (std::process::id(), std::env::args().nth(1).as_deref()) {
        (1, _) => linux::run(),
        (_, Some("job")) => boot::job(),
        (_, Some("memory")) => {
            // (Beside them, the binfmt entries superci-init made kept: see `keep_binfmt`.)
            let kept = std::thread::spawn(|| linux::keep_binfmt(std::time::Duration::from_millis(100)));
            linux::memory();
            let _ = kept.join();
        }
        _ => eprintln!("superci-init: PID 1 in a job's VM, or `job` or `memory` there"),
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use serde_json::Value;
    use std::ffi::CString;
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpStream};
    use std::time::{Duration, Instant};

    const GUEST: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
    const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
    const MASK: Ipv4Addr = Ipv4Addr::new(255, 255, 255, 0);
    const CONFIG: &str = "169.254.169.254:80";
    /// How long the metadata address may take to answer, all asks together.
    const ASKING: Duration = Duration::from_secs(10);

    pub fn run() {
        let started = Instant::now();
        let say = |what: &str| println!("superci-init [{:.3}s] {what}", started.elapsed().as_secs_f64());
        mounts(true);
        console();
        if let Some(loaded) = modules(std::path::Path::new("/modules")) { say(&format!("modules: {loaded}")) }
        if let Some(r) = rosetta() { say(&format!("rosetta: {r}")) }
        // (Carried over a vsock where the computer gives no network device: before any thread of this program.)
        if let Some(port) = std::fs::read_to_string("/proc/cmdline").ok().as_deref().and_then(crate::link::port) {
            say(&format!("link: {}", crate::link::linux::up(port, std::path::Path::new("/modules/link"))));
        }
        // (Both opened now: the job's root, switched to later, need not have them.)
        let (out, info) = (std::fs::OpenOptions::new().write(true).open("/dev/hvc1"), std::fs::File::open("/proc/meminfo"));
        std::thread::spawn(move || memory_reports(out, info, Duration::from_secs(1)));
        let network = network();
        say(&format!("network: {network}"));
        let config = config();
        // (A disk or root not made: no job, rather than one run where it would not be what it asks for.)
        let made: Vec<Result<String, String>> = config.as_ref().map(|c| [crate::disks::build(&c["build"]), crate::disks::root(&c["root"])].into_iter().flatten().collect()).unwrap_or_default();
        for said in &made { say(said.as_ref().unwrap_or_else(|e| e)) }
        let failed = made.iter().any(Result::is_err);
        let status = match config.as_ref().and_then(|c| c["run"].as_array().filter(|r| !r.is_empty() && !failed).cloned()) {
            Some(run) => {
                let argv: Vec<String> = run.iter().map(|a| a.as_str().unwrap_or_default().to_string()).collect();
                let env = config.as_ref().and_then(|c| c["env"].as_object().cloned()).unwrap_or_default();
                // (As the image's machine boots, where it asks to and can: systemd from here on, the job its unit, which
                // says it runs. Not started: said, and the job runs as below.)
                if let Some(c) = config.as_ref().filter(|c| c["boot"] == "systemd") {
                    let Err(e) = crate::boot::systemd(&argv, &env, &c["docker"]);
                    say(&format!("systemd: {e}; the job runs without it"));
                }
                say(&format!("running {}", argv[0]));
                std::process::Command::new(&argv[0]).args(&argv[1..]).env_clear().envs(env.iter().map(|(k, v)| (k, v.as_str().unwrap_or_default())))
                    .spawn().and_then(|job| wait_for_job(job.id())).map_or_else(not_started, ended)
            }
            None if failed => "no job: its disk was not made".to_string(),
            None => format!("no job: {}", config.map_or("no config".into(), |c| c.to_string())),
        };
        say(&status);
        say("power off");
        // (One statement: what was written, this too, is on its disk before the VM ends; and what was said has left by
        // the console, as a terminal's output waits to be sent: a power off cut a last line in half, its end lost.)
        // SAFETY: plain system calls; the VM ends here.
        unsafe { (libc::tcdrain(2), libc::sync(), libc::reboot(libc::LINUX_REBOOT_CMD_POWER_OFF)) };
    }

    /// What every AppArmor profile must allow Rosetta (what its file names: its own /proc files, two settings, a file
    /// of its own in /tmp).
    pub const ROSETTA_RULE: &str = "/run/rosetta/** mr,\n@{PROC}/sys/vm/mmap_min_addr r,\n@{PROC}/sys/kernel/randomize_va_space r,\n@{PROC}/cpuinfo r,\nowner @{PROC}/@{pid}/{auxv,cmdline,exe,maps,mem} r,\nowner @{PROC}/@{pid}/task/@{tid}/{auxv,cmdline,exe} r,\nowner @{PROC}/@{pid}/fd/* r,\nowner /tmp/rosetta.* rw,\n";
    /// Rosetta's binfmt entry: every x64 program, its file opened now (`F`), so it runs them in the job's root too.
    pub const ROSETTA_ENTRY: &str = r":rosetta:M::\x7fELF\x02\x01\x01\x00\x00\x00\x00\x00\x00\x00\x00\x00\x02\x00\x3e\x00:\xff\xff\xff\xff\xff\xfe\xfe\x00\xff\xff\xff\xff\xff\xff\xff\xff\xfe\xff\xff\xff:/rosetta/rosetta:POCF";
    /// The twins' entry: only x64 files the image's twins layer marked (byte 8, EI_ABIVERSION, 1), run by its handler,
    /// which starts their arm64 builds. (Rosetta's mask has that byte 0, so it matches only those unmarked.)
    pub const TWIN_ENTRY: &str = r":twin:M::\x7fELF\x02\x01\x01\x00\x01\x00\x00\x00\x00\x00\x00\x00\x02\x00\x3e\x00:\xff\xff\xff\xff\xff\xfe\xfe\x00\xff\xff\xff\xff\xff\xff\xff\xff\xfe\xff\xff\xff:/.twin/handler:PF";
    /// Whether Rosetta runs this VM's x64 programs.
    pub static ROSETTA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// Rosetta, where the computer shares it (tag `rosetta`, a Mac's x64 job): registered for x64 programs.
    fn rosetta() -> Option<String> {
        let mount = |what: &std::ffi::CStr, at: &std::ffi::CStr, kind: &std::ffi::CStr, flags| {
            let _ = std::fs::create_dir_all(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(at.to_bytes()));
            // SAFETY: mount(2) with valid strings.
            (unsafe { libc::mount(what.as_ptr(), at.as_ptr(), kind.as_ptr(), flags, std::ptr::null()) } == 0).then_some(())
        };
        mount(c"rosetta", c"/rosetta", c"virtiofs", libc::MS_RDONLY)?;
        let _ = mount(c"binfmt_misc", c"/proc/sys/fs/binfmt_misc", c"binfmt_misc", 0);
        let said = register(ROSETTA_ENTRY);
        ROSETTA.store(said == REGISTERED, std::sync::atomic::Ordering::Relaxed);
        Some(said)
    }

    /// What registering a binfmt_misc entry says.
    const REGISTERED: &str = "registered";
    /// A binfmt_misc entry registered: what that says (`REGISTERED`, or why not).
    /// (A step where it is asked for: each caller's own, as a test fails it.)
    #[track_caller]
    pub fn register(entry: &str) -> String {
        match crate::faults::Step::step(std::fs::write("/proc/sys/fs/binfmt_misc/register", entry)) { Ok(()) => REGISTERED.into(), Err(e) => format!("not registered: {e}") }
    }

    /// The entries registered in the job's root, one a line, for `keep_binfmt`.
    const KEPT: &str = "/run/superci/binfmt";
    /// An entry registered in the job's root and kept so for the job: what registering it says.
    #[track_caller]
    pub fn kept(entry: &str) -> String {
        let said = register(entry);
        if said == REGISTERED {
            let _ = std::fs::create_dir_all("/run/superci");
            let _ = std::fs::OpenOptions::new().create(true).append(true).open(KEPT).and_then(|mut f| writeln!(f, "{entry}"));
        }
        said
    }

    /// The binfmt entries superci-init registered (Rosetta's, the twins'), put back each `every` should the job take them
    /// away: binfmt_misc is the whole VM's, and a privileged container booting systemd (systemd-binfmt) empties it, after
    /// which no x64 program starts. (On GitHub's x64 runners x64 runs with none.) Ends at once with none kept.
    pub fn keep_binfmt(every: Duration) {
        let entries: Vec<String> = std::fs::read_to_string(KEPT).unwrap_or_default().lines().map(str::to_string).collect();
        if entries.is_empty() { return }
        let at = |name: &str| format!("/proc/sys/fs/binfmt_misc/{name}");
        loop {
            // (All of binfmt_misc turned off: on again.)
            if std::fs::read_to_string(at("status")).is_ok_and(|s| s.starts_with("disabled")) {
                println!("superci-init: binfmt_misc turned off by the job: on again");
                let _ = std::fs::write(at("status"), "1");
            }
            entries.iter().for_each(|entry| {
                let name = entry.split(':').nth(1).unwrap_or_default();
                match std::fs::read_to_string(at(name)) {
                    Err(_) => println!("superci-init: binfmt entry {name} taken away by the job: {}", register(entry)),
                    Ok(s) if s.starts_with("disabled") => {
                        println!("superci-init: binfmt entry {name} turned off by the job: on again");
                        let _ = std::fs::write(at(name), "1");
                    }
                    Ok(_) => {}
                }
            });
            std::thread::sleep(every);
        }
    }

    /// How a job ended, as superci-init says it (systemd's unit for it says it so too).
    pub fn ended(s: std::process::ExitStatus) -> String { format!("ended: {s}") }
    /// A job that did not start, as superci-init says it.
    pub fn not_started(e: std::io::Error) -> String { format!("not started: {e}") }

    /// The memory reports, run by systemd where it is PID 1 (`boot`): as `run` gives them.
    pub fn memory() {
        memory_reports(std::fs::OpenOptions::new().write(true).open("/dev/hvc1"), std::fs::File::open("/proc/meminfo"), Duration::from_secs(1));
    }

    /// The kernel's modules in `dir` loaded, in their names' order (none there: none to load): what was, each by its
    /// name, one not loaded with why. (One built in or loaded already counts as loaded.)
    pub(crate) fn modules(dir: &std::path::Path) -> Option<String> {
        // (Its files alone: a folder in it is for later, as `link/`.)
        let mut all: Vec<std::path::PathBuf> = std::fs::read_dir(dir).ok()?.flatten().filter(|e| e.file_type().is_ok_and(|t| !t.is_dir())).map(|e| e.path()).collect();
        all.sort();
        Some(load(&all))
    }

    /// These modules loaded, in this order (each after those it needs): what was, each by its name, one not loaded
    /// with why.
    pub(crate) fn load(all: &[std::path::PathBuf]) -> String {
        use std::os::fd::AsRawFd;
        let said: Vec<String> = all.iter().map(|p| {
            let file = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let name = file.split('.').next().unwrap_or_default().to_string();
            // (Compressed, as Ubuntu's are: the kernel itself decompresses it.)
            let flags = if file.ends_with(".ko") { 0 } else { MODULE_INIT_COMPRESSED_FILE };
            let loaded = std::fs::File::open(p).and_then(|f| {
                // SAFETY: finit_module(2) with an open file, empty parameters and its flags.
                let r = unsafe { libc::syscall(libc::SYS_finit_module, f.as_raw_fd(), c"".as_ptr(), flags) };
                if r == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) }
            });
            match loaded {
                Err(e) if e.raw_os_error() != Some(libc::EEXIST) => format!("{name} not loaded ({e})"),
                _ => name,
            }
        }).collect();
        said.join(", ")
    }

    /// finit_module(2)'s flag for a compressed module.
    const MODULE_INIT_COMPRESSED_FILE: libc::c_uint = 4;

    /// What the job uses of the VM's memory, said each `every` on the VM's second console (`/dev/hvc1`, where its
    /// computer gives one: a Mac's), in MB, a line each: the computer gives the VM back what it no longer needs (its
    /// file cache beyond that) and keeps it. Ends when it can say no more.
    fn memory_reports(out: std::io::Result<impl Write>, info: std::io::Result<impl Read + std::io::Seek>, every: Duration) {
        // (No second console, as where its computer gives none: nothing to say.)
        let (Ok(mut out), Ok(mut info)) = (out, info) else { return };
        loop {
            let mut said = String::new();
            let read = info.rewind().and_then(|()| info.read_to_string(&mut said));
            let Some(used) = read.ok().and_then(|_| used_mb(&said)) else { return };
            if writeln!(out, "{used}").is_err() { return }
            std::thread::sleep(every);
        }
    }

    /// In use, from /proc/meminfo: all of it less what is available (free, and file cache it can drop), in MB.
    fn used_mb(meminfo: &str) -> Option<u64> {
        let kb = |key: &str| meminfo.lines().find_map(|l| l.strip_prefix(key)?.split_whitespace().next()?.parse::<u64>().ok());
        Some(kb("MemTotal:")?.saturating_sub(kb("MemAvailable:")?) / 1024)
    }

    #[test]
    fn the_memory_in_use_is_said_each_time_until_it_cannot_be() {
        // (A console that takes two lines, then is gone.)
        struct Console(Vec<u8>, usize);
        impl Write for Console {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { if self.1 == 0 { return Err(std::io::ErrorKind::BrokenPipe.into()) } self.0.extend_from_slice(b); if b.ends_with(b"\n") { self.1 -= 1 } Ok(b.len()) }
            fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
        }
        let info = "MemTotal:       16384000 kB\nMemFree:          1000 kB\nMemAvailable:   12288000 kB\n";
        let mut console = Console(vec![], 2);
        memory_reports(Ok(&mut console), Ok(std::io::Cursor::new(info.as_bytes().to_vec())), Duration::ZERO);
        assert_eq!(String::from_utf8(console.0).unwrap(), "4000\n4000\n");
        // Its meminfo unreadable, or without either line: nothing said.
        let mut console = Console(vec![], 2);
        memory_reports(Ok(&mut console), Ok(std::io::Cursor::new(vec![0xff])), Duration::ZERO);
        memory_reports(Ok(&mut console), Ok(std::io::Cursor::new(b"MemTotal: 1 kB\n".to_vec())), Duration::ZERO);
        memory_reports(Ok(&mut console), Ok(std::io::Cursor::new(b"MemAvailable: 1 kB\n".to_vec())), Duration::ZERO);
        memory_reports(Ok(&mut console), Ok(std::io::Cursor::new(b"MemTotal:\nMemAvailable: 1 kB\n".to_vec())), Duration::ZERO);
        // (No second console, or no meminfo: nothing said.)
        memory_reports(Err::<&mut Console, _>(std::io::ErrorKind::NotFound.into()), Ok(std::io::Cursor::new(info.as_bytes().to_vec())), Duration::ZERO);
        assert!(console.0.is_empty());
        assert_eq!(used_mb("MemTotal: 1024 kB\nMemAvailable: 4096 kB"), Some(0));
    }

    /// As PID 1 we inherit orphaned descendants. Reap them while waiting for the foreground job.
    fn wait_for_job(job: u32) -> std::io::Result<std::process::ExitStatus> {
        reap_until(job, || {
            let mut status = 0;
            // SAFETY: status is writable and -1 waits for any child of this process.
            let pid = unsafe { libc::waitpid(-1, &mut status, 0) };
            if pid < 0 { Err(std::io::Error::last_os_error()) } else { Ok((pid as u32, status)) }
        })
    }

    fn reap_until(job: u32, mut wait: impl FnMut() -> std::io::Result<(u32, i32)>) -> std::io::Result<std::process::ExitStatus> {
        use std::os::unix::process::ExitStatusExt;
        loop {
            match wait() {
                Ok((pid, status)) if pid == job => return Ok(std::process::ExitStatus::from_raw(status)),
                Ok(_) => continue,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }

    #[test]
    fn a_layers_folder_and_files_are_inside_the_image_or_refused() {
        use crate::disks::inside;
        use std::path::Path;
        assert_eq!((inside(""), inside("opt/hostedtoolcache/CodeQL/2.27.6/x64")), (Ok(Path::new("")), Ok(Path::new("opt/hostedtoolcache/CodeQL/2.27.6/x64"))));
        for out in ["../etc", "/etc", "opt/../../etc"] { assert!(inside(out).is_err(), "{out}") }
    }

    #[test]
    fn a_layer_is_read_as_its_bytes_begin_gzipped_plain_or_a_debian_packages_files() {
        use crate::disks::opened;
        let read = |b: Vec<u8>| opened(Box::new(std::io::Cursor::new(b)), &Default::default()).map(|mut r| { let mut s = String::new(); r.read_to_string(&mut s).map(|_| s).unwrap_or_else(|e| format!("error: {e}")) }).unwrap_or_else(|e| format!("not opened: {e}"));
        let gz = |b: &[u8]| { let mut g = flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()); g.write_all(b).unwrap(); g.finish().unwrap() };
        // (An `ar` archive's members: a header of 60 bytes each, its bytes padded to an even length.)
        let member = |name: &str, size: &str, b: &[u8]| { let mut h = format!("{name:<16}{:<12}{:<6}{:<6}{:<8}{size:<10}`\n", 0, 0, 0, 100644).into_bytes(); h.extend_from_slice(b); if b.len() % 2 == 1 { h.push(b'\n') } h };
        let deb = |members: &[Vec<u8>]| [b"!<arch>\n".to_vec(), members.concat()].concat();
        assert_eq!(read(b"plain".to_vec()), "plain");
        assert_eq!(read(b"tiny".to_vec()), "tiny");
        assert_eq!(read(gz(b"zipped")), "zipped");
        // A Debian package: its `data.tar`, plain or gzipped, past the members before it.
        assert_eq!(read(deb(&[member("debian-binary", "4", b"2.0\n"), member("control.tar", "3", b"odd"), member("data.tar", "5", b"files")])), "files");
        assert_eq!(read(deb(&[member("data.tar.gz", &gz(b"zipped files").len().to_string(), &gz(b"zipped files"))])), "zipped files");
        // Without its files, its size not a number, or cut short: said.
        assert_eq!(read(deb(&[member("debian-binary", "4", b"2.0\n")])), "not opened: a Debian package without data.tar");
        assert_eq!(read(deb(&[member("control.tar", "lots", b"x")])), "not opened: a Debian package not whole");
        assert_eq!(read(deb(&[member("control.tar", "99", b"cut")])), "not opened: a Debian package not whole");
    }

    #[test]
    fn only_the_foreground_jobs_exit_ends_the_wait() {
        let mut events = [Ok((7, 0)), Err(std::io::Error::from_raw_os_error(libc::EINTR)), Ok((9, 3 << 8))].into_iter();
        assert_eq!(reap_until(9, || events.next().unwrap()).unwrap().code(), Some(3));
        // This init test process has no children.
        assert_eq!(wait_for_job(9).unwrap_err().raw_os_error(), Some(libc::ECHILD));
    }

    /// The VM's console as this program's input and output, whatever it was given: a root that is no initramfs has no
    /// /dev/console until devtmpfs is mounted.
    fn console() {
        let _ = std::fs::OpenOptions::new().read(true).write(true).open("/dev/console").map(|c| {
            use std::os::fd::AsRawFd;
            // SAFETY: dup2 onto the standard descriptors.
            unsafe { (libc::dup2(c.as_raw_fd(), 0), libc::dup2(c.as_raw_fd(), 1), libc::dup2(c.as_raw_fd(), 2)) }
        });
    }

    pub fn mounts(ram_tmp: bool) {
        // (As a system's own start makes them: terminals, shared memory, and the links to a process's own files
        // that shells use for `<(…)`.)
        for (what, at, kind, data) in [("proc", "/proc", "proc", ""), ("sysfs", "/sys", "sysfs", ""), ("devtmpfs", "/dev", "devtmpfs", ""), ("devpts", "/dev/pts", "devpts", "newinstance,ptmxmode=0666,mode=0620,gid=5"),
            ("tmpfs", "/dev/shm", "tmpfs", "mode=1777"), ("tmpfs", "/run", "tmpfs", "mode=0755"), ("tmpfs", "/tmp", "tmpfs", "mode=1777"), ("cgroup2", "/sys/fs/cgroup", "cgroup2", "")] {
            if at == "/tmp" && !ram_tmp { continue }
            let _ = std::fs::create_dir_all(at);
            let c = |s: &str| CString::new(s).unwrap_or_default();
            // SAFETY: mount(2) with valid strings.
            let data = (!data.is_empty()).then(|| c(data));
            unsafe { libc::mount(c(what).as_ptr(), c(at).as_ptr(), c(kind).as_ptr(), 0, data.as_ref().map_or(std::ptr::null(), |d| d.as_ptr().cast())) };
        }
        for (link, to) in [("/dev/fd", "/proc/self/fd"), ("/dev/stdin", "/proc/self/fd/0"), ("/dev/stdout", "/proc/self/fd/1"), ("/dev/stderr", "/proc/self/fd/2"), ("/dev/ptmx", "pts/ptmx")] {
            let _ = std::fs::remove_file(link);
            let _ = std::os::unix::fs::symlink(to, link);
        }
        let _ = std::fs::create_dir_all("/etc");
        // Full Ubuntu images link this into systemd-resolved’s runtime directory. The VM supplies its own DNS.
        let _ = std::fs::remove_file("/etc/resolv.conf");
        let _ = std::fs::write("/etc/resolv.conf", format!("nameserver {GATEWAY}\n"));
        // And localhost as Ubuntu's own hosts file says it (GitHub's runners have one): without it, `localhost` is asked
        // of the computer's DNS, which may not answer it with this VM's loopback.
        let _ = std::fs::write("/etc/hosts", HOSTS);
    }

    const HOSTS: &str = "127.0.0.1 localhost\n::1 localhost ip6-localhost ip6-loopback\nff02::1 ip6-allnodes\nff02::2 ip6-allrouters\n";

    /// lo and eth0 up, the VM's address, the default route; what was done.
    fn network() -> String {
        // SAFETY: ioctls on a socket with structures filled as each asks.
        unsafe {
            let s = libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0);
            let mut said = vec![];
            for name in ["lo", "eth0"] {
                let mut r: libc::ifreq = std::mem::zeroed();
                r.ifr_name.iter_mut().zip(name.bytes()).for_each(|(c, b)| *c = b as libc::c_char);
                if name == "eth0" {
                    r.ifr_ifru.ifru_addr = sockaddr(GUEST);
                    said.push(libc::ioctl(s, libc::SIOCSIFADDR as _, &r));
                    r.ifr_ifru.ifru_netmask = sockaddr(MASK);
                    said.push(libc::ioctl(s, libc::SIOCSIFNETMASK as _, &r));
                }
                said.push(libc::ioctl(s, libc::SIOCGIFFLAGS as _, &mut r));
                r.ifr_ifru.ifru_flags |= (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
                said.push(libc::ioctl(s, libc::SIOCSIFFLAGS as _, &r));
            }
            let mut route: libc::rtentry = std::mem::zeroed();
            route.rt_dst = sockaddr(Ipv4Addr::UNSPECIFIED);
            route.rt_genmask = sockaddr(Ipv4Addr::UNSPECIFIED);
            route.rt_gateway = sockaddr(GATEWAY);
            route.rt_flags = libc::RTF_UP | libc::RTF_GATEWAY;
            said.push(libc::ioctl(s, libc::SIOCADDRT as _, &route));
            libc::close(s);
            match said.iter().all(|r| *r == 0) { true => format!("{GUEST}/24 through {GATEWAY}"), false => format!("not set ({said:?}: {})", std::io::Error::last_os_error()) }
        }
    }

    fn sockaddr(ip: Ipv4Addr) -> libc::sockaddr {
        let a = libc::sockaddr_in { sin_family: libc::AF_INET as libc::sa_family_t, sin_port: 0, sin_addr: libc::in_addr { s_addr: u32::from(ip).to_be() }, sin_zero: [0; 8] };
        // SAFETY: a sockaddr_in fits a sockaddr (both 16 bytes).
        unsafe { std::mem::transmute::<libc::sockaddr_in, libc::sockaddr>(a) }
    }

    /// The job's config from the metadata address, asked until it answers.
    fn config() -> Option<Value> {
        let start = Instant::now();
        loop {
            let got = TcpStream::connect_timeout(&CONFIG.parse().unwrap(), Duration::from_secs(1)).ok().and_then(|mut s| {
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let mut b = vec![];
                let _ = s.write_all(b"GET /superci/config HTTP/1.1\r\nhost: 169.254.169.254\r\nconnection: close\r\n\r\n").and_then(|_| s.read_to_end(&mut b));
                let text = String::from_utf8_lossy(&b).into_owned();
                text.strip_prefix("HTTP/1.1 200").and_then(|t| t.split_once("\r\n\r\n")).map(|(_, body)| body.to_string())
            });
            if let Some(body) = got { return serde_json::from_str(&body).ok() }
            if start.elapsed() > ASKING { return None }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(target_os = "linux")]
mod disks {
    use crate::faults::Step;
    use serde_json::Value;
    use std::ffi::CString;
    use std::io::{BufReader, Read, Write};
    use std::net::TcpStream;
    use std::path::{Component, Path, PathBuf};
    use std::time::Duration;

    const MKE2FS: &str = "/mke2fs";

    fn c(s: &str) -> CString { CString::new(s).unwrap_or_default() }

    /// A system call's outcome: what failed, said, when it did.
    #[track_caller]
    fn sys(r: libc::c_int, what: impl FnOnce() -> String) -> Result<(), String> {
        match r { 0 => Ok(()), _ => Err(std::io::Error::last_os_error()) }.step().map_err(|e| format!("{}: {e}", what()))
    }

    #[track_caller]
    fn mount(what: &str, at: &str, kind: &str, flags: libc::c_ulong, data: &str) -> Result<(), String> {
        let _ = std::fs::create_dir_all(at);
        // SAFETY: mount(2) with valid strings.
        sys(unsafe { libc::mount(c(what).as_ptr(), c(at).as_ptr(), c(kind).as_ptr(), flags, c(data).as_ptr().cast()) }, || format!("{what} not mounted at {at}"))
    }

    #[track_caller]
    fn format(disk: &str) -> Result<(), String> { format_with(disk, &["-E", "lazy_itable_init=1,lazy_journal_init=1"]) }

    #[track_caller]
    fn format_with(disk: &str, more: &[&str]) -> Result<(), String> {
        let out = std::process::Command::new(MKE2FS).args(["-q", "-F", "-t", "ext4"]).args(more).arg(disk).output().step().map_err(|e| format!("{MKE2FS}: {e}"))?;
        out.status.success().then_some(()).ok_or_else(|| format!("{disk} not formatted: {}", String::from_utf8_lossy(&out.stderr).trim()))
    }

    /// Waits for a disk's device, up to `within`: SCSI disks (a Windows computer's VMs') appear as their bus is probed,
    /// after init starts; virtio's are there already.
    pub fn appeared(device: &str, within: std::time::Duration) -> Result<(), String> {
        let end = std::time::Instant::now() + within;
        while !Path::new(device).exists() {
            if std::time::Instant::now() >= end { return Err(format!("{device} did not appear")) }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        Ok(())
    }

    #[test]
    fn a_disk_is_waited_for_until_it_appears_or_its_time_is_up() {
        let dir = std::env::temp_dir().join(format!("superci-init-appeared-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let later = dir.join("sdb");
        let made = later.clone();
        let t = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(100)); std::fs::write(made, b"").unwrap() });
        appeared(later.to_str().unwrap(), std::time::Duration::from_secs(5)).unwrap();
        t.join().unwrap();
        assert_eq!(appeared(dir.join("sdz").to_str().unwrap(), std::time::Duration::from_millis(50)).unwrap_err(), format!("{}/sdz did not appear", dir.display()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The job's root: the image's disk read-only, the job's own on it, switched to. What was done.
    pub fn root(said: &Value) -> Option<Result<String, String>> {
        let (base, own) = said["base"].as_str().zip(said["own"].as_str())?;
        let (layer, image) = (said["layer"].as_str(), said["image"].as_str());
        let done = (|| {
            for d in [base, own].into_iter().chain(layer) { appeared(d, std::time::Duration::from_secs(10))? }
            mount(base, "/lower", "ext4", libc::MS_RDONLY, "")?;
            // (An image's disk has no journal: it is kept only when it was made to its end, and then it is only read.)
            match image { None => format(own)?, Some("more") => {} Some(_) => format_with(own, &["-O", "^has_journal", "-E", "lazy_itable_init=1"])? }
            mount(own, "/upper", "ext4", 0, "")?;
            for d in ["/upper/data", "/upper/work"] { std::fs::create_dir_all(d).step().map_err(|e| e.to_string())? }
            let lower = match layer { Some(l) => { mount(l, "/layer", "ext4", libc::MS_RDONLY, "")?; "/layer/data:/lower" } None => "/lower" };
            mount("overlay", "/newroot", "overlay", 0, &format!("lowerdir={lower},upperdir=/upper/data,workdir=/upper/work"))?;
            // The job's temporary files share its disk budget with the checkout.
            std::fs::create_dir_all("/upper/tmp").step().map_err(|e| e.to_string())?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions("/upper/tmp", std::fs::Permissions::from_mode(0o1777)).step().map_err(|e| e.to_string())?;
            mount("/upper/tmp", "/newroot/tmp", "", libc::MS_BIND, "")?;
            // Docker's files and containerd's (where Docker keeps images since its containerd store) on the job's own
            // disk itself: their overlay mounts cannot be on an overlay. As on a machine.
            // (Not where an image is made: Docker does not run there, and what a line writes is the image's.)
            for (own, at) in [("/upper/docker", "/newroot/var/lib/docker"), ("/upper/containerd", "/newroot/var/lib/containerd")].into_iter().filter(|_| image.is_none()) {
                for d in [own, at] { std::fs::create_dir_all(d).step().map_err(|e| e.to_string())? }
                mount(own, at, "", libc::MS_BIND, "")?;
            }
            // EROFS can mount image files directly from ext4. Give a fresh runner workspace the job's own disk.
            // An image that provides its own workspace keeps its files and layout.
            let home = Path::new("/newroot/home/runner");
            let work = "/newroot/home/runner/work";
            if let Some(owner) = home.symlink_metadata().ok().filter(|_| image.is_none()) {
                use std::os::unix::fs::MetadataExt;
                if owner.is_dir() && Path::new(work).symlink_metadata().is_err() {
                    let source = "/upper/workspace";
                    std::fs::create_dir(source).step().map_err(|e| e.to_string())?;
                    std::os::unix::fs::chown(source, Some(owner.uid()), Some(owner.gid())).step().map_err(|e| e.to_string())?;
                    mount(source, work, "", libc::MS_BIND, "")?;
                }
            }
            // (GitHub's runners have it, and jobs mount there.)
            let _ = std::fs::create_dir("/newroot/mnt");
            // The tool cache (GitHub's /opt/hostedtoolcache), as on GitHub's runners, where it is open to all: a version
            // setup-go, setup-node or setup-python downloads is kept there by the runner. Its folder and what is right
            // under it (each tool's) given to GitHub's runner account; a folder's owner changed copies up no file's
            // contents, and nothing deeper changes.
            if let Ok(tools) = std::fs::read_dir("/newroot/opt/hostedtoolcache") {
                for at in std::iter::once(PathBuf::from("/newroot/opt/hostedtoolcache")).chain(tools.flatten().map(|e| e.path())) {
                    std::os::unix::fs::lchown(&at, Some(1001), Some(1001)).step().map_err(|e| format!("{}: {e}", at.display()))?;
                }
            }
            // (A measured run's evidence folders, where its probes write as they run: reachable in the job's root too,
            // for this program run again there, as a job's unit is under systemd.)
            std::env::vars().filter(|(k, _)| k.starts_with("SUPERCOV_RUST_EVIDENCE_DIR")).for_each(|(_, at)| {
                let inside = format!("/newroot{at}");
                let _ = std::fs::create_dir_all(&inside);
                // SAFETY: mount(2) with valid strings. (Not a step: only measured runs have it, nothing a job needs.)
                unsafe { libc::mount(c(&at).as_ptr(), c(&inside).as_ptr(), std::ptr::null(), libc::MS_BIND, std::ptr::null()) };
            });
            std::env::set_current_dir("/newroot").step().map_err(|e| e.to_string())?;
            mount(".", "/", "", libc::MS_MOVE, "")?;
            // SAFETY: chroot(2) into the folder just moved to /.
            sys(unsafe { libc::chroot(c(".").as_ptr()) }, || "chroot".into())?;
            std::env::set_current_dir("/").step().map_err(|e| e.to_string())?;
            // (The image's own disk, for who makes it to hold still while it is copied: seen at /run once that is
            // mounted, so kept hold of till then by a folder of its own.)
            let disk = if image.is_some() { std::fs::File::open("/tmp").ok() } else { None };
            crate::linux::mounts(false);
            if let Some(d) = disk {
                use std::os::fd::AsRawFd;
                mount(&format!("/proc/self/fd/{}", d.as_raw_fd()), "/run/superci/disk", "", libc::MS_BIND, "")?;
            }
            // (x64 dmidecode, finding no DMI tables, reads /dev/mem at 0xF0000, which no memory backs in an
            // arm64 VM: Apple's framework stops the VM. Without /dev/mem it says it found none.)
            if crate::linux::ROSETTA.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = std::fs::remove_file("/dev/mem");
                // (PHP's OPcache, in its default memory model, stops Rosetta: "futex(FUTEX_LOCK_PI_PRIVATE) failure: 35".
                // php-fpm's workers crashed in a loop. Its shm model runs.)
                for d in std::fs::read_dir("/etc/php").into_iter().flatten().flatten() {
                    for sapi in ["fpm", "cli", "apache2", "cgi"] {
                        let at = d.path().join(sapi).join("conf.d");
                        if at.is_dir() { let _ = std::fs::write(at.join("99-rosetta.ini"), "opcache.preferred_memory_model=shm\n"); }
                    }
                }
                // (Docker's network hook runs dockerd's /proc/PID/exe, which under Rosetta is Rosetta's own file: a runc
                // first in PATH points such hooks at the process's x64 program.)
                if Path::new("/usr/bin/runc").exists() {
                    let _ = std::fs::create_dir_all("/usr/local/sbin");
                    let _ = std::fs::write("/usr/local/sbin/runc", include_str!("runc-rosetta.py"));
                    let _ = std::fs::set_permissions("/usr/local/sbin/runc", std::os::unix::fs::PermissionsExt::from_mode(0o755));
                }
                // (AppArmor's rule for Rosetta's file: written into the image's disk as it was made, by Rosetta too.)
                // (Rosetta registered again from inside the root, so the path of its file (/proc/self/exe of every x64
                // program) is one the root's AppArmor profiles can name: /run/rosetta/rosetta.)
                if mount("rosetta", "/run/rosetta", "virtiofs", libc::MS_RDONLY, "").is_ok() {
                    let _ = mount("binfmt_misc", "/proc/sys/fs/binfmt_misc", "binfmt_misc", 0, "");
                    let _ = std::fs::write("/proc/sys/fs/binfmt_misc/rosetta", "-1");
                    let entry = crate::linux::ROSETTA_ENTRY.replace("/rosetta/rosetta", "/run/rosetta/rosetta");
                    println!("rosetta in the root: {}", crate::linux::kept(&entry));
                }
                // (The twins (arm64 builds of the image's short-lived tools, its twins layer). What they work out on first use (x64 cpuinfo as Rosetta shows it, what -march=native
                // is) goes in /run/twin, for any user; their entry is matched only for files marked.)
                let _ = std::fs::create_dir_all("/run/twin");
                let _ = std::fs::set_permissions("/run/twin", std::os::unix::fs::PermissionsExt::from_mode(0o1777));
                if Path::new("/.twin/handler").exists() { println!("twins: {}", crate::linux::kept(crate::linux::TWIN_ENTRY)) }
            }
            // The runner starts through runuser. Load the image's /etc/environment for that user session.
            let pam = Path::new("/etc/pam.d/runuser");
            // (Once: an image made here has it from its own start.)
            if std::fs::read_to_string(pam).is_ok_and(|t| !t.contains("\nsession optional pam_env.so")) {
                let mut session = std::fs::OpenOptions::new().append(true).open(pam).step().map_err(|e| e.to_string())?;
                writeln!(session, "\nsession optional pam_env.so").step().map_err(|e| e.to_string())?;
            }
            Ok::<(), String>(())
        })();
        Some(done.map(|_| match layer { Some(l) => format!("root: {base} and {l} under {own}"), None => format!("root: {base} under {own}") }).map_err(|e| format!("root: {e}")))
    }

    /// An image's disk made from its layers. What was done.
    pub fn build(said: &Value) -> Option<Result<String, String>> {
        let disk = said["disk"].as_str()?;
        let done = (|| {
            appeared(disk, std::time::Duration::from_secs(10))?;
            format(disk)?;
            mount(disk, "/image", "ext4", 0, "")?;
            let layers = said["layers"].as_array().cloned().unwrap_or_default();
            // (Each layer said as it is done: a long build shows how far it is.)
            let n = layers.iter().enumerate().try_fold(0, |n, (i, layer)| {
                // (Under its folder, when it says one: CodeQL's bundle, in the tool cache; then the files that say so.)
                let into = Path::new("/image").join(inside(layer["into"].as_str().unwrap_or_default())?);
                std::fs::create_dir_all(&into).step().map_err(|e| format!("{}: {e}", into.display()))?;
                let got = unpack(layer["url"].as_str().unwrap_or_default(), layer["only"].as_str().unwrap_or_default(), &into)?;
                for t in layer["touch"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    std::fs::write(Path::new("/image").join(inside(t)?), "").step().map_err(|e| format!("{t}: {e}"))?;
                }
                println!("layer {} of {} unpacked", i + 1, layers.len());
                Ok::<u64, String>(n + got)
            })?;
            runner_user(Path::new("/image"))?;
            let packages: Vec<&str> = said["packages"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            // (Rosetta reads /proc/self/exe, so the image's x64 tools need /proc in its chroot: its apt as well.)
            let rosetta = Path::new("/rosetta/rosetta").exists();
            if rosetta { let _ = mount("proc", "/image/proc", "proc", 0, ""); }
            // (Kernel modules to index and no depmod to index them, nor modprobe to load them: Ubuntu's kmod, where the
            // image has apt, as GitHub's runner has it.)
            let image = Path::new("/image");
            if !packages.is_empty() { install_packages(&packages, 600)? }
            // (Wanted, not needed: one apt cannot get, as when Ubuntu's archive does not answer, leaves the modules
            // unindexed, the disk made all the same.)
            if !unindexed(image).is_empty() && depmod(image).is_none() && ["usr/bin/apt-get", "bin/apt-get"].iter().any(|a| image.join(a).exists()) {
                println!("kmod: from Ubuntu's archive");
                if let Err(e) = install_packages(&["kmod"], 120) { println!("kmod not installed: {e}") }
            }
            index_modules(image)?;
            // (Every AppArmor profile may read and map Rosetta's file, which runs each x64 program.)
            if rosetta && image.join("etc/apparmor.d/abstractions").is_dir() {
                let _ = std::fs::create_dir_all(image.join("etc/apparmor.d/abstractions/base.d"));
                std::fs::write(image.join("etc/apparmor.d/abstractions/base.d/rosetta"), crate::linux::ROSETTA_RULE).step().map_err(|e| e.to_string())?;
            }
            cache_apparmor(image);
            // SAFETY: umount2(2) with a valid string.
            if rosetta { unsafe { libc::umount2(c("/image/proc").as_ptr(), libc::MNT_DETACH) }; }
            Ok::<u64, String>(n)
        })();
        // (Made or not, the disk let go of: what was written is on it.)
        // SAFETY: sync(2) and umount(2).
        unsafe { libc::sync(); libc::umount(c("/image").as_ptr()) };
        Some(done.map(|n| format!("build: {disk} made, {n} files")).map_err(|e| format!("build: {e}")))
    }

    /// A path inside the image as a layer says it (none: its root); one that would leave it, refused.
    pub(crate) fn inside(path: &str) -> Result<&Path, String> {
        let p = Path::new(path);
        if p.components().all(|c| matches!(c, Component::Normal(_))) { Ok(p) } else { Err(format!("{path}: not inside the image")) }
    }

    /// Installs the packages while the image is writable, using its own distribution's signed apt indexes, within
    /// `most` seconds: an archive that answers slowly or not at all ends it (each apt stopped, then made to), not the
    /// disk's making.
    fn install_packages(packages: &[&str], most: u32) -> Result<(), String> {
        use std::os::unix::process::CommandExt;
        mount("/dev", "/image/dev", "", libc::MS_BIND, "")?;
        let mut apt = std::process::Command::new("/bin/sh");
        apt.args(["-ec", r#"
state=$(mktemp -d)
if [ -e /etc/resolv.conf ] || [ -L /etc/resolv.conf ]; then
    mv /etc/resolv.conf "$state/resolv.conf"
fi
trap 'rm -f /etc/resolv.conf; if [ -e "$state/resolv.conf" ] || [ -L "$state/resolv.conf" ]; then mv "$state/resolv.conf" /etc/resolv.conf; fi; rm -rf "$state"' EXIT
printf 'nameserver 10.0.2.2\n' > /etc/resolv.conf
chmod 755 "$state"
mkdir "$state/lists"
most=$1; shift
end=$(( $(date +%s) + most ))
left() { l=$(( end - $(date +%s) )); [ "$l" -gt 0 ] || { echo "apt: past $most s" >&2; exit 124; }; echo "$l"; }
o="-o Dir::State::lists=$state/lists -o Acquire::Retries=3 -o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30"
l=$(left); timeout -k 5 "$l" apt-get $o -o APT::Update::Error-Mode=any update -qq
l=$(left); timeout -k 5 "$l" apt-get $o install -y --no-install-recommends "$@"
"#, "apt", &most.to_string()]).args(packages).env_clear()
            .env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin")
            .env("DEBIAN_FRONTEND", "noninteractive");
        // SAFETY: in the child before exec, these use the literal paths with chroot(2) and chdir(2).
        unsafe { apt.pre_exec(|| std::os::unix::fs::chroot("/image").and_then(|()| std::env::set_current_dir("/"))); }
        let status = apt.status();
        // SAFETY: umount(2) with a valid string. The child has exited before releasing the bind mount.
        let unmounted = unsafe { libc::umount(c("/image/dev").as_ptr()) };
        let status = status.map_err(|e| format!("apt: {e}"))?;
        if !status.success() { return Err(format!("apt: {status}")) }
        sys(unmounted, || "the image's /dev was not unmounted".into())
    }

    /// The kernel modules a layer put in the image without their index (as Ubuntu's kernel packages leave it to their
    /// install), indexed by the image's own depmod: modprobe finds them, as on GitHub's runner. Each said; an image
    /// without depmod (nor modprobe, then) keeps them as they are.
    fn index_modules(root: &Path) -> Result<(), String> {
        use std::os::unix::process::CommandExt;
        let depmod = depmod(root);
        for kernel in unindexed(root) {
            let Some(depmod) = depmod else { println!("modules of {kernel}: not indexed (the image has no depmod)"); continue };
            let mut index = std::process::Command::new(format!("/{depmod}"));
            index.args(["-a", &kernel]).env_clear().env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin");
            let root = root.to_path_buf();
            // SAFETY: in the child before exec: chroot(2) and chdir(2) only.
            unsafe { index.pre_exec(move || std::os::unix::fs::chroot(&root).and_then(|()| std::env::set_current_dir("/"))); }
            let out = index.output().map_err(|e| format!("depmod: {e}"))?;
            if !out.status.success() { return Err(format!("depmod {kernel}: {}", String::from_utf8_lossy(&out.stderr).trim())) }
            println!("modules of {kernel}: indexed");
        }
        Ok(())
    }

    /// The image's AppArmor profiles compiled once, here, into the cache its parser reads at boot (the same kernel's
    /// features: this VM boots the kernel its jobs do): GitHub's runner image has 160 or so, and compiling them at each
    /// boot took AppArmor 1 s on a Mac and 10 s on a busy runner, before the job could start. Wanted, not needed: one
    /// not cached is said, and compiled at boot as before.
    fn cache_apparmor(root: &Path) {
        use std::os::unix::process::CommandExt;
        let Some(parser) = ["usr/sbin/apparmor_parser", "sbin/apparmor_parser"].into_iter().find(|p| root.join(p).exists()) else { return };
        // (Its features read where the kernel says them: securityfs, under the image's /sys.)
        let _ = mount("securityfs", "/sys/kernel/security", "securityfs", 0, "");
        let _ = mount("/sys", "/image/sys", "", libc::MS_BIND | libc::MS_REC, "");
        let mut compile = std::process::Command::new(format!("/{parser}"));
        compile.args(["--skip-kernel-load", "--write-cache", "--quiet", "--", "/etc/apparmor.d"]).env_clear().env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin");
        // SAFETY: in the child before exec: chroot(2) and chdir(2) only.
        unsafe { compile.pre_exec(|| std::os::unix::fs::chroot("/image").and_then(|()| std::env::set_current_dir("/"))); }
        let out = compile.output();
        // SAFETY: umount2(2) with a valid string; the child has exited.
        unsafe { libc::umount2(c("/image/sys").as_ptr(), libc::MNT_DETACH) };
        match out {
            Ok(o) if o.status.success() => println!("apparmor: profiles cached"),
            Ok(o) => println!("apparmor: not cached ({}): {}", o.status, String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or_default()),
            Err(e) => println!("apparmor: not cached: {e}"),
        }
    }

    /// The kernels whose modules are in the image without their index, by name.
    fn unindexed(root: &Path) -> Vec<String> {
        let mut kernels: Vec<String> = std::fs::read_dir(root.join("usr/lib/modules")).into_iter().flatten().flatten()
            .filter(|k| !k.path().join("modules.dep").exists()).map(|k| k.file_name().to_string_lossy().into_owned()).collect();
        kernels.sort();
        kernels
    }

    /// The image's depmod, where it has one.
    fn depmod(root: &Path) -> Option<&'static str> { ["usr/sbin/depmod", "sbin/depmod"].into_iter().find(|d| root.join(d).exists()) }

    /// GitHub's `runner` account (uid and gid 1001, sudo without a password, as GitHub's runner image has it) in an
    /// image that has none (a slim one): its runner is started as it.
    fn runner_user(root: &Path) -> Result<(), String> {
        let etc = root.join("etc");
        let has = |file: &str| std::fs::read_to_string(etc.join(file)).is_ok_and(|t| t.lines().any(|l| l.starts_with("runner:")));
        let add = |file: &str, line: &str| -> Result<(), String> {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().append(true).open(etc.join(file)).step().map_err(|e| format!("{file}: {e}"))?;
            writeln!(f, "{line}").step().map_err(|e| format!("{file}: {e}"))
        };
        if !etc.join("passwd").exists() || has("passwd") { return Ok(()) }
        // (Each added as a step of its own too.)
        add("passwd", "runner:x:1001:1001:runner:/home/runner:/bin/bash").step()?;
        if !has("group") { add("group", "runner:x:1001:").step()? }
        if etc.join("shadow").exists() && !has("shadow") { add("shadow", "runner:*:19000:0:99999:7:::").step()? }
        if etc.join("sudoers.d").is_dir() {
            let at = etc.join("sudoers.d/runner");
            std::fs::write(&at, "runner ALL=(ALL) NOPASSWD:ALL\n").step().map_err(|e| format!("sudoers: {e}"))?;
            std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o440)).step().map_err(|e| format!("sudoers: {e}"))?;
        }
        Ok(())
    }

    /// A layer read from `url` (plain HTTP, through the job's network) onto `to`: its files, those under `only`
    /// when said, its whiteouts applied. How many files.
    fn unpack(url: &str, only: &str, to: &Path) -> Result<u64, String> {
        let deb = std::cell::Cell::new(false);
        let mut tar = tar::Archive::new(opened(Box::new(Layer::open(url)?), &deb).map_err(|e| format!("{url}: {e}"))?);
        tar.set_preserve_permissions(true);
        tar.set_preserve_ownerships(true);
        tar.set_unpack_xattrs(true);
        tar.set_overwrite(true);
        let mut n = 0;
        for entry in tar.entries().step().map_err(|e| format!("{url}: {e}"))? {
            let mut entry = entry.step().map_err(|e| format!("{url}: {e}"))?;
            // (A folder's name as a layer writes it, `f/`, is the folder `f`.)
            let path: PathBuf = entry.path().step().map_err(|e| format!("{url}: {e}"))?.components().collect();
            if !path.starts_with(only) || path.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) { continue }
            let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            let parent: PathBuf = to.join(path.parent().unwrap_or(Path::new("")));
            // OCI's whiteouts: `.wh..wh..opq` empties its folder of what lower layers put there; `.wh.NAME` takes NAME out.
            if name == ".wh..wh..opq" {
                for e in std::fs::read_dir(&parent).into_iter().flatten().flatten() { remove(&e.path()) }
                continue
            }
            if let Some(gone) = name.strip_prefix(".wh.") { remove(&parent.join(gone)); continue }
            // (A file where a folder was, or the reverse: the later layer's.)
            let at = to.join(&path);
            // (A Debian package's folder where the image has a link to a folder, as a merged /usr's /lib: kept, its files
            // put through it, as dpkg does. Such a package (GitHub's 24.04 kernel's) keeps /lib/modules.)
            if deb.get() && entry.header().entry_type().is_dir() && std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink()) && at.is_dir() { continue }
            if std::fs::symlink_metadata(&at).is_ok_and(|m| m.is_dir() != entry.header().entry_type().is_dir()) { remove(&at) }
            // (A hard link to a file of the image, made here: the target named from the image's root.)
            if entry.header().entry_type() == tar::EntryType::Link {
                let target = entry.link_name().step().map_err(|e| format!("{url}: {e}"))?.unwrap_or_default().into_owned();
                // (Not one to a place outside the image, nor to a file of a part not taken.)
                if target.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) || !target.starts_with(only) { continue }
                remove(&at);
                std::fs::hard_link(to.join(&target), &at).step().map_err(|e| format!("{url}: {} to {}: {e}", path.display(), target.display()))?;
            } else {
                entry.unpack_in(to).step().map_err(|e| format!("{url}: {}: {}", path.display(), chain(&e)))?;
            }
            n += 1;
        }
        Ok(n)
    }

    /// A layer's tar from its bytes, by what they begin with: gzipped (as a registry's layers are), a Debian package
    /// (an `ar` archive: its files' `data.tar`, as Ubuntu's kernel packages have it), else a plain tar.
    /// (`deb`: noted, whether it is a Debian package.)
    pub(crate) fn opened<'a>(mut r: Box<dyn Read + 'a>, deb: &std::cell::Cell<bool>) -> std::io::Result<Box<dyn Read + 'a>> {
        let mut head = Vec::with_capacity(8);
        (&mut r).take(8).read_to_end(&mut head).step()?;
        // (The archive's own mark read: its members follow.)
        if head == b"!<arch>\n" { deb.set(true); return opened(member(r, "data.tar")?, deb) }
        let gzip = head.starts_with(&[0x1f, 0x8b]);
        let r: Box<dyn Read + 'a> = Box::new(std::io::Cursor::new(head).chain(r));
        Ok(if gzip { Box::new(flate2::read::GzDecoder::new(r)) } else { r })
    }

    /// The member of an `ar` archive (read past its mark) whose name begins `name`: its bytes.
    fn member<'a>(mut r: Box<dyn Read + 'a>, name: &str) -> std::io::Result<Box<dyn Read + 'a>> {
        loop {
            // (Each member: a header of 60 bytes, its name the first 16, its size in decimal at 48; its bytes padded to
            // an even length.)
            let mut header = [0u8; 60];
            r.read_exact(&mut header).map_err(|_| std::io::Error::other(format!("a Debian package without {name}"))).step()?;
            let size: u64 = String::from_utf8_lossy(&header[48..58]).trim().parse().map_err(|_| std::io::Error::other("a Debian package not whole")).step()?;
            if header.starts_with(name.as_bytes()) { return Ok(Box::new(r.take(size))) }
            let skip = size + size % 2;
            if std::io::copy(&mut (&mut r).take(skip), &mut std::io::sink()).unwrap_or(0) < skip { return Err(std::io::Error::other("a Debian package not whole")) }
        }
    }

    /// A layer's bytes from `url` (plain HTTP), asked for again when its connection drops or ends short (a job VM's
    /// network can reset one under load): read again from the start, what was read already passed over.
    struct Layer { url: String, r: BufReader<TcpStream>, len: u64, got: u64, asked: u32 }

    impl Layer {
        const MOST: u32 = 4;

        fn open(url: &str) -> Result<Self, String> {
            let (r, len) = Self::ask(url)?;
            Ok(Layer { url: url.to_string(), r, len, got: 0, asked: 1 })
        }

        /// Its answer read up to the body, and the body's length.
        fn ask(url: &str) -> Result<(BufReader<TcpStream>, u64), String> {
            let rest = url.strip_prefix("http://").ok_or_else(|| format!("{url}: not http://"))?;
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            let mut s = TcpStream::connect(host).step().map_err(|e| format!("{url}: {e}"))?;
            let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
            write!(s, "GET /{path} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\n\r\n").step().map_err(|e| format!("{url}: {e}"))?;
            let mut r = BufReader::new(s);
            let mut head = vec![];
            loop {
                let mut b = [0u8];
                r.read_exact(&mut b).step().map_err(|e| format!("{url}: {e}"))?;
                head.push(b[0]);
                if head.ends_with(b"\r\n\r\n") { break }
            }
            let head = String::from_utf8_lossy(&head);
            if !head.starts_with("HTTP/1.1 200") { return Err(format!("{url}: {}", head.lines().next().unwrap_or_default())) }
            // (One that does not say its length is read to its end, as it is.)
            let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())).unwrap_or(0);
            Ok((r, len))
        }
    }

    impl Read for Layer {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            loop {
                let cut = match self.r.read(buf).step() {
                    Ok(0) if self.got < self.len => "it ended short".to_string(),
                    Ok(n) => { self.got += n as u64; return Ok(n) }
                    Err(e) => e.to_string(),
                };
                if self.asked == Self::MOST { return Err(std::io::Error::other(format!("{cut} (asked {} times)", Self::MOST))) }
                println!("{}: {cut}: asked again, from byte {}", self.url, self.got);
                let (mut r, len) = Self::ask(&self.url).map_err(std::io::Error::other)?;
                self.asked += 1;
                // (What was read already passed over. A pass cut short leaves the answer before, where it is: read from
                // there it ends again at once, and is asked for once more.)
                if std::io::copy(&mut (&mut r).take(self.got), &mut std::io::sink()).unwrap_or(0) == self.got { (self.r, self.len) = (r, len) }
            }
        }
    }

    /// An error and what caused it.
    fn chain(e: &dyn std::error::Error) -> String {
        let mut said = e.to_string();
        let mut at = e.source();
        while let Some(c) = at { said.push_str(&format!(": {c}")); at = c.source() }
        said
    }

    fn remove(p: &Path) {
        let _ = std::fs::symlink_metadata(p).map(|m| if m.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) });
    }
}

/// The job's VM booted as the image's own machine: systemd as PID 1, after what it needs is written into the job's
/// root (its own disk's layer, never the image). As GitHub's runner boots, less what is the cloud's (Azure's agents,
/// cloud-init, the network's own managers: the VM's network and resolver are set already) or would wait for what a VM
/// has not (fstab's disks, a terminal's questions).
#[cfg(target_os = "linux")]
mod boot {
    use crate::faults::Step;
    use serde_json::{json, Map, Value};
    use std::ffi::CString;
    use std::path::Path;

    const SYSTEMD: &str = "/lib/systemd/systemd";
    const OWN: &str = "/run/superci";
    const UNITS: &str = "/run/systemd/system";
    /// Where the masks go: before /etc/systemd/system in systemd's order (/run/systemd/system comes after it, so a unit
    /// an image enables in /etc, as GitHub's runner image enables its own agents, would win over a mask there).
    const MASKS: &str = "/run/systemd/system.control";

    /// Not started where GitHub's runner does not run them either, or where a VM has nothing for them (masked: as if
    /// they were not there). A unit the image does not have is masked all the same: nothing.
    pub const MASKED: &[&str] = &[
        // The cloud's: Azure's agents and hosted runner, cloud-init, snaps.
        "walinuxagent.service", "walinuxagent-network-setup.service", "hv-kvp-daemon.service", "hosted-compute-agent.service",
        "cloud-init-local.service", "cloud-init-main.service", "cloud-init-network.service", "cloud-config.service", "cloud-final.service", "cloud-init.target",
        "cloud-init-hotplugd.socket", "snapd.service", "snapd.socket", "snapd.seeded.service", "snapd.apparmor.service", "primer.service",
        // The network and the clock: set by superci-init and the computer.
        "systemd-networkd.service", "systemd-networkd.socket", "systemd-networkd-wait-online.service", "NetworkManager.service", "NetworkManager-wait-online.service",
        "networkd-dispatcher.service", "systemd-resolved.service", "chrony.service", "systemd-timesyncd.service",
        // A terminal on the console (the job's output is there) and first-boot questions; disks and their checks.
        "getty@tty1.service", "serial-getty@ttyS0.service", "serial-getty@hvc0.service", "console-getty.service", "systemd-firstboot.service",
        // No modules to load: the VM's kernel has what it needs built in.
        "systemd-modules-load.service", "systemd-binfmt.service", "proc-sys-fs-binfmt_misc.automount", "proc-sys-fs-binfmt_misc.mount",
        "multipathd.service", "multipathd.socket", "udisks2.service", "lvm2-monitor.service", "iscsid.service", "iscsid.socket", "open-iscsi.service",
        "ModemManager.service", "e2scrub_reap.service", "xfs_scrub_all.service", "secureboot-db.service", "grub-common.service", "grub-initrd-fallback.service",
        // Timers and upkeep a job's few minutes have no use for.
        "apt-daily.timer", "apt-daily-upgrade.timer", "unattended-upgrades.service", "man-db.timer", "fstrim.timer", "motd-news.timer", "dpkg-db-backup.timer",
        "e2scrub_all.timer", "logrotate.timer", "update-notifier-download.timer", "update-notifier-motd.timer", "apport.service", "apport-autoreport.path",
        // ssh: no host keys in the image (left out as the machine's own), and no one to log in.
        "ssh.service", "ssh.socket",
    ];

    /// Where an image is made, besides: Docker, as its layers are kept for jobs another way, and the folder for
    /// temporary files, which stays on the image's disk (a line may need what the one before put there).
    pub const MASKED_IN_IMAGES: &[&str] = &["docker.service", "docker.socket", "containerd.service", "tmp.mount"];

    /// The job's unit: run as soon as the system's own start (its sysctls, its devices) is done, not after the rest
    /// (Docker starts beside it; the runner's started hook waits for it), with the limits GitHub's runner gets.
    pub const JOB_UNIT: &str = "[Unit]
Description=SuperCI job
DefaultDependencies=no
Wants=sysinit.target
After=sysinit.target

[Service]
Type=exec
ExecStart=/run/superci/superci-init job
StandardInput=null
StandardOutput=tty
StandardError=tty
TTYPath=/dev/console
TTYVHangup=no
LimitNOFILE=65536
LimitSTACK=16M
LimitCORE=infinity
TasksMax=infinity
";

    /// The memory reports (a Mac's VM gives them on its second console), from the start: as superci-init's own thread
    /// gives them without systemd (gone with the program systemd replaces).
    pub const MEMORY_UNIT: &str = "[Unit]
Description=SuperCI memory reports
DefaultDependencies=no

[Service]
ExecStart=/run/superci/superci-init memory
";

    fn c(s: &str) -> CString { CString::new(s).unwrap_or_default() }

    /// The root made ready for systemd, then systemd started in this process (PID 1). Returns only if it was not:
    /// why, with nothing the job needs changed.
    pub fn systemd(argv: &[String], env: &Map<String, Value>, docker: &Value) -> Result<std::convert::Infallible, String> {
        if !Path::new(SYSTEMD).is_file() { return Err("the image has none".into()) }
        ready(argv, env, docker, Path::new("/"))?;
        println!("superci-init [{:.3}s] systemd from here on", uptime());
        crate::faults::kept();
        let args = [c(SYSTEMD), c("--unit=multi-user.target"), c("--show-status=false")];
        let mut ptrs: Vec<*const libc::c_char> = args.iter().map(|a| a.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        // (A plain terminal: systemd asks a console it takes for a terminal of its size and colors, into the job's log.)
        let term = c("TERM=dumb");
        let envp: [*const libc::c_char; 2] = [term.as_ptr(), std::ptr::null()];
        // SAFETY: execve(2) with null-terminated arrays of valid strings; returns only on failure.
        unsafe { libc::execve(ptrs[0], ptrs.as_ptr(), envp.as_ptr()) };
        Err(format!("not started: {}", std::io::Error::last_os_error()))
    }

    /// What systemd and the job need, written under `root`: the job and this program where its unit finds them, the
    /// units and masks for this boot, Docker's settings, an fstab with nothing to wait for, the machine's own id.
    pub fn ready(argv: &[String], env: &Map<String, Value>, docker: &Value, root: &Path) -> Result<(), String> {
        let at = |p: &str| root.join(p.trim_start_matches('/'));
        // (Each write a step of its own, named where it is written.)
        #[track_caller]
        fn write(root: &Path, p: &str, text: &str) -> Result<(), String> { std::fs::write(root.join(p.trim_start_matches('/')), text).step().map_err(|e| format!("{p}: {e}")) }
        for d in [OWN, UNITS, MASKS, "/run/systemd/system/multi-user.target.wants", "/etc/docker"] { std::fs::create_dir_all(at(d)).step().map_err(|e| format!("{d}: {e}"))? }
        std::fs::copy("/proc/self/exe", at("/run/superci/superci-init")).step().map_err(|e| format!("superci-init: {e}"))?;
        write(root, "/run/superci/job.json", &json!({ "run": argv, "env": env }).to_string())?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(at("/run/superci/job.json"), std::fs::Permissions::from_mode(0o600)).step().map_err(|e| format!("job.json: {e}"))?;
        // (A measured run's values, as superci-layers gives its containers them: the units run this program too.)
        let measured: String = std::env::vars().filter(|(k, _)| k.starts_with("SUPERCOV_")).map(|(k, v)| format!("Environment=\"{k}={v}\"\n")).collect();
        write(root, "/run/systemd/system/superci-job.service", &format!("{JOB_UNIT}{measured}"))?;
        // (Rosetta translates code as it runs, into memory both written and run: no service may be denied it.)
        if crate::linux::ROSETTA.load(std::sync::atomic::Ordering::Relaxed) {
            std::fs::create_dir_all(at("/run/systemd/system/service.d")).step().map_err(|e| e.to_string())?;
            write(root, "/run/systemd/system/service.d/rosetta.conf", "[Service]\nMemoryDenyWriteExecute=no\n")?;
        }
        std::os::unix::fs::symlink("../superci-job.service", at("/run/systemd/system/multi-user.target.wants/superci-job.service")).step().map_err(|e| format!("its unit: {e}"))?;
        // (The memory reports too: ending at once where the VM has no second console for them.)
        write(root, "/run/systemd/system/superci-memory.service", &format!("{MEMORY_UNIT}{measured}"))?;
        std::os::unix::fs::symlink("../superci-memory.service", at("/run/systemd/system/multi-user.target.wants/superci-memory.service")).step().map_err(|e| format!("its unit: {e}"))?;
        let more = if at("/run/superci/disk").is_dir() { MASKED_IN_IMAGES } else { &[] };
        for unit in MASKED.iter().chain(more) { std::os::unix::fs::symlink("/dev/null", at(&format!("{MASKS}/{unit}"))).step().map_err(|e| format!("{unit}: {e}"))? }
        // (Docker's settings merged into the image's own, before docker.service reads them.)
        if let Some(settings) = docker.as_object().filter(|d| !d.is_empty()) {
            let mut own: Map<String, Value> = std::fs::read_to_string(at("/etc/docker/daemon.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
            own.extend(settings.clone());
            write(root, "/etc/docker/daemon.json", &Value::Object(own).to_string())?;
        }
        write(root, "/etc/fstab", "")?;
        let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid").step().map_err(|e| format!("machine-id: {e}"))?;
        write(root, "/etc/machine-id", &format!("{}\n", id.trim().replace('-', "")))?;
        Ok(())
    }

    /// The VM's time since it started (`/proc/uptime`), as superci-init's lines say it.
    fn uptime() -> f64 { std::fs::read_to_string("/proc/uptime").ok().and_then(|u| u.split_whitespace().next().and_then(|t| t.parse().ok())).unwrap_or_default() }

    /// The job, run by its unit: as superci-init runs it without systemd, the same lines said, then the VM powered off.
    pub fn job() {
        let say = |what: &str| println!("superci-init [{:.3}s] {what}", uptime());
        let job: Value = std::fs::read_to_string("/run/superci/job.json").ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let argv: Vec<String> = job["run"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
        // (Never none: `ready` wrote the job superci-init was given, one with a program.)
        let program = argv.first().cloned().unwrap_or_default();
        say(&format!("running {program}"));
        let env = job["env"].as_object().cloned().unwrap_or_default();
        let status = std::process::Command::new(&program).args(&argv[1.min(argv.len())..]).env_clear().envs(env.iter().map(|(k, v)| (k, v.as_str().unwrap_or_default())))
            .status().map_or_else(crate::linux::not_started, crate::linux::ended);
        say(&status);
        say("power off");
        // SAFETY: plain system calls; the VM ends here, as superci-init ends it without systemd.
        unsafe { (libc::tcdrain(1), libc::sync(), libc::reboot(libc::LINUX_REBOOT_CMD_POWER_OFF)) };
    }
}
