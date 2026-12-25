//! SuperCI's network for a job's VM. The VM's network device is one end of a socket pair, a datagram per Ethernet
//! frame; this stack, in the host program, is the other end, one per job. The VM is given an address by DHCP, a
//! resolver (the computer's own, asked for it), and TCP and UDP to the internet, made from the computer as any
//! program's connections are. Refused: the computer itself, its network, private, link-local, CGNAT, multicast and
//! reserved ranges, and IPv6. The VM reads its config once from the metadata address.
//!
//! smoltcp holds the VM's side of each TCP connection; ARP, DHCP, DNS, UDP and pings of the gateway are answered here.

#[cfg(target_os = "linux")]
pub mod vhost;

use smoltcp::iface::{Config, Interface, PollResult, SocketHandle, SocketSet};
use smoltcp::phy::{self, ChecksumCapabilities, DeviceCapabilities, Medium};
use smoltcp::socket::tcp::{self, State};
use smoltcp::time::{Duration as Span, Instant as Moment};
use smoltcp::wire::{
    ArpOperation, ArpPacket, ArpRepr, DhcpMessageType, DhcpOption, DhcpPacket, DhcpRepr, EthernetAddress, EthernetFrame,
    EthernetProtocol, EthernetRepr, HardwareAddress, Icmpv4Message, Icmpv4Packet, IpAddress, IpCidr, IpListenEndpoint,
    IpProtocol, Ipv4Packet, Ipv4Repr, TcpPacket, UdpPacket, UdpRepr,
};
use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::net::UnixDatagram;
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::Mutex;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// The gateway, the VM's resolver and DHCP server.
pub const GATEWAY: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
/// The address DHCP gives the VM.
pub const GUEST: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
/// Where the VM reads its config, once: `GET /superci/config`.
pub const METADATA: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(169, 254, 169, 254), 80);
pub const CONFIG_PATH: &str = "/superci/config";
/// The largest IP packet either way.
pub const MTU: usize = 1500;
/// The gateway's own hardware address (locally administered).
pub const GATEWAY_MAC: EthernetAddress = EthernetAddress([0x02, 0x5c, 0x00, 0x00, 0x00, 0x02]);
const DNS: SocketAddrV4 = SocketAddrV4::new(GATEWAY, 53);
/// Each TCP connection's room each way inside the stack.
const BUFFER: usize = 256 << 10;
const CONNECT: Duration = Duration::from_secs(10);
const UDP_IDLE: Duration = Duration::from_secs(60);
/// How long a VM may say nothing on a connection before it is let go: longer than smoltcp's longest wait between two
/// asks whether the VM reads again (60 s).
const QUIET: Duration = Duration::from_secs(150);
/// Ranges no connection reaches: this network, private, CGNAT, loopback, link-local, IETF, benchmarking, multicast,
/// reserved and broadcast.
const REFUSED: [(Ipv4Addr, u32); 11] = [
    (Ipv4Addr::new(0, 0, 0, 0), 8),
    (Ipv4Addr::new(10, 0, 0, 0), 8),
    (Ipv4Addr::new(100, 64, 0, 0), 10),
    (Ipv4Addr::new(127, 0, 0, 0), 8),
    (Ipv4Addr::new(169, 254, 0, 0), 16),
    (Ipv4Addr::new(172, 16, 0, 0), 12),
    (Ipv4Addr::new(192, 0, 0, 0), 24),
    (Ipv4Addr::new(192, 168, 0, 0), 16),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(224, 0, 0, 0), 4),
    (Ipv4Addr::new(240, 0, 0, 0), 4),
];

/// What is made of a config as the VM reads it.
pub type AsRead = fn(&[u8]) -> Vec<u8>;

/// What a job's network is given.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// What the VM reads from the metadata address, once (none: never, its asks answered as already taken).
    pub config: Vec<u8>,
    /// What is made of it as the VM reads it (the time it is then, say: a VM resumed from a saved state asks some
    /// seconds after it was given).
    pub as_read: Option<AsRead>,
    /// Where the VM's DNS questions go: the computer's own resolvers (the first).
    pub resolvers: Vec<SocketAddr>,
    /// The computer's own addresses, refused as the private ranges are.
    pub own: Vec<Ipv4Addr>,
    /// Addresses let through though refused: none, but a test's servers on this computer.
    pub allow: Vec<SocketAddrV4>,
    /// Ports of the metadata address that reach a place on the computer: the VM's connections to
    /// 169.254.169.254:PORT go to it (what the computer hands the VM, an image's layers say, at its own pace).
    pub forward: Vec<(u16, SocketAddr)>,
    /// How long a VM that is gone keeps its connections (none: the usual, `QUIET`).
    pub quiet: Option<Duration>,
}

