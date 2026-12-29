//! What is given in a computer's place (see `host`), as far as the dashboard uses it, over the few things whoever draws a
//! page has for it (`Host`). One request is one instance of the program, thrown away after it.
use std::sync::OnceLock;

/// What whoever draws a page does for it.
pub trait Host: Sync {
    /// The time, in milliseconds. (One page is drawn at one moment, however often it is drawn again.)
    fn now(&self) -> f64;
    fn pause(&self, ms: f64);
    /// Work begun beside the rest: its number, or that number below zero (from -1) when what it asked is still on its way.
    fn begin(&self) -> i32;
    fn end(&self);
    /// What is waited for: here if it is done, else nothing goes on until it is.
    fn wait(&self, n: i32);
    /// A request: a line of JSON (`method`, `url`, `headers`), then its body. Its answer the same way (`status` and
    /// `headers`, or `error`), then its body.
    fn ask(&self, said: Vec<u8>) -> Vec<u8>;
}

static HOST: OnceLock<&'static dyn Host> = OnceLock::new();

/// Said once, before anything else is asked of this crate.
pub fn on(host: &'static dyn Host) { let _ = HOST.set(host); }
fn host() -> &'static dyn Host { *HOST.get().expect("host::on was called") }

/// Nothing goes on in the background: a page's own copy of the dashboard ends with the page, so this is done first.
pub fn aside(what: impl FnOnce() + Send + 'static) { what() }

/// No browser to open here, and nobody types.
pub fn open(_: &str) {}
pub fn typed_hidden(_: &str) -> std::io::Result<String> { Err(std::io::Error::other("nobody types here")) }

/// What is put in a cloud is not carried here, only named: whoever sends a request for it puts it in as it goes.
pub mod programs {
    pub const WORKER_JS: &[u8] = b"superci-program:plane-cloudflare.js";
    pub const WORKER_WASM: &[u8] = b"superci-program:plane-cloudflare.wasm";
    pub const RUNNERS_JS: &[u8] = b"superci-program:runners-cloudflare.js";
    pub const RUNNERS_WASM: &[u8] = b"superci-program:runners-cloudflare.wasm";
    pub const PLANE_AWS: &[u8] = b"superci-program:plane-aws.zip";
    pub const PLANE_MODAL: &[u8] = b"superci-program:plane-modal";
    pub const CACHE: [(&str, &[u8]); 3] = [("x86_64", b"superci-program:cache-x86_64"), ("aarch64", b"superci-program:cache-aarch64"), ("x86_64-windows", b"superci-program:cache-x86_64-windows")];
    pub const JOB: [(&str, &[u8]); 3] = [("x86_64", b"superci-program:job-x86_64"), ("aarch64", b"superci-program:job-aarch64"), ("x86_64-windows", b"superci-program:job-x86_64-windows")];
    pub const LAYERS: [(&str, &[u8]); 2] = [("x86_64", b"superci-program:layers-x86_64"), ("aarch64", b"superci-program:layers-aarch64")];
}

/// Scoped threads: one after another as they run, but what they ask is asked at once (`Host::begin`).
pub mod thread {
    use std::cell::RefCell;
    use std::marker::PhantomData;
    use std::time::Duration;

    pub type Result<T> = std::result::Result<T, Box<dyn std::any::Any + Send>>;
    pub struct JoinHandle<T>(PhantomData<T>);
    impl<T> JoinHandle<T> {
        pub fn join(self) -> Result<T> { Err(Box::new("nothing goes on in the background here")) }
        pub fn is_finished(&self) -> bool { true }
    }
    pub fn spawn<T, F: FnOnce() -> T>(_: F) -> JoinHandle<T> { JoinHandle(PhantomData) }
    #[derive(Default)]
    pub struct Builder;
    impl Builder {
        pub fn new() -> Self { Self }
        pub fn spawn<T, F: FnOnce() -> T>(self, f: F) -> std::io::Result<JoinHandle<T>> { Ok(spawn(f)) }
    }

    pub struct Scope<'s, 'e: 's>(RefCell<Vec<i32>>, PhantomData<&'s mut &'s ()>, PhantomData<&'e mut &'e ()>);
    /// (None: still asking. The page is drawn again before anyone can look.)
    pub struct ScopedJoinHandle<'s, T>(Option<T>, i32, PhantomData<&'s ()>);
    impl<'s> Scope<'s, '_> {
        pub fn spawn<T, F: FnOnce() -> T + 's>(&'s self, f: F) -> ScopedJoinHandle<'s, T> {
            let n = super::host().begin();
            let done = (n >= 0).then(|| { let t = f(); super::host().end(); t });
            let n = if n < 0 { -1 - n } else { n };
            self.0.borrow_mut().push(n);
            ScopedJoinHandle(done, n, PhantomData)
        }
    }
    impl<T> ScopedJoinHandle<'_, T> {
        pub fn join(self) -> Result<T> { super::host().wait(self.1); self.0.ok_or_else(|| Box::new("not done") as _) }
    }
    pub fn scope<'e, T, F: for<'s> FnOnce(&'s Scope<'s, 'e>) -> T>(f: F) -> T {
        let s = Scope(RefCell::new(vec![]), PhantomData, PhantomData);
        // SAFETY: borrowed for as long as the scope lasts, as the standard library's own does it.
        let t = f(unsafe { &*(&s as *const Scope) });
        s.0.borrow().iter().for_each(|n| super::host().wait(*n));
        t
    }

    pub fn sleep(d: Duration) { super::host().pause(d.as_secs_f64() * 1000.0) }
    pub fn park() { sleep(Duration::from_secs(1)) }
}

