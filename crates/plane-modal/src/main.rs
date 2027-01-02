//! A SuperCI control plane on Modal. Modal runs Python: a small web endpoint (plane.py, deployed by the dashboard)
//! starts this program once per container and hands it each request, one JSON line on stdin; this answers on stdout.
//! What only Modal's Python client can do, this asks for on stdout and waits for the answer on stdin: the state (a
//! Modal Dict), wake-ups (a schedule calls the sweep), and the jobs' sandboxes (started by the control plane itself).
//! Settings and secrets (the GitHub App, dashboard keys, …) come with each message, from a second Dict the dashboard
//! writes. Requests are handled one at a time, like a Durable Object.
use std::cell::RefCell;
use std::io::{BufRead, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures::channel::oneshot;
use futures::executor::block_on;
use serde_json::{json, Value};

use superci_core::io::{self, Clock, Containers, Http, Request, Response, Store, Timer, Work};
use superci_core::plane::{Cache, Config, ControlPlane};
use superci_core::spec::Size;

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// The questions plane.py has not answered yet, by their numbers. None: it went away.
type Asked = std::sync::Arc<std::sync::Mutex<Option<std::collections::HashMap<u64, oneshot::Sender<Value>>>>>;

/// The line protocol with plane.py: a question out, its answer in, by the question's number (`n`), so that what is done
/// side by side asks side by side; and what was left for after an answer (see `Timer::later`), given to plane.py with
/// the answer.
struct Bridge { messages: std::sync::mpsc::Receiver<Value>, asked: Asked, count: std::cell::Cell<u64>, output: RefCell<std::io::Stdout>, later: RefCell<Vec<String>> }

impl Bridge {
    fn new() -> Bridge {
        let (message, messages) = std::sync::mpsc::channel();
        let asked = Asked::new(std::sync::Mutex::new(Some(Default::default())));
        let waiting = asked.clone();
        // Reads what plane.py says: an answer to who asked, a message to `main`.
        std::thread::spawn(move || {
            for v in std::io::stdin().lock().lines().map_while(|l| serde_json::from_str::<Value>(&l.ok()?).ok()) {
                // (An answer nobody waits for any more is no message.)
                match v["n"].as_u64() {
                    Some(n) => { let _ = waiting.lock().expect("the questions").as_mut().and_then(|w| w.remove(&n)).map(|who| who.send(v)); }
                    None => { let _ = message.send(v); }
                }
            }
            waiting.lock().expect("the questions").take();
        });
        Bridge { messages, asked, count: Default::default(), output: RefCell::new(std::io::stdout()), later: RefCell::new(vec![]) }
    }
    /// What was left for after the answer, taken.
    fn left(&self) -> Vec<String> { std::mem::take(&mut *self.later.borrow_mut()) }
    fn send(&self, v: &Value) {
        let mut out = self.output.borrow_mut();
        let _ = writeln!(out, "{v}");
        let _ = out.flush();
    }
    /// Asks plane.py for something only Modal's client can do.
    async fn ask(&self, mut q: Value) -> io::Result<Value> {
        let n = self.count.replace(self.count.get() + 1);
        (q["type"], q["n"]) = ("ask".into(), n.into());
        let (answer, answered) = oneshot::channel();
        let _ = self.asked.lock().expect("the questions").as_mut().map(|asked| asked.insert(n, answer));
        self.send(&q);
        let a = answered.await.map_err(|_| "plane.py went away")?;
        match a["error"].as_str() { Some(e) => Err(e.to_string()), None => Ok(a) }
    }
}

#[async_trait(?Send)]
impl Store for Bridge {
    async fn get(&self, key: &str) -> io::Result<Option<String>> { Ok(self.ask(json!({ "op": "get", "key": key })).await?["value"].as_str().map(str::to_string)) }
    // Ends kept by plane.py beside each record, as `io::Ending` keeps them (the same records), each write with its end
    // one question: plane.py makes the Dict's calls side by side, where `Ending` asked for each in turn.
    async fn put(&self, key: &str, value: String) -> io::Result<()> { self.ask(json!({ "op": "put", "key": key, "value": value })).await.map(|_| ()) }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> io::Result<()> {
        self.ask(json!({ "op": "put", "key": key, "value": value, "until": until_ms })).await.map(|_| ())
    }
    async fn put_many(&self, records: Vec<(String, String, Option<u64>)>) -> io::Result<()> { self.ask(json!({ "op": "put_many", "records": records })).await.map(|_| ()) }
    async fn put_if_absent(&self, key: &str, value: String) -> io::Result<bool> {
        Ok(self.ask(json!({ "op": "put_if_absent", "key": key, "value": value })).await?["created"] == true)
    }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> io::Result<bool> { self.swap_until(key, was, value, None).await }
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> io::Result<bool> {
        Ok(self.ask(json!({ "op": "swap", "key": key, "was": was, "value": value, "until": until_ms })).await?["swapped"] == true)
    }
    async fn delete(&self, key: &str) -> io::Result<()> { self.ask(json!({ "op": "delete", "key": key })).await.map(|_| ()) }
    async fn expire(&self, now_ms: u64) -> io::Result<usize> { Ok(self.ask(json!({ "op": "expire", "now_ms": now_ms })).await?["gone"].as_u64().unwrap_or(0) as usize) }
    /// A hundred at a time, read side by side by plane.py: one by one, each is a call to Modal's API, and the status a
    /// page shows asks for some 150 (over ten seconds).
    async fn get_many(&self, keys: &[String]) -> io::Result<Vec<Option<String>>> {
        let mut out = Vec::with_capacity(keys.len());
        for chunk in keys.chunks(100) {
            let a = self.ask(json!({ "op": "get_many", "keys": chunk })).await?;
            let values = a["values"].as_array().filter(|v| v.len() == chunk.len()).ok_or("plane.py did not say each record asked for")?;
            out.extend(values.iter().map(|v| v.as_str().map(str::to_string)));
        }
        Ok(out)
    }
    /// What the old one Dict still holds, moved into each kind's (see `modal_plane.py`).
    async fn migrate(&self, budget: usize) -> io::Result<bool> { Ok(self.ask(json!({ "op": "migrate", "budget": budget })).await?["done"] == true) }
    async fn list(&self, prefix: &str) -> io::Result<Vec<(String, String)>> {
        let a = self.ask(json!({ "op": "list", "prefix": prefix })).await?;
        Ok(a["items"].as_array().into_iter().flatten().filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string()))).collect())
    }
}