impl Settings {
    /// A job's network with this config, the computer's resolvers and its own addresses.
    pub fn new(config: Vec<u8>) -> Settings {
        Settings { config, as_read: None, resolvers: computer_resolvers(), own: own_addresses(), allow: vec![], forward: vec![], quiet: None }
    }
}

/// The resolvers a resolv.conf names.
pub fn resolvers(conf: &str) -> Vec<SocketAddr> {
    conf.lines().filter_map(|l| l.trim().strip_prefix("nameserver ")).filter_map(|a| a.trim().parse::<IpAddr>().ok()).map(|ip| SocketAddr::new(ip, 53)).collect()
}

/// The computer's resolvers: resolv.conf's; on Windows its adapters' (those up).
#[cfg(unix)]
pub fn computer_resolvers() -> Vec<SocketAddr> { resolvers(&std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default()) }
#[cfg(windows)]
pub fn computer_resolvers() -> Vec<SocketAddr> {
    let mut seen = vec![];
    for a in ipconfig::get_adapters().unwrap_or_default().iter().filter(|a| a.oper_status() == ipconfig::OperStatus::IfOperStatusUp) {
        for ip in a.dns_servers() { if ip.is_ipv4() && !seen.contains(&SocketAddr::new(*ip, 53)) { seen.push(SocketAddr::new(*ip, 53)) } }
    }
    seen
}

/// The computer's own IPv4 addresses, on every interface.
#[cfg(windows)]
pub fn own_addresses() -> Vec<Ipv4Addr> {
    ipconfig::get_adapters().unwrap_or_default().iter().flat_map(|a| a.ip_addresses().to_vec()).filter_map(|ip| match ip { IpAddr::V4(v4) => Some(v4), IpAddr::V6(_) => None }).collect()
}

/// The computer's own IPv4 addresses, on every interface.
#[cfg(unix)]
pub fn own_addresses() -> Vec<Ipv4Addr> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills `list` with a list freed below; it stays null if it fails.
    unsafe { libc::getifaddrs(&mut list) };
    // SAFETY: each entry and its address are valid until freeifaddrs; an AF_INET address is a sockaddr_in.
    let own = std::iter::successors(unsafe { list.as_ref() }, |a| unsafe { a.ifa_next.as_ref() })
        .filter_map(|a| unsafe { a.ifa_addr.as_ref() }.filter(|s| i32::from(s.sa_family) == libc::AF_INET).map(|s| unsafe { *(s as *const libc::sockaddr as *const libc::sockaddr_in) }))
        .map(|s| Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr)))
        .collect();
    // SAFETY: the list getifaddrs made (or null).
    unsafe { libc::freeifaddrs(list) };
    own
}

/// Whether no connection may reach this address: in a refused range, or the computer's own.
pub fn refused(ip: Ipv4Addr, own: &[Ipv4Addr]) -> bool {
    REFUSED.iter().any(|(net, bits)| (u32::from(ip) ^ u32::from(*net)) >> (32 - bits) == 0) || own.contains(&ip)
}

/// Where a VM's frames come and go: a datagram each (a socket pair, a Mac's and a Linux computer's), or each with its
/// length on a stream (a Hyper-V socket, a Windows computer's).
pub trait Link: Send + Sync + 'static {
    /// The next frame (0: the link closed).
    fn recv(&self, buf: &mut [u8]) -> std::io::Result<usize>;
    /// A frame to the VM: dropped, not waited on, when the VM has no room for it (TCP sends it again; a VM that takes
    /// no more never holds the stack).
    fn send(&self, frame: &[u8]) -> std::io::Result<()>;
    /// Closed both ways: its reader wakes and ends.
    fn close(&self);
    /// Made ready as the stack takes it.
    fn ready(&self) {}
}

#[cfg(unix)]
impl Link for UnixDatagram {
    fn recv(&self, buf: &mut [u8]) -> std::io::Result<usize> { UnixDatagram::recv(self, buf) }
    fn send(&self, frame: &[u8]) -> std::io::Result<()> { UnixDatagram::send(self, frame).map(|_| ()) }
    fn close(&self) { let _ = self.shutdown(Shutdown::Both); }
    // (A frame the VM has no room for waits a second at most, then is dropped.)
    fn ready(&self) { self.set_write_timeout(Some(Duration::from_secs(1))).expect("a socket's timeout set") }
}

