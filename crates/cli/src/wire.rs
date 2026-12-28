//! HTTP as this program serves it, to whoever sits at this computer and to a team: a request read whole, within what one
//! may be and a time, and its answer written. One request a connection: whatever else came on it is let go.
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use superci_core::io::Response;

/// A request as it came.
pub struct Asked { pub method: String, target: String, headers: Vec<(String, String)>, pub body: Vec<u8> }

/// What came: a request, one longer than is taken, one not taken now, or none that can be answered.
pub enum Came { Asked(Asked), TooLong, NotNow, Nothing }

/// The most its headers may be, all of them together, and its body (a pasted workflow file, encoded as a form).
const HEAD_MOST: usize = 64 * 1024;
pub const BODY_MOST: usize = 2 * 1024 * 1024;

impl Asked {
    #[cfg(test)]
    pub fn with(headers: &[(&str, &str)]) -> Asked { Asked { method: "GET".into(), target: "/".into(), headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: vec![] } }

    /// A header, as whoever asks said it once. (Said twice, it is not known which of them is meant: none.)
    pub fn header(&self, name: &str) -> Option<&str> { let mut all = self.headers.iter().filter(|(k, _)| k == name); all.next().filter(|_| all.next().is_none()).map(|(_, v)| v.as_str()) }

    /// The network whoever asks is in, by what passed it on (`io::network`).
    #[cfg(feature = "computer")]
    pub fn network(&self) -> String { superci_core::io::network(&self.headers.iter().filter(|(k, _)| k == "x-forwarded-for").map(|(_, v)| v.as_str()).collect::<Vec<_>>().join(",")) }

    pub fn cookie(&self, name: &str) -> Option<&str> {
        self.headers.iter().filter(|(k, _)| k == "cookie").flat_map(|(_, v)| v.split(';')).find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('='))
    }

    /// Its path, and what is asked of it.
    pub fn url(&self) -> Option<url::Url> { if self.target.starts_with('/') { url::Url::parse(&format!("http://local{}", self.target)).ok() } else { None } }

    fn of(head: &[u8]) -> Option<Asked> {
        let mut lines = std::str::from_utf8(head).ok()?.lines();
        let mut first = lines.next().unwrap_or_default().split_whitespace();
        let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
        let headers = lines.take_while(|l| !l.is_empty()).map(|l| { let (k, v) = l.split_once(':')?; Some((k.trim().to_ascii_lowercase(), v.trim().to_string())) }).collect::<Option<_>>()?;
        Some(Asked { method, target, headers, body: vec![] })
    }
}

/// Where a request's headers end, looked for from `from`.
fn head_ends(got: &[u8], from: usize) -> Option<usize> {
    (from.saturating_sub(3)..got.len()).find_map(|i| if got[i..].starts_with(b"\r\n\r\n") { Some(i + 4) } else if got[i..].starts_with(b"\n\n") { Some(i + 2) } else { None })
}

/// The request on a connection, all of it within `whole`, and no longer than `most` says of one with these headers.
pub fn read(stream: &mut TcpStream, whole: Duration, most: impl FnOnce(&Asked) -> Option<usize>) -> Came {
    let until = Instant::now() + whole;
    let mut part = [0u8; 16 * 1024];
    // (How much more came; 0 once whoever sends it is done sending. None: its time is over, or the connection broke.)
    let mut more = |got: &mut Vec<u8>| -> Option<usize> {
        // (No time left is no time to wait: it is refused.)
        stream.set_read_timeout(Some(until.saturating_duration_since(Instant::now()))).ok()?;
        let n = stream.read(&mut part).ok()?;
        got.extend_from_slice(&part[..n]);
        Some(n)
    };
    let (mut got, mut looked) = (vec![], 0);
    let head = loop {
        if let Some(n) = head_ends(&got, looked) { if n > HEAD_MOST { return Came::TooLong } break n }
        looked = got.len();
        if looked > HEAD_MOST { return Came::TooLong }
        // (Done sending with no empty line after its headers: that is the end of them.)
        match more(&mut got) { Some(0) if !got.is_empty() => break got.len(), Some(1..) => {} _ => return Came::Nothing }
    };
    let Some(mut asked) = Asked::of(&got[..head]) else { return Came::Nothing };
    // (How long its body is is said ahead by everything that sends one here: a browser, a proxy passing that on, superci.)
    // (Said twice, or in parts, nobody knows where it ends: not taken.)
    let said = |name: &str| asked.headers.iter().any(|(k, _)| k == name);
    let length = match asked.header("content-length").map(str::parse::<usize>) { Some(Ok(n)) => n, None if !said("content-length") => 0, _ => return Came::Nothing };
    if said("transfer-encoding") { return Came::Nothing }
    got.drain(..head);
    let Some(most) = most(&asked) else { return Came::NotNow };
    if length > most {
        // (Read and let go, up to 16 MB, so that the sender is done sending and reads the refusal.)
        let mut left = length.min(16 << 20).saturating_sub(got.len());
        while left > 0 { got.clear(); if !more(&mut got).is_some_and(|n| n > 0) { break } left = left.saturating_sub(got.len()) }
        return Came::TooLong
    }
    while got.len() < length { if !more(&mut got).is_some_and(|n| n > 0) { return Came::Nothing } }
    got.truncate(length);
    asked.body = got;
    Came::Asked(asked)
}