#[async_trait(?Send)]
impl Timer for Bridge {
    /// The schedule calls the sweep every minute; plane.py runs it only when one is due.
    async fn wake_in(&self, ms: u64) -> io::Result<()> { self.ask(json!({ "op": "wake", "at_ms": now_ms() + ms })).await.map(|_| ()) }
    async fn woken(&self) -> bool { self.ask(json!({ "op": "woken" })).await.is_ok_and(|a| a["woken"] == true) }
    /// On a thread of its own: what is done beside it goes on (a sweep starts some jobs side by side).
    async fn pause(&self, ms: u64) {
        let (done, waited) = oneshot::channel();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(ms)); done.send(()) });
        waited.await.expect("a wait ends")
    }
    /// plane.py holds the answer itself, once it has let go of the program: the program answers one request at a time,
    /// and a runner asking for its messages would hold every other request behind it (its job's end too).
    async fn hold(&self, _ms: u64) {}
    /// plane.py answers first and hands it back after (`later`): GitHub and GitLab wait ten seconds for an event's
    /// answer, and each of the control plane's reads and writes is a call to Modal's API.
    fn later(&self, what: &str) -> bool { self.later.borrow_mut().push(what.to_string()); true }
}

/// The jobs' sandboxes, started by plane.py with Modal's client (no token needed inside Modal).
struct Sandboxes<'a>(&'a Bridge);