/// Frames on a stream, each after its length (two bytes, big-endian): the VM's side of a Hyper-V socket says them
/// so. Frames to the VM are written by a thread of its own from a queue of 1024: one that finds the queue full is
/// dropped, as a datagram the VM has no room for is.
pub struct Framed {
    reader: Mutex<Box<dyn Read + Send>>,
    queue: Mutex<Option<SyncSender<Vec<u8>>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    closer: Box<dyn Fn() + Send + Sync>,
}

impl Framed {
    /// The stream's two halves (a clone each way), and what closes it both ways.
    pub fn new(reader: impl Read + Send + 'static, mut writer: impl Write + Send + 'static, close: impl Fn() + Send + Sync + 'static) -> Framed {
        let (queue, frames) = sync_channel::<Vec<u8>>(1024);
        let w = thread::spawn(move || {
            for f in frames {
                // (A frame too long for its length is not said: MTU is far below it.)
                let Ok(n) = u16::try_from(f.len()) else { continue };
                if writer.write_all(&[&n.to_be_bytes()[..], &f].concat()).is_err() { break }
            }
        });
        Framed { reader: Mutex::new(Box::new(reader)), queue: Mutex::new(Some(queue)), writer: Mutex::new(Some(w)), closer: Box::new(close) }
    }
}

impl Link for Framed {
    fn recv(&self, buf: &mut [u8]) -> std::io::Result<usize> {
        let mut r = self.reader.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut len = [0u8; 2];
        match r.read_exact(&mut len) { Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(0), other => other? }
        let n = u16::from_be_bytes(len) as usize;
        if n == 0 || n > buf.len() { return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("a frame of {n} bytes"))) }
        r.read_exact(&mut buf[..n])?;
        Ok(n)
    }
    fn send(&self, frame: &[u8]) -> std::io::Result<()> {
        match self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map(|q| q.try_send(frame.to_vec())) {
            Some(Ok(())) | Some(Err(TrySendError::Full(_))) => Ok(()),
            _ => Err(std::io::ErrorKind::BrokenPipe.into()),
        }
    }
    fn close(&self) {
        (self.closer)();
        self.queue.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
        if let Some(w) = self.writer.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take() { let _ = w.join(); }
    }
}

/// A socket pair for a VM's network device, room for bursts each way: the VM's end, then the stack's.
#[cfg(unix)]
pub fn pair() -> std::io::Result<(UnixDatagram, UnixDatagram)> {
    UnixDatagram::pair().map(|(vm, stack)| {
        [&vm, &stack].into_iter().flat_map(|s| [(s, libc::SO_SNDBUF, 1 << 20), (s, libc::SO_RCVBUF, 4 << 20)]).for_each(|(s, option, size): (&UnixDatagram, i32, i32)| {
            // SAFETY: an int option on an open socket.
            unsafe { libc::setsockopt(s.as_raw_fd(), libc::SOL_SOCKET, option, &size as *const i32 as *const libc::c_void, 4) };
        });
        (vm, stack)
    })
}

/// A job's network, running until stopped.
pub struct Stack {
    events: Sender<Event>,
    link: Arc<dyn Link>,
    thread: JoinHandle<()>,
    reader: JoinHandle<()>,
}

impl Stack {
    /// The stack on this end of the VM's link.
    pub fn start(link: impl Link, settings: Settings) -> Stack {
        link.ready();
        let link: Arc<dyn Link> = Arc::new(link);
        let (events, taken) = channel();
        let (l, e) = (link.clone(), events.clone());
        let reader = thread::spawn(move || {
            let mut buf = vec![0; 65536];
            while let Ok(n @ 1..) = l.recv(&mut buf) {
                let _ = e.send(Event::Frame(buf[..n].to_vec()));
            }
        });
        let net = Net::new(link.clone(), events.clone(), settings);
        Stack { events, link, thread: thread::spawn(move || net.run(taken)), reader }
    }

    /// Every connection ended, the socket closed.
    pub fn stop(self) {
        let _ = self.events.send(Event::Stop);
        self.link.close();
        let _ = self.thread.join();
        let _ = self.reader.join();
    }
}

/// A connection or a flow: the VM's port, and where it goes as the VM sees it.
type Key = (u16, SocketAddrV4);

