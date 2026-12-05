//! Your own computers as runners: a computer joins a runner by a code a signed-in person approves, and is given a
//! host key, kept here only as its SHA-256. With it the computer asks for work; nothing else.
//!
//! The join is a device-code flow (RFC 8628): the computer asks for a code (`POST /hosts/join`), shows it, and asks
//! every few seconds whether it was approved (`POST /hosts/join/poll`); a person approves it on a computer that looks
//! after the CI (`POST /hosts/approve`, the dashboard's or `superci hosts approve CODE`). The first ask after that
//! gets the key, once.
//!
//! Kept in the store: `hjoin:<CODE>` (a join waiting, ten minutes at most), `host:<id>` (a computer joined),
//! `hkey:<hash>` (which computer a key is), `change:<ms>-<random>` (the record of changes: who, what, before, after).
use crate::crypto::{random_bytes, random_id, safe_eq, sha256_hex};
use crate::io::{Response, Result, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// How long a code may wait for its approval.
pub const JOIN_MS: u64 = 10 * 60_000;
/// How often a computer waiting for its approval asks.
pub const POLL_S: u64 = 5;
/// The most joins that may wait at once (anyone may ask for a code; nothing is given before a person approves).
pub const MAX_WAITING: usize = 20;
/// What a host key begins with.
pub const KEY_PREFIX: &str = "superci_host_";
/// The letters a code is made of: no vowels (no words), none that look alike.
const CODE_LETTERS: &[u8] = b"BCDFGHJKLMNPQRSTVWXZ";
/// The provider of runners made of people's own computers.
pub const PROVIDER: &str = "machine";

/// A new code to show: eight letters, `BCDF-GHJK`.
pub fn new_code() -> String {
    let letters: String = random_bytes(8).iter().map(|b| CODE_LETTERS[*b as usize % CODE_LETTERS.len()] as char).collect();
    format!("{}-{}", &letters[..4], &letters[4..])
}

/// A code as a person typed it (any case, with or without its dash or spaces), as it is kept; none when it cannot be one.
pub fn code_of(typed: &str) -> Option<String> {
    let letters: String = typed.chars().filter(|c| *c != '-' && !c.is_whitespace()).map(|c| c.to_ascii_uppercase()).collect();
    (letters.len() == 8 && letters.bytes().all(|b| CODE_LETTERS.contains(&b))).then(|| format!("{}-{}", &letters[..4], &letters[4..]))
}

/// What a computer says of itself when it joins.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Machine {
    pub name: String,
    pub os: String,
    pub arch: String,
    pub cpus: u32,
    pub memory_mb: u64,
    pub version: String,
}

impl Machine {
    /// What it said, if it can be: a name of 1 to 64 printable characters, macOS or Linux, arm64 or x64, its CPUs and
    /// memory within what a computer has, and its SuperCI's version.
    pub fn of(v: &Value) -> Option<Machine> {
        let m: Machine = serde_json::from_value(v.clone()).ok()?;
        let name = m.name.trim();
        let ok = (1..=64).contains(&name.chars().count()) && !name.chars().any(char::is_control)
            && matches!(m.os.as_str(), "macos" | "linux") && matches!(m.arch.as_str(), "arm64" | "x64")
            && (1..=1024).contains(&m.cpus) && (256..=16 << 20).contains(&m.memory_mb)
            && (1..=32).contains(&m.version.len()) && m.version.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
        ok.then(|| Machine { name: name.to_string(), ..m })
    }
}

/// A join waiting for its approval, then approved (by whom, into which runner).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Join {
    pub code: String,
    pub device_hash: String,
    pub machine: Machine,
    pub at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub approved: Option<Approval>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Approval { pub runner: String, pub by: String, pub at_ms: u64 }

/// A computer joined: the runner it is in, who approved it and when, when it was last heard from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Host {
    pub id: String,
    pub runner: String,
    pub machine: Machine,
    pub key_hash: String,
    pub by: String,
    pub joined_ms: u64,
    pub last_ms: u64,
}

impl Host {
    /// As it is shown: never its key's hash.
    pub fn shown(&self) -> Value {
        json!({ "id": self.id, "runner": self.runner, "name": self.machine.name, "os": self.machine.os, "arch": self.machine.arch, "cpus": self.machine.cpus,
            "memory_mb": self.machine.memory_mb, "version": self.machine.version, "by": self.by, "joined_ms": self.joined_ms, "last_ms": self.last_ms })
    }
}