pub mod time {
    use std::ops::{Add, Sub};
    use std::time::Duration;

    fn ms() -> Duration { Duration::from_millis(super::host().now() as u64) }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub struct SystemTime(Duration);
    pub const UNIX_EPOCH: SystemTime = SystemTime(Duration::ZERO);
    impl SystemTime {
        pub fn now() -> Self { SystemTime(ms()) }
        pub fn duration_since(&self, since: SystemTime) -> Result<Duration, std::fmt::Error> { self.0.checked_sub(since.0).ok_or(std::fmt::Error) }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub struct Instant(Duration);
    impl Instant {
        pub fn now() -> Self { Instant(ms()) }
        pub fn elapsed(&self) -> Duration { ms().saturating_sub(self.0) }
        pub fn duration_since(&self, since: Instant) -> Duration { self.0.saturating_sub(since.0) }
    }
    impl Add<Duration> for Instant { type Output = Instant; fn add(self, d: Duration) -> Instant { Instant(self.0 + d) } }
    impl Sub<Duration> for Instant { type Output = Instant; fn sub(self, d: Duration) -> Instant { Instant(self.0.saturating_sub(d)) } }
    impl Sub for Instant { type Output = Duration; fn sub(self, o: Instant) -> Duration { self.0.saturating_sub(o.0) } }
}

/// As much of `ureq` as the dashboard uses. (How long to wait, and that an answer's status is never an error, is as whoever
/// asks for the page has it.)
pub mod net {
    pub use http;
    use std::time::Duration;