enum Event {
    Frame(Vec<u8>),
    /// The far end of a connection the VM asked for, or none.
    Connected(Key, Option<TcpStream>),
    /// Bytes from the far end; the next read waits until the VM has them all.
    Data(Key, Vec<u8>),
    /// The far end ended its side: cleanly, or not.
    Ended(Key, bool),
    /// The far end has the last bytes it was given.
    Wrote(Key),
    /// A datagram back to the VM.
    Datagram(Key, Vec<u8>),
    Stop,
}

/// smoltcp's device: IP packets in from the VM, out to it.
#[derive(Default)]
struct Packets {
    rx: VecDeque<Vec<u8>>,
    tx: Vec<Vec<u8>>,
}

struct Rx(Vec<u8>);
struct Tx<'a>(&'a mut Vec<Vec<u8>>);

impl phy::RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R { f(&self.0) }
}

impl phy::TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut b = vec![0; len];
        let r = f(&mut b);
        self.0.push(b);
        r
    }
}

impl phy::Device for Packets {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;
    fn receive(&mut self, _: Moment) -> Option<(Rx, Tx<'_>)> { self.rx.pop_front().map(|p| (Rx(p), Tx(&mut self.tx))) }
    fn transmit(&mut self, _: Moment) -> Option<Tx<'_>> { Some(Tx(&mut self.tx)) }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = MTU;
        c
    }
}

/// A connection the far end took.
struct Flow {
    socket: SocketHandle,
    stream: Arc<TcpStream>,
    /// To the far end: bytes, or the VM's end of sending.
    out: Sender<Option<Vec<u8>>>,
    /// The far end's reader may read on.
    go: Sender<()>,
    /// From the far end, not yet taken by the VM's side.
    pending: Vec<u8>,
    /// The far end's reader waits for `go`.
    waiting: bool,
    ended: Option<bool>,
    writing: bool,
    fin: bool,
}

impl Drop for Flow {
    fn drop(&mut self) { let _ = self.stream.shutdown(Shutdown::Both); }
}

/// A connection to the metadata address: one question, one answer.
struct Asked {
    socket: SocketHandle,
    said: Vec<u8>,
    /// The answer, what of it the socket has not taken yet (it takes up to its buffer at a time); `None` until asked.
    left: Option<Vec<u8>>,
}

/// A UDP flow: its socket on the computer, connected to where the VM sends.
struct Udp {
    socket: Arc<UdpSocket>,
    last: Instant,
}

impl Drop for Udp {
    // Its reader wakes and ends.
    fn drop(&mut self) {
        let _ = socket2::SockRef::from(&*self.socket).shutdown(Shutdown::Both);
    }
}

struct Net {
    link: Arc<dyn Link>,
    events: Sender<Event>,
    settings: Settings,
    config: Option<Vec<u8>>,
    iface: Interface,
    sockets: SocketSet<'static>,
    packets: Packets,
    /// The VM's hardware address, as its frames say.
    guest: EthernetAddress,
    /// Connections whose far end is being asked, with the VM's SYN.
    connecting: HashMap<Key, Vec<u8>>,
    flows: HashMap<Key, Flow>,
    asked: HashMap<Key, Asked>,
    udp: HashMap<Key, Udp>,
}

impl Net {
    fn new(link: Arc<dyn Link>, events: Sender<Event>, settings: Settings) -> Net {
        let mut packets = Packets::default();
        let mut config = Config::new(HardwareAddress::Ip);
        config.random_seed = Instant::now().elapsed().as_nanos() as u64 ^ std::process::id() as u64;
        let mut iface = Interface::new(config, &mut packets, Moment::now());
        iface.update_ip_addrs(|a| { let _ = a.push(IpCidr::new(IpAddress::Ipv4(GATEWAY), 24)); });
        iface.set_any_ip(true);
        Net {
            link, events, config: (!settings.config.is_empty()).then(|| settings.config.clone()), settings, iface, sockets: SocketSet::new(vec![]), packets,
            guest: EthernetAddress::BROADCAST, connecting: HashMap::new(), flows: HashMap::new(), asked: HashMap::new(), udp: HashMap::new(),
        }
    }

