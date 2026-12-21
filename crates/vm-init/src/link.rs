//! A VM's network without a network device (a Windows computer's: OpenVMM on the Windows Hypervisor Platform gives
//! none a program of the computer can serve): `superci.link=vsock:PORT` on the kernel's command line. eth0 is made a
//! TAP, and its Ethernet frames carried over a vsock to the computer's port PORT, each after its two-byte length,
//! where superci-net takes them as it takes a network device's elsewhere. The rest of the VM's network is as on any
//! computer: its address, route and resolver set by `network`.
//!
//! The carrying is a process of its own, forked while superci-init is still alone (one thread): a job booted with
//! systemd replaces superci-init as PID 1, and its network must go on.
use std::io::{Read, Write};

/// The port of `superci.link=vsock:PORT` on a kernel's command line, if it says one.
pub fn port(cmdline: &str) -> Option<u32> {
    cmdline.split_whitespace().find_map(|w| w.strip_prefix("superci.link=vsock:")).and_then(|p| p.parse().ok()).filter(|p| *p > 0)
}

/// Frames read from the TAP (each read one frame) written to the computer, each after its length, until either ends.
pub fn out(mut tap: impl Read, mut to: impl Write) -> std::io::Result<()> {
    let mut b = vec![0u8; 65538];
    loop {
        let n = tap.read(&mut b[2..])?;
        if n == 0 { return Ok(()) }
        // (A TAP frame is at most its MTU and header: far below what two bytes say.)
        let len = u16::try_from(n).map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("a frame of {n} bytes")))?;
        b[..2].copy_from_slice(&len.to_be_bytes());
        to.write_all(&b[..n + 2])?;
    }
}

/// Frames from the computer, each after its length, written to the TAP (one write a frame), until either ends.
pub fn into(mut from: impl Read, mut tap: impl Write) -> std::io::Result<()> {
    let mut b = vec![0u8; 65535];
    loop {
        let mut len = [0u8; 2];
        match from.read_exact(&mut len) { Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(()), r => r? }
        let n = u16::from_be_bytes(len) as usize;
        from.read_exact(&mut b[..n])?;
        // (A TAP takes a frame whole or not at all.)
        if tap.write(&b[..n])? != n { return Err(std::io::Error::new(std::io::ErrorKind::WriteZero, "a frame written in part")) }
    }
}

#[cfg(target_os = "linux")]
pub mod linux {
    use std::fs::File;
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::time::{Duration, Instant};

    /// The modules a vsock to the computer needs where the kernel has them as modules, in the order they load (each
    /// after those it needs), those there taken: under `link/` in the modules superci-init loads. A Windows computer
    /// gives its VMs vsock and hv_sock (Hyper-V's sockets); the VM tests, on Cloud Hypervisor, virtio's.
    pub const MODULES: [&str; 4] = ["vsock.ko.zst", "vmw_vsock_virtio_transport_common.ko.zst", "vmw_vsock_virtio_transport.ko.zst", "hv_sock.ko.zst"];

    /// eth0 made a TAP and carried over a vsock to the computer's `port`, by a process of its own: what was done.
    pub fn up(port: u32, modules: &std::path::Path) -> String {
        let there: Vec<std::path::PathBuf> = MODULES.iter().map(|m| modules.join(m)).filter(|p| p.is_file()).collect();
        let loaded = crate::linux::load(&there);
        let tap = match tap() { Ok(t) => t, Err(e) => return format!("modules: {loaded}; no TAP ({e})") };
        let sock = match vsock(port, Duration::from_secs(10)) { Ok(s) => s, Err(e) => return format!("modules: {loaded}; no vsock to the computer's port {port} ({e})") };
        // SAFETY: fork(2) while this is the only thread; the child only carries frames until either end closes.
        match unsafe { libc::fork() } {
            0 => {
                let (t2, s2) = (tap.try_clone(), sock.try_clone());
                if let (Ok(t2), Ok(s2)) = (t2, s2) { std::thread::spawn(move || super::into(File::from(s2), File::from(t2))); }
                let _ = super::out(File::from(tap), File::from(sock));
                // SAFETY: the child ends here, nothing of its own to flush.
                unsafe { libc::_exit(0) }
            }
            -1 => format!("modules: {loaded}; not carried ({})", std::io::Error::last_os_error()),
            child => format!("modules: {loaded}; eth0 carried over vsock port {port} (process {child})"),
        }
    }