impl Sandboxes<'_> {
    /// One, from GitHub's runner image or an image of the control plane's own (`image`, with the Modal Secret for its
    /// registry).
    /// As a preemptible Modal Function in place of a sandbox when `notice` is given: the link it says a preemption with.
    async fn sandbox(&self, name: &str, work: &Work, max_minutes: u32, size: Size, image: Option<&str>, secret: Option<&str>, notice: Option<&str>) -> io::Result<String> {
        // Placement keeps GitLab jobs (Docker) away from Modal's sandboxes.
        if matches!(work, Work::GitLab { .. } | Work::Gitea { .. }) { return Err(format!("Modal runs no Docker for {} jobs", if matches!(work, Work::GitLab { .. }) { "GitLab" } else { "Gitea" })) }
        // (As every machine is told it: the runner's configuration, and why it fails or the hook that checks its job.)
        let told = work.json();
        let mut q = json!({ "op": "sandbox_start", "name": name, "jit": told["jit"], "fail": told["fail"], "check": told["check"], "max_minutes": max_minutes, "cpu": size.cpu, "cores": superci_core::plane::modal_cores(if notice.is_some() { "functions" } else { "sandbox" }, size.cpu, now_ms()), "ram_gb": size.ram_gb, "disk_gb": size.disk_gb, "gpu": size.gpu.map(str::to_uppercase), "image": image, "image_secret": secret });
        if let Work::Image { order, start, from } = work { (q["order"], q["start"], q["from"]) = (order.as_str().into(), start.as_str().into(), json!(from)) }
        if let Some(n) = notice { q["function"] = true.into(); q["notice"] = n.into() }
        // (This program answers one request at a time: an image being fetched is asked for again, not waited for.)
        q["waits"] = 3.into();
        let a = self.0.ask(q).await?;
        if a["fetching"] == true { return Err(format!("{}Modal", superci_core::plane::FETCHING)) }
        a["id"].as_str().map(str::to_string).ok_or_else(|| "no sandbox id".to_string())
    }
}

#[async_trait(?Send)]
impl Containers for Sandboxes<'_> {
    async fn start(&self, name: &str, work: &Work, max_minutes: u32, size: Size) -> io::Result<String> { self.sandbox(name, work, max_minutes, size, None, None, None).await }
    async fn start_from(&self, name: &str, work: &Work, max_minutes: u32, size: Size, image: &str, secret: Option<&str>) -> io::Result<String> { self.sandbox(name, work, max_minutes, size, Some(image), secret, None).await }
    async fn start_function(&self, name: &str, work: &Work, max_minutes: u32, size: Size, image: Option<(&str, Option<&str>)>, notice: &str) -> io::Result<String> {
        self.sandbox(name, work, max_minutes, size, image.map(|i| i.0), image.and_then(|i| i.1), Some(notice)).await
    }
    async fn stop(&self, id: &str) -> io::Result<()> { self.0.ask(json!({ "op": "sandbox_stop", "id": id })).await.map(|_| ()) }
    async fn snapshot(&self, id: &str) -> io::Result<Option<(String, u64)>> { Ok(self.0.ask(json!({ "op": "sandbox_snapshot", "id": id })).await?["id"].as_str().map(|s| (s.to_string(), 0))) }
    async fn program(&self) -> Option<Vec<u8>> { STANDARD.decode(self.0.ask(json!({ "op": "job_program" })).await.ok()?["program"].as_str()?).ok() }
}

/// The client: one that follows redirects, and one that gives them back as they are (asked of a request for where
/// GitHub keeps a log: the link is the answer, not what is there).
struct Blocking(ureq::Agent, ureq::Agent);

#[async_trait(?Send)]
impl Http for Blocking {
    /// On a thread of its own, so that requests asked for side by side are made so.
    async fn send(&self, r: Request) -> io::Result<Response> {
        let agent = if r.no_follow { &self.1 } else { &self.0 }.clone();
        let (done, answer) = oneshot::channel();
        std::thread::spawn(move || done.send(sent(&agent, &r)));
        answer.await.expect("a request's thread answers")
    }
}

/// A request's answer.
fn sent(agent: &ureq::Agent, r: &Request) -> io::Result<Response> {
    // (In a test, the clouds' stand-in: see `io::stand_in`.)
    let url = io::stand_in(&r.url);
    let builder = r.headers.iter().fold(ureq::http::Request::builder().method(r.method.as_str()).uri(url.as_str()), |b, (k, v)| b.header(k.as_str(), v.as_str()));
    let request = builder.body(r.body.clone()).map_err(|e| e.to_string())?;
    let mut response = agent.run(request).map_err(|e| format!("{} {}: {e}", r.method, r.url))?;
    let headers = response.headers().iter().filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string()))).collect();
    Ok(Response { status: response.status().as_u16(), headers, body: response.body_mut().read_to_vec().map_err(|e| e.to_string())? })
}

