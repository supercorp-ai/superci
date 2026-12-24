//! A job's network driven from a VM's side: a guest stand-in (smoltcp, as a VM's kernel would be) on the VM's end of
//! its link, and frames written by hand for what a kernel would not send. Each test runs on every link a computer
//! gives its VMs: a datagram socket pair (a Mac's, a Linux computer's) and frames on a stream (a Windows computer's
//! Hyper-V socket; here a TCP connection on this computer).
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{self, ChecksumCapabilities, DeviceCapabilities, Medium};
use smoltcp::socket::{dhcpv4, tcp, udp};
use smoltcp::time::Instant as Moment;
use smoltcp::wire::*;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV4, TcpListener, UdpSocket};
use std::cell::Cell;
#[cfg(unix)]
use std::os::unix::net::UnixDatagram;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
#[cfg(unix)]
use superci_net::pair;
use superci_net::{refused, resolvers, Framed, Settings, Stack, CONFIG_PATH, GATEWAY, GATEWAY_MAC, GUEST, METADATA};

const VM_MAC: EthernetAddress = EthernetAddress([0x02, 0, 0, 0, 0, 0x15]);

/// The links a computer gives its VMs.
#[derive(Clone, Copy, Debug)]
enum Kind {
    #[cfg(unix)]
    Datagram,
    Framed,
}

thread_local! { static KIND: Cell<Kind> = const { Cell::new(Kind::Framed) }; }

/// The test, once on each link (its kind said where it fails).
fn each(test: impl Fn()) {
    #[cfg(unix)]
    let kinds = [Kind::Datagram, Kind::Framed];
    #[cfg(not(unix))]
    let kinds = [Kind::Framed];
    for k in kinds {
        KIND.with(|c| c.set(k));
        eprintln!("on a {k:?} link");
        test();
    }
}

/// The VM's end of its link: a frame put, or the next taken (waiting this long at most: none, not at all).
trait End: Send + Sync {
    fn put(&self, frame: &[u8]);
    fn take(&self, wait: Option<Duration>) -> Option<Vec<u8>>;
}

#[cfg(unix)]
impl End for UnixDatagram {
    fn put(&self, frame: &[u8]) { self.send(frame).unwrap(); }
    fn take(&self, wait: Option<Duration>) -> Option<Vec<u8>> {
        match wait { None => self.set_nonblocking(true).unwrap(), Some(w) => { self.set_nonblocking(false).unwrap(); self.set_read_timeout(Some(w)).unwrap() } }
        let mut b = vec![0; 2048];
        self.recv(&mut b).ok().map(|n| { b.truncate(n); b })
    }
}

/// Frames on a TCP connection, each after its two-byte length (as a Windows computer's VM says them on its Hyper-V
/// socket): read by a thread into a queue.
struct Stream { out: Mutex<std::net::TcpStream>, frames: Mutex<Receiver<Vec<u8>>> }

impl End for Stream {
    fn put(&self, frame: &[u8]) { self.out.lock().unwrap().write_all(&[&(frame.len() as u16).to_be_bytes()[..], frame].concat()).unwrap(); }
    fn take(&self, wait: Option<Duration>) -> Option<Vec<u8>> {
        let f = self.frames.lock().unwrap();
        match wait { None => f.try_recv().ok(), Some(w) => f.recv_timeout(w).ok() }
    }
}

/// A VM's link and the stack on its other end.
fn wired(settings: Settings) -> (Arc<dyn End>, Stack) {
    match KIND.with(Cell::get) {
        #[cfg(unix)]
        Kind::Datagram => { let (vm, stack) = pair().unwrap(); (Arc::new(vm), Stack::start(stack, settings)) }
        Kind::Framed => {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let vm = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            let (stack, _) = listener.accept().unwrap();
            let (tx, rx) = channel();
            let mut r = vm.try_clone().unwrap();
            thread::spawn(move || loop {
                let mut len = [0u8; 2];
                if r.read_exact(&mut len).is_err() { break }
                let mut b = vec![0; u16::from_be_bytes(len) as usize];
                if r.read_exact(&mut b).is_err() || tx.send(b).is_err() { break }
            });
            let closer = stack.try_clone().unwrap();
            let link = Framed::new(stack.try_clone().unwrap(), stack, move || { let _ = closer.shutdown(std::net::Shutdown::Both); });
            (Arc::new(Stream { out: Mutex::new(vm), frames: Mutex::new(rx) }), Stack::start(link, settings))
        }
    }
}

