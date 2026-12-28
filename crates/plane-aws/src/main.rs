//! A SuperCI control plane on AWS Lambda (provided.al2023, arm64): GitHub's webhooks arrive through the function's
//! URL; state is one DynamoDB table; secrets (the GitHub App, launchers, dashboard keys) are SecureString parameters
//! under /superci/<id>/ in SSM Parameter Store, written by the dashboard; a schedule calls the sweep every minute,
//! and the function calls itself for a sweep sooner than that (see `Scheduled`). Machines in this account are
//! started with the function's own role, so AWS needs no OpenID Connect here.
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures::executor::block_on;
use serde_json::{json, Value};

use superci_core::aws::{self, Credentials};
use superci_core::io::{self, Clock, Http, Request, Response, Store, Timer};
use superci_core::plane::{Cache, Config, ControlPlane};

mod convert;

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// How long an answer that says to wait is held here at most (see `Timer::hold`).
const HELD_MS: u64 = 8_000;

/// How many of the things one answer left for after it are done at once (see `main`).
const LEFT_AT_ONCE: usize = 4;

/// (Connections kept for the requests made side by side: each new one is a handshake.)
fn agent(redirects: u32) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).max_redirects(redirects).timeout_global(Some(Duration::from_secs(25))).max_idle_connections(64).max_idle_connections_per_host(16).build().into()
}

/// The client: one that follows redirects, and one that gives them back as they are (asked of a request for where
/// GitHub keeps a log: the link is the answer, not what is there).
struct Blocking(ureq::Agent, ureq::Agent);

#[async_trait(?Send)]
impl Http for Blocking {
    /// On a thread of its own, so that requests asked for side by side are made so.
    async fn send(&self, r: Request) -> io::Result<Response> {
        let agent = if r.no_follow { &self.1 } else { &self.0 }.clone();
        let (done, answer) = futures::channel::oneshot::channel();
        std::thread::spawn(move || done.send(sent(&agent, &r)));
        answer.await.expect("a request's thread answers")
    }
}

/// A request's answer.
fn sent(agent: &ureq::Agent, r: &Request) -> io::Result<Response> {
    // (In a test, the clouds' stand-in: see `io::stand_in`.)
    let url = io::stand_in(&r.url);
    let mut builder = ureq::http::Request::builder().method(r.method.as_str()).uri(url.as_str());
    for (k, v) in &r.headers { if url == r.url || !k.eq_ignore_ascii_case("host") { builder = builder.header(k.as_str(), v.as_str()) } }
    let request = builder.body(r.body.clone()).map_err(|e| e.to_string())?;
    let mut response = agent.run(request).map_err(|e| format!("{} {}: {e}", r.method, r.url))?;
    let headers = response.headers().iter().filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string()))).collect();
    Ok(Response { status: response.status().as_u16(), headers, body: response.body_mut().read_to_vec().map_err(|e| e.to_string())? })
}

/// The function's own credentials (from its role, in the environment).
fn own_credentials() -> Credentials {
    let var = |n: &str| std::env::var(n).unwrap_or_default();
    Credentials { access_key_id: var("AWS_ACCESS_KEY_ID"), secret_access_key: var("AWS_SECRET_ACCESS_KEY"), session_token: std::env::var("AWS_SESSION_TOKEN").ok(), expires_at_ms: u64::MAX }
}

/// What DynamoDB says when a call may be made again: too much at once, or a passing fault of its own.
const AGAIN: [&str; 6] = ["ThrottlingException", "ProvisionedThroughputExceededException", "RequestLimitExceeded", "InternalServerError", "ServiceUnavailable", "HTTP 5"];

/// State in one DynamoDB table: each kind of record in a partition of its own (`p`: the key up to its first colon,
/// `live` for `live:1717`; a job in one of `JOB_SHARDS`, see `part`), the key itself as the sort key (`k`), the record
/// as text (`v`), and its end in seconds (`x`, the table's time to live) when it has one. Before 0.19.0 every record
/// was in the one partition `s`, and before 0.21.1 every job in the one partition `job`: until those are moved
/// (`migrate`, a little at each sweep; then `layout` says so), what is not found in its own is looked for there too.
struct Dynamo<'a> { http: &'a dyn Http, table: String, region: String,
    /// Whether records may still be in `s`, and jobs in `job` (asked once per request).
    old: std::cell::Cell<Option<(bool, bool)>> }

/// How many partitions jobs are kept in. DynamoDB reads one partition at most 3,000 times a second, and each webhook
/// and sweep reads every live job: in one partition, many jobs at once were throttled. Changed, jobs are not found.
const JOB_SHARDS: u64 = 16;

/// Whether a key (or a prefix) is a job's, kept in a shard.
fn sharded(key: &str) -> bool { key.starts_with("job:") }

/// The partition a key is kept in: its kind, and for a job its shard (`job.0` to `job.15`, by FNV-1a of the key, a
/// hash that never changes, unlike Rust's own).
fn part(key: &str) -> String {
    if !sharded(key) { return key.split(':').next().unwrap_or(key).to_string() }
    format!("job.{}", key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)) % JOB_SHARDS)
}

/// Where the layout is said to be this one: `kinds` (by 0.19.0 to 0.21.0) once nothing is left in `s`, `kinds shards`
/// once nothing is left in `job` either (an earlier SuperCI takes anything but `kinds` for records in `s`, which costs
/// it only reads).
const LAYOUT: &str = "layout";

impl Dynamo<'_> {
    /// One call, asked again when DynamoDB says to (throttled, or a passing error of its own), as AWS's own SDKs do:
    /// up to ten times, each wait twice the last at most (from 50 ms to 5 s), a random part of it.
    async fn call(&self, op: &str, body: Value) -> io::Result<Value> {
        let (mut most_ms, mut tries) = (50u64, 0);
        loop {
            tries += 1;
            if tries == 10 { break }
            match aws::json_call(self.http, "POST", &format!("https://dynamodb.{}.amazonaws.com/", self.region), &self.region, "dynamodb", Some(&format!("DynamoDB_20120810.{op}")),
                "application/x-amz-json-1.0", Some(&body), &own_credentials(), now_ms()).await {
                Err(e) if AGAIN.iter().any(|kind| e.starts_with(kind)) => {
                    let r = superci_core::crypto::random_bytes(2);
                    std::thread::sleep(std::time::Duration::from_millis(u16::from_le_bytes([r[0], r[1]]) as u64 % most_ms + 1));
                    most_ms = (most_ms * 2).min(5000);
                }
                done => return done,
            }
        }
        aws::json_call(self.http, "POST", &format!("https://dynamodb.{}.amazonaws.com/", self.region), &self.region, "dynamodb", Some(&format!("DynamoDB_20120810.{op}")),
            "application/x-amz-json-1.0", Some(&body), &own_credentials(), now_ms()).await
    }
    fn key(&self, k: &str) -> Value { json!({ "p": { "S": part(k) }, "k": { "S": k } }) }
    fn old_key(&self, p: &str, k: &str) -> Value { json!({ "p": { "S": p }, "k": { "S": k } }) }
    fn item(&self, k: &str, value: String, until_ms: Option<u64>) -> Value {
        let mut item = json!({ "p": { "S": part(k) }, "k": { "S": k }, "v": { "S": value } });
        if let Some(until) = until_ms { item["x"] = json!({ "N": (until / 1000).to_string() }) }
        item
    }
    /// The old partitions a key's (or a prefix's) records may still be in, the newer first.
    async fn old(&self, key: &str) -> io::Result<Vec<&'static str>> {
        let (s, job) = match self.old.get() { Some(old) => old, None => {
            let v = self.call("GetItem", json!({ "TableName": self.table, "Key": self.key(LAYOUT), "ConsistentRead": true })).await?;
            let said = v["Item"]["v"]["S"].as_str();
            let old = (!matches!(said, Some("kinds" | "kinds shards")), said != Some("kinds shards"));
            self.old.set(Some(old));
            old
        } };
        Ok([(job && sharded(key), "job"), (s, "s")].into_iter().filter(|(may, _)| *may).map(|(_, p)| p).collect())
    }
    /// A record still in an old partition: which, and its value.
    async fn get_old(&self, key: &str) -> io::Result<Option<(&'static str, String)>> {
        let parts = self.old(key).await?;
        self.get_old_in(&parts, key).await
    }
    /// The same, in these old partitions.
    async fn get_old_in(&self, parts: &[&'static str], key: &str) -> io::Result<Option<(&'static str, String)>> {
        for &p in parts {
            let v = self.call("GetItem", json!({ "TableName": self.table, "Key": self.old_key(p, key), "ConsistentRead": true })).await?;
            if let Some(found) = v["Item"]["v"]["S"].as_str() { return Ok(Some((p, found.to_string()))) }
        }
        Ok(None)
    }
    /// The same, then the key's own partition read again while records may still be moved: a record moved between
    /// the two reads is there, and is newer than one still in an older partition.
    async fn get_old_or_moved(&self, key: &str) -> io::Result<Option<String>> {
        let parts = self.old(key).await?;
        if parts.is_empty() { return Ok(None) }
        let old = self.get_old_in(&parts, key).await?.map(|(_, v)| v);
        let v = self.call("GetItem", json!({ "TableName": self.table, "Key": self.key(key), "ConsistentRead": true })).await?;
        Ok(v["Item"]["v"]["S"].as_str().map(str::to_string).or(old))
    }
    async fn query(&self, partition: &str, prefix: &str, last: Option<usize>) -> io::Result<Vec<(String, String)>> {
        let (mut out, mut start) = (vec![], Value::Null);
        loop {
            let mut q = json!({ "TableName": self.table, "KeyConditionExpression": "p = :p AND begins_with(k, :k)", "ExpressionAttributeValues": { ":p": { "S": partition }, ":k": { "S": prefix } }, "ConsistentRead": true });
            if let Some(n) = last { q["ScanIndexForward"] = false.into(); q["Limit"] = (n - out.len()).into() }
            if !start.is_null() { q["ExclusiveStartKey"] = start }
            let v = self.call("Query", q).await?;
            for item in v["Items"].as_array().into_iter().flatten() {
                if let (Some(k), Some(val)) = (item["k"]["S"].as_str(), item["v"]["S"].as_str()) { out.push((k.to_string(), val.to_string())) }
            }
            start = v["LastEvaluatedKey"].clone();
            if start.is_null() || last.is_some_and(|n| out.len() >= n) { break }
        }
        if last.is_some() { out.reverse() }
        Ok(out)
    }
    /// A conditional write: whether it was made.
    async fn put_when(&self, put: Value) -> io::Result<bool> {
        match self.call("PutItem", put).await { Ok(_) => Ok(true), Err(e) if e.starts_with("ConditionalCheckFailedException") => Ok(false), Err(e) => Err(e) }
    }
}

