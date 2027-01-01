//! A control plane on a server of somebody's own (`crates/plane-server`): a program apart from this one, known by its
//! address, and asked with this computer's key alone. What is written through a cloud for the others is written to it
//! itself (`superci_core::keeps`); its program is looked after on its server, and nothing here reaches that.
use serde_json::{json, Value};

use crate::cloudflare::{health, plane_key, plane_send};
use crate::plane::Plane;
use crate::Result;

/// What is run on its server (the Compose file's control plane is called `control-plane`): for a code that lets a
/// computer in, for the token a move away takes, for a new version, and to end it.
pub const CODE: &str = "docker compose exec control-plane superci-control-plane code";
pub const LEAVE: &str = "docker compose exec control-plane superci-control-plane leave";
pub const UPDATE: &str = "docker compose pull && docker compose up -d";
pub const END: &str = "docker compose down --volumes";

/// How long a computer's key lasts there, and with how much of that left it is renewed: whoever opens SuperCI once in
/// two and a half months stays in. (A control plane takes one for 90 days at most, by its own clock.)
pub const KEY_DAYS: u64 = 89;
pub const RENEWED_DAYS: u64 = 80;

/// Why one does not take this computer's key, and the way back in.
pub fn key_over(url: &str) -> String {
    format!("The control plane at {url} does not take this computer's key (it ended, or was taken away). On its server, `{CODE}` prints a code; then `superci join {url} --code=CODE` lets this computer in again.")
}

/// What it answered, as an error: its own words, where it said why.
fn no(url: &str, status: u16, said: &Value) -> String {
    match (status, said["error"].as_str()) {
        (401, _) => key_over(url),
        (_, Some(why)) => format!("{}.", why.trim_end_matches('.')),
        _ => format!("The control plane at {url} answered {status}."),
    }
}

/// Puts a setting, or (none) takes it away.
pub fn set(url: &str, key: &str, name: &str, value: Option<&str>) -> Result<()> {
    match plane_send("POST", url, key, "/config", &json!({ name: value })) { (200, _) => Ok(()), (status, said) => Err(no(url, status, &said)) }
}

/// The names of the settings it keeps.
pub fn names(url: &str, key: &str) -> Result<Vec<String>> {
    match plane_send("GET", url, key, "/config", &Value::Null) {
        (200, v) => Ok(v["settings"].as_array().into_iter().flatten().filter_map(|s| s["name"].as_str().map(str::to_string)).collect()),
        (status, said) => Err(no(url, status, &said)),
    }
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
        (status, said) => Err(no(url, status, &said)),
    }
}