/// The VM's network device: frames to and from its end of the link.
struct Wire(Arc<dyn End>);
struct Rx(Vec<u8>);
struct Tx<'a>(&'a dyn End);

impl phy::RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R { f(&self.0) }
}
impl phy::TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut b = vec![0; len];
        let r = f(&mut b);
        self.0.put(&b);
        r
    }
}
impl phy::Device for Wire {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;
    fn receive(&mut self, _: Moment) -> Option<(Rx, Tx<'_>)> {
        self.0.take(None).map(|b| (Rx(b), Tx(&*self.0)))
    }
    fn transmit(&mut self, _: Moment) -> Option<Tx<'_>> { Some(Tx(&*self.0)) }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ethernet;
        c.max_transmission_unit = 1514;
        c
    }
}

/// A VM on a job's network.
struct Vm {
    iface: Interface,
    sockets: SocketSet<'static>,
    wire: Wire,
    stack: Stack,
    port: u16,
}

impl Vm {
    /// Started, given its address by DHCP; the lease it was given.
    fn up(settings: Settings) -> (Vm, dhcpv4::Config<'static>) {
        let (end, stack) = wired(settings);
        let mut wire = Wire(end);
        let iface = Interface::new(Config::new(VM_MAC.into()), &mut wire, Moment::now());
        let mut vm = Vm { iface, sockets: SocketSet::new(vec![]), wire, stack, port: 49152 };
        let dhcp = vm.sockets.add(dhcpv4::Socket::new());
        let lease = vm.until("a lease", |vm| match vm.sockets.get_mut::<dhcpv4::Socket>(dhcp).poll() {
            Some(dhcpv4::Event::Configured(c)) => Some(dhcpv4::Config { server: c.server, address: c.address, router: c.router, dns_servers: c.dns_servers.clone(), packet: None }),
            _ => None,
        });
        vm.iface.update_ip_addrs(|a| { a.push(IpCidr::Ipv4(lease.address)).unwrap(); });
        vm.iface.routes_mut().add_default_ipv4_route(lease.router.unwrap()).unwrap();
        (vm, lease)
    }

    fn turn(&mut self) { self.iface.poll(Moment::now(), &mut self.wire, &mut self.sockets); }

    /// What `f` finds, turning until it does (five seconds at most).
    fn until<T>(&mut self, what: &str, mut f: impl FnMut(&mut Vm) -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            self.turn();
            if let Some(t) = f(self) { return t }
            assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn tcp(&mut self, h: SocketHandle) -> &mut tcp::Socket<'static> { self.sockets.get_mut(h) }

    /// A connection asked for (not waited for).
    fn connect(&mut self, to: SocketAddrV4) -> SocketHandle {
        let mut s = tcp::Socket::new(tcp::SocketBuffer::new(vec![0; 1 << 20]), tcp::SocketBuffer::new(vec![0; 1 << 20]));
        self.port += 1;
        s.connect(self.iface.context(), (IpAddress::Ipv4(*to.ip()), to.port()), self.port).unwrap();
        self.sockets.add(s)
    }

    /// Connected, or reset (false).
    fn opened(&mut self, h: SocketHandle) -> bool {
        self.until("connected or reset", |vm| match vm.tcp(h).state() {
            tcp::State::Established => Some(true),
            tcp::State::Closed => Some(false),
            _ => None,
        })
    }

    /// All of `bytes` sent.
    fn send(&mut self, h: SocketHandle, bytes: &[u8]) {
        let mut sent = 0;
        self.until("all sent", |vm| { sent += vm.tcp(h).send_slice(&bytes[sent..]).unwrap(); (sent == bytes.len()).then_some(()) });
    }

    /// Everything until the far end closes.
    fn read_all(&mut self, h: SocketHandle) -> Vec<u8> {
        let mut got = vec![];
        self.until("the far end closing", |vm| {
            let s = vm.tcp(h);
            while s.can_recv() { s.recv(|b| { got.extend_from_slice(b); (b.len(), ()) }).unwrap(); }
            (!s.may_recv()).then_some(())
        });
        got
    }

    fn udp(&mut self, port: u16) -> SocketHandle {
        let mut s = udp::Socket::new(
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 8], vec![0; 16 << 10]),
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 8], vec![0; 16 << 10]),
        );
        s.bind(port).unwrap();
        self.sockets.add(s)
    }

    /// A datagram's answer and where it came from, or none within half a second.
    fn ask(&mut self, h: SocketHandle, to: SocketAddrV4, bytes: &[u8]) -> Option<(Vec<u8>, IpEndpoint)> {
        self.sockets.get_mut::<udp::Socket>(h).send_slice(bytes, (IpAddress::Ipv4(*to.ip()), to.port())).unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            self.turn();
            let mut b = vec![0; 4096];
            if let Ok((n, meta)) = self.sockets.get_mut::<udp::Socket>(h).recv_slice(&mut b) { b.truncate(n); return Some((b, meta.endpoint)) }
            thread::sleep(Duration::from_millis(1));
        }
        None
    }
}