#[async_trait(?Send)]
impl Store for Dynamo<'_> {
    async fn get(&self, key: &str) -> io::Result<Option<String>> {
        let v = self.call("GetItem", json!({ "TableName": self.table, "Key": self.key(key), "ConsistentRead": true })).await?;
        match v["Item"]["v"]["S"].as_str() { Some(s) => Ok(Some(s.to_string())), None => self.get_old_or_moved(key).await }
    }
    async fn put(&self, key: &str, value: String) -> io::Result<()> {
        self.call("PutItem", json!({ "TableName": self.table, "Item": self.item(key, value, None) })).await.map(|_| ())
    }
    /// Requests run in parallel here: DynamoDB's condition makes the claim atomic.
    async fn put_if_absent(&self, key: &str, value: String) -> io::Result<bool> {
        if self.get_old(key).await?.is_some() { return Ok(false) }
        self.put_when(json!({ "TableName": self.table, "Item": self.item(key, value, None), "ConditionExpression": "attribute_not_exists(k)" })).await
    }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> io::Result<bool> { self.swap_until(key, was, value, None).await }
    async fn delete(&self, key: &str) -> io::Result<()> {
        self.call("DeleteItem", json!({ "TableName": self.table, "Key": self.key(key) })).await?;
        for p in self.old(key).await? { self.call("DeleteItem", json!({ "TableName": self.table, "Key": self.old_key(p, key) })).await?; }
        Ok(())
    }
    /// A job's records are read from every shard, in the key's order as one partition gives them. The old partitions
    /// are read first, the older first, so a record moved meanwhile is found where it went, and the newer copy wins.
    async fn list(&self, prefix: &str) -> io::Result<Vec<(String, String)>> {
        let mut out = std::collections::BTreeMap::new();
        for p in self.old(prefix).await?.into_iter().rev() { out.extend(self.query(p, prefix, None).await?) }
        // (A job's in each shard; another kind's in its own partition.)
        for s in 0..if sharded(prefix) { JOB_SHARDS } else { 0 } { out.extend(self.query(&format!("job.{s}"), prefix, None).await?) }
        if !sharded(prefix) { out.extend(self.query(&part(prefix), prefix, None).await?) }
        Ok(out.into_iter().collect())
    }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> io::Result<()> {
        self.call("PutItem", json!({ "TableName": self.table, "Item": self.item(key, value, Some(until_ms)) })).await.map(|_| ())
    }
    /// The same for a write over what was read: only while the value is still that one. (A record still in an old
    /// partition is written in its own, only while that one is not there yet.)
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> io::Result<bool> {
        let mut put = json!({ "TableName": self.table, "Item": self.item(key, value, until_ms) });
        let in_old = match was { Some(was) if !self.old(key).await?.is_empty() => {
            let here = self.call("GetItem", json!({ "TableName": self.table, "Key": self.key(key), "ConsistentRead": true })).await?;
            if here["Item"].is_null() { self.get_old(key).await?.filter(|(_, v)| v == was).map(|(p, _)| p) } else { None }
        } _ => None };
        match was {
            Some(was) if in_old.is_none() => { put["ConditionExpression"] = "v = :was".into(); put["ExpressionAttributeValues"] = json!({ ":was": { "S": was } }) }
            _ => put["ConditionExpression"] = "attribute_not_exists(k)".into(),
        }
        let made = self.put_when(put).await?;
        if let (true, Some(p)) = (made, in_old) { self.call("DeleteItem", json!({ "TableName": self.table, "Key": self.old_key(p, key) })).await?; }
        Ok(made)
    }
    /// (Jobs, in shards, are never asked for this way: they are read whole.)
    async fn list_last(&self, prefix: &str, n: usize) -> io::Result<Vec<(String, String)>> {
        if n == 0 { return Ok(vec![]) }
        if sharded(prefix) || !self.old(prefix).await?.is_empty() {
            let mut all = self.list(prefix).await?;
            return Ok(all.split_off(all.len().saturating_sub(n)))
        }
        self.query(&part(prefix), prefix, Some(n)).await
    }
    /// A hundred at a time (DynamoDB's most), asked again for what it leaves for later (what it still leaves after
    /// eight times, read one by one).
    async fn get_many(&self, keys: &[String]) -> io::Result<Vec<Option<String>>> {
        let mut found: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut left: std::collections::HashSet<String> = std::collections::HashSet::new();
        for chunk in keys.chunks(100) {
            let mut want: Vec<Value> = chunk.iter().collect::<std::collections::BTreeSet<_>>().into_iter().map(|k| self.key(k)).collect();
            let mut asked = 0;
            loop {
                asked += 1;
                let v = self.call("BatchGetItem", json!({ "RequestItems": { &self.table: { "Keys": want, "ConsistentRead": true } } })).await?;
                for item in v["Responses"][&self.table].as_array().into_iter().flatten() {
                    if let (Some(k), Some(val)) = (item["k"]["S"].as_str(), item["v"]["S"].as_str()) { found.insert(k.to_string(), val.to_string()); }
                }
                want = v["UnprocessedKeys"][&self.table]["Keys"].as_array().cloned().unwrap_or_default();
                if want.is_empty() || asked == 8 { break }
            }
            left.extend(want.iter().filter_map(|k| k["k"]["S"].as_str().map(str::to_string)));
        }
        let mut out = Vec::with_capacity(keys.len());
        for k in keys { out.push(match found.get(k) { Some(v) => Some(v.clone()), None if left.contains(k) => self.get(k).await?, None => self.get_old_or_moved(k).await? }) }
        Ok(out)
    }
    /// Moves what is left in the old partitions into each record's own (not over one written there since, its end
    /// kept), then says the layout is this one. The newer partition first, as it is read first: a key in both keeps
    /// its newer record.
    async fn migrate(&self, budget: usize) -> io::Result<bool> {
        let old = self.old("job:").await?;
        for &p in &old {
            let v = self.call("Query", json!({ "TableName": self.table, "KeyConditionExpression": "p = :p", "ExpressionAttributeValues": { ":p": { "S": p } }, "Limit": budget.max(1), "ConsistentRead": true })).await?;
            let items = v["Items"].as_array().cloned().unwrap_or_default();
            for item in &items {
                let (Some(k), Some(val)) = (item["k"]["S"].as_str(), item["v"]["S"].as_str()) else { continue };
                let mut moved = self.item(k, val.to_string(), None);
                if let Some(x) = item.get("x") { moved["x"] = x.clone() }
                self.put_when(json!({ "TableName": self.table, "Item": moved, "ConditionExpression": "attribute_not_exists(k)" })).await?;
                self.call("DeleteItem", json!({ "TableName": self.table, "Key": self.old_key(p, k) })).await?;
            }
            if !items.is_empty() || !v["LastEvaluatedKey"].is_null() { return Ok(false) }
        }
        // (Said once, when the last was moved: a layout said already is left as it is.)
        if !old.is_empty() {
            self.put(LAYOUT, "kinds shards".into()).await?;
            self.old.set(Some((false, false)));
        }
        Ok(true)
    }
}

struct SystemClock;
impl Clock for SystemClock { fn now_ms(&self) -> u64 { now_ms() } }

/// A wake-up asked for within this long is the function's own doing; a later one is left to the schedule.
const SOON_MS: u64 = 30_000;
/// How much sooner than the one on its way a sweep is wanted for a call of its own.
const MUCH_SOONER_MS: u64 = 5_000;

/// The schedule calls the sweep every minute, which is late for what is asked for sooner: a start that failed and
/// is tried again, jobs waiting for room (twenty seconds). For those the function calls itself, not waiting for the
/// answer; that call waits out the time and sweeps (see `main`). One such call is on its way at a time, however
/// many jobs ask (claimed in the table): a sweep is for every job, and asks for the next itself while any waits.
/// Where it may not call itself (a role from before), the schedule does it, as it did.
struct Scheduled<'a> { http: &'a dyn Http, store: &'a Dynamo<'a>, region: &'a str, function: &'a str,
    /// What is to be done once the request at hand is answered (see `main`).
    later: &'a std::cell::RefCell<Vec<String>>,
    /// When this call ends, whatever it is doing (ms).
    ends: u64 }

/// Where a sweep that is going notes itself (when it began, ms).
const SWEEPING: &str = "aws:sweeping";

/// Where a sweep asked for in a moment, that found another going, says so: that one takes its jobs on while it still has
/// starts to wait for (see `Timer::woken`), or has it run once it is over itself.
const SWEEP_AGAIN: &str = "aws:sweep-again";

/// The most a job's start takes: a sweep with less left takes no more on.
const A_START_MS: u64 = 90_000;

/// Asked for this soon, a sweep is for room just made.
const IN_A_MOMENT_MS: u64 = 5_000;

/// Whether a sweep noted as going since `since` was cut off: it began longer ago than a call may run (`runs_for`, this
/// call's whole time: the function's own, as every call's), and half a minute more. Never sooner than a minute and a
/// half, as before the function's time was raised: a sweep still going is never taken for cut off, and two never start
/// a machine for the same job.
fn cut_off(since: u64, now: u64, runs_for: u64) -> bool { now.saturating_sub(since) >= (runs_for + 30_000).max(90_000) }

/// Where a sweep that is on its way is noted (when it is for, ms). One still there well after its time never came.
const WAKING: &str = "aws:waking";

impl Scheduled<'_> {
    /// Whether a sweep found another going since this was last asked (see `SWEEP_AGAIN`).
    async fn again(&self) -> bool {
        let noted = self.store.get(SWEEP_AGAIN).await.is_ok_and(|noted| noted.is_some());
        if noted { let _ = self.store.delete(SWEEP_AGAIN).await; }
        noted
    }

    /// The sweep asked for at `at` has come: another may be asked for. A note of a later one stays (a sooner sweep came
    /// before this one, and asked for the next): taken away here, both would ask for the next sweep, and each of those
    /// for two more, until sweeps ran without a pause while a job waited for room.
    async fn woke(&self, at: u64) {
        if self.store.get(WAKING).await.ok().flatten().and_then(|v| v.parse::<u64>().ok()).is_none_or(|noted| noted <= at) { let _ = self.store.delete(WAKING).await; }
    }
}