    fn run(mut self, taken: Receiver<Event>) {
        loop {
            let wait = self.iface.poll_delay(Moment::now(), &self.sockets).map_or(Duration::from_secs(1), |d| Duration::from_micros(d.total_micros()));
            let first = taken.recv_timeout(wait.min(Duration::from_secs(1))).ok();
            for event in first.into_iter().chain(taken.try_iter().take(1024)) {
                match event {
                    Event::Frame(f) => self.frame(&f),
                    Event::Connected(key, stream) => self.connected(key, stream),
                    Event::Data(key, bytes) => { let _ = self.flows.get_mut(&key).map(|f| { f.pending.extend_from_slice(&bytes); f.waiting = true; }); }
                    Event::Ended(key, clean) => { let _ = self.flows.get_mut(&key).map(|f| f.ended = Some(clean)); }
                    Event::Wrote(key) => { let _ = self.flows.get_mut(&key).map(|f| f.writing = false); }
                    Event::Datagram(key, bytes) => self.udp_to(self.guest, key.1, SocketAddrV4::new(GUEST, key.0), &bytes),
                    Event::Stop => return,
                }
            }
            self.udp.retain(|_, u| u.last.elapsed() < UDP_IDLE);
            self.turn();
        }
    }

    /// smoltcp, the connections and what they send, until nothing more moves; then the ended ones let go.
    fn turn(&mut self) {
        loop {
            let polled = self.iface.poll(Moment::now(), &mut self.packets, &mut self.sockets);
            let moved = self.pump();
            for p in std::mem::take(&mut self.packets.tx) {
                send(&self.link, self.guest, EthernetProtocol::Ipv4, p.len(), |b| b.copy_from_slice(&p));
            }
            if polled == PollResult::None && !moved { break }
        }
        let ended = |s: &tcp::Socket| matches!(s.state(), State::Closed | State::TimeWait);
        let flows: Vec<Key> = self.flows.iter().filter(|(_, f)| ended(self.sockets.get(f.socket))).map(|(k, _)| *k).collect();
        for key in flows {
            let flow = self.flows.remove(&key).unwrap();
            self.sockets.remove(flow.socket);
        }
        let asked: Vec<Key> = self.asked.iter().filter(|(_, a)| ended(self.sockets.get(a.socket))).map(|(k, _)| *k).collect();
        for key in asked {
            let a = self.asked.remove(&key).unwrap();
            self.sockets.remove(a.socket);
        }
    }

    /// Bytes between each connection's two ends; whether any moved.
    fn pump(&mut self) -> bool {
        let mut moved = false;
        for f in self.flows.values_mut() {
            let s = self.sockets.get_mut::<tcp::Socket>(f.socket);
            let n = s.send_slice(&f.pending).unwrap_or(0);
            f.pending.drain(..n);
            moved |= n > 0;
            if f.waiting && f.pending.is_empty() {
                f.waiting = false;
                let _ = f.go.send(());
            }
            // (The far end's end comes after all it sent was given to the VM: its reader reads on only when
            // nothing is pending. Its socket changed so is polled again before it is let go: its FIN or reset sent.)
            let before = s.state();
            match f.ended {
                Some(true) => s.close(),
                Some(false) => s.abort(),
                _ => {}
            }
            moved |= s.state() != before;
            if !f.writing && s.can_recv() {
                let mut b = vec![0; s.recv_queue()];
                let n = s.recv_slice(&mut b).unwrap_or(0);
                b.truncate(n);
                let _ = f.out.send(Some(b));
                f.writing = true;
                moved = true;
            } else if !f.writing && !f.fin && matches!(s.state(), State::CloseWait | State::LastAck | State::Closing | State::TimeWait) {
                let _ = f.out.send(None);
                f.fin = true;
            }
        }
        for a in self.asked.values_mut() {
            let s = self.sockets.get_mut::<tcp::Socket>(a.socket);
            let mut b = [0; 2048];
            let n = s.recv_slice(&mut b).unwrap_or(0);
            a.said.extend_from_slice(&b[..n]);
            if a.left.is_none() && s.may_send() && a.said.windows(4).any(|w| w == b"\r\n\r\n") {
                a.left = Some(answer(&a.said, &mut self.config, self.settings.as_read));
            }
            // (Given as the socket takes it: a config bigger than its buffer arrives whole, then the socket closes.)
            if let Some(left) = a.left.as_mut().filter(|l| !l.is_empty()) {
                let sent = s.send_slice(left).unwrap_or(0);
                left.drain(..sent);
                if left.is_empty() { s.close() }
                moved |= sent > 0;
            }
        }
        moved
    }