    #[derive(Debug)]
    pub struct Error(String);
    impl std::fmt::Display for Error { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) } }
    impl std::error::Error for Error {}
    impl From<http::Error> for Error { fn from(e: http::Error) -> Self { Error(e.to_string()) } }

    #[derive(Clone, Default)]
    pub struct Agent;
    pub struct Config;
    pub struct ConfigBuilder;
    impl Agent { pub fn config_builder() -> ConfigBuilder { ConfigBuilder } }
    impl From<Config> for Agent { fn from(_: Config) -> Self { Agent } }
    impl ConfigBuilder {
        pub fn http_status_as_error(self, _: bool) -> Self { self }
        pub fn timeout_global(self, _: Option<Duration>) -> Self { self }
        pub fn build(self) -> Config { Config }
    }

    pub struct RequestBuilder(http::request::Builder);
    pub fn get(url: impl AsRef<str>) -> RequestBuilder { Agent.get(url) }
    fn asked(method: &str, url: impl AsRef<str>) -> RequestBuilder { RequestBuilder(http::Request::builder().method(method).uri(url.as_ref())) }
    impl Agent {
        pub fn get(&self, url: impl AsRef<str>) -> RequestBuilder { asked("GET", url) }
        pub fn post(&self, url: impl AsRef<str>) -> RequestBuilder { asked("POST", url) }
        pub fn put(&self, url: impl AsRef<str>) -> RequestBuilder { asked("PUT", url) }
        pub fn delete(&self, url: impl AsRef<str>) -> RequestBuilder { asked("DELETE", url) }
        pub fn run(&self, r: http::Request<impl Into<Vec<u8>>>) -> Result<http::Response<Body>, Error> {
            let (head, body) = r.into_parts();
            let headers: Vec<(&str, &str)> = head.headers.iter().filter_map(|(k, v)| Some((k.as_str(), v.to_str().ok()?))).collect();
            let mut said = serde_json::json!({ "method": head.method.as_str(), "url": head.uri.to_string(), "headers": headers }).to_string().into_bytes();
            said.push(b'\n');
            said.extend(body.into());
            let answer = super::host().ask(said);
            let at = answer.iter().position(|b| *b == b'\n').unwrap_or(answer.len());
            let head: serde_json::Value = serde_json::from_slice(&answer[..at]).map_err(|e| Error(e.to_string()))?;
            if let Some(e) = head["error"].as_str() { return Err(Error(e.to_string())) }
            let mut b = http::Response::builder().status(head["status"].as_u64().unwrap_or(500) as u16);
            for h in head["headers"].as_array().into_iter().flatten() { b = b.header(h[0].as_str().unwrap_or_default(), h[1].as_str().unwrap_or_default()) }
            Ok(b.body(Body(answer.get(at + 1..).unwrap_or_default().to_vec()))?)
        }
    }
    impl RequestBuilder {
        pub fn header(self, k: &str, v: impl AsRef<str>) -> Self { RequestBuilder(self.0.header(k, v.as_ref())) }
        pub fn call(self) -> Result<http::Response<Body>, Error> { self.send("") }
        pub fn send_empty(self) -> Result<http::Response<Body>, Error> { self.send("") }
        pub fn send(self, body: impl AsRef<[u8]>) -> Result<http::Response<Body>, Error> { Agent.run(self.0.body(body.as_ref().to_vec())?) }
    }

    /// An answer's body, all of it here already.
    pub struct Body(pub(super) Vec<u8>);
    pub struct Reading<'a>(&'a mut Body, u64);
    impl Body {
        pub fn read_to_vec(&mut self) -> Result<Vec<u8>, Error> { Ok(std::mem::take(&mut self.0)) }
        pub fn read_to_string(&mut self) -> Result<String, Error> { String::from_utf8(std::mem::take(&mut self.0)).map_err(|e| Error(e.to_string())) }
        pub fn read_json<T: serde::de::DeserializeOwned>(&mut self) -> Result<T, Error> { serde_json::from_slice(&std::mem::take(&mut self.0)).map_err(|e| Error(e.to_string())) }
        pub fn with_config(&mut self) -> Reading<'_> { Reading(self, u64::MAX) }
    }
    impl<'a> Reading<'a> {
        pub fn limit(self, most: u64) -> Self { Reading(self.0, most) }
        pub fn read_to_vec(self) -> Result<Vec<u8>, Error> { if self.0.0.len() as u64 > self.1 { Err(Error("the answer is too long".into())) } else { self.0.read_to_vec() } }
        pub fn reader(self) -> std::io::Cursor<Vec<u8>> { std::io::Cursor::new(std::mem::take(&mut self.0.0)) }
    }
}

/// (Which certificates are good is as whoever asks for the page has it.)
pub fn trusted_here(c: net::ConfigBuilder) -> net::ConfigBuilder { c }

/// Modal's API, as gRPC has it: asked like everything else, by whoever draws the page.
pub mod transport {
    use http_body::Frame;
    use std::task::{Context, Poll};
    use tonic::codegen::{http, Bytes, Service};
    type Body = tonic::body::Body;

    #[derive(Clone)]
    pub struct Channel(String);
    #[derive(Default)]
    pub struct ClientTlsConfig;
    pub struct Endpoint(String);
    impl ClientTlsConfig { pub fn new() -> Self { Self } pub fn with_webpki_roots(self) -> Self { self } }
    impl Endpoint {
        pub fn from_shared(at: impl Into<String>) -> Result<Self, std::io::Error> { Ok(Self(at.into())) }
        pub fn tls_config(self, _: ClientTlsConfig) -> Result<Self, std::io::Error> { Ok(self) }
        pub fn timeout(self, _: std::time::Duration) -> Self { self }
        pub async fn connect(&self) -> Result<Channel, std::io::Error> { Ok(Channel(self.0.clone())) }
    }

    /// An answer here whole: its messages, then what gRPC says after them.
    struct Whole(Option<Bytes>, Option<http::HeaderMap>);
    impl http_body::Body for Whole {
        type Data = Bytes;
        type Error = std::convert::Infallible;
        fn poll_frame(mut self: std::pin::Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
            let data = self.0.take().map(Frame::data);
            Poll::Ready(data.or_else(|| self.1.take().map(Frame::trailers)).map(Ok))
        }
    }