/// A VM's end with no kernel: frames written by hand, and what comes back.
struct Raw {
    vm: Arc<dyn End>,
    stack: Stack,
}

impl Raw {
    fn up(settings: Settings) -> Raw {
        let (vm, stack) = wired(settings);
        Raw { vm, stack }
    }

    /// The frames answered to these, in order: each followed by a ping of the gateway (answered at once, while what
    /// smoltcp answers goes out once the frames before it are read), then a tenth of a second more.
    fn answers(&self, frames: &[Vec<u8>]) -> Vec<Vec<Vec<u8>>> {
        frames.iter().enumerate().map(|(i, f)| {
            self.vm.put(f);
            let mark = (i as u16).to_be_bytes();
            self.vm.put(&ping(GATEWAY, &mark, true));
            let mut got = vec![];
            let mut marked = None;
            loop {
                let wait = marked.map_or(Duration::from_secs(5), |t: Instant| Duration::from_millis(100).saturating_sub(t.elapsed()));
                if wait.is_zero() { break got }
                let Some(b) = self.vm.take(Some(wait)) else { assert!(marked.is_some(), "no answer to the ping after frame {i}"); break got };
                if is_pong(&b, &mark) { marked = Some(Instant::now()) } else { got.push(b) }
            }
        }).collect()
    }
}

fn ethernet(kind: EthernetProtocol, payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 14 + payload.len()];
    let mut f = EthernetFrame::new_unchecked(&mut b[..]);
    EthernetRepr { src_addr: VM_MAC, dst_addr: GATEWAY_MAC, ethertype: kind }.emit(&mut f);
    f.payload_mut().copy_from_slice(payload);
    b
}

fn ip(src: Ipv4Addr, dst: Ipv4Addr, kind: IpProtocol, payload: &[u8]) -> Vec<u8> {
    let r = Ipv4Repr { src_addr: src, dst_addr: dst, next_header: kind, payload_len: payload.len(), hop_limit: 64 };
    let mut b = vec![0; 20 + payload.len()];
    let mut p = Ipv4Packet::new_unchecked(&mut b[..]);
    r.emit(&mut p, &ChecksumCapabilities::default());
    p.payload_mut().copy_from_slice(payload);
    ethernet(EthernetProtocol::Ipv4, &b)
}

fn ping(to: Ipv4Addr, data: &[u8], good: bool) -> Vec<u8> {
    let r = Icmpv4Repr::EchoRequest { ident: 7, seq_no: 1, data };
    let mut b = vec![0; r.buffer_len()];
    let mut p = Icmpv4Packet::new_unchecked(&mut b[..]);
    r.emit(&mut p, &ChecksumCapabilities::default());
    if !good { p.set_checksum(p.checksum() ^ 1) }
    ip(GUEST, to, IpProtocol::Icmp, &b)
}

fn is_pong(frame: &[u8], data: &[u8]) -> bool {
    EthernetFrame::new_checked(frame).ok().filter(|f| f.ethertype() == EthernetProtocol::Ipv4)
        .and_then(|f| Ipv4Packet::new_checked(f.payload().to_vec()).ok())
        .filter(|p| p.next_header() == IpProtocol::Icmp && p.src_addr() == GATEWAY)
        .and_then(|p| Icmpv4Packet::new_checked(p.as_ref()[20..].to_vec()).ok())
        .is_some_and(|p| p.msg_type() == Icmpv4Message::EchoReply && p.verify_checksum() && p.as_ref()[8..] == *data)
}

fn segment(port: u16, to: SocketAddrV4, syn: bool, ack: bool) -> Vec<u8> {
    let mut b = vec![0; 20];
    let mut t = TcpPacket::new_unchecked(&mut b[..]);
    t.set_src_port(port);
    t.set_dst_port(to.port());
    t.set_seq_number(TcpSeqNumber(1000));
    t.set_ack_number(TcpSeqNumber(if ack { 5 } else { 0 }));
    t.set_header_len(20);
    t.clear_flags();
    t.set_syn(syn);
    t.set_ack(ack);
    t.set_window_len(8192);
    t.fill_checksum(&IpAddress::Ipv4(GUEST), &IpAddress::Ipv4(*to.ip()));
    ip(GUEST, *to.ip(), IpProtocol::Tcp, &b)
}