    fn frame(&mut self, bytes: &[u8]) {
        let Ok(eth) = EthernetFrame::new_checked(bytes) else { return };
        self.guest = eth.src_addr();
        match eth.ethertype() {
            EthernetProtocol::Arp => self.arp(eth.payload()),
            EthernetProtocol::Ipv4 => self.ipv4(eth.payload()),
            _ => {}
        }
    }

    /// Only the gateway's address and the metadata address are answered for (macOS asks for the metadata
    /// address itself: 169.254.0.0/16 is on its link there); everything else is reached through the gateway.
    fn arp(&self, bytes: &[u8]) {
        let Ok(ArpRepr::EthernetIpv4 { operation: ArpOperation::Request, source_hardware_addr, source_protocol_addr, target_protocol_addr, .. }) =
            ArpPacket::new_checked(bytes).and_then(|p| ArpRepr::parse(&p))
        else { return };
        if target_protocol_addr != GATEWAY && target_protocol_addr != *METADATA.ip() { return }
        let reply = ArpRepr::EthernetIpv4 { operation: ArpOperation::Reply, source_hardware_addr: GATEWAY_MAC, source_protocol_addr: target_protocol_addr, target_hardware_addr: source_hardware_addr, target_protocol_addr: source_protocol_addr };
        send(&self.link, source_hardware_addr, EthernetProtocol::Arp, reply.buffer_len(), |b| reply.emit(&mut ArpPacket::new_unchecked(b)));
    }

    fn ipv4(&mut self, bytes: &[u8]) {
        let Ok(p) = Ipv4Packet::new_checked(bytes) else { return };
        let Ok(ip) = Ipv4Repr::parse(&p, &ChecksumCapabilities::default()) else { return };
        match ip.next_header {
            IpProtocol::Tcp => self.tcp(ip, p.payload(), &bytes[..usize::from(p.total_len())]),
            IpProtocol::Udp => self.udp(ip, p.payload()),
            IpProtocol::Icmp => self.icmp(ip, p.payload()),
            _ => {}
        }
    }

    /// A connection's first SYN: to the metadata address, answered here (its forwarded ports go where they are
    /// forwarded); elsewhere let through, the far end asked
    /// first, the SYN kept until it answers; refused, or anything else, to smoltcp (which resets what it has no
    /// connection for).
    fn tcp(&mut self, ip: Ipv4Repr, segment: &[u8], packet: &[u8]) {
        let Ok(t) = TcpPacket::new_checked(segment) else { return };
        let key = (t.src_port(), SocketAddrV4::new(ip.dst_addr, t.dst_port()));
        let syn = t.syn() && !t.ack();
        let known = self.flows.contains_key(&key) || self.asked.contains_key(&key);
        if !syn || known {
            self.packets.rx.push_back(packet.to_vec());
        } else if key.1 == METADATA {
            let socket = self.listen(METADATA);
            self.asked.insert(key, Asked { socket, said: vec![], left: None });
            self.packets.rx.push_back(packet.to_vec());
        } else if let Some(far) = self.far_end(key.1) {
            let events = self.events.clone();
            self.connecting.entry(key).or_insert_with(|| {
                thread::spawn(move || { let _ = events.send(Event::Connected(key, TcpStream::connect_timeout(&far, CONNECT).ok())); });
                packet.to_vec()
            });
        } else {
            self.packets.rx.push_back(packet.to_vec());
        }
    }

    /// The far end answered: the VM's SYN goes on, to a connection if the far end took one, else to a reset.
    fn connected(&mut self, key: Key, stream: Option<TcpStream>) {
        self.packets.rx.push_back(self.connecting.remove(&key).unwrap_or_default());
        let Some(stream) = stream else { return };
        let socket = self.listen(key.1);
        let stream = Arc::new(stream);
        let _ = stream.set_nodelay(true);
        let (out, writes) = channel::<Option<Vec<u8>>>();
        let (go, gone) = channel::<()>();
        let (w, e) = (stream.clone(), self.events.clone());
        thread::spawn(move || {
            // (Each write in turn until the sender goes; none, when it goes first.)
            writes.into_iter().for_each(|piece| match piece {
                Some(b) => { let _ = (&*w).write_all(&b); let _ = e.send(Event::Wrote(key)); }
                None => { let _ = w.shutdown(Shutdown::Write); }
            });
        });
        let (r, e) = (stream.clone(), self.events.clone());
        thread::spawn(move || {
            let mut buf = vec![0; 64 << 10];
            loop {
                match (&*r).read(&mut buf) {
                    Ok(n @ 1..) => { let _ = e.send(Event::Data(key, buf[..n].to_vec())); let _ = gone.recv(); }
                    end => { let _ = e.send(Event::Ended(key, end.is_ok())); break }
                }
            }
        });
        self.flows.insert(key, Flow { socket, stream, out, go, pending: vec![], waiting: false, ended: None, writing: false, fin: false });
    }

