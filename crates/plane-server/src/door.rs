//! Where it listens: each connection is one request, within what one may be and a time, so that a stranger who sends much
//! or keeps connections open leaves room for everybody else.
use std::net::{IpAddr, TcpListener, TcpStream};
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
/// How much one may send (GitHub's longest event is 25 MB), and how many may send more than what nearly all do, at once.
const EVENT_MOST: usize = 25 * 1024 * 1024;
const EVENT_LONG: usize = 1024 * 1024;
const LONG_AT_ONCE: usize = 4;
const LONG_WAITS: Duration = Duration::from_secs(5);

static DOOR: Room = Room::of(AT_ONCE, OF_ONE);
static LONG: Room = Room::of(LONG_AT_ONCE, LONG_AT_ONCE);

/// Answers whoever comes, until the program ends.
pub fn listens(here: &Arc<Here>, listener: &TcpListener) -> ! {
    loop {
        // (No room for another connection now: a moment later there is.)
        let Ok((stream, peer)) = listener.accept() else { std::thread::sleep(Duration::from_millis(50)); continue };
        // (A connection from this computer or a private network is a proxy's: whoever asks through it is counted once it says from where.)
        let from = network(&peer.ip().to_string());
        let Some(all) = DOOR.takes("") else { continue };
        let Some(its) = of_network(&DOOR, &from) else { continue };
        let here = here.clone();
        let _ = std::thread::Builder::new().stack_size(STACK).spawn(move || { let _taken = (all, its); one(&here, &DOOR, &LONG, stream, peer.ip(), from) });
    }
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