fn datagram(from: u16, to: SocketAddrV4, payload: &[u8], good: bool) -> Vec<u8> {
    let mut b = vec![0; 8 + payload.len()];
    let mut u = UdpPacket::new_unchecked(&mut b[..]);
    UdpRepr { src_port: from, dst_port: to.port() }.emit(&mut u, &IpAddress::Ipv4(GUEST), &IpAddress::Ipv4(*to.ip()), payload.len(), |p| p.copy_from_slice(payload), &ChecksumCapabilities::default());
    if !good { u.set_checksum(u.checksum() ^ 1) }
    ip(GUEST, *to.ip(), IpProtocol::Udp, &b)
}

fn dhcp(kind: DhcpMessageType) -> Vec<u8> {
    let r = DhcpRepr {
        message_type: kind, transaction_id: 9, secs: 0, client_hardware_address: VM_MAC, client_ip: Ipv4Addr::UNSPECIFIED, your_ip: Ipv4Addr::UNSPECIFIED,
        server_ip: Ipv4Addr::UNSPECIFIED, router: None, subnet_mask: None, relay_agent_ip: Ipv4Addr::UNSPECIFIED, broadcast: true, requested_ip: Some(GUEST),
        client_identifier: None, server_identifier: Some(GATEWAY), parameter_request_list: None, dns_servers: None, max_size: None, lease_duration: None,
        renew_duration: None, rebind_duration: None, additional_options: &[],
    };
    let mut b = vec![0; r.buffer_len()];
    r.emit(&mut DhcpPacket::new_unchecked(&mut b[..])).unwrap();
    b
}

fn dhcp_from(payload: &[u8]) -> Vec<u8> {
    let mut b = vec![0; 8 + payload.len()];
    UdpRepr { src_port: 68, dst_port: 67 }.emit(&mut UdpPacket::new_unchecked(&mut b[..]), &IpAddress::Ipv4(Ipv4Addr::UNSPECIFIED), &IpAddress::Ipv4(Ipv4Addr::BROADCAST), payload.len(), |p| p.copy_from_slice(payload), &ChecksumCapabilities::default());
    ip(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST, IpProtocol::Udp, &b)
}

fn arp(operation: ArpOperation, target: Ipv4Addr) -> Vec<u8> {
    let r = ArpRepr::EthernetIpv4 { operation, source_hardware_addr: VM_MAC, source_protocol_addr: GUEST, target_hardware_addr: EthernetAddress([0; 6]), target_protocol_addr: target };
    let mut b = vec![0; r.buffer_len()];
    r.emit(&mut ArpPacket::new_unchecked(&mut b[..]));
    ethernet(EthernetProtocol::Arp, &b)
}

/// The kind of IP packet a frame holds and its source, or none.
fn ip_of(frame: &[u8]) -> Option<(IpProtocol, Ipv4Addr, Vec<u8>)> {
    let f = EthernetFrame::new_checked(frame).ok()?;
    let p = Ipv4Packet::new_checked(f.payload()).ok()?;
    Some((p.next_header(), p.src_addr(), p.payload().to_vec()))
}

fn allowing(addrs: &[SocketAddr]) -> Settings {
    Settings { config: b"jit config".to_vec(), allow: addrs.iter().map(|a| match a { SocketAddr::V4(a) => *a, SocketAddr::V6(_) => unreachable!() }).collect(), ..Settings::default() }
}

