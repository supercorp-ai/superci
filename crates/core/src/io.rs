//! What a control plane needs from its runtime (a Cloudflare Worker and Durable Object, an AWS Lambda, a test): HTTP out,
//! key-value storage, the time and a wake-up timer. The control plane's logic sees only these, so it runs unchanged on any of them.
use async_trait::async_trait;

pub type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Asked of one request only (a job's log): a redirect is given back as it is, not followed, so the caller goes
    /// on to another site without this request's credentials (and a link is answered with the link, not with what
    /// is there). Every runtime gives it back as it is.
    pub no_follow: bool,
}

impl Request {
    pub fn new(method: &str, url: &str) -> Self {
        Request { method: method.into(), url: url.into(), ..Default::default() }
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }
    pub fn without_following(mut self) -> Self {
        self.no_follow = true;
        self
    }
    /// The network whoever asks is in, by what passed the request on (`x-forwarded-for`): empty when nothing says so.
    /// (Written as one header or as several: what the last proxy wrote is at the end of them all.)
    pub fn network(&self) -> String { network(&self.headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("x-forwarded-for")).map(|(_, v)| v.as_str()).collect::<Vec<_>>().join(",")) }
}

/// The network of whoever asks, in what the proxies on the way wrote of it (`x-forwarded-for`: each adds at its end whom
/// it was asked by). The last address there that is not one of a private network: what stands before it is only what
/// whoever asked wrote themself. An IPv4 address, or an IPv6 network of the size one customer may have to themselves
/// (/48). Empty when there is none.
pub fn network(forwarded_for: &str) -> String {
    use std::net::{IpAddr, SocketAddr};
    let address = |s: &str| s.parse::<IpAddr>().ok().or_else(|| s.parse::<SocketAddr>().ok().map(|a| a.ip())).map(|a| a.to_canonical());
    match forwarded_for.rsplit(',').filter_map(|s| address(s.trim())).find(|a| !private(*a)) {
        Some(IpAddr::V6(a)) => { let s = a.segments(); format!("{:x}:{:x}:{:x}::/48", s[0], s[1], s[2]) }
        Some(a) => a.to_string(),
        None => String::new(),
    }
}

