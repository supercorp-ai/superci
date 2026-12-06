//! A job's network for Cloud Hypervisor (Linux): a vhost-user net device whose frames go to and from the VM's end of
//! the stack's socket pair. The VM's queues live in its own memory, shared with this process; nothing of the job's
//! network is on the computer's.
use std::collections::VecDeque;
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixDatagram;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use vhost::vhost_user::message::{VhostUserProtocolFeatures, VhostUserVirtioFeatures};
use vhost_user_backend::{VhostUserBackendMut, VhostUserDaemon, VringRwLock, VringT};
use virtio_queue::QueueT;
use vm_memory::{Bytes, GuestAddressSpace, GuestMemoryAtomic, GuestMemoryMmap};
use vmm_sys_util::epoll::EventSet;
use vmm_sys_util::event::{new_event_consumer_and_notifier, EventConsumer, EventFlag, EventNotifier};

const RX: u16 = 0;
const TX: u16 = 1;
/// Frames from the stack, waiting.
const FRAMES: u16 = 3;
/// The virtio-net header ahead of each frame (version 1: with `num_buffers`).
const HEADER: usize = 12;
/// Frames held for the VM while it has no buffers; past this, dropped (TCP sends again).
const HELD: usize = 4096;
const VIRTIO_F_VERSION_1: u64 = 1 << 32;

struct Net {
    link: UnixDatagram,
    memory: GuestMemoryAtomic<GuestMemoryMmap>,
    held: VecDeque<Vec<u8>>,
    exit: (EventConsumer, EventNotifier),
}

impl Net {
    /// The VM's frames, out to the stack.
    fn send(&mut self, vring: &VringRwLock) {
        let memory = self.memory.memory();
        let mut v = vring.get_mut();
        while let Some(chain) = v.get_queue_mut().pop_descriptor_chain(memory.clone()) {
            let head = chain.head_index();
            let frame: Vec<u8> = chain.readable().flat_map(|d| {
                let mut b = vec![0; d.len() as usize];
                let _ = memory.read_slice(&mut b, d.addr());
                b
            }).collect();
            let _ = self.link.send(frame.get(HEADER..).unwrap_or_default());
            let _ = v.add_used(head, 0);
        }
        let _ = v.signal_used_queue();
    }

    /// The stack's frames, into the VM's buffers while it has some.
    fn receive(&mut self, vring: &VringRwLock) {
        let mut b = vec![0; 65536];
        while let Ok(n) = self.link.recv(&mut b) {
            self.held.push_back(b[..n].to_vec());
        }
        while self.held.len() > HELD { self.held.pop_front(); }
        let memory = self.memory.memory();
        let mut v = vring.get_mut();
        let mut given = false;
        while let Some(chain) = self.held.front().and_then(|_| v.get_queue_mut().pop_descriptor_chain(memory.clone())) {
            let head = chain.head_index();
            let frame = self.held.pop_front().unwrap_or_default();
            let mut header = [0u8; HEADER];
            header[10] = 1;
            let bytes = [&header[..], &frame].concat();
            let mut at = 0;
            for d in chain.writable() {
                let n = (d.len() as usize).min(bytes.len() - at);
                let _ = memory.write_slice(&bytes[at..at + n], d.addr());
                at += n;
            }
            let _ = v.add_used(head, at as u32);
            given = true;
        }
        let _ = given.then(|| v.signal_used_queue());
    }
}

impl VhostUserBackendMut for Net {
    type Bitmap = ();
    type Vring = VringRwLock;

    fn num_queues(&self) -> usize { 2 }
    fn max_queue_size(&self) -> usize { 1024 }
    fn features(&self) -> u64 { VIRTIO_F_VERSION_1 | VhostUserVirtioFeatures::PROTOCOL_FEATURES.bits() }
    fn protocol_features(&self) -> VhostUserProtocolFeatures { VhostUserProtocolFeatures::MQ | VhostUserProtocolFeatures::REPLY_ACK | VhostUserProtocolFeatures::CONFIGURE_MEM_SLOTS }
    fn set_event_idx(&mut self, _enabled: bool) {}
    fn update_memory(&mut self, memory: GuestMemoryAtomic<GuestMemoryMmap>) -> io::Result<()> {
        self.memory = memory;
        Ok(())
    }
    fn queues_per_thread(&self) -> Vec<u64> { vec![0b11] }
    fn exit_event(&self, _thread: usize) -> Option<(EventConsumer, EventNotifier)> {
        self.exit.0.try_clone().ok().zip(self.exit.1.try_clone().ok())
    }

    fn handle_event(&mut self, event: u16, _: EventSet, vrings: &[VringRwLock], _thread: usize) -> io::Result<()> {
        match event {
            TX => self.send(&vrings[TX as usize]),
            _ => self.receive(&vrings[RX as usize]),
        }
        Ok(())
    }
}

/// Serves the VM's network device at `socket` (Cloud Hypervisor's `--net vhost_user=true,socket=…`), its frames
/// to and from `link` (the VM's end of [`crate::pair`]), until the VM lets go.
pub fn serve(socket: &Path, link: UnixDatagram) -> io::Result<JoinHandle<()>> {
    let mut listener = vhost::vhost_user::Listener::new(socket, true).map_err(io::Error::other)?;
    // (None of these fails on a socket and a process that are fine.)
    link.set_nonblocking(true).expect("a socket made non-blocking");
    let fd = link.as_raw_fd();
    let exit = new_event_consumer_and_notifier(EventFlag::NONBLOCK).expect("an event");
    let net = Net { link, memory: GuestMemoryAtomic::new(GuestMemoryMmap::new()), held: VecDeque::new(), exit };
    let mut daemon = VhostUserDaemon::new("superci-net".into(), Arc::new(RwLock::new(net)), GuestMemoryAtomic::new(GuestMemoryMmap::new())).expect("a vhost-user daemon");
    daemon.get_epoll_handlers()[0].register_listener(fd, EventSet::IN, FRAMES as u64).expect("the stack's socket watched");
    Ok(thread::spawn(move || {
        let _ = daemon.start(&mut listener).and_then(|_| daemon.wait());
        daemon.get_epoll_handlers()[0].send_exit_event();
    }))
}