fn error(status: u16, text: &str) -> Response { Response::json(&json!({ "error": text })).with_status(status) }

async fn get<T: serde::de::DeserializeOwned>(store: &dyn Store, key: &str) -> Result<Option<T>> {
    Ok(store.get(key).await?.and_then(|v| serde_json::from_str(&v).ok()))
}

/// The joins waiting now (those whose ten minutes are up are not).
async fn waiting(store: &dyn Store, now: u64) -> Result<Vec<Join>> {
    Ok(store.list("hjoin:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Join>(&v).ok()).filter(|j| now < j.at_ms + JOIN_MS).collect())
}

/// A computer asks to join: it is given a code to show and a secret of its own to ask with.
pub async fn join(store: &dyn Store, now: u64, body: &[u8]) -> Result<Response> {
    let Some(machine) = serde_json::from_slice::<Value>(body).ok().and_then(|v| Machine::of(&v)) else { return Ok(error(400, "Say the computer's name, os (macos or linux), arch (arm64 or x64), cpus, memory_mb and version")) };
    if waiting(store, now).await?.len() >= MAX_WAITING { return Ok(error(429, "Too many computers are waiting to be approved: try again in a few minutes")) }
    let device = hex(&random_bytes(32));
    let join = Join { code: new_code(), device_hash: sha256_hex(device.as_bytes()), machine, at_ms: now, approved: None };
    // (A code already waiting, by chance: another.)
    if !store.swap_until(&format!("hjoin:{}", join.code), None, serde_json::to_string(&join).unwrap_or_default(), Some(now + JOIN_MS)).await? { return Ok(error(503, "Try again")) }
    Ok(Response::json(&json!({ "code": join.code, "device": device, "poll_s": POLL_S, "until_ms": now + JOIN_MS })))
}

/// A computer waiting asks again: not yet (202), gone (404: its ten minutes are up, or another took its key), or its
/// host key, once.
pub async fn poll(store: &dyn Store, now: u64, body: &[u8]) -> Result<Response> {
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    let (Some(code), Some(device)) = (v["code"].as_str().and_then(code_of), v["device"].as_str()) else { return Ok(error(400, "Say the code and the device secret it came with")) };
    let at = format!("hjoin:{code}");
    let Some(kept) = store.get(&at).await? else { return Ok(error(404, "This code is not waiting: ask for another")) };
    let Ok(join) = serde_json::from_str::<Join>(&kept) else { return Ok(error(404, "This code is not waiting: ask for another")) };
    if !safe_eq(sha256_hex(device.as_bytes()).as_bytes(), join.device_hash.as_bytes()) { return Ok(error(404, "This code is not waiting: ask for another")) }
    // (Its record goes by itself: it was kept with its end.)
    if now >= join.at_ms + JOIN_MS { return Ok(error(404, "This code's ten minutes are up: ask for another")) }
    let Some(approval) = join.approved.clone() else { return Ok(Response::json(&json!({ "waiting": true, "poll_s": POLL_S })).with_status(202)) };
    // (Taken once: a second ask, at the same moment, finds it gone.)
    if !store.swap(&at, Some(&kept), "{}".into()).await? { return Ok(error(404, "This code was used: ask for another")) }
    store.delete(&at).await?;
    let key = format!("{KEY_PREFIX}{}", hex(&random_bytes(32)));
    let host = Host { id: format!("h{}", random_id(11)), runner: approval.runner, machine: join.machine, key_hash: sha256_hex(key.as_bytes()), by: approval.by.clone(), joined_ms: now, last_ms: now };
    store.put(&format!("host:{}", host.id), serde_json::to_string(&host).unwrap_or_default()).await?;
    store.put(&format!("hkey:{}", host.key_hash), host.id.clone()).await?;
    change(store, now, &approval.by, &format!("host {} joined {}", host.id, host.runner), Value::Null, host.shown()).await?;
    Ok(Response::json(&json!({ "host": host.id, "runner": host.runner, "key": key })))
}

/// A person approves a code waiting, into one of the CI's runners of computers.
pub async fn approve(store: &dyn Store, now: u64, body: &[u8], by: &str, runners: &[String]) -> Result<Response> {
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    let Some(code) = v["code"].as_str().and_then(code_of) else { return Ok(error(400, "A code is eight letters, as the computer shows it (BCDF-GHJK)")) };
    let runner = v["runner"].as_str().unwrap_or_default();
    if !runners.iter().any(|r| r == runner) {
        let said = if runners.is_empty() { "This CI has no runner of your own computers yet".to_string() } else { format!("Say which runner: {}", runners.join(", ")) };
        return Ok(error(400, &said))
    }
    let at = format!("hjoin:{code}");
    let Some(kept) = store.get(&at).await? else { return Ok(error(404, "No computer is waiting with this code")) };
    let Some(mut join) = serde_json::from_str::<Join>(&kept).ok().filter(|j| now < j.at_ms + JOIN_MS) else { return Ok(error(404, "No computer is waiting with this code")) };
    if join.approved.is_some() { return Ok(error(409, "This code is approved already")) }
    join.approved = Some(Approval { runner: runner.to_string(), by: by.to_string(), at_ms: now });
    if !store.swap(&at, Some(&kept), serde_json::to_string(&join).unwrap_or_default()).await? { return Ok(error(409, "This code is approved already")) }
    Ok(Response::json(&json!({ "ok": true, "code": code, "runner": runner, "name": join.machine.name })))
}

/// The computers joined, and those waiting for an approval.
pub async fn list(store: &dyn Store, now: u64) -> Result<Response> {
    let mut hosts: Vec<Host> = store.list("host:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    hosts.sort_by(|a, b| (&a.runner, &a.machine.name, &a.id).cmp(&(&b.runner, &b.machine.name, &b.id)));
    let waiting: Vec<Value> = waiting(store, now).await?.into_iter().filter(|j| j.approved.is_none())
        .map(|j| json!({ "code": j.code, "name": j.machine.name, "os": j.machine.os, "arch": j.machine.arch, "cpus": j.machine.cpus, "memory_mb": j.machine.memory_mb, "until_ms": j.at_ms + JOIN_MS })).collect();
    Ok(Response::json(&json!({ "hosts": hosts.iter().map(Host::shown).collect::<Vec<_>>(), "waiting": waiting, "now_ms": now })))
}

/// A computer taken out: its key ends at once.
pub async fn delete(store: &dyn Store, now: u64, id: &str, by: &str) -> Result<Response> {
    let Some(host) = get::<Host>(store, &format!("host:{id}")).await? else { return Ok(error(404, "No such computer")) };
    store.delete(&format!("hkey:{}", host.key_hash)).await?;
    store.delete(&format!("host:{id}")).await?;
    change(store, now, by, &format!("host {id} removed from {}", host.runner), host.shown(), Value::Null).await?;
    Ok(Response::json(&json!({ "ok": true, "host": id })))
}

/// The computer a host key is, if it is one this CI has.
pub async fn of_key(store: &dyn Store, given: &str) -> Result<Option<Host>> {
    if !given.starts_with(KEY_PREFIX) { return Ok(None) }
    let hash = sha256_hex(given.as_bytes());
    let Some(id) = store.get(&format!("hkey:{hash}")).await? else { return Ok(None) };
    Ok(get::<Host>(store, &format!("host:{id}")).await?.filter(|h| safe_eq(h.key_hash.as_bytes(), hash.as_bytes())))
}

/// A computer says it is there: when it was last heard from is kept (a minute apart at most).
pub async fn hello(store: &dyn Store, now: u64, given: &str) -> Result<Response> {
    let Some(mut host) = of_key(store, given).await? else { return Ok(error(401, "This computer's key is not one this CI takes: it was removed. Join it again with `superci-host serve`")) };
    if now >= host.last_ms + 60_000 {
        host.last_ms = now;
        store.put(&format!("host:{}", host.id), serde_json::to_string(&host).unwrap_or_default()).await?;
    }
    Ok(Response::json(&json!({ "host": host.id, "runner": host.runner })))
}

/// An entry in the record of changes: who (the device that did it), what, when, before and after.
pub async fn change(store: &dyn Store, now: u64, who: &str, what: &str, before: Value, after: Value) -> Result<()> {
    store.put(&format!("change:{now:015}-{}", random_id(6)), json!({ "at_ms": now, "who": who, "what": what, "before": before, "after": after }).to_string()).await
}

fn hex(bytes: &[u8]) -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() }