/// Whether an address is of this computer or a private network (a proxy's, a container's, a tailnet's): shared by all it
/// passes on.
pub fn private(a: std::net::IpAddr) -> bool {
    match a.to_canonical() {
        std::net::IpAddr::V4(a) => a.is_loopback() || a.is_private() || a.is_link_local() || a.is_unspecified() || (a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64),
        std::net::IpAddr::V6(a) => a.is_loopback() || a.is_unspecified() || a.is_unique_local() || a.is_unicast_link_local(),
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Response { status, headers: vec![("content-type".into(), content_type.into()), ("cache-control".into(), "no-store".into())], body: body.into() }
    }
    pub fn text(status: u16, body: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", body)
    }
    pub fn json(value: &serde_json::Value) -> Self {
        Self::new(200, "application/json", value.to_string())
    }
    pub fn redirect(location: &str) -> Self {
        let mut r = Self::new(303, "text/plain; charset=utf-8", "");
        r.headers.push(("location".into(), location.into()));
        r
    }
    pub fn with_status(mut self, status: u16) -> Self {
        self.status = status;
        self
    }
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

#[async_trait(?Send)]
pub trait Http {
    async fn send(&self, request: Request) -> Result<Response>;
}

/// State kept by a control plane, as records by key (`<kind>:<rest>`: `job:1717`, `rline:<token>:000001`). A store
/// keeps each kind apart where it can (a DynamoDB partition of its own), so one kind's traffic never slows another's;
/// a record can be given an end (`put_until`), after which the store removes it by itself (DynamoDB) or in `expire`
/// (the others). An end is only for tidying: what reads a record still weighs its times, as it is not gone at once.
#[async_trait(?Send)]
pub trait Store {
    async fn get(&self, key: &str) -> Result<Option<String>>;
    async fn put(&self, key: &str, value: String) -> Result<()>;
    /// Writes only when the key is new; whether it wrote. The one step that must be atomic where requests run in
    /// parallel (a job is claimed once, however many deliveries of its event arrive).
    async fn put_if_absent(&self, key: &str, value: String) -> Result<bool>;
    /// Writes only when the key holds `was` (nothing: when it is new); whether it wrote. Atomic where requests run
    /// in parallel and the runtime can make it so (a job's record is written only over what was read of it); the
    /// two steps one after the other where it cannot.
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> Result<bool> { swap_in_two_steps(self, key, was, value).await }
    async fn delete(&self, key: &str) -> Result<()>;
    /// Every record whose key begins with `prefix`, by key. The prefix names a kind (`job:`), or part of one.
    async fn list(&self, prefix: &str) -> Result<Vec<(String, String)>>;
    /// The same, kept until `until_ms` (ms since the epoch) and then removed.
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> Result<()> { let _ = until_ms; self.put(key, value).await }
    /// Several records written, each with its end (none: kept), in turn, or side by side where the store makes each
    /// write a call of its own (see Modal's). One not written: an error, whichever of the others were.
    async fn put_many(&self, records: Vec<(String, String, Option<u64>)>) -> Result<()> {
        for (key, value, until) in records {
            match until { Some(until) => self.put_until(&key, value, until).await?, None => self.put(&key, value).await? }
        }
        Ok(())
    }
    /// `swap`, with an end (none: kept).
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> Result<bool> { let _ = until_ms; self.swap(key, was, value).await }
    /// The last `n` records under `prefix`, by key, the last last (keys that sort by time: the newest).
    async fn list_last(&self, prefix: &str, n: usize) -> Result<Vec<(String, String)>> {
        let mut all = self.list(prefix).await?;
        all.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(all.split_off(all.len().saturating_sub(n)))
    }
    /// Several records at once, in the order asked (absent: none).
    async fn get_many(&self, keys: &[String]) -> Result<Vec<Option<String>>> {
        let mut out = Vec::with_capacity(keys.len());
        for k in keys { out.push(self.get(k).await?) }
        Ok(out)
    }
    /// Removes what has passed its end, where the store does not by itself; how many.
    async fn expire(&self, now_ms: u64) -> Result<usize> { let _ = now_ms; Ok(0) }
    /// Moves records kept in an earlier layout of this store into its own, at most `budget` of them; whether none
    /// is left (most stores have only the one layout).
    async fn migrate(&self, budget: usize) -> Result<bool> { let _ = budget; Ok(true) }
}

/// `Store::swap` as two steps, read then written, for a store that has no write over what was read (one request at a
/// time: a Durable Object's, a Modal Dict's).
pub async fn swap_in_two_steps<S: Store + ?Sized>(store: &S, key: &str, was: Option<&str>, value: String) -> Result<bool> {
    if store.get(key).await?.as_deref() != was { return Ok(false) }
    store.put(key, value).await.map(|_| true)
}

/// Ends for a store that has none of its own (a Durable Object's, a Modal Dict): each record given an end has it
/// beside it (`~e:<key>`), and a mark that sorts by it (`~x:<until>:<key>`) for `expire` to find the ones due. A record
/// written again keeps only its newest end (none, when written without one), so an older mark never removes it.
pub struct Ending<S>(pub S);

fn end_key(key: &str) -> String { format!("~e:{key}") }

/// A store lent: the same store.
#[async_trait(?Send)]
impl<T: Store + ?Sized> Store for &T {
    async fn get(&self, key: &str) -> Result<Option<String>> { (**self).get(key).await }
    async fn put(&self, key: &str, value: String) -> Result<()> { (**self).put(key, value).await }
    async fn put_if_absent(&self, key: &str, value: String) -> Result<bool> { (**self).put_if_absent(key, value).await }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> Result<bool> { (**self).swap(key, was, value).await }
    async fn delete(&self, key: &str) -> Result<()> { (**self).delete(key).await }
    async fn list(&self, prefix: &str) -> Result<Vec<(String, String)>> { (**self).list(prefix).await }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> Result<()> { (**self).put_until(key, value, until_ms).await }
    async fn put_many(&self, records: Vec<(String, String, Option<u64>)>) -> Result<()> { (**self).put_many(records).await }
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> Result<bool> { (**self).swap_until(key, was, value, until_ms).await }
    async fn list_last(&self, prefix: &str, n: usize) -> Result<Vec<(String, String)>> { (**self).list_last(prefix, n).await }
    async fn get_many(&self, keys: &[String]) -> Result<Vec<Option<String>>> { (**self).get_many(keys).await }
    async fn expire(&self, now_ms: u64) -> Result<usize> { (**self).expire(now_ms).await }
    async fn migrate(&self, budget: usize) -> Result<bool> { (**self).migrate(budget).await }
}

#[async_trait(?Send)]
impl<S: Store> Store for Ending<S> {
    async fn get(&self, key: &str) -> Result<Option<String>> { self.0.get(key).await }
    async fn put(&self, key: &str, value: String) -> Result<()> { self.0.put(key, value).await?; self.0.delete(&end_key(key)).await }
    async fn put_if_absent(&self, key: &str, value: String) -> Result<bool> {
        let made = self.0.put_if_absent(key, value).await?;
        if made { self.0.delete(&end_key(key)).await? }
        Ok(made)
    }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> Result<bool> { self.swap_until(key, was, value, None).await }
    async fn delete(&self, key: &str) -> Result<()> { self.0.delete(key).await?; self.0.delete(&end_key(key)).await }
    async fn list(&self, prefix: &str) -> Result<Vec<(String, String)>> { self.0.list(prefix).await }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> Result<()> {
        self.0.put(key, value).await?;
        self.0.put(&end_key(key), until_ms.to_string()).await?;
        self.0.put(&format!("~x:{until_ms:013}:{key}"), String::new()).await
    }
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> Result<bool> {
        if !self.0.swap(key, was, value).await? { return Ok(false) }
        match until_ms {
            Some(until) => { self.0.put(&end_key(key), until.to_string()).await?; self.0.put(&format!("~x:{until:013}:{key}"), String::new()).await? }
            None => self.0.delete(&end_key(key)).await?,
        }
        Ok(true)
    }
    async fn list_last(&self, prefix: &str, n: usize) -> Result<Vec<(String, String)>> { self.0.list_last(prefix, n).await }
    async fn get_many(&self, keys: &[String]) -> Result<Vec<Option<String>>> { self.0.get_many(keys).await }
    async fn expire(&self, now_ms: u64) -> Result<usize> {
        let mut gone = 0;
        for (mark, _) in self.0.list("~x:").await? {
            let Some((until, key)) = mark.strip_prefix("~x:").and_then(|r| r.split_once(':')) else { continue };
            let Ok(until) = until.parse::<u64>() else { continue };
            if until > now_ms { continue }
            // Only while this is still its end: written again since, it keeps its newer one.
            if self.0.get(&end_key(key)).await?.as_deref() == Some(until.to_string().as_str()) {
                self.0.delete(key).await?;
                self.0.delete(&end_key(key)).await?;
                gone += 1;
            }
            self.0.delete(&mark).await?;
        }
        Ok(gone)
    }
    async fn migrate(&self, budget: usize) -> Result<bool> { self.0.migrate(budget).await }
}

/// What a machine runs: GitHub's runner with a just-in-time configuration (exactly one job), or GitLab's runner with a
/// project runner's token (the next job with its tags), see `gitlab::RUNNER_SCRIPT`.
#[derive(Clone, Debug, PartialEq)]
pub enum Work {
    /// `check`: where its runner asks, before any of a job's steps, whether the job it was given may use its queue (a
    /// queue with rules: GitHub hands a runner any job with its label, see `plane::Allow`); None: any job may.
    GitHub { jit: String, check: Option<String> },
    GitLab { url: String, token: String },
    /// Gitea's runner for one job: `runner`, the file of its registration, and `check`, where the machine asks whether the
    /// job it took may run, before that reaches Docker (see `gitea::GATE`); none: any job with its label may.
    Gitea { runner: String, check: Option<String> },
    /// A runner that takes a job and fails it at once, before any of its steps: `why` is the line it prints (base64,
    /// so any text is safe on a command line), a GitHub `::error::` saying why SuperCI could not run it.
    Fail { jit: String, why: String },
    /// A job with an image of its own in a container (see `snapshots`): `order` is what its `superci-job` is told,
    /// `start` the script that fetches and starts that, `from` the kept disk its container starts from.
    Image { order: String, start: String, from: Option<String> },
}

impl Work {
    /// As machines are told it: `{"jit": …}` or `{"gitlab": {"url": …, "token": …}}`.
    pub fn json(&self) -> serde_json::Value {
        match self {
            Work::GitHub { jit, check: None } => serde_json::json!({ "jit": jit }),
            // (`check`: base64 of the hook script itself; an address that cannot be one fails the job rather than run it.)
            Work::GitHub { jit, check: Some(link) } => match crate::aws::check_hook(link) {
                Ok(script) => serde_json::json!({ "jit": jit, "check": script }),
                Err(e) => { use base64::Engine; serde_json::json!({ "jit": jit, "fail": base64::engine::general_purpose::STANDARD.encode(format!("::error title=SuperCI did not run this job::{e}")) }) }
            },
            Work::GitLab { url, token } => serde_json::json!({ "gitlab": { "url": url, "token": token } }),
            Work::Gitea { runner, check } => serde_json::json!({ "gitea": { "runner": runner, "check": check } }),
            Work::Fail { jit, why } => serde_json::json!({ "jit": jit, "fail": why }),
            Work::Image { order, start, from } => serde_json::json!({ "order": order, "start": start, "from": from }),
        }
    }
}

/// Containers the control plane's own runtime can start (a Cloudflare Worker with a container class): one per job.
#[async_trait(?Send)]
pub trait Containers {
    /// Starts a runner for `work` on a machine of `size`; its id.
    async fn start(&self, name: &str, work: &Work, max_minutes: u32, size: crate::spec::Size) -> Result<String>;
    /// The same, from an image of the control plane's own (`plane::RunnerImage`: its address, and the Modal Secret
    /// for a private registry). Only Modal's sandboxes start one (placement sends no such job elsewhere).
    async fn start_from(&self, _name: &str, _work: &Work, _max_minutes: u32, _size: crate::spec::Size, _image: &str, _secret: Option<&str>) -> Result<String> {
        Err("these containers start from no image of your own".into())
    }
    /// The same as a preemptible Modal Function (the `modal-functions` row, `plane::MODAL_FUNCTIONS`), from GitHub's runner image or an image of
    /// the control plane's own (its address and Modal Secret), told `notice`: the link it says it was preempted with.
    /// Only a Modal control plane's start one.
    async fn start_function(&self, _name: &str, _work: &Work, _max_minutes: u32, _size: crate::spec::Size, _image: Option<(&str, Option<&str>)>, _notice: &str) -> Result<String> {
        Err("these containers run no Modal Functions".into())
    }
    async fn stop(&self, id: &str) -> Result<()>;
    /// Has a container's whole disk kept (see `snapshots`): the kept disk's id and size, or None while it is still being
    /// kept (asked again then).
    async fn snapshot(&self, _id: &str) -> Result<Option<(String, u64)>> { Err("these containers' disks are not kept".into()) }
    /// `superci-job` for them, where the control plane has it with it.
    async fn program(&self) -> Option<Vec<u8>> { None }
}

pub trait Clock {
    fn now_ms(&self) -> u64;
}

/// Whether `at` is still before `until` (the moment a key, a kept answer or a wait lasts to): every such check says it
/// this one way, so each ends at the moment it says, not a moment after.
pub fn before(at: u64, until: u64) -> bool { at < until }

/// An HTTP answer that says what was asked was done (2xx); a redirect or an error is not.
pub fn done(status: u16) -> bool { (200..300).contains(&status) }

#[async_trait(?Send)]
pub trait Timer {
    /// Calls the control plane's `alarm` at the latest after `ms` (an earlier pending wake-up stays).
    async fn wake_in(&self, ms: u64) -> Result<()>;
    /// Whether a wake-up asked for is due while the sweep at hand is still going (a runtime runs one at a time: it would
    /// come after). It is then taken: the sweep at hand does what it was for. No where the runtime cannot tell, and
    /// where a sweep has no time left for more.
    async fn woken(&self) -> bool { false }
    /// Waits `ms` in place, the request being answered waiting with it, where the runtime can; at once where not.
    async fn pause(&self, _ms: u64) {}
    /// Holds an answer that says to wait (`x-superci-hold`: a runner asking for a message when there is none) `ms`
    /// before it goes: in place, unless the runtime holds it itself once the answer has left the control plane (one
    /// that answers one request at a time, so that the others are not held behind it).
    async fn hold(&self, ms: u64) { self.pause(ms).await }
    /// Leaves `what` to be done once the request at hand is answered: the runtime then gives it to the control
    /// plane's `later`. Whether it will; a runtime that cannot says no, and it is done before the answer.
    fn later(&self, _what: &str) -> bool { false }
}

/// Typed JSON values in a `Store`.
pub async fn get_json<T: serde::de::DeserializeOwned>(store: &dyn Store, key: &str) -> Result<Option<T>> {
    match store.get(key).await? {
        Some(v) => serde_json::from_str(&v).map(Some).map_err(|e| format!("{key}: {e}")),
        None => Ok(None),
    }
}

pub async fn put_json<T: serde::Serialize>(store: &dyn Store, key: &str, value: &T) -> Result<()> {
    store.put(key, json(value)).await
}

/// One of SuperCI's own records as JSON text: its fields are strings, numbers, lists and maps keyed by strings, which
/// serde_json always writes.
pub fn json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("SuperCI's records are always JSON")
}