#[test]
fn a_vm_is_given_its_address_gateway_and_resolver_and_only_the_gateway_and_metadata_answer_arp_and_pings() {
    each(|| {
        let (vm, lease) = Vm::up(Settings::default());
        assert_eq!(lease.address, Ipv4Cidr::new(GUEST, 24));
        assert_eq!(lease.router, Some(GATEWAY));
        assert_eq!(lease.dns_servers.as_slice(), [GATEWAY]);
        vm.stack.stop();

        let raw = Raw::up(Settings::default());
        let short_ip = ethernet(EthernetProtocol::Ipv4, &[0x45, 0, 0, 10]);
        let mut bad_ip = ip(GUEST, GATEWAY, IpProtocol::Udp, &[0; 8]);
        bad_ip[14 + 10] ^= 1;
        let answers = raw.answers(&[
            arp(ArpOperation::Request, GATEWAY),
            dhcp_from(&dhcp(DhcpMessageType::Request)),
            arp(ArpOperation::Request, *METADATA.ip()),
            // Nothing for each of these.
            arp(ArpOperation::Request, Ipv4Addr::new(10, 0, 2, 9)),
            arp(ArpOperation::Reply, GATEWAY),
            vec![1, 2, 3],
            ethernet(EthernetProtocol::Ipv6, &[0; 40]),
            short_ip,
            bad_ip,
            ip(GUEST, Ipv4Addr::new(1, 1, 1, 1), IpProtocol::Unknown(47), &[0; 8]),
            ping(Ipv4Addr::new(1, 1, 1, 1), b"x", true),
            ping(GATEWAY, b"x", false),
            ip(GUEST, GATEWAY, IpProtocol::Icmp, &[13, 0, 0xf2, 0xff, 0, 0, 0, 0]),
            ip(GUEST, GATEWAY, IpProtocol::Icmp, &[8, 0]),
            dhcp_from(&dhcp(DhcpMessageType::Release)),
            dhcp_from(&[0; 10]),
            dhcp_from(&[0; 300]),
            datagram(5000, SocketAddrV4::new(GATEWAY, 53), b"q", false),
            ip(GUEST, GATEWAY, IpProtocol::Udp, &[0; 4]),
            ip(GUEST, GATEWAY, IpProtocol::Tcp, &[0; 4]),
        ]);
        let arp_reply = ArpRepr::parse(&ArpPacket::new_checked(EthernetFrame::new_checked(&answers[0][0][..]).unwrap().payload()).unwrap()).unwrap();
        assert_eq!(arp_reply, ArpRepr::EthernetIpv4 { operation: ArpOperation::Reply, source_hardware_addr: GATEWAY_MAC, source_protocol_addr: GATEWAY, target_hardware_addr: VM_MAC, target_protocol_addr: GUEST });
        let (_, from, udp) = ip_of(&answers[1][0]).unwrap();
        let packet = DhcpPacket::new_checked(&udp[8..]).unwrap();
        let ack = DhcpRepr::parse(&packet).unwrap();
        assert_eq!((from, ack.message_type, ack.your_ip, ack.transaction_id), (GATEWAY, DhcpMessageType::Ack, GUEST, 9));
        // macOS asks for the metadata address itself; the gateway answers for it.
        let metadata_reply = ArpRepr::parse(&ArpPacket::new_checked(EthernetFrame::new_checked(&answers[2][0][..]).unwrap().payload()).unwrap()).unwrap();
        assert_eq!(metadata_reply, ArpRepr::EthernetIpv4 { operation: ArpOperation::Reply, source_hardware_addr: GATEWAY_MAC, source_protocol_addr: *METADATA.ip(), target_hardware_addr: VM_MAC, target_protocol_addr: GUEST });
        assert!(answers[3..].iter().all(Vec::is_empty), "{answers:?}");
        raw.stack.stop();
    });
}