struct SystemClock;
impl Clock for SystemClock { fn now_ms(&self) -> u64 { now_ms() } }

/// The control plane's settings: its id and label (from the deploy), the rest from the dashboard's Dict.
fn config(secrets: &Value) -> Config {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let mut c = Config::new(var("PLANE_ID").unwrap_or_default());
    if let Some(v) = var("LABEL") { c.label = v.to_ascii_lowercase() }
    c.own_cloud = "modal".into();
    c.containers = secrets["CONTAINERS"].as_str() == Some("on");
    let all: Vec<(String, String)> = secrets.as_object().into_iter().flatten().filter_map(|(n, v)| Some((n.clone(), v.as_str()?.to_string()))).collect();
    c.read_settings(&all);
    c
}

fn main() {
    let bridge = Bridge::new();
    let agent = |redirects: u32| ureq::Agent::config_builder().http_status_as_error(false).max_redirects(redirects).timeout_global(Some(Duration::from_secs(25))).max_idle_connections(64).max_idle_connections_per_host(16).build().into();
    let http = Blocking(agent(10), agent(0));
    let cache = Cache::default();
    while let Ok(msg) = bridge.messages.recv() {
        let config = config(&msg["secrets"]);
        let sandboxes = Sandboxes(&bridge);
        let store = &bridge;
        let plane = ControlPlane { store: &store, http: &http, clock: &SystemClock, timer: &bridge, config: &config, cache: &cache, containers: Some(&sandboxes) };
        // A sweep (nobody waits for its answer), or what was left for after an answer (one done may leave another):
        // each in its turn, until none is left.
        if msg["kind"] == "alarm" || msg["kind"] == "later" {
            let mut r = if msg["kind"] == "alarm" { block_on(plane.alarm()) } else { Ok(()) };
            if let Err(e) = &r { eprintln!("superci: {e}") }
            let url = msg["url"].as_str().unwrap_or_default();
            let mut left: Vec<String> = msg["what"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(str::to_string)).collect();
            while !left.is_empty() {
                let what = left.remove(0);
                if let Err(e) = block_on(plane.later(url, &what)) { eprintln!("superci: {what}: {e}"); r = Err(e) }
                left.extend(bridge.left());
            }
            bridge.send(&json!({ "type": "done", "error": r.err() }));
            continue;
        }
        let mut r = Request::new(msg["method"].as_str().unwrap_or("GET"), msg["url"].as_str().unwrap_or("/")).with_body(STANDARD.decode(msg["body"].as_str().unwrap_or_default()).unwrap_or_default());
        for (k, v) in msg["headers"].as_object().into_iter().flatten() { if let Some(v) = v.as_str() { r.headers.push((k.to_ascii_lowercase(), v.to_string())) } }
        let response = block_on(plane.handle(r));
        let headers: serde_json::Map<String, Value> = response.headers.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
        bridge.send(&json!({ "type": "response", "status": response.status, "headers": headers, "body": STANDARD.encode(&response.body), "later": bridge.left() }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A job of GitLab's or Gitea's is never placed on Modal (it needs Docker), and were one given, nothing is asked of plane.py.
    #[test]
    fn a_job_that_needs_docker_is_refused_a_sandbox() {
        for (work, whose) in [(Work::GitLab { url: "https://gitlab.com".into(), token: "glrt-x".into() }, "GitLab"), (Work::Gitea { runner: "{}".into(), check: None }, "Gitea")] {
            let bridge = Bridge::new();
            let said = block_on(Sandboxes(&bridge).start("superci-1", &work, 10, Size { cpu: 2, ram_gb: 8, disk_gb: 14, gpu: None }));
            assert_eq!(said, Err(format!("Modal runs no Docker for {whose} jobs")));
        }
    }
}
