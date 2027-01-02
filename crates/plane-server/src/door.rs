//! Where it listens: each connection is one request, within what one may be and a time, so that a stranger who sends much
//! or keeps connections open leaves room for everybody else.
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use superci_core::io::{network, Response};
use superci_core::room::{Place, Room};
use superci_core::wire::{self, Asked, Came};

use crate::here::{Here, STACK};

/// How many it answers at once: in all, and of one network. (GitHub, GitLab, and computers that wait for work, many of them
/// behind one address.)
const AT_ONCE: usize = 1024;
const OF_ONE: usize = 256;
/// How long a request may take to arrive.
const ARRIVES: Duration = Duration::from_secs(15);
/// How much one may send (GitHub's longest event is 25 MB), and how many may send more than what nearly all do (1 MB), at once.
const EVENT_MOST: usize = 26_214_400;
const EVENT_LONG: usize = 1_048_576;
const LONG_AT_ONCE: usize = 4;
const LONG_WAITS: Duration = Duration::from_secs(5);

static DOOR: Room = Room::of(AT_ONCE, OF_ONE);
static LONG: Room = Room::of(LONG_AT_ONCE, LONG_AT_ONCE);

/// Answers whoever comes, until the program ends.
pub fn listens(here: &Arc<Here>, listener: &TcpListener) -> ! { loop { comes(here, &DOOR, listener.accept()) } }

/// One more connection: answered beside the others, or closed at once where there is no room for it.
fn comes(here: &Arc<Here>, door: &'static Room, came: std::io::Result<(TcpStream, SocketAddr)>) {
    // (This computer has no room for another connection now: a moment later it has.)
    let Ok((stream, peer)) = came else { return std::thread::sleep(Duration::from_millis(50)) };
    // (A connection from this computer or a private network is a proxy's: whoever asks through it is counted once it says from where.)
    let from = network(&peer.ip().to_string());
    let Some(all) = door.takes("") else { return };
    let Some(its) = of_network(door, &from) else { return };
    let here = here.clone();
    let _ = std::thread::Builder::new().stack_size(STACK).spawn(move || { let _taken = (all, its); one(&here, door, &LONG, stream, peer.ip(), from) });
}

/// A place for one of that network; where that is not known, only all of them together are counted.
fn of_network<'a>(room: &'a Room, from: &str) -> Option<Option<Place<'a>>> { if from.is_empty() { Some(None) } else { room.takes(from).map(Some) } }