    /// A TAP named eth0, its frames without a header of their own.
    fn tap() -> std::io::Result<OwnedFd> {
        let f = std::fs::OpenOptions::new().read(true).write(true).open("/dev/net/tun")?;
        // SAFETY: TUNSETIFF with an ifreq naming eth0, IFF_TAP | IFF_NO_PI.
        unsafe {
            let mut r: libc::ifreq = std::mem::zeroed();
            r.ifr_name.iter_mut().zip(b"eth0").for_each(|(c, b)| *c = *b as libc::c_char);
            r.ifr_ifru.ifru_flags = (libc::IFF_TAP | libc::IFF_NO_PI) as libc::c_short;
            if libc::ioctl(std::os::fd::AsRawFd::as_raw_fd(&f), libc::TUNSETIFF as _, &r) != 0 { return Err(std::io::Error::last_os_error()) }
        }
        Ok(OwnedFd::from(f))
    }

    /// A vsock connected to the computer's `port`, tried until `within` is up (the computer listens as the VM starts).
    fn vsock(port: u32, within: Duration) -> std::io::Result<OwnedFd> {
        let start = Instant::now();
        loop {
            // SAFETY: a socket made, then connect(2) with a sockaddr_vm for the host's CID and the port.
            let tried = unsafe {
                let s = libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
                if s < 0 { Err(std::io::Error::last_os_error()) } else {
                    let s = OwnedFd::from_raw_fd(s);
                    let mut a: libc::sockaddr_vm = std::mem::zeroed();
                    a.svm_family = libc::AF_VSOCK as libc::sa_family_t;
                    a.svm_cid = libc::VMADDR_CID_HOST;
                    a.svm_port = port;
                    if libc::connect(std::os::fd::AsRawFd::as_raw_fd(&s), &a as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_vm>() as u32) == 0 { Ok(s) } else { Err(std::io::Error::last_os_error()) }
                }
            };
            match tried {
                Ok(s) => return Ok(s),
                Err(e) if start.elapsed() >= within => return Err(e),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_is_the_command_lines_own() {
        assert_eq!(port("console=ttyS0 superci.link=vsock:5000 quiet"), Some(5000));
        assert_eq!(port("superci.link=vsock:1"), Some(1));
        for none in ["", "console=ttyS0", "superci.link=vsock:", "superci.link=vsock:0", "superci.link=vsock:x", "superci.link=tcp:5000", "xsuperci.link=vsock:5"] {
            assert_eq!(port(none), None, "{none}");
        }
    }

    /// Reads of these sizes, one a frame (as a TAP gives them).
    struct Frames(Vec<Vec<u8>>);
    impl Read for Frames {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() { return Ok(0) }
            let f = self.0.remove(0);
            b[..f.len()].copy_from_slice(&f);
            Ok(f.len())
        }
    }

    #[test]
    fn frames_go_out_after_their_length_until_the_tap_ends() {
        let mut to = vec![];
        out(Frames(vec![vec![1, 2, 3], vec![9]]), &mut to).unwrap();
        assert_eq!(to, [0, 3, 1, 2, 3, 0, 1, 9]);
        assert!(out(Frames(vec![vec![0; 65536]]), &mut vec![]).is_err());
        let mut full = [0u8; 3];
        assert!(out(Frames(vec![vec![1, 2, 3]]), &mut full[..]).is_err());
    }

    /// A TAP that takes each frame whole, or (`short`) a byte less.
    struct Tap(Vec<Vec<u8>>, bool);
    impl Write for Tap {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.0.push(b.to_vec()); Ok(if self.1 { b.len() - 1 } else { b.len() }) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }

    #[test]
    fn frames_come_in_whole_one_write_each_until_the_computer_ends() {
        let mut tap = Tap(vec![], false);
        into(&[0u8, 3, 1, 2, 3, 0, 1, 9][..], &mut tap).unwrap();
        assert_eq!(tap.0, [vec![1, 2, 3], vec![9]]);
        assert_eq!(into(&[0u8, 3, 1][..], &mut Tap(vec![], false)).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
        // (Ended within a length: ended.)
        assert!(into(&[0u8][..], &mut Tap(vec![], false)).is_ok());
        assert_eq!(into(&[0u8, 2, 1, 2][..], &mut Tap(vec![], true)).unwrap_err().kind(), std::io::ErrorKind::WriteZero);
    }
}
