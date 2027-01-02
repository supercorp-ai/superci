//! A control plane on a server of somebody's own (`crates/plane-server`): a program apart from this one, known by its
//! address, and asked with this computer's key alone. What is written through a cloud for the others is written to it
//! itself (`superci_core::keeps`); its program is looked after on its server, and nothing here reaches that.
use serde_json::{json, Value};

use crate::cloudflare::{asked_for, health, plane_get, plane_key, plane_post, plane_send};
use crate::plane::Plane;
use crate::Result;

/// What is run on its server (the Compose file's control plane is called `control-plane`): for a code that lets a
/// computer in, for the token a move away takes, for a new version, and to end it.
pub use superci_core::keeps::CODE;
pub const LEAVE: &str = "docker compose exec control-plane superci-control-plane leave";
pub const UPDATE: &str = "docker compose pull && docker compose up -d";
pub const END: &str = "docker compose down --volumes";

/// How long a computer's key lasts there, and with how much of that left it is renewed: whoever opens SuperCI once in
/// two and a half months stays in. (A control plane takes one for 90 days at most, by its own clock.)
pub const KEY_DAYS: u64 = 89;
pub const RENEWED_DAYS: u64 = 80;

/// Why one does not take this computer's key (`with`: what it was asked with), and the way back in: as whoever signed in
/// there came in, or with a code.
pub fn key_over(url: &str, with: &str) -> String {
    if asked_for(with, url).0.starts_with(superci_core::people::KEY_PREFIX) { return format!("The sign-in at {url} has ended (its time was over, or someone ended it). Sign in again: `superci join {url}`.") }
    format!("The control plane at {url} does not take this computer's key (it ended, or was taken away). On its server, `{CODE}` prints a code, which lets this computer in again: `superci join {url} --code=CODE`.")
}

/// What it answered, as an error: its own words, where it said why.
fn no(url: &str, with: &str, status: u16, said: &Value) -> String {
    match (status, said["error"].as_str()) {
        (401, _) => key_over(url, with),
        (_, Some(why)) => format!("{}.", why.trim_end_matches('.')),
        _ => format!("The control plane at {url} answered {status}."),
    }
}

/// Brings the program of one that does so itself to that version: it takes it, tries it, and goes on as it was where that
/// does not work, which is said as an error. `step`: 0 while it is taken, 1 while it is tried.
pub fn updates(url: &str, key: &str, to: &str, step: &dyn Fn(usize)) -> Result<()> {
    plane_post(url, key, "/update", &json!({ "version": to }))?;
    // (It answers nobody while one is tried.)
    for _ in 0..UPDATES_WITHIN_S {
        crate::aws::pause(1000);
        if health(url).is_some_and(|h| h["version"] == to) { return Ok(()) }
        let said = plane_get(url, key, "/update").unwrap_or_default();
        if let Some(why) = said["failed"]["why"].as_str() { return Err(format!("{}. It goes on with the version it had.", why.trim_end_matches('.'))) }
        step(usize::from(said["step"] != "taking"));
    }
    Err(format!("The control plane at {url} did not come back as {to} in ten minutes. Its log says why: docker compose logs control-plane"))
}
const UPDATES_WITHIN_S: usize = 600;

/// Puts a setting, or (none) takes it away.
pub fn set(url: &str, key: &str, name: &str, value: Option<&str>) -> Result<()> {
    match plane_send("POST", url, key, "/config", &json!({ name: value })) { (200, _) => Ok(()), (status, said) => Err(no(url, key, status, &said)) }
}

/// Whether one takes this computer's key now; none where it does not say (it does not answer, or not as itself).
pub fn takes(url: &str, key: &str) -> Option<bool> {
    match plane_send("GET", url, key, "/config", &Value::Null).0 { 200 => Some(true), 401 => Some(false), _ => None }
}

/// The one at an address, as it says of itself to anyone.
pub fn at(url: &str) -> Result<Plane> {
    let said = health(url).unwrap_or_default();
    let id = said["plane"].as_str().filter(|id| !id.is_empty()).ok_or_else(|| format!("No control plane answers at {url}. Is it started, and is this its address (SUPERCI_ADDRESS)?"))?;
    Ok(Plane::Server { url: url.to_string(), plane_id: id.to_string(), label: said["label"].as_str().unwrap_or("superci").to_string() })
}

/// Lets this computer in with a code its server printed: its folder's key, under that name, is taken there from now on.
pub fn lets_in(url: &str, code: &str, name: &str, key: &str) -> Result<()> {
    match plane_send("POST", url, "", "/join/code", &json!({ "code": code.trim(), "name": name, "key": plane_key(key, url) })) {
        (200, _) => Ok(()),
        (404, _) => Err(format!("That code is over, or was used already. On the server, `{CODE}` prints another.")),
        (status, said) => Err(no(url, key, status, &said)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// What one answers is said as it meant it: a key it does not take with the way back in, its own words where it had any,
    /// and else the number; and a key is said not to be taken only where it said so itself.
    #[test]
    fn what_a_server_answers_is_said_as_it_meant_it() {
        let says = Arc::new(Mutex::new((200, "{}")));
        let its = says.clone();
        let at = superci_testkit::front_refusing("http://127.0.0.1:9", move |_, _| { let (status, said) = *its.lock().unwrap(); Some((status, said.into())) });
        for (answer, put, taken) in [
            ((200, "{}"), None, Some(true)),
            ((401, r#"{"error":"Not signed in"}"#), Some(key_over(&at, "key")), Some(false)),
            ((400, r#"{"error":"There is no such setting."}"#), Some("There is no such setting.".to_string()), None),
            ((503, "a page of what is in front of it"), Some(format!("The control plane at {at} answered 503.")), None),
        ] {
            *says.lock().unwrap() = answer;
            assert_eq!((set(&at, "key", "NAME", Some("Acme")).err(), takes(&at, "key"), lets_in(&at, "a-code", "DEVICE_KEY_1_A", "key").err()), (put.clone(), taken, put), "{answer:?}");
        }
        *says.lock().unwrap() = (404, r#"{"error":"Not found"}"#);
        assert!(lets_in(&at, "a-code", "DEVICE_KEY_1_A", "key").unwrap_err().contains("is over, or was used already"));
    }
}
