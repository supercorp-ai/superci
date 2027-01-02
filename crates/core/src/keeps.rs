//! A control plane whose settings nothing around it keeps: one on a server of somebody's own. What a dashboard writes
//! through a cloud for the others (GitHub's App, GitLab's token, providers' keys, each computer's own key) it writes to
//! this one itself, with an Admin's key (`POST /config`). A setting is put or taken away, and never read back: `GET
//! /config` says which there are. Where they are kept is the runtime's to say (`Config::keeps`); a control plane in a cloud
//! has no such place, and its settings are changed with its cloud's sign-in.
//!
//! The first computer has no key yet. Whoever runs the server has its program print a code (`new_code`), and the computer
//! that code is typed on is let in, once, within the hour (`POST /join/code`).
//!
//! Dashboards of other versions ask this too: what is here only grows.
use std::collections::BTreeMap;

use async_trait::async_trait;
use serde_json::{json, Value};

use crate::crypto::{random_id, sha256_hex};
use crate::io::{Response, Result, Store};
use crate::people::{error, Asker, By};
use crate::plane::{read_key, Config, SETTINGS_MAX_BYTES};

/// Where a control plane's settings are, where it keeps them itself. (`Config::read_settings` reads them.)
#[async_trait(?Send)]
pub trait Keeps: Send + Sync {
    /// Puts each of these, or (none) takes it away: all of them, or none. The next request goes by them.
    async fn set(&self, changes: &[(String, Option<String>)]) -> Result<()>;
    /// The name of each there is, with when it was put.
    async fn names(&self) -> Result<Vec<(String, u64)>>;
}

/// The settings there can be, by their whole name; and by how it begins, what is after that being letters, digits and `_`.
const WHOLE: [&str; 14] = ["LABELS", "NAME", "GITHUB_APP", "GITLAB", "GITEA", "SIGN_IN_GITHUB", "SIGN_IN_GITLAB", "SIGN_IN_GITEA", "MACHINE", "AWS_CONNECT", "AWS_REGIONS", "AWS_NETWORKS", "CF_LOCATION", "CF_IMAGE"];
const BEGIN: [&str; 7] = ["GITHUB_APP_", "GITLAB_", "GITEA_", "SANDBOX_KEY_", "SECRET_", DEVICE, "READ_KEY_"];
const DEVICE: &str = "DEVICE_KEY_";

pub fn known(name: &str) -> bool {
    WHOLE.contains(&name) || BEGIN.iter().any(|p| name.strip_prefix(p).is_some_and(|rest| (1..=120).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')))
}

/// The most said in one request, and the longest a computer's key may last from now: 90 days (`people`: a teammate's as long).
const AT_ONCE: usize = 200;
const DEVICE_MS: u64 = 7_776_000_000;
/// The fewest characters of a computer's key: nobody can guess one of them.
const KEY_LEAST: usize = 32;

/// When a computer's key ends, by its name (`DEVICE_KEY_<unix seconds>_<random>`).
fn ends(name: &str) -> Option<u64> { let (until, its) = name.strip_prefix(DEVICE)?.split_once('_')?; until.parse::<u64>().ok().filter(|_| !its.is_empty())?.checked_mul(1000) }

/// Why a computer's key is not one that can be put, if so.
fn no_key(now: u64, name: &str, key: &str) -> Option<&'static str> {
    match ends(name) {
        None => Some("A computer's key is named DEVICE_KEY_, when it ends (unix seconds), _ and a word of its own"),
        Some(end) if end <= now || end > now + DEVICE_MS => Some("A computer's key lasts at most 90 days from now"),
        Some(_) => (key.len() < KEY_LEAST).then_some("A computer's key has at least 32 characters"),
    }
}

/// Why one may not be put or taken away by whoever asks, if so.
fn refused(now: u64, who: &Asker, name: &str, value: Option<&str>) -> Option<(u16, String)> {
    let no = |status: u16, said: &str| Some((status, said.to_string()));
    // (With it everything here is handed out, keys too: see `ControlPlane::move_out`. Whoever holds a key of the CI's
    // does not hold the server.)
    if name == "MOVE_TOKEN" { return no(403, "Leaving for another control plane is begun on the server this one runs on, not from here") }
    if !known(name) { return Some((400, format!("{} is no setting kept here", name.chars().take(80).collect::<String>()))) }
    let value = value?;
    if value.len() >= SETTINGS_MAX_BYTES { return no(413, "a setting longer than 60 kB") }
    let (device, read) = (name.starts_with(DEVICE), name.starts_with("READ_KEY_"));
    // (A key made here is nobody's: it would stay with an Admin who is let go. A person's own go with them, see `people`.)
    if (device || read) && who.by != By::Device { return no(403, "A person's keys are made as theirs (POST /keys), and their computer joins as theirs (superci join)") }
    if device { return no_key(now, name, value).and_then(|why| no(400, why)) }
    if read && read_key(name, value).is_none() { return no(400, "A key to read with is named READ_KEY_, when it ends (unix seconds), _ and its name, and kept as its SHA-256") }
    None
}

/// What is asked where settings are changed in another way, by what there is.
const ELSEWHERE: &str = "This control plane's settings are kept by the cloud it runs in: they are changed with its sign-in there";

/// The computers' keys that have ended: of no use to anyone, they go with the next change.
fn over(c: &Config, now: u64) -> impl Iterator<Item = (String, Option<String>)> + '_ {
    c.device_key_names.iter().filter(move |(n, _)| ends(n).is_some_and(|end| end <= now)).map(|(n, _)| (n.clone(), None))
}