fn one(here: &Here, door: &Room, long: &Room, mut stream: TcpStream, peer: IpAddr, mut from: String) {
    let direct = !from.is_empty();
    let (mut its, mut longs) = (None, None);
    let came = wire::read(&mut stream, ARRIVES, |a: &Asked| {
        if !direct { from = a.network(); its = Some(of_network(door, &from)?) }
        if a.may_be_over(EVENT_LONG) {
            // (Waited for a little: each is there for a moment only.)
            let until = Instant::now() + LONG_WAITS;
            longs = loop { match long.takes("") { Some(t) => break Some(t), None if Instant::now() > until => return None, None => std::thread::sleep(Duration::from_millis(50)) } };
        }
        Some(EVENT_MOST)
    });
    let asked = match came {
        Came::Asked(a) => a,
        Came::TooLong => return wire::write(&mut stream, &Response::text(413, "That is more than this control plane takes."), false),
        Came::NotNow => return wire::write(&mut stream, &Response::text(429, "Too many at once. Try again in a moment.").with_header("retry-after", "10"), false),
        Came::Nothing => return,
    };
    let bare = asked.method == "HEAD";
    // (Whether it works, for whatever watches over this server: why not is in the log.)
    if asked.target == "/ready" {
        let r = match here.wrong() { None => Response::text(200, "ok"), Some(_) => Response::text(503, "This control plane does not work as it should. Its log says why.") };
        return wire::write(&mut stream, &r, bare)
    }
    if here.is_tried() { return wire::write(&mut stream, &Response::text(503, "The control plane is being updated. Try again in a moment.").with_header("retry-after", "5"), bare) }
    let peer = if direct { peer.to_canonical().to_string() } else { String::new() };
    let Some(r) = asked.of(here.at(), &peer) else { return wire::write(&mut stream, &Response::text(400, "That is no path here."), bare) };
    let (mut r, left) = here.answers(r);
    if !from.is_empty() { here.is_heard() }
    // (It answers programs: nothing of its is a page.)
    for (k, v) in [("x-content-type-options", "nosniff"), ("content-security-policy", "default-src 'none'; frame-ancestors 'none'; sandbox"), ("x-robots-tag", "noindex")] { r = r.with_header(k, v) }
    here.holds(&left);
    wire::write(&mut stream, &r, bare);
    // (Whoever asked has the whole answer, and goes on.)
    drop((stream, its, longs));
    here.goes_on(left);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::Folder;
    use crate::here::tests::begun;
    use crate::here::ENDS_WITHIN;
    use std::io::{Read, Write};

    /// A connection as it is at both its ends, with this said already.
    fn says(what: &str) -> (TcpStream, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut theirs = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        theirs.write_all(what.as_bytes()).unwrap();
        (theirs, l.accept().unwrap().0)
    }
    fn hears(mut theirs: TcpStream) -> String { let mut s = String::new(); let _ = theirs.read_to_string(&mut s); s }
    const HEALTH: &str = "GET /health HTTP/1.1\r\nhost: door.test\r\nx-forwarded-for: 198.51.100.7\r\n\r\n";

    /// Somebody who comes without a proxy is counted by where they come from, whatever they say of it.
    #[test]
    fn whoever_comes_directly_is_known_by_their_own_address() {
        static OPEN: Room = Room::of(9, 1);
        static FULL: Room = Room::of(0, 9);
        let f = Folder::new();
        let here = begun(&f, "https://door.test");
        let stranger: SocketAddr = "203.0.113.5:4000".parse().unwrap();
        let comes_to = |door: &'static Room, what: &str| { let (theirs, ours) = says(what); comes(&here, door, Ok((ours, stranger))); hears(theirs) };
        assert!(!here.was_heard() && comes_to(&OPEN, HEALTH).contains(" 200 ") && here.was_heard());
        {
            // (What they say of another network takes none of its places.)
            let _other = OPEN.takes("198.51.100.7").unwrap();
            let mut answered = String::new();
            // (Their last one is given back just after its answer.)
            for _ in 0..100 { answered = comes_to(&OPEN, HEALTH); if !answered.is_empty() { break } std::thread::sleep(Duration::from_millis(20)) }
            assert!(answered.contains(" 200 "), "{answered}");
        }
        let _theirs = loop { if let Some(p) = OPEN.takes("203.0.113.5") { break p } std::thread::sleep(Duration::from_millis(10)) };
        assert_eq!((comes_to(&OPEN, HEALTH), comes_to(&FULL, HEALTH)), (String::new(), String::new()));
        // One that did not come after all is nobody's.
        comes(&here, &OPEN, Err(std::io::Error::other("too many open files")));
        assert!(here.stops(ENDS_WITHIN));
    }

    /// On trial, it says whether it works, and answers nobody else: nor does it look after anything.
    #[test]
    fn one_on_trial_answers_nobody_yet() {
        static OPEN: Room = Room::of(9, 9);
        let f = Folder::new();
        let here = crate::here::tests::tried(&f, "https://door.test");
        let asked = |path: &str| { let (theirs, ours) = says(&format!("GET {path} HTTP/1.1\r\nhost: door.test\r\n\r\n")); comes(&here, &OPEN, Ok((ours, "127.0.0.1:9".parse().unwrap()))); hears(theirs) };
        let (ready, health) = (asked("/ready"), asked("/health"));
        assert!(ready.contains(" 200 ") && health.contains(" 503 ") && health.contains("retry-after: 5") && health.contains("being updated"), "{ready} {health}");
        here.looks_for_itself();
        let swept = || here.records.about("swept_ms").unwrap().is_some();
        assert!(!swept());
        here.goes_live();
        for _ in 0..500 { if swept() { break } std::thread::sleep(Duration::from_millis(20)) }
        assert!(swept() && asked("/health").contains(" 200 "));
        assert!(here.stops(ENDS_WITHIN));
    }

    /// A long one waits for one before it to be taken in, and is.
    #[test]
    fn a_long_one_waits_for_its_turn() {
        let (door, long) = (Room::of(9, 9), Room::of(1, 1));
        let f = Folder::new();
        let here = begun(&f, "https://door.test");
        let (theirs, ours) = says(&format!("POST /webhook HTTP/1.1\r\nhost: door.test\r\ncontent-length: {}\r\n\r\n", EVENT_LONG + 1));
        let before = long.takes("").unwrap();
        std::thread::scope(|s| {
            let answers = s.spawn(|| one(&here, &door, &long, ours, "127.0.0.1".parse().unwrap(), String::new()));
            std::thread::sleep(Duration::from_millis(300));
            assert!(!answers.is_finished());
            drop(before);
            let mut sends = theirs.try_clone().unwrap();
            s.spawn(move || sends.write_all(&vec![b'a'; EVENT_LONG + 1]));
            assert!(hears(theirs).contains(" 401 "));
        });
        // (It came from this computer: no sign that the address outside leads here.)
        assert!(!here.was_heard());
        assert!(here.stops(ENDS_WITHIN));
    }
}
