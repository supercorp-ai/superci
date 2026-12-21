//! Frames on a stream (a Windows computer's Hyper-V socket): each after its two-byte length; one the VM has no room
//! for dropped, never waited on.
use std::io::{Cursor, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use superci_net::{Framed, Link};

/// A connected pair on this computer: ours, and the link's.
fn connected() -> (TcpStream, TcpStream) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let ours = TcpStream::connect(l.local_addr().unwrap()).unwrap();
    (ours, l.accept().unwrap().0)
}

fn framed(s: TcpStream) -> Framed {
    let closer = s.try_clone().unwrap();
    Framed::new(s.try_clone().unwrap(), s, move || { let _ = closer.shutdown(Shutdown::Both); })
}

#[test]
fn frames_go_each_way_after_their_length() {
    let (mut ours, theirs) = connected();
    let link = framed(theirs);
    ours.write_all(&[0, 3, 1, 2, 3, 0, 1, 9]).unwrap();
    let mut b = [0; 64];
    assert_eq!(link.recv(&mut b).unwrap(), 3);
    assert_eq!(&b[..3], [1, 2, 3]);
    assert_eq!(link.recv(&mut b).unwrap(), 1);
    assert_eq!(b[0], 9);
    link.send(&[4, 5]).unwrap();
    let mut got = [0; 4];
    ours.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    ours.read_exact(&mut got).unwrap();
    assert_eq!(got, [0, 2, 4, 5]);
    // (Its end: closed, the reader says none; sending, a broken pipe.)
    drop(ours);
    assert_eq!(link.recv(&mut b).unwrap(), 0);
    link.close();
    assert_eq!(link.send(&[1]).unwrap_err().kind(), std::io::ErrorKind::BrokenPipe);
    link.close();
}

#[test]
fn a_frame_of_no_bytes_or_more_than_its_room_is_refused_and_a_cut_one_fails() {
    let no_close = || {};
    let read = |bytes: Vec<u8>| { let l = Framed::new(Cursor::new(bytes), std::io::sink(), no_close); let mut b = [0; 4]; l.recv(&mut b) };
    assert_eq!(read(vec![0, 0]).unwrap_err().kind(), std::io::ErrorKind::InvalidData);
    let big = read(vec![0, 5, 1, 2, 3, 4, 5]).unwrap_err();
    assert_eq!((big.kind(), big.to_string()), (std::io::ErrorKind::InvalidData, "a frame of 5 bytes".to_string()));
    assert_eq!(read(vec![0, 4, 1, 2, 3, 4]).unwrap(), 4);
    assert_eq!(read(vec![0, 4, 1]).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
    assert_eq!(read(vec![0]).unwrap(), 0);
    assert_eq!(read(vec![]).unwrap(), 0);
    // (A stream that fails, not ended: its error.)
    struct Failing;
    impl std::io::Read for Failing { fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> { Err(std::io::ErrorKind::ConnectionReset.into()) } }
    let l = Framed::new(Failing, std::io::sink(), no_close);
    assert_eq!(l.recv(&mut [0; 4]).unwrap_err().kind(), std::io::ErrorKind::ConnectionReset);
}

/// A writer that takes nothing until let go, keeping what it was given.
#[derive(Clone)]
struct Held(Arc<Mutex<Vec<u8>>>, Arc<Mutex<()>>);
impl Write for Held {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { let _g = self.1.lock().unwrap(); self.0.lock().unwrap().extend_from_slice(b); Ok(b.len()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

#[test]
fn frames_the_vm_has_no_room_for_are_dropped_not_waited_on_and_one_too_long_is_not_said() {
    let held = Held(Arc::default(), Arc::default());
    let gate = held.1.lock().unwrap();
    let link = Framed::new(std::io::empty(), held.clone(), || {});
    // (One too long for its length first, while the queue is empty, so the writer always comes to it: sent after
    // the queue is full, it was dropped there, the writer reaching it only when it happened to have taken one more.)
    link.send(&vec![7; 70_000]).unwrap();
    let start = std::time::Instant::now();
    // (One taken by the writer, held; 1024 queued; the rest dropped, none waited on.)
    for i in 0..3000u16 { link.send(&i.to_be_bytes()).unwrap() }
    assert!(start.elapsed() < Duration::from_secs(2));
    drop(gate);
    link.close();
    let written = held.0.lock().unwrap().clone();
    let frames: Vec<u16> = written.chunks(4).map(|c| { assert_eq!(&c[..2], [0, 2]); u16::from_be_bytes([c[2], c[3]]) }).collect();
    // (The long one holds a place in the queue until the writer comes to it: one fewer of the rest when it had not yet.)
    assert!((1023..=1026).contains(&frames.len()), "{}", frames.len());
    assert_eq!(frames[..10], (0..10).collect::<Vec<_>>()[..]);
}

/// A writer that fails.
struct Broken;
impl Write for Broken {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> { Err(std::io::ErrorKind::BrokenPipe.into()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

#[test]
fn a_stream_that_takes_no_more_ends_its_writer() {
    let link = Framed::new(std::io::empty(), Broken, || {});
    link.send(&[1]).unwrap();
    // (Its writer ended at the first frame: what is sent after is refused, at once; closing finds it ended.)
    let start = std::time::Instant::now();
    while link.send(&[2]).is_ok() { assert!(start.elapsed() < Duration::from_secs(5), "its writer never ended"); std::thread::sleep(Duration::from_millis(5)) }
    assert_eq!(link.send(&[3]).unwrap_err().kind(), std::io::ErrorKind::BrokenPipe);
    link.close();
}