    fn listen(&mut self, at: SocketAddrV4) -> SocketHandle {
        let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; BUFFER]), tcp::SocketBuffer::new(vec![0; BUFFER]));
        let _ = s.listen(IpListenEndpoint { addr: Some(IpAddress::Ipv4(*at.ip())), port: at.port() });
        // (A connection nothing is said on stays, as on any network: the VM's kernel is asked now and then, and answers
        // for it. Only that of a VM that answers no more ends.)
        let quiet = Span::from(self.settings.quiet.unwrap_or(QUIET));
        s.set_timeout(Some(quiet));
        s.set_keep_alive(Some(quiet / 5));
        s.set_nagle_enabled(false);
        self.sockets.add(s)
    }

    /// Where a connection to `to` goes on the computer's side: a port of the metadata address forwarded, or `to` itself
    /// when it is let through; none, refused.
    fn far_end(&self, to: SocketAddrV4) -> Option<SocketAddr> {
        match *to.ip() == *METADATA.ip() {
            true => self.settings.forward.iter().find(|(port, _)| *port == to.port()).map(|(_, at)| *at),
            false => self.let_through(to).then_some(SocketAddr::V4(to)),
        }
    }

    fn let_through(&self, to: SocketAddrV4) -> bool { self.settings.allow.contains(&to) || !refused(*to.ip(), &self.settings.own) }

    fn udp(&mut self, ip: Ipv4Repr, bytes: &[u8]) {
        let Ok((u, payload)) = UdpPacket::new_checked(bytes)
            .and_then(|p| UdpRepr::parse(&p, &IpAddress::Ipv4(ip.src_addr), &IpAddress::Ipv4(ip.dst_addr), &ChecksumCapabilities::default()).map(|u| (u, p.payload())))
        else { return };
        let to = SocketAddrV4::new(ip.dst_addr, u.dst_port);
        if u.dst_port == 67 {
            self.dhcp(payload);
        } else if to == DNS || self.let_through(to) {
            self.forward((u.src_port, to), payload);
        }
    }

    /// A datagram on its flow's socket: DNS to the computer's resolver, the rest where the VM sent it.
    fn forward(&mut self, key: Key, payload: &[u8]) {
        let far = match key.1 == DNS { true => self.settings.resolvers.first().copied(), false => Some(SocketAddr::V4(key.1)) };
        let events = self.events.clone();
        let flow = match self.udp.entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
            std::collections::hash_map::Entry::Vacant(e) => far.and_then(|far| udp_flow(key, far, events)).map(|u| e.insert(u)),
        };
        let _ = flow.map(|f| { f.last = Instant::now(); f.socket.send(payload) });
    }

    /// An address for the VM: offered when it asks, given when it asks for it.
    fn dhcp(&self, bytes: &[u8]) {
        let Ok(p) = DhcpPacket::new_checked(bytes) else { return };
        let Ok(asked) = DhcpRepr::parse(&p) else { return };
        let message_type = match asked.message_type {
            DhcpMessageType::Discover => DhcpMessageType::Offer,
            DhcpMessageType::Request => DhcpMessageType::Ack,
            _ => return,
        };
        let (dns, mtu) = (GATEWAY.octets(), (MTU as u16).to_be_bytes());
        let options = [DhcpOption { kind: 6, data: &dns }, DhcpOption { kind: 26, data: &mtu }];
        let reply = DhcpRepr {
            message_type, transaction_id: asked.transaction_id, secs: 0, client_hardware_address: asked.client_hardware_address,
            client_ip: Ipv4Addr::UNSPECIFIED, your_ip: GUEST, server_ip: GATEWAY, router: Some(GATEWAY), subnet_mask: Some(Ipv4Addr::new(255, 255, 255, 0)),
            relay_agent_ip: Ipv4Addr::UNSPECIFIED, broadcast: false, requested_ip: None, client_identifier: None, server_identifier: Some(GATEWAY),
            parameter_request_list: None, dns_servers: None, max_size: None, lease_duration: Some(86_400), renew_duration: None, rebind_duration: None,
            additional_options: &options,
        };
        let mut b = vec![0; reply.buffer_len()];
        let _ = reply.emit(&mut DhcpPacket::new_unchecked(&mut b[..]));
        self.udp_to(EthernetAddress::BROADCAST, SocketAddrV4::new(GATEWAY, 67), SocketAddrV4::new(Ipv4Addr::BROADCAST, 68), &b);
    }

    /// Pings of the gateway are answered; nothing else is.
    fn icmp(&self, ip: Ipv4Repr, bytes: &[u8]) {
        let mut reply = bytes.to_vec();
        let Ok(mut p) = Icmpv4Packet::new_checked(&mut reply[..]) else { return };
        if ip.dst_addr != GATEWAY || p.msg_type() != Icmpv4Message::EchoRequest || !p.verify_checksum() { return }
        p.set_msg_type(Icmpv4Message::EchoReply);
        p.fill_checksum();
        self.ip_to(self.guest, GATEWAY, ip.src_addr, IpProtocol::Icmp, &reply);
    }

    /// A datagram to the VM, in one frame (a larger one is not sent: the VM asks again, as DNS does over TCP).
    fn udp_to(&self, mac: EthernetAddress, from: SocketAddrV4, to: SocketAddrV4, payload: &[u8]) {
        if 28 + payload.len() > MTU { return }
        let mut b = vec![0; 8 + payload.len()];
        UdpRepr { src_port: from.port(), dst_port: to.port() }.emit(
            &mut UdpPacket::new_unchecked(&mut b[..]), &IpAddress::Ipv4(*from.ip()), &IpAddress::Ipv4(*to.ip()), payload.len(),
            |p| p.copy_from_slice(payload), &ChecksumCapabilities::default(),
        );
        self.ip_to(mac, *from.ip(), *to.ip(), IpProtocol::Udp, &b);
    }

    fn ip_to(&self, mac: EthernetAddress, src: Ipv4Addr, dst: Ipv4Addr, kind: IpProtocol, payload: &[u8]) {
        let ip = Ipv4Repr { src_addr: src, dst_addr: dst, next_header: kind, payload_len: payload.len(), hop_limit: 64 };
        send(&self.link, mac, EthernetProtocol::Ipv4, ip.buffer_len() + payload.len(), |b| {
            let mut p = Ipv4Packet::new_unchecked(b);
            ip.emit(&mut p, &ChecksumCapabilities::default());
            p.payload_mut().copy_from_slice(payload);
        });
    }
}

