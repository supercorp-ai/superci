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
        format!("modules: {loaded}; {}", carried(port, tap(std::path::Path::new("/dev/net/tun")), || vsock(libc::AF_VSOCK, port, Duration::from_secs(10)), apart))
    }

    /// What came of carrying eth0: its TAP (made or not), then a socket to the computer, then a process carrying them.
    pub fn carried(port: u32, tap: std::io::Result<OwnedFd>, sock: impl FnOnce() -> std::io::Result<OwnedFd>, carrier: impl FnOnce(OwnedFd, OwnedFd) -> std::io::Result<i32>) -> String {
        let tap = match tap { Ok(t) => t, Err(e) => return format!("no TAP ({e})") };
        let sock = match sock() { Ok(s) => s, Err(e) => return format!("no vsock to the computer's port {port} ({e})") };
        match carrier(tap, sock) { Ok(child) => format!("eth0 carried over vsock port {port} (process {child})"), Err(e) => format!("not carried ({e})") }
    }

    /// A system call's answer: below 0, its error.
    pub fn cvt(r: i32) -> std::io::Result<i32> { if r < 0 { Err(std::io::Error::last_os_error()) } else { Ok(r) } }

    /// `carry` in a process of its own: its id.
    fn apart(tap: OwnedFd, sock: OwnedFd) -> std::io::Result<i32> {
        // SAFETY: fork(2) while this is the only thread; the child only carries frames until either end closes.
        cvt(unsafe { libc::fork() }).inspect(|&child| if child == 0 { std::process::exit(carry(tap, sock)) })
    }

    /// Frames both ways between a TAP and the computer, until either ends: 0 then.
    pub fn carry(tap: OwnedFd, sock: OwnedFd) -> i32 {
        // (Each read and write one call on its file, so both ways may share them.)
        let (tap, sock) = (std::sync::Arc::new(File::from(tap)), std::sync::Arc::new(File::from(sock)));
        let (t2, s2) = (tap.clone(), sock.clone());
        std::thread::spawn(move || super::into(&*s2, &*t2));
        let _ = super::out(&*tap, &*sock);
        0
    }

    /// A TAP named eth0 (made by `tun`, /dev/net/tun), its frames without a header of their own.
    pub fn tap(tun: &std::path::Path) -> std::io::Result<OwnedFd> {
        let f = std::fs::OpenOptions::new().read(true).write(true).open(tun)?;
        // SAFETY: TUNSETIFF with an ifreq naming eth0, IFF_TAP | IFF_NO_PI.
        let set = unsafe {
            let mut r: libc::ifreq = std::mem::zeroed();
            r.ifr_name.iter_mut().zip(b"eth0").for_each(|(c, b)| *c = *b as libc::c_char);
            r.ifr_ifru.ifru_flags = (libc::IFF_TAP | libc::IFF_NO_PI) as libc::c_short;
            libc::ioctl(std::os::fd::AsRawFd::as_raw_fd(&f), libc::TUNSETIFF as _, &r)
        };
        cvt(set).map(|_| OwnedFd::from(f))
    }

    /// A socket of `family` (AF_VSOCK) connected to the computer's `port`, tried until `within` is up (the computer
    /// listens as the VM starts).
    pub fn vsock(family: i32, port: u32, within: Duration) -> std::io::Result<OwnedFd> {
        let start = Instant::now();
        loop {
            // SAFETY: a socket made, then connect(2) with a sockaddr_vm for the host's CID and the port.
            let tried = cvt(unsafe { libc::socket(family, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) }).and_then(|s| unsafe {
                let s = OwnedFd::from_raw_fd(s);
                let mut a: libc::sockaddr_vm = std::mem::zeroed();
                a.svm_family = libc::AF_VSOCK as libc::sa_family_t;
                a.svm_cid = libc::VMADDR_CID_HOST;
                a.svm_port = port;
                cvt(libc::connect(std::os::fd::AsRawFd::as_raw_fd(&s), &a as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_vm>() as u32)).map(|_| s)
            });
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
        // (Either end failing: its error.)
        assert_eq!(into(Failing, &mut Tap(vec![], false)).unwrap_err().kind(), std::io::ErrorKind::ConnectionReset);
        assert_eq!(into(&[0u8, 1, 9][..], Failing).unwrap_err().kind(), std::io::ErrorKind::ConnectionReset);
        assert_eq!(out(Failing, &mut vec![]).unwrap_err().kind(), std::io::ErrorKind::ConnectionReset);
    }

    /// A stream that fails either way.
    struct Failing;
    impl Read for Failing { fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> { Err(std::io::ErrorKind::ConnectionReset.into()) } }
    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> { Err(std::io::ErrorKind::ConnectionReset.into()) }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }

    /// eth0's carrying, on this computer: each step's failure said; frames carried both ways until either end closes.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_carrier_says_what_failed_and_carries_frames_both_ways_until_an_end_closes() {
        use linux::*;
        use std::os::fd::{FromRawFd, OwnedFd};
        use std::os::unix::net::{UnixDatagram, UnixStream};
        use std::time::Duration;
        let fd = || OwnedFd::from(UnixStream::pair().unwrap().0);
        // Each step's failure, said.
        assert!(tap(std::path::Path::new("/no/such/tun")).is_err());
        // (Not a TUN device: TUNSETIFF refused.)
        assert!(tap(std::path::Path::new("/dev/null")).is_err());
        assert!(vsock(-1, 5000, Duration::ZERO).is_err());
        // (A socket made, its connect refused: tried again until its time is up.)
        let t = std::time::Instant::now();
        assert!(vsock(libc::AF_UNIX, 5000, Duration::from_millis(150)).is_err());
        assert!(t.elapsed() >= Duration::from_millis(150));
        assert_eq!(cvt(3).unwrap(), 3);
        assert!(cvt(-1).is_err());
        let no = || Err(std::io::Error::other("refused"));
        assert_eq!(carried(5000, no(), || unreachable!(), |_, _| unreachable!()), "no TAP (refused)");
        assert_eq!(carried(5000, Ok(fd()), no, |_, _| unreachable!()), "no vsock to the computer's port 5000 (refused)");
        assert_eq!(carried(5000, Ok(fd()), || Ok(fd()), |_, _| Err(std::io::Error::other("no process"))), "not carried (no process)");
        assert_eq!(carried(5000, Ok(fd()), || Ok(fd()), |_, _| Ok(42)), "eth0 carried over vsock port 5000 (process 42)");
        // Carried: a frame each way (the TAP one read a frame), until the TAP's other end closes. (A TAP stood in for by
        // a SOCK_SEQPACKET pair: a frame a read, as a TAP's, and its end read as one; a datagram pair's never is.)
        let mut ends = [0; 2];
        // SAFETY: a socket pair into two descriptors this test then owns.
        assert_eq!(unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, ends.as_mut_ptr()) }, 0);
        // SAFETY: each descriptor just made, owned once.
        let (tap_here, tap_there) = unsafe { (UnixDatagram::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
        let (sock_here, sock_there) = UnixStream::pair().unwrap();
        let (ended, carrier) = std::sync::mpsc::channel();
        std::thread::spawn(move || ended.send(carry(tap_there, OwnedFd::from(sock_there))));
        tap_here.send(&[1, 2, 3]).unwrap();
        let mut got = [0u8; 5];
        (&sock_here).read_exact(&mut got).unwrap();
        assert_eq!(got, [0, 3, 1, 2, 3]);
        (&sock_here).write_all(&[0, 2, 7, 8]).unwrap();
        let mut frame = [0u8; 16];
        let n = tap_here.recv(&mut frame).unwrap();
        assert_eq!(&frame[..n], [7, 8]);
        drop(tap_here);
        // (Within seconds: a carrier that missed its end fails here, not as a test that never ends.)
        assert_eq!(carrier.recv_timeout(Duration::from_secs(10)), Ok(0));
    }
}