/// An answer, and the connection's end. (Nothing of it is kept by a browser, unless it says itself how long.) `bare`:
/// asked for its head alone.
pub fn write(stream: &mut TcpStream, r: &Response, bare: bool) {
    let mut head = format!("HTTP/1.1 {} X\r\ncontent-length: {}\r\n", r.status, r.body.len());
    if r.header("cache-control").is_none() { head.push_str("cache-control: no-store\r\n") }
    head.push_str("connection: close\r\n");
    // (A header is one line, whatever is in it.)
    for (k, v) in &r.headers { head.push_str(k); head.push_str(": "); head.extend(v.chars().filter(|c| !c.is_control())); head.push_str("\r\n") }
    head.push_str("\r\n");
    let _ = stream.write_all(head.as_bytes());
    if !bare { let _ = stream.write_all(&r.body); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// What is read of these parts, each sent a moment after the one before it.
    fn sent(parts: &[&[u8]], whole: Duration) -> Came { sent_and(parts, whole, false) }
    /// (`done`: and nothing after them, said by closing that side.)
    fn sent_and(parts: &[&[u8]], whole: Duration, done: bool) -> Came { sent_of(parts, whole, done, |a| Some(if a.cookie("superci").is_some() { BODY_MOST } else { LESS })) }
    fn sent_of(parts: &[&[u8]], whole: Duration, done: bool, most: impl FnOnce(&Asked) -> Option<usize>) -> Came {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let (at, parts) = (listener.local_addr().unwrap(), parts.iter().map(|p| p.to_vec()).collect::<Vec<_>>());
        let sender = std::thread::spawn(move || {
            let mut s = TcpStream::connect(at).unwrap();
            for p in parts { if s.write_all(&p).is_err() { return } std::thread::sleep(Duration::from_millis(20)) }
            if done { let _ = s.shutdown(std::net::Shutdown::Write); }
            let _ = s.read(&mut [0u8; 1]);
        });
        let (mut s, _) = listener.accept().unwrap();
        let came = read(&mut s, whole, most);
        drop(s);
        let _ = sender.join();
        came
    }
    const SOON: Duration = Duration::from_secs(5);
    /// What one who is not known may send.
    const LESS: usize = 64 * 1024;

    #[test]
    fn a_request_is_read_whole_however_it_arrives() {
        let Came::Asked(a) = sent(&[b"POST /x?a=1&b=%20c HTTP/1.1\r\nHost: ci.acme.dev\r\nCo", b"okie: a=1; superci=abc\r\ncookie: b=2\r\nContent-Length: 5\r\n\r", b"\nhe", b"llo and more"], SOON) else { panic!() };
        assert_eq!((a.method.as_str(), a.body.as_slice(), a.header("host")), ("POST", &b"hello"[..], Some("ci.acme.dev")));
        assert_eq!((a.cookie("superci"), a.cookie("b"), a.cookie("super"), a.header("cookie")), (Some("abc"), Some("2"), None, None));
        let url = a.url().unwrap();
        assert_eq!((url.path(), url.query_pairs().map(|(_, v)| v.into_owned()).collect::<Vec<_>>()), ("/x", vec!["1".to_string(), " c".to_string()]));
        // (A program that ends its lines with one byte.)
        assert!(matches!(sent(&[b"GET / HTTP/1.1\nhost: x\n\n"], SOON), Came::Asked(a) if a.header("host") == Some("x") && a.body.is_empty()));
        // (And one that is done sending after its last header. A body cut short is none.)
        assert!(matches!(sent_and(&[b"GET / HTTP/1.1\r\nhost: x\r\n"], SOON, true), Came::Asked(a) if a.header("host") == Some("x")));
        for cut in [&b""[..], b"POST / HTTP/1.1\r\ncontent-length: 9\r\n\r\nhel"] { assert!(matches!(sent_and(&[cut], SOON, true), Came::Nothing)) }
    }

    #[test]
    fn what_is_too_long_or_never_whole_is_not_taken() {
        assert!(matches!(sent(&[format!("GET / HTTP/1.1\r\nx: {}\r\n\r\n", "a".repeat(HEAD_MOST + 100)).as_bytes()], SOON), Came::TooLong));
        for (whose, most) in [("cookie: superci=abc\r\n", BODY_MOST), ("", LESS)] {
            let of = |long: usize| sent(&[format!("POST / HTTP/1.1\r\n{whose}content-length: {long}\r\n\r\n").as_bytes(), &vec![b'a'; long]], SOON);
            assert!(matches!(of(most + 1), Came::TooLong) && matches!(of(most), Came::Asked(a) if a.body.len() == most));
        }
        for no in [&b"GET / HTTP/1.1\r\nno colon\r\n\r\n"[..], b"GET\r\n\r\n", b"POST / HTTP/1.1\r\ncontent-length: -1\r\n\r\n", b"POST / HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n", b"POST / HTTP/1.1\r\ntransfer-encoding: a\r\ntransfer-encoding: chunked\r\n\r\n", b"POST / HTTP/1.1\r\ncontent-length: 1\r\ncontent-length: 2\r\n\r\nab", b"\xff\xfe\r\n\r\n"] { assert!(matches!(sent(&[no], SOON), Came::Nothing), "{}", String::from_utf8_lossy(no)) }
        assert!(sent(&[b"GET http://elsewhere/ HTTP/1.1\r\n\r\n"], SOON).asked().url().is_none());
        // (No line at all; headers that go on and on; a body refused that came along with them, and one never sent.)
        assert!(matches!(sent(&[b"\r\n\r\n"], SOON), Came::Nothing));
        assert!(matches!(sent(&[format!("GET / HTTP/1.1\r\nx: {}", "a".repeat(HEAD_MOST + 100)).as_bytes()], SOON), Came::TooLong));
        // (However they arrive: never at the most they may be, only under it and over it.)
        assert!(matches!(sent(&[b"GET / HTTP/1.1\r\nx: ", "a".repeat(HEAD_MOST + 100).as_bytes()], SOON), Came::TooLong));
        assert!(matches!(sent_of(&[b"POST / HTTP/1.1\r\ncontent-length: 5\r\n\r\nhello"], SOON, false, |_| Some(2)), Came::TooLong));
        assert!(matches!(sent_of(&[b"POST / HTTP/1.1\r\ncontent-length: 5\r\n\r\nhe"], SOON, true, |_| Some(2)), Came::TooLong));
        // (Not now: told at once, whatever else is still to come.)
        assert!(matches!(sent_of(&[b"POST / HTTP/1.1\r\ncontent-length: 5\r\n\r\nhe"], Duration::from_secs(30), false, |_| None), Came::NotNow));
        assert!(matches!(sent(&[b"GET / HTTP/1.1\r\n\r\n"], Duration::ZERO), Came::Nothing));
        assert!(matches!(sent(&[b"GET / HT"], Duration::from_millis(100)), Came::Nothing), "and then nothing more");
        // One who sends a byte now and then is not waited for longer than its time.
        let began = Instant::now();
        assert!(matches!(sent(&[&b"G"[..]; 60], Duration::from_millis(200)), Came::Nothing) && began.elapsed() < SOON);
    }

    /// What is refused for its length is read all the same, so that whoever sends it is done and reads why.
    #[test]
    fn a_body_that_is_refused_is_read_to_its_end() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut from = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut s, _) = listener.accept().unwrap();
        let sender = std::thread::spawn(move || {
            from.write_all(b"POST / HTTP/1.1\r\ncontent-length: 3000000\r\n\r\n").unwrap();
            from.write_all(&vec![b'a'; 3_000_000]).unwrap();
            from
        });
        let began = Instant::now();
        assert!(matches!(read(&mut s, Duration::from_secs(20), |_| Some(LESS)), Came::TooLong));
        // (To its end, and not waiting for more than that.)
        assert!(began.elapsed() < Duration::from_secs(10));
        let _from = sender.join().unwrap();
        s.set_nonblocking(true).unwrap();
        assert_eq!(s.read(&mut [0u8; 1]).unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
    }

    impl Came { fn asked(self) -> Asked { match self { Came::Asked(a) => a, _ => panic!("no request") } } }

    #[test]
    fn an_answers_header_is_one_line() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut from = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (mut s, _) = listener.accept().unwrap();
        write(&mut s, &Response::text(200, "hello").with_header("location", "/a\r\nset-cookie: x=1"), true);
        drop(s);
        let mut said = String::new();
        from.read_to_string(&mut said).unwrap();
        assert!(said.contains("location: /aset-cookie: x=1\r\n") && said.contains("content-length: 5\r\n") && said.ends_with("\r\n\r\n"), "{said}");
    }
}