#[test]
fn tcp_goes_both_ways_where_it_is_let_through_and_ends_as_either_end_ends_it() {
    each(|| {
        // The far end echoes until the VM is done, then ends.
        let echo = TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_at = echo.local_addr().unwrap();
        thread::spawn(move || {
            let (mut c, _) = echo.accept().unwrap();
            let mut b = vec![0; 65536];
            while let Ok(n @ 1..) = c.read(&mut b) { c.write_all(&b[..n]).unwrap() }
        });
        // This one sends 2 MB and ends first.
        let talker = TcpListener::bind("127.0.0.1:0").unwrap();
        let talker_at = talker.local_addr().unwrap();
        thread::spawn(move || {
            let (mut c, _) = talker.accept().unwrap();
            c.write_all(&vec![7; 2 << 20]).unwrap();
        });
        // And this one resets the connection, once the VM has it (told by `reset`), before the VM sends anything.
        let resetter = TcpListener::bind("127.0.0.1:0").unwrap();
        let resetter_at = resetter.local_addr().unwrap();
        let (reset, now) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            let (c, _) = resetter.accept().unwrap();
            let _ = now.recv();
            // (Lingering no time: its close resets.)
            socket2::SockRef::from(&c).set_linger(Some(Duration::ZERO)).unwrap();
        });
        let (mut vm, _) = Vm::up(allowing(&[echo_at, talker_at, resetter_at]));
        let v4 = |a: SocketAddr| match a { SocketAddr::V4(a) => a, SocketAddr::V6(_) => unreachable!() };

        let c = vm.connect(v4(echo_at));
        assert!(vm.opened(c));
        let sent: Vec<u8> = (0..1 << 20).map(|i| (i % 251) as u8).collect();
        vm.send(c, &sent);
        vm.tcp(c).close();
        assert!(vm.read_all(c) == sent, "the echo differs");
        vm.until("closed", |vm| matches!(vm.tcp(c).state(), tcp::State::TimeWait | tcp::State::Closed).then_some(()));

        let c = vm.connect(v4(talker_at));
        assert!(vm.opened(c));
        // Its SYN again, the connection open: smoltcp has it.
        vm.wire.0.put(&segment(vm.port, v4(talker_at), true, false));
        // The VM reads only once the stack has had to hold what it could not take.
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(300) { thread::sleep(Duration::from_millis(5)) }
        assert_eq!(vm.read_all(c).len(), 2 << 20);
        vm.tcp(c).close();
        vm.until("closed", |vm| matches!(vm.tcp(c).state(), tcp::State::TimeWait | tcp::State::Closed).then_some(()));

        let c = vm.connect(v4(resetter_at));
        assert!(vm.opened(c));
        reset.send(()).unwrap();
        let mut seen = vec![];
        let start = Instant::now();
        loop {
            vm.turn();
            let state = vm.tcp(c).state();
            if seen.last() != Some(&state) { seen.push(state) }
            if state == tcp::State::Closed { break }
            assert!(start.elapsed() < Duration::from_secs(5), "never reset: {seen:?}");
            thread::sleep(Duration::from_millis(1));
        }
        vm.stack.stop();
    });
}

#[test]
fn a_connection_nothing_is_said_on_stays_while_its_vm_is_there_and_ends_once_it_is_gone() {
    each(|| {
        // The far end says a word once told to, then waits for the end.
        let slow = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = slow.local_addr().unwrap();
        let ((say, now), (over, ended)) = (channel::<()>(), channel::<bool>());
        thread::spawn(move || {
            let (mut c, _) = slow.accept().unwrap();
            now.recv().unwrap();
            c.write_all(b"at last").unwrap();
            over.send(!matches!(c.read(&mut [0; 9]), Ok(1..))).unwrap();
        });
        let (mut vm, _) = Vm::up(Settings { quiet: Some(Duration::from_secs(2)), ..allowing(&[at]) });
        let c = vm.connect(match at { SocketAddr::V4(a) => a, SocketAddr::V6(_) => unreachable!() });
        assert!(vm.opened(c));
        // Quiet for longer than a VM that is gone would be waited for.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) { vm.turn(); thread::sleep(Duration::from_millis(5)) }
        assert_eq!(vm.tcp(c).state(), tcp::State::Established);
        say.send(()).unwrap();
        vm.until("the word", |vm| vm.tcp(c).recv(|b| (b.len(), b == b"at last")).unwrap().then_some(()));
        assert!(ended.try_recv().is_err());
        // And the VM gone: nothing of it answers any more.
        assert!(ended.recv_timeout(Duration::from_secs(5)).unwrap());
        vm.stack.stop();
    });
}

#[test]
fn connections_to_the_computer_its_network_or_nowhere_are_reset() {
    each(|| {
        let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let SocketAddr::V4(closed) = closed else { unreachable!() };
        let own = Ipv4Addr::new(203, 0, 113, 7);
        let (mut vm, _) = Vm::up(Settings { own: vec![own], allow: vec![closed], ..Settings::default() });
        for to in [SocketAddrV4::new(Ipv4Addr::new(10, 1, 1, 1), 80), SocketAddrV4::new(Ipv4Addr::new(192, 168, 0, 1), 443), SocketAddrV4::new(Ipv4Addr::LOCALHOST, closed.port() ^ 1), SocketAddrV4::new(own, 80), closed] {
            let c = vm.connect(to);
            assert!(!vm.opened(c), "{to} was let through");
        }
        vm.stack.stop();
        assert!(refused(Ipv4Addr::new(100, 64, 0, 1), &[]) && refused(Ipv4Addr::new(169, 254, 169, 254), &[]) && refused(Ipv4Addr::new(239, 1, 1, 1), &[]) && refused(Ipv4Addr::BROADCAST, &[]));
        assert!(!refused(Ipv4Addr::new(1, 1, 1, 1), &[]) && !refused(Ipv4Addr::new(100, 128, 0, 1), &[]) && !refused(Ipv4Addr::new(172, 32, 0, 1), &[]));
    });
}

