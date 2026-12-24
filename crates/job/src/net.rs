//! The web, as `superci_core` asks for it, over plain blocking requests: this program does one thing at a time, and
//! what goes on beside it (a job's sign of life) is a thread of its own.
use std::time::Duration;
use superci_core::io::{Http, Request, Response, Result};

/// How long one answer may take: GitHub's broker holds a question for fifty seconds when it has nothing to say.
const LONGEST: Duration = Duration::from_secs(100);
/// The largest answer: an image's folder, whole.
const MOST: u64 = 1 << 30;

pub struct Net(ureq::Agent);

impl Default for Net {
    fn default() -> Net { Net(agent(LONGEST)) }
}

pub fn agent(longest: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(longest)).timeout_connect(Some(Duration::from_secs(20))).build().into()
}

#[async_trait::async_trait(?Send)]
impl Http for Net {
    async fn send(&self, request: Request) -> Result<Response> {
        let host = request.url.split('/').nth(2).unwrap_or_default().to_string();
        let said = |e: ureq::Error| format!("{host}: {e}");
        let mut b = ureq::http::Request::builder().method(request.method.as_str()).uri(&request.url);
        for (k, v) in &request.headers { b = b.header(k, v) }
        let body = b.body(request.body).map_err(|e| format!("{host}: {e}"))?;
        let mut r = self.0.run(body).map_err(said)?;
        let headers = r.headers().iter().map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
        let body = r.body_mut().with_config().limit(MOST).read_to_vec().map_err(said)?;
        Ok(Response { status: r.status().as_u16(), headers, body })
    }
}

/// Runs what `superci_core` does to its end (nothing here waits on anything but the web, which blocks).
pub fn done<T>(what: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(what) }

/// The same, asked again while it fails: a request lost on the way is no reason to fail a job. `tries` in all, waiting
/// one second, then two, then four.
pub fn again<T, E: std::fmt::Display>(tries: u32, mut what: impl FnMut() -> std::result::Result<T, E>) -> std::result::Result<T, E> {
    let mut n = 0;
    loop {
        match what() {
            Err(e) if n + 1 < tries => { eprintln!("superci-job: {e}; asked again"); std::thread::sleep(Duration::from_secs(1 << n.min(4))); n += 1 }
            r => return r,
        }
    }
}

/// The other end of the web, for a test: every question answered as `says` has it (its method and address, and what it
/// holds; a status, and what is said), for as long as it is asked. Its address.
#[cfg(test)]
pub fn stands<T: AsRef<[u8]>>(says: impl Fn(&str, &[u8]) -> (u16, T) + Send + 'static) -> String {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for c in l.incoming() {
        let mut c = c.unwrap();
        let (mut all, mut b) = (vec![], [0; 65_536]);
        let (what, body) = loop {
            let n = c.read(&mut b).unwrap();
            assert!(n > 0, "a question cut short");
            all.extend_from_slice(&b[..n]);
            let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
            let head = String::from_utf8_lossy(&all[..end]).into_owned();
            let long: usize = head.lines().filter_map(|l| l.split_once(": ")).find(|(k, _)| k.eq_ignore_ascii_case("content-length")).map_or(0, |(_, v)| v.parse().unwrap());
            if all.len() >= end + 4 + long { break (head.lines().next().unwrap().trim_end_matches(" HTTP/1.1").to_string(), &all[end + 4..]) }
        };
        let (status, said) = says(&what, body);
        let _ = write!(c, "HTTP/1.1 {status} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", said.as_ref().len()).and_then(|()| c.write_all(said.as_ref()));
    });
    at
}
