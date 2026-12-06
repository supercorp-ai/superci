//! SuperCI's init: PID 1 in a job's VM (Linux). Mounts what a system needs, sets the VM's address as SuperCI's
//! network gives it (10.0.2.15/24 through 10.0.2.2, which also resolves), reads the job's config once from the
//! metadata address, runs what it says, then powers the VM off: the VM ends when the job does.
//!
//! The config: `{"run": [program, args...], "env": {"NAME": "value"}}`; the job gets that environment alone.

fn main() {
    #[cfg(target_os = "linux")]
    linux::run();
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
        mounts();
        console();
        let network = network();
        say(&format!("network: {network}"));
        let config = config();
        let status = match config.as_ref().and_then(|c| c["run"].as_array().filter(|r| !r.is_empty()).cloned()) {
            Some(run) => {
                let argv: Vec<String> = run.iter().map(|a| a.as_str().unwrap_or_default().to_string()).collect();
                say(&format!("running {}", argv[0]));
                let env = config.as_ref().and_then(|c| c["env"].as_object().cloned()).unwrap_or_default();
                std::process::Command::new(&argv[0]).args(&argv[1..]).env_clear().envs(env.iter().map(|(k, v)| (k, v.as_str().unwrap_or_default())))
                    .status().map_or_else(|e| format!("not started: {e}"), |s| format!("ended: {s}"))
            }
            None => format!("no job: {}", config.map_or("no config".into(), |c| c.to_string())),
        };
        say(&status);
        say("power off");
        // (One statement: what was written, this too, is on its disk before the VM ends.)
        // SAFETY: plain system calls; the VM ends here.
        unsafe { (libc::sync(), libc::reboot(libc::LINUX_REBOOT_CMD_POWER_OFF)) };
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

    fn mounts() {
        for (what, at, kind) in [("proc", "/proc", "proc"), ("sysfs", "/sys", "sysfs"), ("devtmpfs", "/dev", "devtmpfs"), ("tmpfs", "/run", "tmpfs"), ("tmpfs", "/tmp", "tmpfs"), ("cgroup2", "/sys/fs/cgroup", "cgroup2")] {
            let _ = std::fs::create_dir_all(at);
            let c = |s: &str| CString::new(s).unwrap_or_default();
            // SAFETY: mount(2) with valid strings.
            unsafe { libc::mount(c(what).as_ptr(), c(at).as_ptr(), c(kind).as_ptr(), 0, std::ptr::null()) };
        }
        let _ = std::fs::create_dir_all("/etc");
        let _ = std::fs::write("/etc/resolv.conf", format!("nameserver {GATEWAY}\n"));
    }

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