#[test]
fn a_config_bigger_than_the_sockets_buffer_arrives_whole() {
    each(|| {
        // (A job's script of a few hundred KB: once cut at the socket's buffer, the VM got no job.)
        let big: Vec<u8> = (0..1 << 20).map(|i| b'a' + (i % 26) as u8).collect();
        // (And made up as it is read, where that is asked for.)
        let (mut vm, _) = Vm::up(Settings { config: big[1..].to_vec(), as_read: Some(|c| [b"a", c].concat()), ..allowing(&[]) });
        let c = vm.connect(METADATA);
        assert!(vm.opened(c));
        vm.send(c, format!("GET {CONFIG_PATH} HTTP/1.1\r\n\r\n").as_bytes());
        let got = vm.read_all(c);
        let body = got.windows(4).position(|w| w == b"\r\n\r\n").map(|i| &got[i + 4..]).unwrap_or_default();
        assert!(got.starts_with(b"HTTP/1.1 200 OK\r\n") && body == big, "{} bytes of {}", body.len(), big.len());
        vm.stack.stop();
    });
}

#[test]
fn the_vm_reads_its_config_once_at_the_metadata_address() {
    each(|| {
        let (mut vm, _) = Vm::up(allowing(&[]));
        let read = |vm: &mut Vm, said: &[&[u8]]| {
            let c = vm.connect(METADATA);
            assert!(vm.opened(c));
            for (i, s) in said.iter().enumerate() {
                if i > 0 { let t = Instant::now(); while t.elapsed() < Duration::from_millis(50) { vm.turn(); thread::sleep(Duration::from_millis(1)) } }
                vm.send(c, s);
            }
            String::from_utf8(vm.read_all(c)).unwrap()
        };
        let first = read(&mut vm, &[format!("GET {CONFIG_PATH} HTTP/1.1\r\nhost: x\r\n").as_bytes(), b"\r\n"]);
        assert!(first.starts_with("HTTP/1.1 200 OK\r\n") && first.ends_with("\r\n\r\njit config"), "{first}");
        let again = read(&mut vm, &[format!("GET {CONFIG_PATH} HTTP/1.1\r\n\r\n").as_bytes()]);
        assert!(again.starts_with("HTTP/1.1 410 Gone\r\n"), "{again}");
        let elsewhere = read(&mut vm, &[b"GET /latest/meta-data HTTP/1.1\r\n\r\n"]);
        assert!(elsewhere.starts_with("HTTP/1.1 404 Not Found\r\n"), "{elsewhere}");
        vm.stack.stop();

        // A SYN twice, and a SYN-ACK or an ACK for no connection: the metadata address answers once, smoltcp the rest.
        let raw = Raw::up(Settings::default());
        let answers = raw.answers(&[segment(40000, METADATA, true, false), segment(40000, METADATA, true, false), segment(40001, METADATA, true, true), segment(40002, METADATA, false, true)]);
        let flags = |f: &Vec<u8>| { let (_, _, t) = ip_of(f).unwrap(); let t = TcpPacket::new_checked(t).unwrap(); (t.syn(), t.ack(), t.rst()) };
        assert_eq!(answers[0].iter().map(flags).collect::<Vec<_>>(), [(true, true, false)]);
        assert_eq!(answers[2..].iter().map(|a| a.iter().map(flags).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec![(false, false, true)], vec![(false, false, true)]]);
        raw.stack.stop();
    });
}