    /// (Trailers come as headers named so: an answer is a status, headers and a body here.)
    const TRAILER: &str = "x-trailer-";
    fn asked(at: &str, r: http::Request<Body>) -> Result<http::Response<Body>, Box<dyn std::error::Error>> {
        let (head, mut body) = r.into_parts();
        let mut sent = vec![];
        // (A call's message is here whole: nothing of it is waited for.)
        while let Poll::Ready(Some(frame)) = http_body::Body::poll_frame(std::pin::Pin::new(&mut body), &mut Context::from_waker(std::task::Waker::noop())) {
            sent.extend(frame?.into_data().unwrap_or_default())
        }
        let ask = http::Request::builder().method(head.method).uri(format!("{at}{}", head.uri.path()));
        let ask = head.headers.iter().fold(ask, |ask, (k, v)| ask.header(k, v));
        let said = super::net::Agent.run(ask.body(sent)?)?;
        let (mut head, body) = said.into_parts();
        let mut trailers = http::HeaderMap::new();
        for (k, v) in std::mem::take(&mut head.headers).iter() {
            match k.as_str().strip_prefix(TRAILER) { Some(k) => trailers.append(http::HeaderName::try_from(k)?, v.clone()), None => head.headers.append(k, v.clone()) };
        }
        let bytes = body.0;
        Ok(http::Response::from_parts(head, Body::new(Whole((!bytes.is_empty()).then(|| bytes.into()), (!trailers.is_empty()).then_some(trailers)))))
    }
    impl Service<http::Request<Body>> for Channel {
        type Response = http::Response<Body>;
        type Error = std::io::Error;
        type Future = std::future::Ready<Result<Self::Response, Self::Error>>;
        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> { Poll::Ready(Ok(())) }
        fn call(&mut self, r: http::Request<Body>) -> Self::Future { std::future::ready(asked(&self.0, r).map_err(|e| std::io::Error::other(e.to_string()))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::time::Duration;

    /// Whoever draws the page, as one test has them: what they were asked, in their order; how long was paused; and which
    /// of the work begun beside the rest is still on its way.
    #[derive(Default)]
    struct Draws { asked: RefCell<Vec<String>>, paused: Cell<f64>, begun: Cell<i32>, on_its_way: Cell<Option<i32>> }
    thread_local!(static DRAWS: Draws = Draws::default());
    fn note(what: String) { DRAWS.with(|d| d.asked.borrow_mut().push(what)) }
    fn asked() -> Vec<String> { DRAWS.with(|d| d.asked.take()) }

    /// (Tests run side by side, each on a thread of its own, with one host to them all.)
    struct OfThisTest;
    impl Host for OfThisTest {
        fn now(&self) -> f64 { DRAWS.with(|d| 1_790_000_000_000.0 + d.paused.get()) }
        fn pause(&self, ms: f64) { DRAWS.with(|d| d.paused.set(d.paused.get() + ms)) }
        fn begin(&self) -> i32 {
            let (n, not_yet) = DRAWS.with(|d| (d.begun.replace(d.begun.get() + 1), d.on_its_way.get()));
            note(format!("begin {n}"));
            if not_yet == Some(n) { -1 - n } else { n }
        }
        fn end(&self) { note("end".into()) }
        fn wait(&self, n: i32) { note(format!("wait {n}")) }
        /// It answers by the address asked for.
        fn ask(&self, said: Vec<u8>) -> Vec<u8> {
            let said = String::from_utf8(said).unwrap();
            let (head, body) = said.split_once('\n').unwrap();
            let head: serde_json::Value = serde_json::from_str(head).unwrap();
            note(format!("{} {} {} {body}", head["method"].as_str().unwrap(), head["url"].as_str().unwrap(), head["headers"]));
            let answer = |head: serde_json::Value, body: &[u8]| [head.to_string().as_bytes(), b"\n", body].concat();
            match head["url"].as_str().unwrap().rsplit('/').next().unwrap() {
                "json" => answer(serde_json::json!({ "status": 201, "headers": [["content-type", "application/json"], ["x-a", "1"], ["x-a", "2"]] }), br#"{"n":7}"#),
                "bytes" => answer(serde_json::json!({ "status": 200 }), &[0xff, 0xfe]),
                "nothing" => serde_json::json!({ "status": 204 }).to_string().into_bytes(),
                "odd" => answer(serde_json::json!({ "status": 200, "headers": [["not a name", "1"]] }), b""),
                "no-status" => answer(serde_json::json!({}), b""),
                "said" => answer(serde_json::json!({ "status": 200, "headers": [["content-type", "application/grpc"], ["x-trailer-grpc-status", "0"], ["x-trailer-grpc-message", "ok"]] }), b"\0\0\0\0\x01a"),
                "bad-trailer" => answer(serde_json::json!({ "status": 200, "headers": [["x-trailer-", "0"]] }), b""),
                "garbled" => b"what?".to_vec(),
                _ => answer(serde_json::json!({ "error": "nobody there" }), b""),
            }
        }
    }

    /// A request goes to whoever draws the page as a line of JSON and its body, and its answer comes back the same way. What
    /// cannot be sent, was not answered, or cannot be read is said.
    #[test]
    fn a_request_and_its_answer_go_through_whoever_draws_the_page() {
        on(&OfThisTest);
        let agent: net::Agent = trusted_here(net::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(5)))).build().into();
        let mut r = agent.post("https://a.example/json").header("x-key", "k").send(r#"{"a":1}"#).unwrap();
        assert_eq!((r.status().as_u16(), r.headers().get_all("x-a").iter().count(), r.body_mut().read_json::<serde_json::Value>().unwrap()), (201, 2, serde_json::json!({ "n": 7 })));
        for sent in [net::get("https://a.example/json").call(), agent.put("https://a.example/json").send_empty(), agent.delete("https://a.example/json").call()] { assert_eq!(sent.unwrap().body_mut().read_to_string().unwrap(), r#"{"n":7}"#) }
        assert_eq!(asked(), [r#"POST https://a.example/json [["x-key","k"]] {"a":1}"#, "GET https://a.example/json [] ", "PUT https://a.example/json [] ", "DELETE https://a.example/json [] "]);
        // (A header that is no text is left out.)
        agent.run(net::http::Request::get("https://a.example/json").header("x-raw", net::http::HeaderValue::from_bytes(b"\xfa").unwrap()).header("x-b", "2").body("").unwrap()).unwrap();
        assert_eq!(asked(), [r#"GET https://a.example/json [["x-b","2"]] "#]);

        // Its body in each way it is read: whole, as text, as JSON, up to a size.
        let got = |url: &str| agent.get(url).call().unwrap();
        assert_eq!((got("https://a.example/bytes").body_mut().read_to_vec().unwrap(), got("https://a.example/nothing").body_mut().read_to_vec().unwrap()), (vec![0xff, 0xfe], vec![]));
        assert!(got("https://a.example/bytes").body_mut().read_to_string().is_err() && got("https://a.example/bytes").body_mut().read_json::<serde_json::Value>().is_err());
        assert_eq!(got("https://a.example/bytes").body_mut().with_config().limit(2).read_to_vec().unwrap().len(), 2);
        assert_eq!(got("https://a.example/bytes").body_mut().with_config().limit(1).read_to_vec().unwrap_err().to_string(), "the answer is too long");
        let mut read = vec![];
        std::io::Read::read_to_end(&mut got("https://a.example/bytes").body_mut().with_config().reader(), &mut read).unwrap();
        assert_eq!((read, got("https://a.example/no-status").status().as_u16()), (vec![0xff, 0xfe], 500));

        // No address, a header that is none, nobody there, and an answer that is none or holds what no answer does.
        assert!(agent.get("not an address").call().is_err() && agent.get("https://a.example/json").header("x-key", "\n").call().is_err());
        assert_eq!(agent.get("https://a.example/away").call().err().unwrap().to_string(), "nobody there");
        assert!(agent.get("https://a.example/garbled").call().is_err() && agent.get("https://a.example/odd").call().is_err());
    }

    /// What goes on side by side is begun one after another, all of it before any is waited for; what is still on its way is
    /// not there yet: the page is drawn again once it is. Nothing goes on behind a page.
    #[test]
    fn what_goes_on_side_by_side_is_begun_at_once_and_waited_for() {
        on(&OfThisTest);
        DRAWS.with(|d| d.on_its_way.set(Some(1)));
        let (first, second) = thread::scope(|s| { let (a, b) = (s.spawn(|| 1), s.spawn(|| 2)); (a.join().ok(), b.join().ok()) });
        assert_eq!((first, second), (Some(1), None));
        assert_eq!(asked(), ["begin 0", "end", "begin 1", "wait 0", "wait 1", "wait 0", "wait 1"]);
        let behind = thread::spawn(|| panic!("not begun"));
        assert!(behind.is_finished() && behind.join().is_err());
        assert!(thread::Builder::new().spawn(|| panic!("not begun")).unwrap().join().is_err());
        let (says, said) = std::sync::mpsc::channel();
        aside(move || says.send(std::thread::current().id()).unwrap());
        assert_eq!(said.try_recv(), Ok(std::thread::current().id()));
        open("https://a.example/");
        assert!(typed_hidden("Key: ").is_err());
    }

    /// The time is whoever draws the page's, and so is each pause.
    #[test]
    fn the_time_is_theirs_who_draw_the_page() {
        on(&OfThisTest);
        let (began, at) = (time::Instant::now(), time::SystemTime::now());
        thread::sleep(Duration::from_millis(1500));
        thread::park();
        assert_eq!((began.elapsed(), time::Instant::now().duration_since(began), time::Instant::now() - began), (Duration::from_millis(2500), Duration::from_millis(2500), Duration::from_millis(2500)));
        assert_eq!((began + Duration::from_secs(2) - Duration::from_secs(2), began.duration_since(time::Instant::now())), (began, Duration::ZERO));
        assert_eq!(at.duration_since(time::UNIX_EPOCH).unwrap(), Duration::from_millis(1_790_000_000_000));
        assert!(at < time::SystemTime::now() && at.duration_since(time::SystemTime::now()).is_err());
    }

    /// A call of Modal's: its message, then its answer's, with what gRPC says after it.
    #[test]
    fn a_call_goes_the_same_way_and_what_comes_after_its_answer_is_told_apart() {
        use http_body::Body as _;
        use std::task::{Context, Poll, Waker};
        use tonic::body::Body;
        use tonic::codegen::{http, Service};
        /// A message that breaks off.
        struct Broken;
        impl http_body::Body for Broken {
            type Data = tonic::codegen::Bytes;
            type Error = std::io::Error;
            fn poll_frame(self: std::pin::Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> { Poll::Ready(Some(Err(std::io::Error::other("broke off")))) }
        }
        on(&OfThisTest);
        let mut cx = Context::from_waker(Waker::noop());
        let mut call = |at: &str, path: &str, body: Body| {
            let to = transport::Endpoint::from_shared(at).unwrap().tls_config(transport::ClientTlsConfig::new().with_webpki_roots()).unwrap().timeout(Duration::from_secs(5));
            let mut channel = futures::executor::block_on(to.connect()).unwrap();
            assert!(channel.poll_ready(&mut cx).is_ready());
            futures::executor::block_on(channel.call(http::Request::post(format!("http://ignored.example/{path}")).header("te", "trailers").body(body).unwrap()))
        };
        let (head, mut body) = call("https://api.modal.example", "said", Body::new("b".to_string())).unwrap().into_parts();
        assert_eq!(asked(), [r#"POST https://api.modal.example/said [["te","trailers"]] b"#]);
        assert_eq!((head.headers.len(), head.headers["content-type"].to_str().unwrap()), (1, "application/grpc"));
        let mut cx = Context::from_waker(Waker::noop());
        let mut next = || match std::pin::Pin::new(&mut body).poll_frame(&mut cx) { Poll::Ready(f) => f.map(Result::unwrap), Poll::Pending => panic!("all of it is here") };
        assert_eq!(next().unwrap().into_data().unwrap().as_ref(), b"\0\0\0\0\x01a");
        assert_eq!(next().unwrap().into_trailers().unwrap()["grpc-message"], "ok");
        assert!(next().is_none());
        // Nothing in it, and nothing after it.
        let (_, body) = call("https://api.modal.example", "nothing", Body::empty()).unwrap().into_parts();
        let mut body = body;
        assert!(matches!(std::pin::Pin::new(&mut body).poll_frame(&mut Context::from_waker(Waker::noop())), Poll::Ready(None)));
        for (at, path, body) in [("https://api.modal.example", "away", Body::empty()), ("https://api.modal.example", "said", Body::new(Broken)), ("not an address", "said", Body::empty()), ("https://api.modal.example", "bad-trailer", Body::empty())] { assert!(call(at, path, body).is_err(), "{at} {path}") }
    }
}