#[async_trait(?Send)]
impl Timer for Scheduled<'_> {
    async fn wake_in(&self, ms: u64) -> io::Result<()> {
        if superci_core::io::before(SOON_MS, ms) || self.function.is_empty() { return Ok(()) }
        let at = now_ms() + ms;
        // (Nothing here fails what asked: the schedule's sweep comes within the minute whatever happens.)
        if !self.store.put_if_absent(WAKING, at.to_string()).await.unwrap_or(false) {
            let coming = self.store.get(WAKING).await.ok().flatten().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            // (One on its way does for both, unless this is wanted well before it.)
            if now_ms() < coming + SOON_MS && coming < at + MUCH_SOONER_MS { return Ok(()) }
            let _ = self.store.put(WAKING, at.to_string()).await;
        }
        let body = json!({ "superci": "wake", "at": at, "soon": ms <= IN_A_MOMENT_MS }).to_string();
        let url = format!("https://lambda.{}.amazonaws.com/2015-03-31/functions/{}/invocations", self.region, self.function);
        let headers = vec![("content-type".to_string(), "application/json".to_string()), ("x-amz-invocation-type".to_string(), "Event".to_string())];
        let sent = match aws::sigv4("POST", &url, &headers, body.as_bytes(), &own_credentials(), self.region, "lambda", &aws::amz_date(now_ms())) {
            Ok(signed) => { let mut r = Request::new("POST", &url).with_body(body); r.headers = signed; self.http.send(r).await.is_ok_and(|r| superci_core::io::done(r.status)) }
            Err(_) => false,
        };
        if !sent { let _ = self.store.delete(WAKING).await; }
        Ok(())
    }
    async fn woken(&self) -> bool {
        superci_core::io::before(now_ms() + A_START_MS, self.ends) && self.again().await
    }
    /// On a thread of its own: what is done beside it goes on (see `LEFT_AT_ONCE`).
    async fn pause(&self, ms: u64) {
        let (done, waited) = futures::channel::oneshot::channel();
        std::thread::spawn(move || { std::thread::sleep(Duration::from_millis(ms)); done.send(()) });
        waited.await.expect("a wait ends")
    }
    /// Shorter than asked: each answer held keeps a function of its own busy to its end, also once the runner it is for
    /// is gone, and a new AWS account runs ten at once (nine jobs of a run from a computer left none for the tenth's
    /// runner, nor for GitHub's events). The runner asks again.
    async fn hold(&self, ms: u64) { self.pause(ms.min(HELD_MS)).await }
    /// Done by `main` once the answer is given: the function goes on running until it asks for its next request.
    fn later(&self, what: &str) -> bool { self.later.borrow_mut().push(what.to_string()); true }
}

/// What marks a parameter's value in SSM: its version (one more with each write) and when it was written (a parameter
/// removed and made again starts at version 1 again, at another time). Two answers with the same mark for a parameter
/// hold the same value.
type Mark = (u64, u64);

/// Each parameter's mark, by name, of an answer's parameters. None when one of them has none: nothing is told by
/// such an answer.
fn marks(parameters: &[Value]) -> Option<Vec<(String, Mark)>> {
    let mut all = parameters.iter().map(|p| Some((p["Name"].as_str()?.to_string(), (p["Version"].as_u64()?, p["LastModifiedDate"].as_f64()?.to_bits())))).collect::<Option<Vec<_>>>()?;
    all.sort();
    Some(all)
}

/// The parameters under /superci/<id>/ as SSM has them now (it gives ten at a time). `decrypted`: with their values,
/// for which SSM asks KMS once for each; without, as they are kept (encrypted), which asks KMS nothing.
fn parameters(http: &dyn Http, creds: &Credentials, region: &str, plane_id: &str, decrypted: bool) -> io::Result<Vec<Value>> {
    let (mut all, mut next) = (vec![], None::<String>);
    loop {
        let mut body = json!({ "Path": format!("/superci/{plane_id}/"), "Recursive": false, "WithDecryption": decrypted, "MaxResults": 10 });
        if let Some(n) = &next { body["NextToken"] = json!(n) }
        let mut v = block_on(aws::json_call(http, "POST", &format!("https://ssm.{region}.amazonaws.com/"), region, "ssm", Some("AmazonSSM.GetParametersByPath"), "application/x-amz-json-1.1", Some(&body), creds, now_ms()))?;
        if let Some(page) = v["Parameters"].as_array_mut() { all.append(page) }
        next = v["NextToken"].as_str().map(str::to_string);
        if next.is_none() { break }
    }
    Ok(all)
}

/// The secrets under /superci/<id>/, looked at at most every 15 seconds, and decrypted only when one of them was
/// written, added or removed since they were last read. Each value is kept with the mark it was read with, from the
/// same answer; a look reads the marks alone, and the values again unless every mark is as kept.
///
/// SSM answers a read with what one of its hosts has, which for some seconds after a write may be what was there
/// before (seen at AWS: the new version, then one several writes old, then the new one again). Such an answer is
/// kept as what it is, its values with their own marks, and the first look that finds other marks reads again: what
/// is held is always the values of the marks held, and the newest once SSM's hosts agree, as it was when every look
/// decrypted them all.
///
/// KMS is asked once for each secret when the function starts and when one changes: not at every look (seven
/// secrets read each minute were 300,000 requests to KMS a month, with nothing running).
struct Secrets { at: Option<Instant>, values: Vec<(String, String)>, marks: Option<Vec<(String, Mark)>> }

impl Secrets {
    /// `fresh`: a dashboard key not seen yet arrived (a new session just set it): looked at again now, at most every second.
    fn refresh(&mut self, http: &dyn Http, creds: &Credentials, region: &str, plane_id: &str, fresh: bool) -> io::Result<()> {
        let within = if fresh { Duration::from_secs(1) } else { Duration::from_secs(15) };
        if self.at.is_some_and(|t| t.elapsed() < within) { return Ok(()) }
        // (Nothing kept to go by, at the first read or after an answer without marks: read whole, as before.)
        let as_kept = match &self.marks { Some(kept) => marks(&parameters(http, creds, region, plane_id, false)?).is_some_and(|now| now == *kept), None => false };
        if !as_kept {
            // (Kept only once the whole of it is read: a read that fails leaves what was kept, and the next look reads again.)
            let read = parameters(http, creds, region, plane_id, true)?;
            self.values = read.iter().filter_map(|p| { let n = p["Name"].as_str()?; Some((n.rsplit('/').next().unwrap_or(n).to_string(), p["Value"].as_str()?.to_string())) }).collect();
            self.marks = marks(&read);
        }
        self.at = Some(Instant::now());
        Ok(())
    }
}

fn config(secrets: &Secrets, account_id: &str) -> Config {
    let var = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let mut c = Config::new(var("PLANE_ID").unwrap_or_default());
    if let Some(v) = var("LABEL") { c.label = v.to_ascii_lowercase() }
    if let Some(v) = var("INSTANCE_TYPES") { c.instance_types = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect() }
    c.read_settings(&secrets.values);
    c.aws_own = Some((account_id.to_string(), var("RUNNER_REGION").or(var("AWS_REGION")).unwrap_or_default()));
    c.aws_own_creds = Some(own_credentials());
    c
}

/// A function URL event (payload 2.0) as a request.
fn request(event: &Value) -> Request {
    let ctx = &event["requestContext"];
    let query = event["rawQueryString"].as_str().filter(|q| !q.is_empty()).map(|q| format!("?{q}")).unwrap_or_default();
    let url = format!("https://{}{}{query}", ctx["domainName"].as_str().unwrap_or_default(), event["rawPath"].as_str().unwrap_or("/"));
    let body = event["body"].as_str().unwrap_or_default();
    let body = if event["isBase64Encoded"] == true { STANDARD.decode(body).unwrap_or_default() } else { body.as_bytes().to_vec() };
    let mut r = Request::new(ctx["http"]["method"].as_str().unwrap_or("GET"), &url).with_body(body);
    for (k, v) in event["headers"].as_object().into_iter().flatten() { if let Some(v) = v.as_str() { r.headers.push((k.to_ascii_lowercase(), v.to_string())) } }
    // (Who asks, as AWS itself says it.)
    if let Some(from) = ctx["http"]["sourceIp"].as_str() { r.headers.retain(|(k, _)| k != "x-forwarded-for"); r.headers.push(("x-forwarded-for".into(), from.into())) }
    r
}

fn response(r: Response) -> Value {
    let headers: serde_json::Map<String, Value> = r.headers.into_iter().map(|(k, v)| (k, Value::String(v))).collect();
    json!({ "statusCode": r.status, "headers": headers, "body": STANDARD.encode(&r.body), "isBase64Encoded": true })
}

/// The converter's loop (see `convert`): one layer a request, answered with what was made.
fn converter(api: &str) -> ! {
    let (http, runtime) = (Blocking(agent(10), agent(0)), ureq::Agent::from(ureq::Agent::config_builder().http_status_as_error(false).build()));
    let mkfs = format!("{}/mkfs.erofs", std::env::var("LAMBDA_TASK_ROOT").unwrap_or_else(|_| "/var/task".into()));
    loop {
        let Ok(mut next) = runtime.get(&format!("http://{api}/2018-06-01/runtime/invocation/next")).call() else { continue };
        let id = next.headers().get("lambda-runtime-aws-request-id").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let event: Value = next.body_mut().read_json().unwrap_or_default();
        let done = match serde_json::from_value::<convert::Job>(event) {
            Ok(job) => { let done = convert::convert(&http, &own_credentials(), &job, &mkfs, &std::env::temp_dir()); eprintln!("superci: {done}"); done }
            Err(e) => json!({ "error": format!("not a layer to convert: {e}") }),
        };
        let _ = runtime.post(&format!("http://{api}/2018-06-01/runtime/invocation/{id}/response")).send_json(done);
    }
}