/// `POST /config`: `{ "NAME": "value", "OTHER": null }`: each put, or (null) taken away, all of them or none.
pub async fn change(c: &Config, now: u64, raw: &[u8], who: &Asker) -> Result<Response> {
    let Some(keeps) = &c.keeps else { return Ok(error(409, ELSEWHERE)) };
    let asked = serde_json::from_slice::<BTreeMap<String, Option<String>>>(raw).ok().filter(|a| (1..=AT_ONCE).contains(&a.len()));
    let Some(asked) = asked else { return Ok(error(400, "Settings are said as { \"NAME\": \"value\" }, and null for one to take away: 200 at most")) };
    if let Some((status, why)) = asked.iter().find_map(|(name, value)| refused(now, who, name, value.as_deref())) { return Ok(error(status, &why)) }
    let changes: Vec<(String, Option<String>)> = over(c, now).filter(|(n, _)| !asked.contains_key(n)).collect::<Vec<_>>().into_iter().chain(asked).collect();
    keeps.set(&changes).await.map(|()| Response::json(&json!({ "ok": true })))
}

/// `GET /config`: the settings there are, each with when it was put, and never what it is.
pub async fn names(c: &Config) -> Result<Response> {
    let Some(keeps) = &c.keeps else { return Ok(error(409, ELSEWHERE)) };
    let all = keeps.names().await?;
    Ok(Response::json(&json!({ "settings": all.into_iter().map(|(name, at)| json!({ "name": name, "set_ms": at })).collect::<Vec<_>>() })))
}

/// What is run on its server for a code (its Compose file calls it `control-plane`).
pub const CODE: &str = "docker compose exec control-plane superci-control-plane code";
/// How long a code is good for.
pub const CODE_MS: u64 = 3_600_000;
fn kept_as(code: &str) -> String { format!("pcode:{}", sha256_hex(code.as_bytes())) }
const USED: &str = "used";

/// A code for a computer with no key yet, good once and for an hour: for the control plane's own program to print where
/// whoever runs it reads that. (Of 26 letters and digits nobody guesses one, and it is kept only as its SHA-256.)
pub async fn new_code(store: &dyn Store, now: u64) -> Result<String> {
    let code = random_id(26);
    store.put_until(&kept_as(&code), (now + CODE_MS).to_string(), now + CODE_MS).await.map(|()| code)
}

/// What a computer is told that asks to join a CI with no people (`POST /join`): how one comes here.
pub fn nobody_yet(c: &Config) -> &'static str {
    if c.keeps.is_none() { return "This CI has no people yet: whoever looks after it adds them first (superci people create)" }
    "This CI has no people yet. Whoever runs its server joins with the code its control plane prints (superci join and its address, with --code=), and adds the others (superci people create)"
}