/// A UDP flow's socket on the computer, connected to where it goes, its replies read back to the VM until it closes.
fn udp_flow(key: Key, far: SocketAddr, events: Sender<Event>) -> Option<Udp> {
    let any = match far { SocketAddr::V4(_) => SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)), SocketAddr::V6(_) => SocketAddr::from((Ipv6Addr::UNSPECIFIED, 0)) };
    UdpSocket::bind(any).and_then(|s| s.connect(far).map(|_| s)).ok().map(|s| {
        let socket = Arc::new(s);
        let r = socket.clone();
        thread::spawn(move || {
            let mut buf = vec![0; 65536];
            while let Ok(n @ 1..) = r.recv(&mut buf) {
                let _ = events.send(Event::Datagram(key, buf[..n].to_vec()));
            }
        });
        Udp { socket, last: Instant::now() }
    })
}

/// The answer at the metadata address: the config once, then that it was taken.
fn answer(said: &[u8], config: &mut Option<Vec<u8>>, as_read: Option<AsRead>) -> Vec<u8> {
    let (status, body) = match said.starts_with(format!("GET {CONFIG_PATH} ").as_bytes()) {
        true => config.take().map_or(("410 Gone", b"Already taken.\n".to_vec()), |c| ("200 OK", as_read.map_or_else(|| c.clone(), |f| f(&c)))),
        false => ("404 Not Found", b"Not here.\n".to_vec()),
    };
    [format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes(), body].concat()
}

/// A frame from the gateway.
fn send(link: &Arc<dyn Link>, to: EthernetAddress, kind: EthernetProtocol, len: usize, fill: impl FnOnce(&mut [u8])) {
    let mut b = vec![0; 14 + len];
    let mut f = EthernetFrame::new_unchecked(&mut b[..]);
    EthernetRepr { src_addr: GATEWAY_MAC, dst_addr: to, ethertype: kind }.emit(&mut f);
    fill(f.payload_mut());
    let _ = link.send(&b);
}