#[test]
fn dns_goes_to_the_computers_resolver_and_udp_where_it_is_let_through() {
    each(|| {
        // A resolver on each family; one answers too large for a frame.
        let resolver = |at: &str| {
            let s = UdpSocket::bind(at).unwrap();
            let addr = s.local_addr().unwrap();
            thread::spawn(move || {
                let mut b = [0; 512];
                while let Ok((n, from)) = s.recv_from(&mut b) {
                    let answer = if &b[..n] == b"large" { vec![1; 2000] } else { [b"answer to ", &b[..n]].concat() };
                    s.send_to(&answer, from).unwrap();
                }
            });
            addr
        };
        let (v4, v6) = (resolver("127.0.0.1:0"), resolver("[::1]:0"));
        let echo = resolver("127.0.0.1:0");
        let SocketAddr::V4(echo_at) = echo else { unreachable!() };
        let closed = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let SocketAddr::V4(closed) = closed else { unreachable!() };
        let dns = SocketAddrV4::new(GATEWAY, 53);

        let (mut vm, _) = Vm::up(Settings { resolvers: vec![v4, v6], allow: vec![echo_at, closed], ..Settings::default() });
        let s = vm.udp(40000);
        assert_eq!(vm.ask(s, dns, b"example.com"), Some((b"answer to example.com".to_vec(), IpEndpoint::new(IpAddress::Ipv4(GATEWAY), 53))));
        assert_eq!(vm.ask(s, dns, b"again").map(|a| a.0), Some(b"answer to again".to_vec()));
        assert_eq!(vm.ask(s, dns, b"large"), None);
        assert_eq!(vm.ask(s, echo_at, b"hi").map(|(b, from)| (b, from.port)), Some((b"answer to hi".to_vec(), echo_at.port())));
        assert_eq!(vm.ask(s, SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, 53), 53), b"private"), None);
        assert_eq!(vm.ask(s, SocketAddrV4::new(Ipv4Addr::new(203, 0, 113, 5), 9), b"nowhere"), None);
        // Nothing listens: the computer says so, and the flow's reader ends.
        assert_eq!(vm.ask(s, closed, b"anyone?"), None);
        assert_eq!(vm.ask(s, closed, b"anyone?"), None);
        vm.stack.stop();

        let (mut vm, _) = Vm::up(Settings { resolvers: vec![v6], ..Settings::default() });
        let s = vm.udp(40000);
        assert_eq!(vm.ask(s, dns, b"six").map(|a| a.0), Some(b"answer to six".to_vec()));
        vm.stack.stop();
        let (mut vm, _) = Vm::up(Settings::default());
        let s = vm.udp(40000);
        assert_eq!(vm.ask(s, dns, b"no resolver"), None);
        vm.stack.stop();
    });
}

#[test]
fn a_job_network_takes_the_computers_resolvers_and_addresses() {
    let s = Settings::new(b"c".to_vec());
    assert!(s.own.contains(&Ipv4Addr::LOCALHOST) && s.allow.is_empty() && s.config == b"c", "{s:?}");
    assert_eq!(
        resolvers("# made by hand\nnameserver 1.1.1.1\nnameserver   ::1 \nnameserver fe80::1%en0\nsearch home\nnameserver\n"),
        [SocketAddr::from((Ipv4Addr::new(1, 1, 1, 1), 53)), SocketAddr::from((Ipv6Addr::LOCALHOST, 53))]
    );
}

#[test]
fn a_stack_stopped_ends_its_connections_and_lets_go_of_its_flows_sockets() {
    each(|| {
        let far = TcpListener::bind("127.0.0.1:0").unwrap();
        let SocketAddr::V4(tcp_at) = far.local_addr().unwrap() else { unreachable!() };
        // (A far end that answers once and says where the flow's socket is.)
        let echo = UdpSocket::bind("127.0.0.1:0").unwrap();
        let SocketAddr::V4(udp_at) = echo.local_addr().unwrap() else { unreachable!() };
        let (flow_at, at) = channel();
        thread::spawn(move || {
            let mut b = [0; 64];
            let (n, from) = echo.recv_from(&mut b).unwrap();
            echo.send_to(&b[..n], from).unwrap();
            flow_at.send(from).unwrap();
        });
        let (mut vm, _) = Vm::up(Settings { allow: vec![tcp_at, udp_at], ..Settings::default() });
        let c = vm.connect(tcp_at);
        assert!(vm.opened(c));
        let (mut accepted, _) = far.accept().unwrap();
        let s = vm.udp(40000);
        assert_eq!(vm.ask(s, udp_at, b"hi").map(|a| a.0), Some(b"hi".to_vec()));
        let flow = at.recv_timeout(Duration::from_secs(5)).unwrap();
        vm.stack.stop();
        // Its connection ended at the far end...
        accepted.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let ended = accepted.read(&mut [0; 16]);
        assert!(matches!(ended, Ok(0)) || ended.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset), "{ended:?}");
        // ...and its flow's socket closed, its reader ended: its port free again.
        let start = Instant::now();
        while UdpSocket::bind(flow).is_err() {
            assert!(start.elapsed() < Duration::from_secs(5), "{flow} still held");
            thread::sleep(Duration::from_millis(20));
        }
    });
}

#[test]
fn a_stack_stopped_before_any_frame_ends() {
    each(|| {
        let t = Instant::now();
        let (_vm_end, stack) = wired(Settings::default());
        stack.stop();
        assert!(t.elapsed() < Duration::from_secs(5));
    });
}