/// A control plane on this computer, as tests serve one: an address taken as an https one in a debug build only.
#[cfg(debug_assertions)]
pub fn local_test_address(url: &str) -> bool { url.starts_with("http://127.0.0.1:") }
#[cfg(not(debug_assertions))]
pub fn local_test_address(_: &str) -> bool { false }

/// An outside address, or, in a debug build with `SUPERCI_STAND_IN=URL`, the stand-in's for it (`superci_testkit`'s,
/// as `URL/<the host>/<path>`): AWS, GitHub's API (and GitHub Enterprise Cloud's, `*.ghe.com`), what a sign-in with GitHub is asked by, people's pictures, where GitHub keeps logs, gitlab.com, gitea.com, Cloudflare's API, Daytona, E2B, Freestyle, Gaara and Modal's launchers (Modal's own API,
/// gRPC, is reached at the stand-in itself).
/// What tests run (the CLI, the dashboard, the AWS control plane's program) reaches no cloud.
pub fn stand_in(url: &str) -> String {
    #[cfg(debug_assertions)]
    if let Some(at) = std::env::var("SUPERCI_STAND_IN").ok().filter(|a| !a.is_empty()) { return stand_in_at(url, &at) }
    url.to_string()
}

/// An outside address as the stand-in at `at` has it, or as it is when the stand-in has nothing for its host (the
/// same in any build: what the CLI's live checks use offline, the stand-in given them rather than in the environment).
pub fn stand_in_at(url: &str, at: &str) -> String {
    match url.strip_prefix("https://").filter(|u| u.split('/').next().is_some_and(|h| h.ends_with(".amazonaws.com") || h.ends_with(".signin.aws.amazon.com") || h.ends_with(".blob.core.windows.net") || h == "api.github.com" || h.ends_with(".ghe.com") || h == "gitlab.com" || h == "gitea.com" || h == "api.cloudflare.com" || h == "dash.cloudflare.com" || h == "registry.cloudflare.com" || h == "ghcr.io" || h.ends_with(".workers.dev") || h.ends_with(".modal.run") || h == "app.daytona.io" || h.ends_with(".app.daytona.io") || h.ends_with(".e2b.app") || h == "api.freestyle.sh" || h == "api.blaxel.ai" || h == "app.gaara.sh" || h.ends_with(".bl.run") || h == "avatars.githubusercontent.com" || h == "secure.gravatar.com") || u.starts_with("github.com/login/oauth/")) {
        Some(rest) => format!("{}/{rest}", at.trim_end_matches('/')),
        None => url.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::{network, private, Request};

    #[test]
    fn whoever_asks_is_known_by_the_last_address_that_is_not_a_proxys() {
        for (said, is) in [
            ("203.0.113.9", "203.0.113.9"), (" 198.51.100.1 , 203.0.113.9 ", "203.0.113.9"), ("203.0.113.9, 10.1.2.3, 172.17.0.1, 192.168.1.1, 127.0.0.1", "203.0.113.9"),
            ("203.0.113.9:4711", "203.0.113.9"), ("::ffff:203.0.113.9", "203.0.113.9"), ("203.0.113.9, 100.64.0.1, 169.254.1.1, 0.0.0.0", "203.0.113.9"),
            ("2001:db8:1:2::3", "2001:db8:1::/48"), ("[2001:db8:1:ffff::3]:443", "2001:db8:1::/48"), ("2001:db8:2::1, fd00::1, fe80::1, ::1, ::", "2001:db8:2::/48"),
            ("203.0.113.9, unknown", "203.0.113.9"), ("", ""), ("unknown", ""), ("10.0.0.1", ""),
        ] { assert_eq!(network(said), is, "{said}") }
        assert_eq!(Request::new("POST", "https://plane.dev/join").network(), "");
        assert_eq!(Request::new("POST", "https://plane.dev/join").with_header("X-Forwarded-For", "203.0.113.9").network(), "203.0.113.9");
        assert_eq!(Request::new("POST", "https://plane.dev/join").with_header("x-forwarded-for", "198.51.100.1").with_header("x-forwarded-for", "203.0.113.9").network(), "203.0.113.9");
        for (a, is) in [("100.63.255.255", false), ("100.64.0.0", true), ("100.127.255.255", true), ("100.128.0.0", false), ("101.64.0.0", false), ("::ffff:10.0.0.1", true)] { assert_eq!(private(a.parse().unwrap()), is, "{a}") }
    }
}