fn main() {
    let api = std::env::var("AWS_LAMBDA_RUNTIME_API").expect("runs in AWS Lambda");
    if std::env::var("SUPERCI_CONVERTER").is_ok_and(|v| v == "1") { converter(&api) }
    let region = std::env::var("AWS_REGION").unwrap_or_default();
    let (http, runtime) = (Blocking(agent(10), agent(0)), ureq::Agent::from(ureq::Agent::config_builder().http_status_as_error(false).build()));
    let table = std::env::var("TABLE").unwrap_or_default();
    let plane_id = std::env::var("PLANE_ID").unwrap_or_default();
    let function = std::env::var("AWS_LAMBDA_FUNCTION_NAME").unwrap_or_default();
    let cache = Cache::default();
    let mut secrets = Secrets { at: None, values: vec![], marks: None };
    loop {
        let Ok(mut next) = runtime.get(&format!("http://{api}/2018-06-01/runtime/invocation/next")).call() else { continue };
        let id = next.headers().get("lambda-runtime-aws-request-id").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        let account_id = next.headers().get("lambda-runtime-invoked-function-arn").and_then(|v| v.to_str().ok()).and_then(|a| a.split(':').nth(4)).unwrap_or_default().to_string();
        // How long this call may run (the function's time, as set: Lambda says when it ends).
        let runs_for = next.headers().get("lambda-runtime-deadline-ms").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<u64>().ok()).map_or(0, |end| end.saturating_sub(now_ms()));
        let event: Value = next.body_mut().read_json().unwrap_or_default();
        // Whoever comes with a key (the dashboard, a command) gets the settings as they are now, not as they
        // were up to fifteen seconds ago: a change is seen at once, and the next one starts from it. A key not
        // known yet is a new session's, set a moment ago. Webhooks and the sweep carry none, and use what was read.
        let bearer = event["headers"]["authorization"].as_str().and_then(|a| a.strip_prefix("Bearer ")).unwrap_or_default();
        let unknown = bearer.len() >= 16;
        // A move's steps need what the dashboard wrote a moment ago (the App, GitLab): read fresh for them too.
        let moving = event["rawPath"].as_str().is_some_and(|p| p.starts_with("/move/"));
        let refreshed = secrets.refresh(&http, &own_credentials(), &region, &plane_id, unknown || moving);
        let config = config(&secrets, &account_id);
        let store = Dynamo { http: &http, table: table.clone(), region: region.clone(), old: std::cell::Cell::new(None) };
        let later = std::cell::RefCell::new(vec![]);
        let timer = Scheduled { http: &http, store: &store, region: &region, function: &function, later: &later, ends: now_ms() + runs_for };
        let plane = ControlPlane { store: &store, http: &http, clock: &SystemClock, timer: &timer, config: &config, cache: &cache, containers: None };
        let outcome: io::Result<Value> = (|| {
            refreshed?;
            // One sweep at a time: the schedule's and the function's own could otherwise each start a machine for
            // the same waiting job. One that finds another going leaves it to that one (which asks for the next
            // itself); a note older than the function may run is of a sweep that was cut off.
            let sweep = || -> io::Result<Value> {
                let now = now_ms();
                if !block_on(store.put_if_absent(SWEEPING, now.to_string())).unwrap_or(true) {
                    let since = block_on(store.get(SWEEPING)).ok().flatten().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    if !cut_off(since, now, runs_for) {
                        if event["soon"] == true { let _ = block_on(store.put(SWEEP_AGAIN, now.to_string())); }
                        return Ok(json!({ "swept": false }))
                    }
                    let _ = block_on(store.put(SWEEPING, now.to_string()));
                }
                let done = block_on(plane.alarm()).map(|_| json!({ "swept": true }));
                let _ = block_on(store.delete(SWEEPING));
                if block_on(timer.again()) { let _ = block_on(timer.wake_in(0)); }
                done
            };
            if event["superci"] == "sweep" { return sweep() }
            // Its own call for a sweep sooner than the schedule's: the time is waited out here, then the sweep.
            if event["superci"] == "wake" {
                let at = event["at"].as_u64().unwrap_or(0);
                std::thread::sleep(Duration::from_millis(at.saturating_sub(now_ms()).min(SOON_MS)));
                block_on(timer.woke(at));
                return sweep()
            }
            Ok(response(block_on(plane.handle(request(&event)))))
        })();
        let _ = match outcome {
            Ok(v) => runtime.post(&format!("http://{api}/2018-06-01/runtime/invocation/{id}/response")).send_json(v),
            Err(e) => { eprintln!("superci: {e}"); runtime.post(&format!("http://{api}/2018-06-01/runtime/invocation/{id}/error")).send_json(json!({ "errorMessage": e, "errorType": "superci" })) }
        };
        // What was left for after the answer (a queued job's machine: GitHub has its answer, and AWS is asked now).
        // The function runs on until it asks for its next request, and takes no other meanwhile.
        let url = request(&event).url;
        // (Some at once: a run from a computer leaves a start for each of its jobs, and each asks AWS for seconds. One
        // thing done may leave another: until none is left.)
        loop {
            let some: Vec<String> = { let mut left = later.borrow_mut(); let n = left.len().min(LEFT_AT_ONCE); left.drain(..n).collect() };
            if some.is_empty() { break }
            block_on(futures::future::join_all(some.iter().map(async |what| if let Err(e) = plane.later(&url, what).await { eprintln!("superci: {what}: {e}") })));
        }
    }
}

#[cfg(test)]
mod tests {
    //! The DynamoDB store against a stand-in for DynamoDB's own API (its calls and answers as AWS gives them, kept in
    //! memory): what every store promises, the partitions it keeps records in, ends, and moving the layout before
    //! 0.19.0 over while it is read.
    use super::*;

    #[test]
    fn a_sweep_is_taken_as_cut_off_only_after_a_call_could_have_run_and_half_a_minute_more() {
        use super::cut_off;
        // The function's time of 60 s (and none said): a minute and a half, as it was.
        assert_eq!((cut_off(0, 89_999, 60_000), cut_off(0, 90_000, 60_000), cut_off(0, 90_000, 0)), (false, true, true));
        // 180 s: a sweep 100 s along is still going; one 210 s along was cut off.
        assert_eq!((cut_off(0, 100_000, 180_000), cut_off(0, 209_999, 180_000), cut_off(0, 210_000, 180_000)), (false, false, true));
        // A note from the future (another clock) is going.
        assert!(!cut_off(5_000, 1_000, 180_000));
    }

    use std::cell::RefCell;
    use std::collections::BTreeMap;

    /// DynamoDB in memory: items by (partition, key), with the calls the store makes. It answers a page of two items at
    /// a time (so the store pages), leaves some keys of a batch for later the first time, and says it is throttled
    /// once in a while (so the store asks again).
    #[derive(Default)]
    struct FakeDynamo { items: RefCell<BTreeMap<(String, String), Value>>, calls: RefCell<u64>, unprocessed_once: RefCell<bool>,
        /// The call (counted from 1) answered with an error the store does not ask again for.
        fail_at: RefCell<Option<u64>>,
        /// A query's next page said to be empty, more after it (as DynamoDB may answer).
        empty_page_once: RefCell<bool>,
        /// Throttled ever more (every call): what asking again does not get past.
        throttled: RefCell<bool>,
        /// Every batch leaves all but its first key for later.
        unprocessed_always: RefCell<bool> }

    #[async_trait(?Send)]
    impl Http for FakeDynamo {
        async fn send(&self, r: Request) -> io::Result<Response> {
            let n = { let mut c = self.calls.borrow_mut(); *c += 1; *c };
            let op = r.header("x-amz-target").unwrap_or_default().trim_start_matches("DynamoDB_20120810.").to_string();
            let fail = |kind: &str| Ok(Response::new(400, "application/x-amz-json-1.0", json!({ "__type": format!("com.amazonaws.dynamodb.v20120810#{kind}"), "message": kind }).to_string()));
            if n % 13 == 0 || *self.throttled.borrow() { return fail("ThrottlingException") }
            if *self.fail_at.borrow() == Some(n) { return fail("ValidationException") }
            let b: Value = serde_json::from_slice(&r.body).unwrap_or_default();
            let key = |k: &Value| (k["p"]["S"].as_str().unwrap_or_default().to_string(), k["k"]["S"].as_str().unwrap_or_default().to_string());
            let ok = |v: Value| Ok(Response::new(200, "application/x-amz-json-1.0", v.to_string()));
            let mut items = self.items.borrow_mut();
            match op.as_str() {
                "GetItem" => ok(match items.get(&key(&b["Key"])) { Some(i) => json!({ "Item": i }), None => json!({}) }),
                "PutItem" => {
                    let at = key(&b["Item"]);
                    let held = items.get(&at);
                    let allowed = match b["ConditionExpression"].as_str() {
                        Some("attribute_not_exists(k)") => held.is_none(),
                        Some("v = :was") => held.is_some_and(|h| h["v"] == b["ExpressionAttributeValues"][":was"]),
                        _ => true,
                    };
                    if !allowed { return fail("ConditionalCheckFailedException") }
                    items.insert(at, b["Item"].clone());
                    ok(json!({}))
                }
                "DeleteItem" => { items.remove(&key(&b["Key"])); ok(json!({})) }
                "Query" => {
                    let vals = &b["ExpressionAttributeValues"];
                    let (p, prefix) = (vals[":p"]["S"].as_str().unwrap_or_default(), vals[":k"]["S"].as_str().unwrap_or(""));
                    let mut hits: Vec<Value> = items.iter().filter(|((ip, ik), _)| ip == p && ik.starts_with(prefix)).map(|(_, i)| i.clone()).collect();
                    if b["ScanIndexForward"] == false { hits.reverse() }
                    let after = b["ExclusiveStartKey"]["k"]["S"].as_str().map(str::to_string);
                    let forward = b["ScanIndexForward"] != false;
                    let start = after.map(|a| hits.iter().position(|i| i["k"]["S"].as_str() == Some(a.as_str())).map(|x| x + 1).unwrap_or(0)).unwrap_or(0);
                    // (An eventually consistent read may not see a recent write yet: here it never does.)
                    if b["ConsistentRead"] != true { return ok(json!({ "Items": [] })) }
                    if self.empty_page_once.replace(false) { return ok(json!({ "Items": [], "LastEvaluatedKey": { "p": { "S": p }, "k": { "S": "" } } })) }
                    let page = b["Limit"].as_u64().unwrap_or(2).min(2) as usize;
                    let shown: Vec<Value> = hits.iter().skip(start).take(page).cloned().collect();
                    let more = start + page < hits.len();
                    let _ = forward;
                    ok(if more { json!({ "Items": shown, "LastEvaluatedKey": { "p": { "S": p }, "k": shown.last().unwrap()["k"] } }) } else { json!({ "Items": shown }) })
                }
                "BatchGetItem" => {
                    let table = b["RequestItems"].as_object().unwrap().keys().next().unwrap().clone();
                    let keys = b["RequestItems"][&table]["Keys"].as_array().cloned().unwrap_or_default();
                    let first = !*self.unprocessed_once.borrow();
                    *self.unprocessed_once.borrow_mut() = true;
                    let (now, later) = if (first || *self.unprocessed_always.borrow()) && keys.len() > 1 { keys.split_at(1) } else { keys.split_at(keys.len()) };
                    let found: Vec<Value> = now.iter().filter_map(|k| items.get(&key(k)).cloned()).collect();
                    ok(json!({ "Responses": { &table: found }, "UnprocessedKeys": if later.is_empty() { json!({}) } else { json!({ &table: { "Keys": later } }) } }))
                }
                other => panic!("a call the store does not make: {other}"),
            }
        }
    }