/// `POST /join/code`: a computer with such a code, or with a key that is taken here already, puts its own key:
/// `{ code, name, key }`, named and made as a dashboard does for every control plane (`DEVICE_KEY_<ends>_<random>`). The
/// control plane's id. Asked again with the same key, as an answer may be lost on the way, it is there already.
pub async fn join(c: &Config, store: &dyn Store, now: u64, raw: &[u8]) -> Result<Response> {
    let Some(keeps) = &c.keeps else { return Ok(error(409, "A computer comes to this control plane with the sign-in of the cloud it runs in (superci login), or joins where its team's dashboard is (superci join)")) };
    let v: Value = serde_json::from_slice(raw).unwrap_or_default();
    let text = |k: &str| v[k].as_str().unwrap_or_default().trim();
    let (code, name, key) = (text("code"), text("name"), text("key"));
    if let Some(why) = no_key(now, name, key) { return Ok(error(400, why)) }
    if !known(name) { return Ok(error(400, "A computer's key is named with letters, digits and _")) }
    let there = Ok(Response::json(&json!({ "ok": true, "plane": c.plane_id })));
    if takes(c, now, key) { return there }
    // (A standing key of whoever runs the server, say: it may put others, see `change`.)
    let at = kept_as(code);
    let was = if takes(c, now, code) { None } else {
        let was = store.get(&at).await?.filter(|until| until.parse::<u64>().is_ok_and(|until| now < until));
        // (Once: of two that come with it at the same moment, one is let in.)
        match was { Some(was) if store.swap_until(&at, Some(&was), USED.into(), Some(now + CODE_MS)).await? => Some(was), _ => return Ok(error(404, "This code is over, or was used already")) }
    };
    let changes: Vec<(String, Option<String>)> = over(c, now).chain([(name.to_string(), Some(key.to_string()))]).collect();
    let put = keeps.set(&changes).await;
    // (Not put: the code is good still.)
    if let (Err(_), Some(was)) = (&put, was) { let until = was.parse().unwrap_or(now); let _ = store.put_until(&at, was, until).await; }
    put.and(there)
}

/// Whether a computer's key is taken here now.
fn takes(c: &Config, now: u64, key: &str) -> bool { key.len() >= KEY_LEAST && c.device_keys.iter().any(|(until, k)| now < *until && crate::crypto::safe_eq(k.as_bytes(), key.as_bytes())) }

#[cfg(test)]
mod tests {
    use super::*;

    /// A key is taken while its time lasts, whole, and by no other.
    #[test]
    fn a_key_is_taken_until_its_time_is_over() {
        let (key, other) = ("k".repeat(KEY_LEAST), "o".repeat(KEY_LEAST));
        let mut c = Config::new("acme".into());
        c.device_keys = vec![(1_000, key.clone()), (u64::MAX, "short".into())];
        assert!(takes(&c, 999, &key) && !takes(&c, 1_000, &key) && !takes(&c, 999, &other) && !takes(&c, 999, "short"));
    }

    /// A computer's key lasts from a moment to 90 days, both told to the millisecond.
    #[test]
    fn a_computers_key_lasts_90_days_at_most() {
        let (key, now) = ("k".repeat(KEY_LEAST), 1_790_000_000_000);
        let of = |end_s: u64, now: u64| no_key(now, &format!("DEVICE_KEY_{end_s}_A"), &key);
        let (soon, last) = (1_790_000_001, 1_790_000_000 + 90 * 86_400);
        assert_eq!((of(soon, now), of(last, now)), (None, None));
        assert!(of(soon, now + 1_000).is_some() && of(last, now - 1).unwrap().contains("at most 90 days"));
    }

    /// Whatever a control plane reads of its settings can be put here, but for what is written another way: where jobs run
    /// and the launchers (`POST /settings`, its own record), the token of a move (on the server itself), and whether one in
    /// AWS runs jobs there.
    #[test]
    fn every_setting_that_is_read_can_be_put_here() {
        let src = include_str!("plane.rs");
        let reads = src.split_once("pub fn read_settings(").unwrap().1.split_once("\n    }\n").unwrap().0;
        let said = |by: &str| reads.split(by).skip(1).filter_map(|r| r.split_once("\")").map(|(name, _)| name.to_string())).collect::<std::collections::BTreeSet<_>>();
        let (mut whole, begin) = (said("get(\""), said("named(\""));
        // (Each application to sign in with is read by what it is with: see `signin::applications`.)
        whole.extend(crate::signin::WITH.iter().map(|w| w.setting().to_string()));
        let elsewhere = ["AWS_RUNNERS", "LAUNCHERS", "MOVE_TOKEN", "ROUTING"];
        assert_eq!(whole.iter().map(String::as_str).filter(|n| !known(n)).collect::<Vec<_>>(), elsewhere);
        assert!(whole.len() == WHOLE.len() + elsewhere.len() && begin.len() == BEGIN.len() - 1, "{whole:?} {begin:?}");
        assert!(begin.iter().all(|p| known(&format!("{p}1"))) && crate::sandboxes::KEYED.iter().all(|s| known(&s.secret())), "{begin:?}");
    }
}