    fn store(fake: &FakeDynamo) -> Dynamo<'_> { Dynamo { http: fake, table: "superci-plane-t".into(), region: "us-east-1".into(), old: std::cell::Cell::new(None) } }

    /// Lambda taking (or refusing) the function's calls to itself; DynamoDB as above.
    #[derive(Default)]
    struct Lambda { refuse: std::cell::Cell<bool>, called: RefCell<Vec<Request>> }
    #[async_trait(?Send)]
    impl Http for Lambda {
        async fn send(&self, r: Request) -> io::Result<Response> {
            self.called.borrow_mut().push(r);
            Ok(Response::new(if self.refuse.get() { 403 } else { 202 }, "application/json", "{}"))
        }
    }

    #[test]
    fn a_sweep_sooner_than_the_schedules_is_one_call_to_itself_at_a_time() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds" } }));
        let s = store(&fake);
        let (lambda, later) = (Lambda::default(), RefCell::new(vec![]));
        let timer = Scheduled { http: &lambda, store: &s, region: "us-east-1", function: "superci-plane-t", later: &later, ends: now_ms() + 180_000 };
        // Later than half a minute: the schedule's minute does it.
        block_on(timer.wake_in(60_000)).unwrap();
        assert!(lambda.called.borrow().is_empty());
        // Sooner: one call, not waited for, signed, saying when.
        block_on(timer.wake_in(20_000)).unwrap();
        let called = lambda.called.borrow()[0].clone();
        assert_eq!((called.url.as_str(), called.header("x-amz-invocation-type")), ("https://lambda.us-east-1.amazonaws.com/2015-03-31/functions/superci-plane-t/invocations", Some("Event")));
        assert!(called.header("authorization").is_some_and(|a| a.contains("/us-east-1/lambda/aws4_request")));
        let at = serde_json::from_slice::<Value>(&called.body).unwrap()["at"].as_u64().unwrap();
        assert!(at >= now_ms() + 19_000 && at <= now_ms() + 20_000);
        // Another asked for meanwhile: the one on its way does for both; wanted well before it, a call of its own.
        block_on(timer.wake_in(18_000)).unwrap();
        assert_eq!(lambda.called.borrow().len(), 1);
        block_on(timer.wake_in(1_000)).unwrap();
        assert_eq!(lambda.called.borrow().len(), 2);
        block_on(timer.wake_in(1_000)).unwrap();
        assert_eq!(lambda.called.borrow().len(), 2);
        // One noted long ago never came: a call again.
        block_on(s.put(WAKING, (now_ms() - 120_000).to_string())).unwrap();
        block_on(timer.wake_in(1_000)).unwrap();
        assert_eq!(lambda.called.borrow().len(), 3);
        // Refused (a role from before, which may not call itself): its note taken away, the schedule does it.
        block_on(s.delete(WAKING)).unwrap();
        lambda.refuse.set(true);
        block_on(timer.wake_in(1_000)).unwrap();
        assert_eq!(block_on(s.get(WAKING)).unwrap(), None);
        // A function with no name (not on Lambda) calls nothing; what is left for later is kept for after the answer.
        let none = Scheduled { http: &lambda, store: &s, region: "us-east-1", function: "", later: &later, ends: now_ms() + 180_000 };
        block_on(none.wake_in(1_000)).unwrap();
        assert_eq!(lambda.called.borrow().len(), 4);
        assert!(timer.later("start job:1"));
        assert_eq!(*later.borrow(), ["start job:1"]);
        let began = Instant::now();
        block_on(timer.pause(30));
        assert!(began.elapsed() >= Duration::from_millis(30));
    }

    /// A job that waits for room asks for a sweep in thirty seconds, and the sweep that tried it for one in twenty:
    /// two calls. Each comes, and asks for the same again: never more than those two and the two they lead to are on their
    /// way, however long it waits.
    #[test]
    fn a_job_that_waits_never_has_more_sweeps_coming_than_it_asked_for() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds" } }));
        let s = store(&fake);
        let (lambda, later) = (Lambda::default(), RefCell::new(vec![]));
        let timer = Scheduled { http: &lambda, store: &s, region: "us-east-1", function: "superci-plane-t", later: &later, ends: now_ms() + 180_000 };
        let waits = || { block_on(timer.wake_in(30_000)).unwrap(); block_on(timer.wake_in(20_000)).unwrap() };
        let (mut coming, mut seen, mut most) = (Vec::<u64>::new(), 0, 0);
        waits();
        for _ in 0..12 {
            coming.extend(lambda.called.borrow()[seen..].iter().map(|c| serde_json::from_slice::<Value>(&c.body).unwrap()["at"].as_u64().unwrap()));
            seen = lambda.called.borrow().len();
            most = most.max(coming.len());
            // (The time until the soonest comes goes by: what is on its way, and the note, are that much nearer.)
            coming.sort();
            let passed = coming[0].saturating_sub(now_ms());
            coming.iter_mut().for_each(|at| *at -= passed);
            if let Some(noted) = block_on(s.get(WAKING)).unwrap() { block_on(s.put(WAKING, (noted.parse::<u64>().unwrap() - passed).to_string())).unwrap() }
            block_on(timer.woke(coming.remove(0)));
            waits();
        }
        assert_eq!((most, seen <= 14), (3, true), "{most} at once, {seen} in all");
        // One whose note is gone already (refused, or taken away by an earlier version): nothing to take away.
        block_on(s.delete(WAKING)).unwrap();
        block_on(timer.woke(1));
        assert_eq!(block_on(s.get(WAKING)).unwrap(), None);
    }

    #[test]
    fn it_keeps_each_kind_of_record_in_a_partition_of_its_own_and_does_what_every_store_does() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds" } }));
        let s = store(&fake);
        block_on(s.put("job:1", "one".into())).unwrap();
        block_on(s.put("job:2", "two".into())).unwrap();
        block_on(s.put("job:3", "three".into())).unwrap();
        block_on(s.put("live:2", String::new())).unwrap();
        assert!(fake.items.borrow().contains_key(&(part("job:1"), "job:1".to_string())) && fake.items.borrow().contains_key(&("live".to_string(), "live:2".to_string())));
        assert_eq!(block_on(s.get("job:2")).unwrap().as_deref(), Some("two"));
        assert_eq!(block_on(s.list("job:")).unwrap().len(), 3, "every page of it");
        assert_eq!(block_on(s.list_last("job:", 2)).unwrap().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["job:2", "job:3"]);
        assert_eq!(block_on(s.get_many(&["job:3".into(), "job:9".into(), "job:1".into()])).unwrap(), [Some("three".to_string()), None, Some("one".to_string())], "what a batch left for later is asked again");
        assert!(!block_on(s.put_if_absent("job:1", "again".into())).unwrap() && block_on(s.put_if_absent("job:4", "four".into())).unwrap());
        assert!(!block_on(s.swap("job:1", Some("not this"), "x".into())).unwrap() && block_on(s.swap("job:1", Some("one"), "uno".into())).unwrap());
        block_on(s.put_until("rline:t:1", "lines".into(), 1_790_000_000_000)).unwrap();
        assert_eq!(fake.items.borrow()[&("rline".to_string(), "rline:t:1".to_string())]["x"]["N"], "1790000000", "its end in seconds, for the table's time to live");
        block_on(s.delete("job:4")).unwrap();
        assert_eq!(block_on(s.get("job:4")).unwrap(), None);
        assert!(block_on(s.migrate(10)).unwrap(), "nothing of an earlier layout");
    }

    #[test]
    fn migration_keeps_newer_writes_and_refuses_a_stale_swap() {
        let fake = FakeDynamo::default();
        let s = store(&fake);
        let old_key = ("s".to_string(), "job:1".to_string());
        fake.items.borrow_mut().insert(old_key.clone(), json!({ "p": { "S": "s" }, "k": { "S": "job:1" }, "v": { "S": "queued" } }));
        assert!(!block_on(s.swap("job:1", Some("running"), "done".into())).unwrap());
        assert_eq!(block_on(s.get("job:1")).unwrap().as_deref(), Some("queued"));
        block_on(s.put("job:1", "running".into())).unwrap();
        assert!(!block_on(s.swap("job:1", Some("queued"), "stale".into())).unwrap());
        assert!(block_on(s.swap("job:1", Some("running"), "done".into())).unwrap());
        assert!(fake.items.borrow().contains_key(&old_key), "the new write leaves cleanup to migration");
        assert!(!block_on(s.migrate(1)).unwrap(), "the last page still had work");
        assert!(!fake.items.borrow().contains_key(&old_key));
        assert!(block_on(s.migrate(1)).unwrap(), "an empty page confirms completion");
        let current = store(&fake);
        assert_eq!(block_on(current.get("job:1")).unwrap().as_deref(), Some("done"));
        assert!(block_on(current.old("job:1")).unwrap().is_empty(), "no partition of an earlier layout is left");
        fake.calls.replace(0);
        assert!(block_on(current.swap("job:1", Some("done"), "saved".into())).unwrap());
        assert_eq!(*fake.calls.borrow(), 1, "a migrated write needs no lookup");
    }

    #[test]
    fn records_of_the_layout_before_are_read_where_they_are_and_moved_over_a_little_at_a_time() {
        let fake = FakeDynamo::default();
        let old = |k: &str, v: &str| (("s".to_string(), k.to_string()), json!({ "p": { "S": "s" }, "k": { "S": k }, "v": { "S": v } }));
        fake.items.borrow_mut().extend([old("job:1", "one"), old("job:2", "two"), old("job:3", "three"), old("hello:1", "h")]);
        let s = store(&fake);
        // Read as they are, before anything moved; a write over one goes to its own partition.
        assert_eq!(block_on(s.get("job:2")).unwrap().as_deref(), Some("two"));
        assert_eq!(block_on(s.list("job:")).unwrap().len(), 3);
        assert!(!block_on(s.put_if_absent("job:1", "x".into())).unwrap(), "one in the old partition is there");
        assert!(block_on(s.swap("job:3", Some("three"), "tres".into())).unwrap(), "written in its own partition, the old one gone");
        assert!(fake.items.borrow().contains_key(&(part("job:3"), "job:3".to_string())) && !fake.items.borrow().contains_key(&("s".to_string(), "job:3".to_string())));
        // Moved a few at each sweep, never over what was written since; then the layout says so.
        assert!(!block_on(s.migrate(2)).unwrap());
        while !block_on(s.migrate(2)).unwrap() {}
        assert!(!fake.items.borrow().keys().any(|(p, _)| p == "s"), "nothing left in the old partition");
        assert_eq!(block_on(s.get("job:3")).unwrap().as_deref(), Some("tres"));
        assert_eq!(block_on(s.get("hello:1")).unwrap().as_deref(), Some("h"));
        assert_eq!(fake.items.borrow()[&("layout".to_string(), "layout".to_string())]["v"]["S"], "kinds shards");
    }

    #[test]
    fn jobs_are_spread_over_shards_and_read_as_one_partition() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds shards" } }));
        let s = store(&fake);
        for i in 0..40 { block_on(s.put(&format!("job:{i:03}"), i.to_string())).unwrap() }
        block_on(s.put("job:gl7-1", "gitlab".into())).unwrap();
        // Spread over most of the shards, never the partition `job`; a key always in the same one.
        let used: std::collections::BTreeSet<String> = fake.items.borrow().keys().map(|(p, _)| p.clone()).filter(|p| p.starts_with("job")).collect();
        assert!(used.len() >= 12 && !used.contains("job"), "{used:?}");
        assert_eq!((part("job:001"), part("live:1"), part("layout")), (part("job:001"), "live".to_string(), "layout".to_string()));
        // Listed in the key's order across every shard, as one partition gives them; a prefix within the kind too.
        let all = block_on(s.list("job:")).unwrap();
        assert_eq!(all.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>(), (0..40).map(|i| format!("job:{i:03}")).chain(["job:gl7-1".to_string()]).collect::<Vec<_>>());
        assert_eq!(block_on(s.list("job:gl")).unwrap(), [("job:gl7-1".to_string(), "gitlab".to_string())]);
        assert_eq!(block_on(s.list_last("job:0", 3)).unwrap().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["job:037", "job:038", "job:039"]);
        assert_eq!(block_on(s.get_many(&["job:005".into(), "job:999".into(), "job:031".into()])).unwrap(), [Some("5".to_string()), None, Some("31".to_string())]);
        assert!(block_on(s.migrate(10)).unwrap(), "nothing of an earlier layout");
    }

    /// Another kind's last records, in a table whose records were all moved: read from its own partition backwards,
    /// page after page until there are enough, given in the key's order; the layout not said again.
    #[test]
    fn the_last_records_of_a_kind_are_read_backwards_from_its_partition() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds shards" } }));
        let s = store(&fake);
        for i in 1..=5 { block_on(s.put(&format!("rline:t:{i}"), i.to_string())).unwrap() }
        fake.calls.replace(0);
        assert_eq!(block_on(s.list_last("rline:t:", 3)).unwrap().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["rline:t:3", "rline:t:4", "rline:t:5"]);
        assert_eq!(*fake.calls.borrow(), 3, "where the layout is, then two pages of one partition");
        assert_eq!(block_on(s.list("rline:")).unwrap().len(), 5);
        assert_eq!(block_on(s.get("rline:t:9")).unwrap(), None);
        fake.calls.replace(0);
        assert!(block_on(s.migrate(10)).unwrap());
        assert_eq!(*fake.calls.borrow(), 0, "nothing to move, the layout said already");
    }

    #[test]
    fn jobs_in_the_one_partition_before_are_read_there_and_moved_to_their_shards() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds" } }));
        let before = |k: &str, v: &str| (("job".to_string(), k.to_string()), json!({ "p": { "S": "job" }, "k": { "S": k }, "v": { "S": v }, "x": { "N": "1790000000" } }));
        fake.items.borrow_mut().extend([before("job:1", "one"), before("job:2", "two"), before("job:3", "three"), before("job:4", "four")]);
        let s = store(&fake);
        block_on(s.put("job:5", "five".into())).unwrap();
        // Read where they are, with what is in the shards; one that is not anywhere, none.
        assert_eq!(block_on(s.get("job:2")).unwrap().as_deref(), Some("two"));
        assert_eq!(block_on(s.list("job:")).unwrap().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["job:1", "job:2", "job:3", "job:4", "job:5"]);
        assert_eq!(block_on(s.list_last("job:", 2)).unwrap().iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["job:4", "job:5"]);
        assert_eq!(block_on(s.get_many(&["job:1".into(), "job:9".into(), "job:5".into()])).unwrap(), [Some("one".to_string()), None, Some("five".to_string())]);
        assert!(!block_on(s.put_if_absent("job:1", "x".into())).unwrap(), "one in the partition before is there");
        // A write over one goes to its shard, and the one before is gone; a delete takes it from both.
        assert!(block_on(s.swap("job:3", Some("three"), "tres".into())).unwrap());
        assert!(fake.items.borrow().contains_key(&(part("job:3"), "job:3".to_string())) && !fake.items.borrow().contains_key(&("job".to_string(), "job:3".to_string())));
        block_on(s.delete("job:4")).unwrap();
        assert_eq!(block_on(s.get("job:4")).unwrap(), None);
        // Moved a few at each sweep (its end kept), never over what was written since; then the layout says so.
        block_on(s.put("job:2", "dos".into())).unwrap();
        assert!(!block_on(s.migrate(1)).unwrap());
        while !block_on(s.migrate(1)).unwrap() {}
        assert!(!fake.items.borrow().keys().any(|(p, _)| p == "job"), "nothing left in the partition before");
        assert_eq!(fake.items.borrow()[&(part("job:1"), "job:1".to_string())]["x"]["N"], "1790000000");
        assert_eq!(block_on(store(&fake).get("job:2")).unwrap().as_deref(), Some("dos"));
        assert_eq!(fake.items.borrow()[&("layout".to_string(), "layout".to_string())]["v"]["S"], "kinds shards");
    }

    #[test]
    fn a_job_in_both_old_partitions_keeps_its_newer_record_when_moved() {
        let fake = FakeDynamo::default();
        let at = |p: &str, k: &str, v: &str| ((p.to_string(), k.to_string()), json!({ "p": { "S": p }, "k": { "S": k }, "v": { "S": v } }));
        fake.items.borrow_mut().extend([at("s", "job:1", "one"), at("job", "job:1", "two"), at("s", "job:2", "only in s")]);
        assert_eq!(block_on(store(&fake).get("job:1")).unwrap().as_deref(), Some("two"));
        while !block_on(store(&fake).migrate(1)).unwrap() {}
        assert_eq!(block_on(store(&fake).get("job:1")).unwrap().as_deref(), Some("two"), "read as before it was moved");
        assert_eq!(block_on(store(&fake).get("job:2")).unwrap().as_deref(), Some("only in s"));
        assert!(!fake.items.borrow().keys().any(|(p, _)| p == "s" || p == "job"), "nothing left in either");
    }

    /// What every store's caller does with the old layout and the new, as one scenario: each step's own error kept,
    /// none stopping the next (what a sweep run of it fails along the way).
    fn every_operation(fake: &FakeDynamo) -> Vec<String> {
        let old = |k: &str, v: &str| (("s".to_string(), k.to_string()), json!({ "p": { "S": "s" }, "k": { "S": k }, "v": { "S": v } }));
        fake.items.borrow_mut().extend([old("job:1", "one"), old("job:2", "two"), old("job:3", "three"), old("hello:1", "h")]);
        fake.items.borrow_mut().insert(("job".into(), "job:5".into()), json!({ "p": { "S": "job" }, "k": { "S": "job:5" }, "v": { "S": "five" } }));
        // (A store each time, as each request has: it asks again where the layout is.)
        let s = || store(fake);
        let mut errors = vec![];
        let mut keep = |r: io::Result<()>| if let Err(e) = r { errors.push(e) };
        keep(block_on(s().get("job:2")).map(|_| ()));
        keep(block_on(s().get("job:9")).map(|_| ()));
        keep(block_on(s().list("job:")).map(|_| ()));
        keep(block_on(s().list("hello:")).map(|_| ()));
        keep(block_on(s().list_last("job:", 2)).map(|_| ()));
        keep(block_on(s().get_many(&["job:3".into(), "job:9".into(), "job:5".into()])).map(|_| ()));
        keep(block_on(s().get_many(&(0..10).map(|i| format!("job:{i}")).collect::<Vec<_>>())).map(|_| ()));
        keep(block_on(s().put_if_absent("job:1", "x".into())).map(|_| ()));
        keep(block_on(s().put_if_absent("job:6", "six".into())).map(|_| ()));
        keep(block_on(s().swap("job:3", Some("three"), "tres".into())).map(|_| ()));
        keep(block_on(s().swap("job:5", Some("five"), "cinco".into())).map(|_| ()));
        keep(block_on(s().swap("job:7", None, "seven".into())).map(|_| ()));
        // (Not in its own partition, and the old one's value is not the one read: not written.)
        keep(block_on(s().swap("hello:1", Some("not h"), "x".into())).map(|_| ()));
        keep(block_on(s().delete("job:2")));
        keep(block_on(s().put("job:8", "eight".into())));
        keep(block_on(s().put_until("rline:t:1", "lines".into(), 1_790_000_000_000)));
        for _ in 0..4 { keep(block_on(s().migrate(2)).map(|_| ())) }
        keep(block_on(s().list_last("job:", 2)).map(|_| ()));
        keep(block_on(s().list_last("rline:", 2)).map(|_| ()));
        keep(block_on(s().get("rline:t:9")).map(|_| ()));
        errors
    }

    /// Each of DynamoDB's calls in turn answered with an error it is not asked again for: the store says it, as
    /// DynamoDB said it, and the operations after it go on.
    /// (Also with DynamoDB leaving every batch's keys for later but one. The clean runs alone unless
    /// `SUPERCI_SWEEP_FAULTS=1`, each `SUPERCI_SWEEP_SLICE` its share, as the other sweeps.)
    #[test]
    fn the_store_holds_with_each_call_and_store_operation_failing() {
        let (k0, n) = superci_testkit::sweep::slice();
        let faults = std::env::var("SUPERCI_SWEEP_FAULTS").is_ok_and(|v| v == "1");
        for unprocessed in [false, true] {
            let clean = FakeDynamo { unprocessed_always: RefCell::new(unprocessed), ..Default::default() };
            assert_eq!(every_operation(&clean), Vec::<String>::new());
            let calls = if faults { *clean.calls.borrow() } else { 0 };
            for k in (1..=calls).filter(|k| (*k as usize - 1) % n == k0 - 1) {
                let fake = FakeDynamo { unprocessed_always: RefCell::new(unprocessed), ..Default::default() };
                *fake.fail_at.borrow_mut() = Some(k);
                let errors = every_operation(&fake);
                assert!(errors.iter().all(|e| e.starts_with("ValidationException")), "call {k}: {errors:?}");
            }
        }
    }

    /// What DynamoDB may answer that is not a record (an item without its key or value), an empty page with more
    /// after it, a batch with nothing of what was asked, and throttling that does not end.
    #[test]
    fn the_store_reads_what_dynamodb_answers_amiss_and_stops_asking_again() {
        let fake = FakeDynamo::default();
        let s = store(&fake);
        // (Partition "job", no value; "s", no key: neither is a record.)
        fake.items.borrow_mut().insert(("job".into(), "job:0".into()), json!({ "p": { "S": "job" }, "k": { "S": "job:0" } }));
        fake.items.borrow_mut().insert(("s".into(), "job:x".into()), json!({ "p": { "S": "s" }, "v": { "S": "no key" } }));
        assert_eq!(block_on(s.list("job:")).unwrap(), vec![]);
        assert_eq!(block_on(s.get_many(&["job:0".into()])).unwrap(), [None]);
        assert!(!block_on(s.migrate(5)).unwrap() || fake.items.borrow().contains_key(&("layout".to_string(), "layout".to_string())));
        assert_eq!(block_on(s.list_last("job:", 0)).unwrap(), vec![]);
        // (In a table whose records were all moved: a batch's item with no value is not a record either.)
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds shards" } }));
        fake.items.borrow_mut().insert((part("job:0"), "job:0".into()), json!({ "p": { "S": part("job:0") }, "k": { "S": "job:0" } }));
        assert_eq!(block_on(store(&fake).get_many(&["job:0".into()])).unwrap(), [None]);
        // A page that says nothing, more after it.
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("s".into(), "job:1".into()), json!({ "p": { "S": "s" }, "k": { "S": "job:1" }, "v": { "S": "one" } }));
        *fake.empty_page_once.borrow_mut() = true;
        assert!(!block_on(store(&fake).migrate(5)).unwrap(), "more to come");
        // A batch DynamoDB keeps leaving for later: asked eight times, what it gave kept.
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds" } }));
        for i in 0..10 { fake.items.borrow_mut().insert(("job".into(), format!("job:{i}")), json!({ "p": { "S": "job" }, "k": { "S": format!("job:{i}") }, "v": { "S": "v" } })); }
        *fake.unprocessed_always.borrow_mut() = true;
        let got = block_on(store(&fake).get_many(&(0..10).map(|i| format!("job:{i}")).collect::<Vec<_>>())).unwrap();
        assert_eq!(got.iter().filter(|g| g.is_some()).count(), 10, "the rest read one by one");
        // Throttled every time: asked again ten times, then what DynamoDB said.
        let fake = FakeDynamo::default();
        *fake.throttled.borrow_mut() = true;
        assert!(block_on(store(&fake).get("job:1")).unwrap_err().starts_with("ThrottlingException"));
        assert_eq!(*fake.calls.borrow(), 10);
    }

    /// An address answering each request as given (its first line and headers handed back): a redirect, a header that
    /// is not text, a body cut short.
    fn answering(answer: &'static [u8]) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || for mut c in listener.incoming().flatten() {
            use std::io::{Read, Write};
            let mut head = [0u8; 4096];
            let n = c.read(&mut head).unwrap_or(0);
            let _ = tx.send(String::from_utf8_lossy(&head[..n]).to_string());
            let _ = c.write_all(answer);
        });
        (at, rx)
    }

    /// The client as the function uses it: its headers sent as given (a host too, when nothing stands in for the
    /// address), a redirect given back when asked not to follow it, a header that is not text left out; what cannot be
    /// asked, or is answered short, said.
    #[test]
    fn the_client_sends_what_it_is_given_and_says_what_went_wrong() {
        let http = Blocking(agent(10), agent(0));
        let (at, asked) = answering(b"HTTP/1.1 302 Found\r\nlocation: https://logs.example/1\r\nx-odd: \xff\xfe\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        let r = block_on(http.send(Request::new("GET", &format!("{at}/log")).with_header("host", "example.com").with_header("x-a", "1").without_following())).unwrap();
        assert_eq!((r.status, r.header("location"), r.header("x-odd")), (302, Some("https://logs.example/1"), None));
        let head = asked.recv().unwrap().to_ascii_lowercase();
        assert!(head.contains("host: example.com") && head.contains("x-a: 1"), "{head}");
        let (short, _) = answering(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\nconnection: close\r\n\r\nshort");
        assert!(block_on(http.send(Request::new("GET", &short))).is_err());
        assert!(block_on(http.send(Request::new("GET", "http://not a host/"))).is_err());
        let closed = { let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); format!("http://{}", l.local_addr().unwrap()) };
        assert!(block_on(http.send(Request::new("POST", &closed))).unwrap_err().starts_with("POST http://127.0.0.1:"));
    }

    /// A sweep still going takes on what another that found it going was asked for, once; not with too little of its call
    /// left for a job's start (that sweep has another run once it is over).
    #[test]
    fn a_sweep_takes_on_what_another_was_asked_for_while_it_has_the_time() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds" } }));
        let s = store(&fake);
        let (lambda, later) = (Lambda::default(), RefCell::new(vec![]));
        let with = |left: u64| Scheduled { http: &lambda, store: &s, region: "us-east-1", function: "superci-plane-t", later: &later, ends: now_ms() + left };
        assert!(!block_on(with(180_000).woken()));
        block_on(s.put(SWEEP_AGAIN, now_ms().to_string())).unwrap();
        assert!(!block_on(with(A_START_MS - 1_000).woken()));
        assert_eq!((block_on(with(180_000).woken()), block_on(with(180_000).woken())), (true, false));
        // Only one asked for in a moment is for room just made.
        for (ms, soon) in [(IN_A_MOMENT_MS, true), (IN_A_MOMENT_MS + 1, false)] {
            block_on(s.delete(WAKING)).unwrap();
            block_on(with(180_000).wake_in(ms)).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&lambda.called.borrow().last().unwrap().body).unwrap()["soon"], soon);
        }
    }

    /// A call to itself that cannot be signed (a region no address is made of): not sent, its note taken away.
    #[test]
    fn a_call_to_itself_that_cannot_be_signed_is_left_to_the_schedule() {
        let fake = FakeDynamo::default();
        fake.items.borrow_mut().insert(("layout".into(), "layout".into()), json!({ "p": { "S": "layout" }, "k": { "S": "layout" }, "v": { "S": "kinds" } }));
        let s = store(&fake);
        let (lambda, later) = (Lambda::default(), RefCell::new(vec![]));
        let timer = Scheduled { http: &lambda, store: &s, region: "us east-1", function: "superci-plane-t", later: &later, ends: now_ms() + 180_000 };
        block_on(timer.wake_in(1_000)).unwrap();
        assert!(lambda.called.borrow().is_empty());
        assert_eq!(block_on(s.get(WAKING)).unwrap(), None);
    }

    /// SSM's parameters in memory, answered as SSM answers GetParametersByPath (ten at a time; a value only when asked
    /// with decryption, else what stands for its ciphertext), with how many values it decrypted: each is a request to KMS.
    #[derive(Default)]
    struct FakeSsm { kept: RefCell<BTreeMap<String, (String, u64, f64)>>, asked: RefCell<Vec<bool>>, decrypted: RefCell<usize>,
        /// An answer with values is an error meanwhile (KMS refusing, say).
        refusing: RefCell<bool>,
        /// Parameters are answered without their versions.
        unmarked: RefCell<bool>,
        /// Every call is an error meanwhile (SSM itself failing).
        failing: RefCell<bool>,
        /// What an answer leaves out: a field of each parameter, or its `Parameters` altogether.
        without: RefCell<Option<&'static str>>,
        /// What the next calls are answered from, each in its turn: the parameters as they were then (a host of SSM's
        /// that does not have a write yet), or as they are (None).
        behind: RefCell<std::collections::VecDeque<Option<BTreeMap<String, (String, u64, f64)>>>> }

    impl FakeSsm {
        /// A parameter written: its version one more, at this time.
        fn put(&self, name: &str, value: &str, at: f64) {
            let mut kept = self.kept.borrow_mut();
            let version = kept.get(name).map_or(1, |(_, v, _)| v + 1);
            kept.insert(name.to_string(), (value.to_string(), version, at));
        }
        /// What was asked since the last time this was: each call, with whether it asked for values.
        fn asked(&self) -> Vec<bool> { std::mem::take(&mut *self.asked.borrow_mut()) }
    }

    #[async_trait(?Send)]
    impl Http for FakeSsm {
        async fn send(&self, r: Request) -> io::Result<Response> {
            assert_eq!((r.url.as_str(), r.header("x-amz-target")), ("https://ssm.us-east-1.amazonaws.com/", Some("AmazonSSM.GetParametersByPath")));
            let b: Value = serde_json::from_slice(&r.body).unwrap();
            let (decrypt, from) = (b["WithDecryption"] == true, b["NextToken"].as_str().map_or(0, |t| t.parse::<usize>().unwrap()));
            self.asked.borrow_mut().push(decrypt);
            if *self.failing.borrow() { return Ok(Response::new(400, "application/x-amz-json-1.1", json!({ "__type": "ThrottlingException", "message": "Rate exceeded" }).to_string())) }
            if *self.without.borrow() == Some("Parameters") { return Ok(Response::new(200, "application/x-amz-json-1.1", "{}")) }
            if decrypt && *self.refusing.borrow() { return Ok(Response::new(400, "application/x-amz-json-1.1", json!({ "__type": "AccessDeniedException", "message": "The ciphertext refers to a customer master key that does not exist" }).to_string())) }
            let (then, now) = (self.behind.borrow_mut().pop_front().flatten(), self.kept.borrow());
            let kept = then.as_ref().unwrap_or(&*now);
            let under: Vec<_> = kept.iter().filter(|(n, _)| n.starts_with(b["Path"].as_str().unwrap())).collect();
            let page: Vec<Value> = under.iter().skip(from).take(10).map(|(name, (value, version, at))| {
                if decrypt { *self.decrypted.borrow_mut() += 1 }
                let mut p = json!({ "Name": name, "Type": "SecureString", "Value": if decrypt { value.clone() } else { format!("AQICAHh{name}{version}") }, "Version": version, "LastModifiedDate": at, "DataType": "text" });
                if *self.unmarked.borrow() { p.as_object_mut().unwrap().remove("Version"); }
                if let Some(field) = *self.without.borrow() { p.as_object_mut().unwrap().remove(field); }
                p
            }).collect();
            let mut out = json!({ "Parameters": page });
            if from + 10 < under.len() { out["NextToken"] = json!((from + 10).to_string()) }
            Ok(Response::new(200, "application/x-amz-json-1.1", out.to_string()))
        }
    }

    fn creds() -> Credentials { Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: None, expires_at_ms: u64::MAX } }

    /// The secrets, twelve of them (two pages), as a function that just started holds them, with the SSM they are in.
    fn secrets_read() -> (FakeSsm, Secrets) {
        let ssm = FakeSsm::default();
        for i in 0..12 { ssm.put(&format!("/superci/p1/KEY_{i:02}"), &format!("value {i}"), 1_764_000_000.25) }
        ssm.put("/superci/other/KEY", "another control plane's", 1_764_000_000.25);
        let mut secrets = Secrets { at: None, values: vec![], marks: None };
        secrets.refresh(&ssm, &creds(), "us-east-1", "p1", false).unwrap();
        assert_eq!((ssm.asked(), *ssm.decrypted.borrow(), secrets.values.len()), (vec![true, true], 12, 12));
        (ssm, secrets)
    }

    /// The next look, as one that long after the last.
    fn look(secrets: &mut Secrets, ssm: &FakeSsm, after_s: u64, fresh: bool) -> io::Result<()> {
        secrets.at = secrets.at.map(|t| t.checked_sub(Duration::from_secs(after_s)).expect("a clock that began before this test"));
        secrets.refresh(ssm, &creds(), "us-east-1", "p1", fresh)
    }

    fn value<'a>(secrets: &'a Secrets, name: &str) -> Option<&'a str> { secrets.values.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str()) }

    /// Looked at again with nothing changed, the secrets are not decrypted again: SSM is asked what it keeps, and KMS
    /// nothing. One written, added, removed, or removed and made again is read at the look after it.
    #[test]
    fn secrets_are_decrypted_again_only_when_one_changed_and_a_change_is_taken_at_the_next_look() {
        let (ssm, mut secrets) = secrets_read();
        // Within the time between looks nothing is asked: one second for a request that came with a key, fifteen else.
        look(&mut secrets, &ssm, 0, true).unwrap();
        look(&mut secrets, &ssm, 14, false).unwrap();
        assert_eq!(ssm.asked(), Vec::<bool>::new());
        // After it, as often as it is looked at: what SSM keeps is asked for (its two pages), no value.
        look(&mut secrets, &ssm, 1, false).unwrap();
        for _ in 0..5 { look(&mut secrets, &ssm, 15, false).unwrap() }
        assert_eq!((ssm.asked(), *ssm.decrypted.borrow(), value(&secrets, "KEY_03")), (vec![false; 12], 12, Some("value 3")));
        // One written (its version one more): all read again at the next look, and not at the one after.
        ssm.put("/superci/p1/KEY_03", "written", 1_764_000_100.5);
        look(&mut secrets, &ssm, 1, true).unwrap();
        assert_eq!((ssm.asked(), *ssm.decrypted.borrow(), value(&secrets, "KEY_03")), (vec![false, false, true, true], 24, Some("written")));
        look(&mut secrets, &ssm, 15, false).unwrap();
        assert_eq!((ssm.asked(), *ssm.decrypted.borrow()), (vec![false, false], 24));
        // One added (a new session's key), and one removed.
        ssm.put("/superci/p1/DEVICE_KEY_1", "a new session's", 1_764_000_200.0);
        look(&mut secrets, &ssm, 1, true).unwrap();
        assert_eq!((value(&secrets, "DEVICE_KEY_1"), secrets.values.len(), *ssm.decrypted.borrow()), (Some("a new session's"), 13, 37));
        ssm.kept.borrow_mut().remove("/superci/p1/KEY_00");
        look(&mut secrets, &ssm, 15, false).unwrap();
        assert_eq!((value(&secrets, "KEY_00"), secrets.values.len(), *ssm.decrypted.borrow()), (None, 12, 49));
        // One removed and made again with another value: version 1 as it was, written at another time.
        ssm.kept.borrow_mut().remove("/superci/p1/KEY_11");
        ssm.put("/superci/p1/KEY_11", "made again", 1_764_000_300.0);
        look(&mut secrets, &ssm, 15, false).unwrap();
        assert_eq!((value(&secrets, "KEY_11"), *ssm.decrypted.borrow()), (Some("made again"), 61));
        // Another control plane's are not this one's to look at.
        ssm.put("/superci/other/KEY", "written", 1_764_000_400.0);
        ssm.asked();
        look(&mut secrets, &ssm, 15, false).unwrap();
        assert_eq!((ssm.asked(), *ssm.decrypted.borrow()), (vec![false, false], 61));
    }

    /// A change that could not be read (KMS refusing, SSM failing) is said, what was kept stays whole, and the next
    /// request reads again without waiting; an answer that leaves the versions out tells nothing, and every look
    /// decrypts as it did before.
    #[test]
    fn a_change_that_cannot_be_read_is_read_at_the_next_request_and_answers_without_versions_are_never_gone_by() {
        let (ssm, mut secrets) = secrets_read();
        ssm.put("/superci/p1/KEY_03", "written", 1_764_000_100.5);
        *ssm.refusing.borrow_mut() = true;
        assert!(look(&mut secrets, &ssm, 15, false).unwrap_err().starts_with("AccessDeniedException"));
        assert_eq!((ssm.asked(), value(&secrets, "KEY_03"), secrets.values.len()), (vec![false, false, true], Some("value 3"), 12));
        // (The look that failed does not count as one: the next comes at once.)
        *ssm.refusing.borrow_mut() = false;
        look(&mut secrets, &ssm, 0, false).unwrap();
        assert_eq!((ssm.asked(), value(&secrets, "KEY_03")), (vec![false, false, true, true], Some("written")));
        // Without versions: read whole at every look, and gone by again once they are back.
        *ssm.unmarked.borrow_mut() = true;
        look(&mut secrets, &ssm, 15, false).unwrap();
        look(&mut secrets, &ssm, 15, false).unwrap();
        assert_eq!((ssm.asked(), secrets.values.len()), (vec![false, false, true, true, true, true], 12));
        *ssm.unmarked.borrow_mut() = false;
        look(&mut secrets, &ssm, 15, false).unwrap();
        look(&mut secrets, &ssm, 15, false).unwrap();
        assert_eq!(ssm.asked(), vec![true, true, false, false]);
        // No parameters at all are none changed.
        let (none, mut empty) = (FakeSsm::default(), Secrets { at: None, values: vec![], marks: None });
        for _ in 0..2 { look(&mut empty, &none, 15, false).unwrap() }
        assert_eq!((none.asked(), *none.decrypted.borrow(), empty.values.len()), (vec![true, false], 0, 0));
        // What SSM does not list is said as that, and what was kept stays whole.
        ssm.asked();
        *ssm.failing.borrow_mut() = true;
        assert!(look(&mut secrets, &ssm, 15, false).unwrap_err().starts_with("ThrottlingException"));
        *ssm.failing.borrow_mut() = false;
        assert_eq!((ssm.asked(), secrets.values.len(), value(&secrets, "KEY_03")), (vec![false], 12, Some("written")));
        // An answer that leaves out when its parameters were written tells as little as one without their versions:
        // read whole. Parameters without their names are no one's secrets, and an answer without parameters holds
        // none; once SSM answers whole again, so are they.
        for (left_out, held) in [("LastModifiedDate", 12), ("Name", 0), ("Parameters", 0)] {
            *ssm.without.borrow_mut() = Some(left_out);
            look(&mut secrets, &ssm, 15, false).unwrap();
            assert_eq!((secrets.values.len(), ssm.asked().contains(&true)), (held, true), "{left_out}");
        }
        *ssm.without.borrow_mut() = None;
        look(&mut secrets, &ssm, 15, false).unwrap();
        assert_eq!((ssm.asked(), secrets.values.len()), (vec![false, false, true, true], 12));
    }

    /// SSM answering a read with what was there before a write, as its hosts do for some seconds after one (seen at
    /// AWS, 30 November 2026: of 116 looks after 29 writes, 38 were answered so). What is held is always the value of
    /// the version held, never one's value with another's version, and the look that finds another version reads again.
    #[test]
    fn an_answer_from_before_a_write_is_kept_as_what_it_is_and_put_right_at_the_next_look() {
        let ssm = FakeSsm::default();
        ssm.put("/superci/p1/KEY", "one", 1_764_000_000.25);
        let mut secrets = Secrets { at: None, values: vec![], marks: None };
        secrets.refresh(&ssm, &creds(), "us-east-1", "p1", false).unwrap();
        let before = ssm.kept.borrow().clone();
        ssm.put("/superci/p1/KEY", "two", 1_764_000_100.5);
        ssm.asked();
        // What a look asked, and what is held after it: the value, and the version it is held as.
        let mut looked = |behind: &[bool]| {
            ssm.behind.borrow_mut().extend(behind.iter().map(|b| b.then(|| before.clone())));
            look(&mut secrets, &ssm, 15, false).unwrap();
            (ssm.asked(), value(&secrets, "KEY").map(str::to_string), secrets.marks.as_ref().map(|m| m[0].1 .0))
        };
        let (one, two) = (|asked: Vec<bool>| (asked, Some("one".to_string()), Some(1)), |asked: Vec<bool>| (asked, Some("two".to_string()), Some(2)));
        // The marks read have the write, the values read after them are from before it: kept as the version they are.
        assert_eq!(looked(&[false, true]), one(vec![false, true]));
        // So the next look finds another version than it holds, and reads again.
        assert_eq!(looked(&[]), two(vec![false, true]));
        // Marks from before the write, the values as they are now: read again, and what is held stays the newest.
        assert_eq!(looked(&[true, false]), two(vec![false, true]));
        // Both from before: taken as SSM said them, as a look that decrypted everything took them, and put right at
        // the next. Then nothing more is decrypted.
        assert_eq!(looked(&[true, true]), one(vec![false, true]));
        assert_eq!(looked(&[]), two(vec![false, true]));
        assert_eq!(looked(&[]), two(vec![false]));
    }
}
