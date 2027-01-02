//! The people of a CI: who asks, what each may do, and the keys they made.
//!
//! Whoever asks is one thing (`Asker`), however they came: said by the runtime (`Config::asker`: a front of its own that
//! signs people in), by a person's own key, by a computer signed in to the CI's cloud (its device key: an Admin), or by such
//! a computer for a person (`AS`: a team's dashboard, where people sign in). What it may ask is one table (`NEEDS`): a route
//! that is not in it is asked by nobody.
//!
//! Kept in the store: `person:<id>`, `access` (who comes in by themselves, and where the team's dashboard is), `pkey:<hash>`
//! (a person's key, kept only as its SHA-256), `pseen:<hash>` (when it was last used), `phere:<id>` (when a person was last
//! here) and `pjoin:<CODE>` (a computer waiting to be approved as somebody's).
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::crypto::{random_bytes, safe_eq, sha256_hex};
use crate::io::{get_json, Response, Result, Store};

/// What someone may do in a CI: look; also cancel, clear and start runs; change everything.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role { Viewer, Operator, Admin }

impl Role {
    pub const ALL: [Role; 3] = [Role::Viewer, Role::Operator, Role::Admin];
    pub fn name(self) -> &'static str { match self { Role::Viewer => "Viewer", Role::Operator => "Operator", Role::Admin => "Admin" } }
    /// What someone with it is.
    pub fn one(self) -> &'static str { match self { Role::Viewer => "a Viewer", Role::Operator => "an Operator", Role::Admin => "an Admin" } }
    pub fn word(self) -> &'static str { match self { Role::Viewer => "viewer", Role::Operator => "operator", Role::Admin => "admin" } }
    pub fn of(word: &str) -> Option<Role> { Role::ALL.into_iter().find(|r| r.word() == word) }
}

/// What a route needs of whoever asks it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    /// Nobody: a code host, a job's machine or somebody's computer, each with a proof the route itself checks.
    Nobody,
    Viewer,
    /// Someone themself, whatever their role: not a key made to read or to start runs.
    Person,
    /// An Operator, or a key made to start runs.
    Run,
    Operator,
    Admin,
}

/// Every route, and who may ask it. (`*`: any method, or one step of a path; `**`: all that follows.)
const NEEDS: &[(&str, &str, Need)] = &[
    ("GET", "/.well-known/openid-configuration", Need::Nobody), ("GET", "/.well-known/jwks.json", Need::Nobody), ("GET", "/health", Need::Nobody),
    ("POST", "/webhook", Need::Nobody), ("POST", "/gitlab/webhook", Need::Nobody), ("POST", "/gitea/webhook", Need::Nobody), ("POST", "/gitea/check", Need::Nobody), ("POST", "/aws/callback", Need::Nobody),
    ("POST", "/interrupted", Need::Nobody), ("POST", "/hello", Need::Nobody), ("POST", "/carrier", Need::Nobody), ("POST", "/runner-check", Need::Nobody),
    ("POST", "/hosts/join", Need::Nobody), ("POST", "/hosts/join/poll", Need::Nobody), ("POST", "/hosts/leave", Need::Nobody), ("POST", "/hosts/hello", Need::Nobody), ("POST", "/hosts/xcodes/again", Need::Nobody),
    ("*", "/runner/**", Need::Nobody), ("GET", "/cache/**", Need::Nobody), ("POST", "/cache/**", Need::Nobody),
    ("POST", "/join", Need::Nobody), ("POST", "/join/poll", Need::Nobody), ("POST", "/join/code", Need::Nobody),
    ("GET", "/update", Need::Viewer), ("POST", "/update", Need::Admin),
    ("GET", "/signin", Need::Nobody), ("GET", "/signin/*", Need::Nobody), ("POST", "/signin/key", Need::Nobody),

    ("GET", "/me", Need::Viewer), ("GET", "/status", Need::Viewer), ("GET", "/job", Need::Viewer), ("GET", "/job/log", Need::Viewer), ("GET", "/jobs", Need::Viewer),
    ("GET", "/run", Need::Viewer), ("GET", "/runs", Need::Viewer), ("GET", "/runs/*", Need::Viewer), ("GET", "/runs/*/log", Need::Viewer), ("GET", "/runs/*/artifacts", Need::Viewer),
    ("GET", "/workflows", Need::Viewer), ("GET", "/labels/check", Need::Viewer), ("GET", "/hosts", Need::Viewer), ("GET", "/caches", Need::Viewer), ("GET", "/images", Need::Viewer),
    ("GET", "/github/deliveries", Need::Viewer), ("GET", "/gitlab/projects", Need::Viewer), ("GET", "/gitea/repos", Need::Viewer), ("GET", "/people", Need::Viewer),
    // (Each person's own: see `keys_of`, `make_key` and `end_key`.)
    ("GET", "/keys", Need::Person), ("POST", "/keys", Need::Person), ("DELETE", "/keys/*", Need::Person), ("POST", "/join/approve", Need::Person),

    ("POST", "/runs", Need::Run), ("POST", "/runs/tree", Need::Run), ("POST", "/runs/*/cancel", Need::Run),

    ("GET", "/github/default-branch", Need::Operator), ("POST", "/caches/delete", Need::Operator), ("POST", "/images/forget", Need::Operator),
    ("POST", "/xcodes/again", Need::Operator), ("POST", "/hosts/*/clear", Need::Operator), ("POST", "/sandboxes/stop", Need::Operator),

    ("GET", "/config", Need::Admin), ("POST", "/config", Need::Admin), ("POST", "/settings", Need::Admin), ("POST", "/labels/ignore", Need::Admin), ("GET", "/secrets", Need::Admin), ("POST", "/keys/hello", Need::Admin), ("POST", "/hosts/approve", Need::Admin), ("DELETE", "/hosts/*", Need::Admin),
    ("POST", "/gitlab/projects", Need::Admin), ("POST", "/gitea/repos", Need::Admin), ("GET", "/github/public-repos", Need::Admin), ("GET", "/workflows/past", Need::Admin), ("POST", "/github/uninstall", Need::Admin), ("POST", "/leave", Need::Admin),
    ("POST", "/move/export", Need::Admin), ("POST", "/move/import", Need::Admin), ("POST", "/move/claim", Need::Admin), ("POST", "/move/away", Need::Admin),
    ("POST", "/aws/accounts", Need::Admin), ("POST", "/aws/forget", Need::Admin), ("POST", "/permissions/given", Need::Admin), ("POST", "/permissions/later", Need::Admin), ("POST", "/bills", Need::Admin), ("POST", "/costs", Need::Admin),
    ("POST", "/people", Need::Admin), ("POST", "/people/seen", Need::Admin), ("POST", "/people/access", Need::Admin), ("DELETE", "/people/*", Need::Admin),
];

/// Who may ask a route; none: nobody, there is no such route.
pub fn need(method: &str, path: &str) -> Option<Need> {
    let is = |pattern: &str| {
        if let Some(under) = pattern.strip_suffix("**") { return path.strip_prefix(under).is_some_and(|rest| !rest.is_empty()) }
        let (mut a, mut b) = (pattern.split('/'), path.split('/'));
        loop { match (a.next(), b.next()) { (None, None) => return true, (Some("*"), Some(step)) if !step.is_empty() => {} (Some(p), Some(step)) if p == step => {} _ => return false } }
    };
    // (A path said whole before one with a step left open: `/runs/tree` is no run called tree.)
    let of = |whole: bool| NEEDS.iter().find(|(m, p, _)| (*m == method || *m == "*") && p.contains('*') != whole && is(p)).map(|(_, _, n)| *n);
    of(true).or_else(|| of(false))
}

/// How whoever asks came.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum By {
    /// Nobody: a route that asks for none.
    Nobody,
    /// Signed in, on a page or with their own computer's key.
    Person,
    /// A computer signed in to the CI's cloud.
    Device,
    /// A key that only reads, and one that also starts runs and stops them.
    Read,
    Run,
}

/// Who asks something of a CI.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Asker {
    /// A person's id, or the name of a computer's key, or of a key with no person.
    pub id: String,
    /// What people read (empty: not known here, see `ControlPlane::called`).
    pub name: String,
    pub role: Role,
    pub by: By,
    /// The person's key it came with, by name, where it came with one.
    pub key: Option<String>,
}

impl Asker {
    pub fn person(p: &Person, role: Role) -> Asker { Asker { id: p.id.clone(), name: p.name.clone(), role, by: By::Person, key: None } }
    pub fn nobody() -> Asker { Asker { id: String::new(), name: String::new(), role: Role::Viewer, by: By::Nobody, key: None } }
    pub fn device(name: &str) -> Asker { Asker { id: name.into(), name: String::new(), role: Role::Admin, by: By::Device, key: None } }

    pub fn may(&self, need: Need) -> bool {
        match need {
            Need::Nobody => true,
            Need::Viewer => self.by != By::Nobody,
            Need::Person => matches!(self.by, By::Person | By::Device),
            Need::Run => self.by == By::Run || self.role >= Role::Operator,
            Need::Operator => self.role >= Role::Operator,
            Need::Admin => self.role >= Role::Admin,
        }
    }

    /// Who a run says it was started by: a key by its own name, else the person (none: a computer signed in to the CI's
    /// cloud).
    pub fn starts_as(&self) -> Option<&str> {
        match self.by { By::Read | By::Run => Some(self.key.as_deref().unwrap_or(&self.name)), By::Person => Some(&self.name), By::Device | By::Nobody => None }
    }

    /// In one word: a person by their name, a computer signed in to the CI's cloud by its key's.
    pub fn word(&self) -> &str { if self.name.is_empty() { &self.id } else { &self.name } }

    /// Why they may not, as they read it.
    pub fn refused(&self, need: Need) -> &'static str {
        match (self.by, need) {
            (By::Read | By::Run, _) => "This key reads (a run key also starts runs). What was asked is asked by its person: on the team's dashboard, or with their own computer's key.",
            (_, Need::Admin) => "Only an Admin can do this.",
            _ => "Only an Operator or an Admin can do this.",
        }
    }
}

/// The header a computer signed in to the CI's cloud says a person's id in, for whom it asks: they get what their role
/// gives and no more.
pub const AS: &str = "x-superci-as";

/// One of the CI's people.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Person {
    /// `gh:123`, `gl:gitlab.com:7`, `gt:git.acme.dev:7`, `ts:ann@acme.dev`: where they sign in, and who they are there for good.
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub login: String,
    #[serde(default, skip_serializing_if = "String::is_empty")] pub picture: String,
    /// None: kept out by an Admin, until one lets them in again.
    pub role: Option<Role>,
    /// Where they come in from by themselves (`github:acme`: see `Access`), and whether they own that. None: an Admin
    /// added them.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub from: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub owner: bool,
    /// An Admin said their role: what they are where they come from no longer changes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub by_hand: bool,
    pub added_ms: u64,
    /// When they last signed in; read with everyone (`listed`), when they were last here, to about ten minutes.
    #[serde(default)] pub last_ms: u64,
}

/// Who comes in by themselves, and where the team's dashboard is.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug, Default)]
pub struct Access {
    #[serde(default, skip_serializing_if = "Option::is_none")] pub at: Option<String>,
    /// By where they come from. One not here: an organization's or a group's owners are Admins and its members Viewers;
    /// from anywhere else nobody comes in by themselves.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub from: BTreeMap<String, Level>,
}

/// What an organization's owners and its other members are here (none: they do not come in by themselves).
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
pub struct Level { pub owner: Option<Role>, pub member: Option<Role> }

impl Access {
    pub fn level(&self, from: &str) -> Level {
        let known = ["github:", "gitlab:", "gitea:"].iter().any(|p| from.starts_with(p));
        self.from.get(from).copied().unwrap_or(if known { Level { owner: Some(Role::Admin), member: Some(Role::Viewer) } } else { Level { owner: None, member: None } })
    }
    fn role(&self, from: &str, owner: bool) -> Option<Role> { let l = self.level(from); if owner { l.owner } else { l.member } }
    /// What it gives somebody who is in (none of them: they are out). None: that is not by this, as an Admin said what they
    /// are, or that they are kept out.
    fn gives(&self, p: &Person) -> Option<Option<Role>> { p.from.as_deref().filter(|_| p.role.is_some() && !p.by_hand).map(|from| self.role(from, p.owner)) }
}

/// What a person's key is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Reads.
    Read,
    /// Reads, starts runs and stops them, while its person may.
    Run,
    /// Their own computer's: all they may do.
    Device,
    /// The team's dashboard's own, and nobody's: it signs people in, and asks for each as them (`AS`). It is made with a
    /// computer signed in to the CI's cloud, once, and after that with itself, so that a dashboard that is always on
    /// needs no such sign-in to go on.
    Server,
}

impl Kind {
    fn word(self) -> &'static str { match self { Kind::Read => "read", Kind::Run => "run", Kind::Device => "device", Kind::Server => "server" } }
}

/// A person's key (`person` empty: the team's dashboard's). It ends with its time, when someone ends it, and with its person.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub struct Key { pub name: String, pub kind: Kind, pub person: String, pub made_ms: u64, pub until_ms: u64 }

/// A computer waiting to be approved as somebody's, then approved (as whose, and until when its key lasts). `from`: which
/// network it asks from (see `hosts::mark_of`).
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
struct Join { code: String, secret_hash: String, name: String, at_ms: u64, #[serde(default, skip_serializing_if = "Option::is_none")] approved: Option<(String, u64)>, #[serde(default, skip_serializing_if = "String::is_empty")] from: String }

const DAY_MS: u64 = 86_400_000;
/// How long it is known when somebody was last here, and when a key was last used.
const SEEN_MS: u64 = 400 * DAY_MS;
/// How long a key may last, a read or run key and a computer's (or a dashboard's); and the most one person has at once.
const KEY_DAYS: (u64, u64) = (365, 90);
const KEYS_EACH: usize = 50;

pub(crate) fn error(status: u16, said: &str) -> Response { Response::json(&json!({ "error": said })).with_status(status) }
fn ok(v: Value) -> Result<Response> { Ok(Response::json(&v)) }
fn body(raw: &[u8]) -> Value { serde_json::from_slice(raw).unwrap_or_default() }
/// Text somebody gave to be read by others: on one line, and so much of it.
pub(crate) fn line(v: &Value, most: usize) -> String { v.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(most).collect::<String>().trim().to_string() }

/// What an id begins with: where somebody signs in (GitHub, GitLab, Gitea, Tailscale). Said with everyone (`GET /people`), so
/// that a dashboard knows what this control plane knows.
pub const WHERE: [&str; 4] = ["gh", "gl", "gt", "ts"];

/// An id as it may be kept (it is a part of a key in the store and of a path): where, then who.
pub fn valid_id(id: &str) -> bool {
    (4..=200).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._:+-".contains(&b)) && WHERE.iter().any(|p| id.split_once(':').is_some_and(|(at, _)| at == *p))
}

fn at(id: &str) -> String { format!("person:{id}") }

pub async fn person(store: &dyn Store, id: &str) -> Result<Option<Person>> { if valid_id(id) { Ok(read(store, id).await?.1) } else { Ok(None) } }

/// A person, with their record as it was read: what is said of them next is written over that alone (see `keep`).
async fn read(store: &dyn Store, id: &str) -> Result<(Option<String>, Option<Person>)> {
    let raw = store.get(&at(id)).await?;
    let p = raw.as_deref().filter(|v| *v != GONE).map(serde_json::from_str).transpose().map_err(|e| format!("{}: {e}", at(id)))?;
    Ok((raw, p))
}

/// What is in the record of somebody gone, until it goes by itself: gone is one write, over what was read of them, as
/// everything said of a person is.
const GONE: &str = "{}";
const GONE_MS: u64 = 3_600_000;
/// How many times something is said anew when somebody else said something of the same person, or of who comes in, at the
/// same moment; and what is answered then.
const TRIES: usize = 5;
const MEANWHILE: &str = "Somebody else changed this at the same moment. Try again";

/// Whoever asks, as they read it (`GET /me`): who they are here, their role, and what they may do.
pub fn me(who: &Asker, called: &str) -> Value {
    json!({ "id": who.id, "name": called, "role": who.role, "person": who.by == By::Person || who.key.is_some(), "key": who.key,
        "may": { "run": who.may(Need::Run), "operate": who.may(Need::Operator), "admin": who.may(Need::Admin) } })
}

/// Everyone, those kept out too: Admins first, then by name.
pub async fn all(store: &dyn Store) -> Result<Vec<Person>> {
    let mut out: Vec<Person> = store.list("person:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str(&v).ok()).collect();
    out.sort_by_key(|p| (std::cmp::Reverse(p.role), p.name.to_lowercase(), p.id.clone()));
    Ok(out)
}

/// Everyone, each with when they were last here (`GET /people`).
pub async fn listed(store: &dyn Store) -> Result<Vec<Person>> {
    let here: BTreeMap<String, u64> = store.list(HERE).await?.into_iter().filter_map(|(k, v)| Some((k[HERE.len()..].to_string(), v.parse().ok()?))).collect();
    let mut out = all(store).await?;
    for p in &mut out { p.last_ms = p.last_ms.max(here.get(&p.id).copied().unwrap_or(0)) }
    Ok(out)
}

/// When a person was last here: they asked for something themself, on a page or with their own computer.
const HERE: &str = "phere:";
pub async fn here(store: &dyn Store, now: u64, id: &str) -> Result<()> { store.put_until(&format!("{HERE}{id}"), now.to_string(), now + SEEN_MS).await }

pub async fn access(store: &dyn Store) -> Result<Access> { Ok(get_json(store, "access").await?.unwrap_or_default()) }

/// Keeps a person, if nobody else changed them since they were read (`was`: their record then): whether it did. (Someone
/// kept out by an Admin while they are looked up stays out.)
async fn keep(store: &dyn Store, was: Option<&str>, p: &Person) -> Result<bool> { store.swap(&at(&p.id), was, crate::io::json(p)).await }

const LAST: &str = "They are the last Admin. Make someone else one first.";
/// Whether anyone else is an Admin.
async fn another_admin(store: &dyn Store, than: &str) -> Result<bool> { Ok(all(store).await?.iter().any(|p| p.id != than && p.role == Some(Role::Admin))) }

/// Two Admins who put each other down at the same moment each saw the other as one: whoever finds none left once theirs is
/// done gives it back: by hand, where they come from may not give it any more. Whether that was so.
async fn stays_admin(store: &dyn Store, was: &Person) -> Result<bool> {
    if another_admin(store, "").await? { return Ok(false) }
    let stays = Person { by_hand: was.by_hand || access(store).await?.gives(was) != Some(was.role), ..was.clone() };
    for _ in 0..TRIES { if keep(store, read(store, &was.id).await?.0.as_deref(), &stays).await? { break } }
    Ok(true)
}

/// A person, or one kept out, as others read them.
pub fn shown(p: &Person) -> Value {
    json!({ "id": p.id, "name": p.name, "login": p.login, "picture": p.picture, "role": p.role, "from": p.from, "owner": p.owner, "by_hand": p.by_hand, "added_ms": p.added_ms, "last_ms": p.last_ms })
}

/// Ends every key of a person's: how many there were.
async fn keyless(store: &dyn Store, id: &str) -> Result<usize> {
    let theirs: Vec<String> = keys(store).await?.into_iter().filter(|(_, k)| k.person == id).map(|(h, _)| h).collect();
    for hash in &theirs { ended(store, hash).await? }
    Ok(theirs.len())
}

/// Someone gone, with their keys, if nobody else changed them since they were read: how many keys that was. None: somebody
/// did. (Their keys go first, so that whatever stops this half way, nobody gone still has one; and once more after, for one
/// made at the same moment, see `made_for`.)
async fn gone(store: &dyn Store, now: u64, id: &str, was: Option<&str>) -> Result<Option<usize>> {
    let theirs = keyless(store, id).await?;
    if !store.swap_until(&at(id), was, GONE.into(), Some(now + GONE_MS)).await? { return Ok(None) }
    store.delete(&format!("{HERE}{id}")).await?;
    Ok(Some(theirs + keyless(store, id).await?))
}

/// `POST /people/seen`: someone signed in where the CI's people do. `{ id, name, login, picture, from, owner }`: who they
/// are there, and what they come in by. Answered with them as they are here, or why they do not come in (403). `here:
/// false`: only what they are there was looked up again, without them: whoever is not one of the CI's people by then
/// (404) comes in by signing in, and not by that.
pub async fn seen(store: &dyn Store, now: u64, raw: &[u8]) -> Result<Response> {
    let v = body(raw);
    let id = v["id"].as_str().unwrap_or_default();
    if !valid_id(id) { return Ok(error(400, "Say who: id, and name")) }
    let (from, owner) = (v["from"].as_str().filter(|f| !f.is_empty() && f.len() <= 200).map(str::to_string), v["owner"] == true);
    for _ in 0..TRIES {
        let (access, (raw, was)) = (access(store).await?, read(store, id).await?);
        if was.is_none() && v["here"] == false { return Ok(error(404, "No such person here")) }
        let role = match &was {
            Some(p) if p.role.is_none() => return Ok(error(403, "An Admin of this CI keeps you out. Ask one to let you in.")),
            // (Someone an Admin added stays; one who came in from somewhere, and whose role an Admin said since, while they
            // are still there.)
            Some(p) if p.from.is_none() || (p.by_hand && from.is_some()) => p.role,
            _ => from.as_deref().and_then(|f| access.role(f, owner)),
        };
        let Some(role) = role else {
            if was.is_some() && gone(store, now, id, raw.as_deref()).await?.is_none() { continue }
            return Ok(error(403, "You are not one of this CI's people yet. Ask an Admin to add you."))
        };
        let text = |k: &str, most: usize| line(&v[k], most);
        let name = Some(text("name", 80)).filter(|n| !n.is_empty()).or_else(|| was.as_ref().map(|p| p.name.clone())).unwrap_or_else(|| id.to_string());
        let picture = Some(text("picture", 500)).filter(|p| p.starts_with("https://")).unwrap_or_default();
        let next = Person {
            id: id.into(), name, login: text("login", 80), picture, role: Some(role), owner,
            // (Someone an Admin added stays added, wherever they come from.)
            from: match &was { Some(p) if p.from.is_none() => None, _ => from.clone() },
            by_hand: was.as_ref().is_some_and(|p| p.by_hand), added_ms: was.as_ref().map_or(now, |p| p.added_ms),
            last_ms: if v["here"] == false { was.as_ref().map_or(0, |p| p.last_ms) } else { now },
        };
        if was.as_ref() != Some(&next) && !keep(store, raw.as_deref(), &next).await? { continue }
        // (Who comes in by themselves was changed meanwhile, for those who were in by then: this one goes by it too.)
        if self::access(store).await? != access { continue }
        return ok(json!({ "person": shown(&next) }))
    }
    Ok(error(503, MEANWHILE))
}

/// `POST /people`: someone added, or their role changed: `{ id, role }`, and for someone new `name` (and `login`,
/// `picture`). A `role` of `null` keeps them out.
pub async fn set(store: &dyn Store, now: u64, raw: &[u8], who: &Asker) -> Result<Response> {
    let v = body(raw);
    let id = v["id"].as_str().unwrap_or_default();
    if !valid_id(id) { return Ok(error(400, "Say who: gh:ID, gl:HOST:ID, gt:HOST:ID or ts:LOGIN")) }
    let role = match &v["role"] { Value::Null if v.as_object().is_some_and(|o| o.contains_key("role")) => None, Value::String(r) if Role::of(r).is_some() => Role::of(r), _ => return Ok(error(400, "A role is viewer, operator or admin")) };
    for _ in 0..TRIES {
        let (raw, was) = read(store, id).await?;
        let one_less = was.as_ref().filter(|p| p.role == Some(Role::Admin) && role != Some(Role::Admin) && who.by != By::Device);
        if one_less.is_some() && !another_admin(store, id).await? { return Ok(error(409, LAST)) }
        let name = Some(line(&v["name"], 80)).filter(|n| !n.is_empty()).or_else(|| was.as_ref().map(|p| p.name.clone())).unwrap_or_else(|| id.to_string());
        let or_was = |k: &str, most: usize, w: fn(&Person) -> &String| Some(line(&v[k], most)).filter(|t| !t.is_empty()).or_else(|| was.as_ref().map(|p| w(p).clone())).unwrap_or_default();
        let next = Person {
            id: id.into(), name, login: or_was("login", 80, |p| &p.login), picture: Some(or_was("picture", 500, |p| &p.picture)).filter(|p| p.starts_with("https://")).unwrap_or_default(), role,
            from: was.as_ref().and_then(|p| p.from.clone()), owner: was.as_ref().is_some_and(|p| p.owner), by_hand: true, added_ms: was.as_ref().map_or(now, |p| p.added_ms), last_ms: was.as_ref().map_or(0, |p| p.last_ms),
        };
        // (Kept first: from then on none of their keys is taken. See `with_key`.)
        if !keep(store, raw.as_deref(), &next).await? { continue }
        if let Some(p) = one_less { if stays_admin(store, p).await? { return Ok(error(409, LAST)) } }
        if role.is_none() { keyless(store, id).await?; }
        return ok(json!({ "person": shown(&next) }))
    }
    Ok(error(503, MEANWHILE))
}

/// `DELETE /people/ID`: someone gone, with their keys. (Who comes in by themselves comes in again, the next time they
/// sign in: to keep someone out, their role is taken away, see `set`.)
pub async fn remove(store: &dyn Store, now: u64, id: &str, who: &Asker) -> Result<Response> {
    if !valid_id(id) { return Ok(error(404, "No such person here")) }
    for _ in 0..TRIES {
        let (raw, Some(was)) = read(store, id).await? else { return Ok(error(404, "No such person here")) };
        let one_less = was.role == Some(Role::Admin) && who.by != By::Device;
        if one_less && !another_admin(store, id).await? { return Ok(error(409, LAST)) }
        let Some(keys) = gone(store, now, id, raw.as_deref()).await? else { continue };
        if one_less && stays_admin(store, &was).await? { return Ok(error(409, LAST)) }
        return ok(json!({ "ok": true, "keys_ended": keys }))
    }
    Ok(error(503, MEANWHILE))
}

/// `POST /people/access`: who comes in by themselves (`from`: for each place named, `{ owner, member }`, or `null` for as
/// it is unless said), and where the team's dashboard is (`at`). What is not said stays. Everyone who came from a place
/// gets what it gives now, but for those whose role an Admin said.
pub async fn set_access(store: &dyn Store, now: u64, raw: &[u8], who: &Asker) -> Result<Response> {
    let v = body(raw);
    for _ in 0..TRIES {
        let raw = store.get("access").await?;
        let was: Access = raw.as_deref().map(serde_json::from_str).transpose().map_err(|e| format!("access: {e}"))?.unwrap_or_default();
        let mut next = was.clone();
        if let Some(at) = v["at"].as_str() {
            if !(at.starts_with("https://") || at.starts_with("http://")) || at.len() > 300 { return Ok(error(400, "Where the team's dashboard is starts with https://")) }
            next.at = Some(at.trim_end_matches('/').to_string());
        }
        for (from, level) in v["from"].as_object().into_iter().flatten() {
            if from.is_empty() || from.len() > 200 { return Ok(error(400, "Where from?")) }
            match serde_json::from_value::<Option<Level>>(level.clone()) { Ok(Some(l)) => { next.from.insert(from.clone(), l); } Ok(None) => { next.from.remove(from); } Err(_) => return Ok(error(400, "Say what owners and members are: viewer, operator, admin or null")) }
        }
        if next != was {
            if who.by != By::Device && !all(store).await?.iter().any(|p| next.gives(p).unwrap_or(p.role) == Some(Role::Admin)) { return Ok(error(409, "That would leave no Admin. Make someone one by hand first.")) }
            if !store.swap("access", raw.as_deref(), crate::io::json(&next)).await? { continue }
        }
        // (Those who are in by now, also when it was said before, and that was broken off: whoever comes in meanwhile looks
        // at this again, see `seen`.)
        let (mut changed, mut were, mut holds) = (0, vec![], false);
        for _ in 0..TRIES {
            for p in all(store).await?.into_iter().filter(|p| next.gives(p).is_some_and(|role| role != p.role)) {
                match follows(store, now, &p.id, &next).await? { Some(it) => changed += usize::from(it), None => return Ok(error(503, MEANWHILE)) }
                were.extend(Some(p).filter(|p| p.role == Some(Role::Admin)));
            }
            // (Said otherwise meanwhile: what this one did last may be over what that one did. It goes by what holds now.)
            let is = self::access(store).await?;
            holds = is == next;
            if holds { break }
            next = is;
        }
        // (The other Admin there was as this began may be none by now: one of those who were by where they come from stays
        // one, by hand.)
        if let Some(p) = were.first().filter(|_| who.by != By::Device) { stays_admin(store, p).await?; }
        if !holds { return Ok(error(503, MEANWHILE)) }
        return ok(json!({ "access": next, "changed": changed }))
    }
    Ok(error(503, MEANWHILE))
}

/// Someone who came in from a place is what it gives now, or out: whether that changed them. None: they were changed again
/// and again meanwhile.
async fn follows(store: &dyn Store, now: u64, id: &str, access: &Access) -> Result<Option<bool>> {
    for _ in 0..TRIES {
        let (raw, Some(p)) = read(store, id).await? else { return Ok(Some(false)) };
        let Some(role) = access.gives(&p).filter(|role| *role != p.role) else { return Ok(Some(false)) };
        let done = match role { Some(_) => keep(store, raw.as_deref(), &Person { role, ..p }).await?, None => gone(store, now, id, raw.as_deref()).await?.is_some() };
        if done { return Ok(Some(true)) }
    }
    Ok(None)
}

/// Every person's key, by its hash.
async fn keys(store: &dyn Store) -> Result<Vec<(String, Key)>> {
    Ok(store.list("pkey:").await?.into_iter().filter_map(|(k, v)| Some((k["pkey:".len()..].to_string(), serde_json::from_str(&v).ok()?))).collect())
}

async fn ended(store: &dyn Store, hash: &str) -> Result<()> {
    store.delete(&format!("pkey:{hash}")).await?;
    store.delete(&format!("pseen:{hash}")).await
}

/// What a key is called where it is listed and ended: a part of its hash.
fn key_id(hash: &str) -> &str { &hash[..hash.len().min(16)] }

/// Whoever a person's key is of, as it may ask now: their role as it is now, and no more than the key is for. None: no
/// such key, or its time or its person is over.
pub async fn with_key(store: &dyn Store, now: u64, given: &str) -> Result<Option<(Asker, String)>> {
    if !given.starts_with(KEY_PREFIX) { return Ok(None) }
    let hash = sha256_hex(given.as_bytes());
    let Some(k) = get_json::<Key>(store, &format!("pkey:{hash}")).await?.filter(|k| now < k.until_ms) else { return Ok(None) };
    if k.kind == Kind::Server { return Ok(Some((Asker { name: format!("The dashboard at {}", k.name), ..Asker::device(&k.name) }, hash))) }
    let Some((p, role)) = person(store, &k.person).await?.and_then(|p| { let role = p.role?; Some((p, role)) }) else { return Ok(None) };
    let (role, by) = match k.kind { Kind::Device | Kind::Server => (role, By::Person), Kind::Run if role >= Role::Operator => (Role::Viewer, By::Run), _ => (Role::Viewer, By::Read) };
    Ok(Some((Asker { id: p.id, name: p.name, role, by, key: Some(k.name) }, hash)))
}

/// What a person's key begins with, and one their own computer has.
pub const KEY_PREFIX: &str = "superci_";
pub const DEVICE_KEY: &str = "superci_device_";

/// A key made, for a person or (`person` empty) the team's dashboard, and its hash.
async fn made(store: &dyn Store, now: u64, person: &str, kind: Kind, name: &str, until_ms: u64) -> Result<(String, String)> {
    let key = format!("{KEY_PREFIX}{}_{}", kind.word(), random_bytes(32).iter().map(|b| format!("{b:02x}")).collect::<String>());
    let hash = sha256_hex(key.as_bytes());
    // (Its record goes a day after it ends: until then a list says that it ended.)
    store.put_until(&format!("pkey:{hash}"), crate::io::json(&Key { name: name.into(), kind, person: person.into(), made_ms: now, until_ms }), until_ms + DAY_MS).await?;
    Ok((key, hash))
}

/// The same for a person. None: they are gone, or kept out, by the time it is there, and it is ended as their others were
/// (`keyless`, which may have been before this one was there).
async fn made_for(store: &dyn Store, now: u64, id: &str, kind: Kind, name: &str, until_ms: u64) -> Result<Option<(String, String)>> {
    let (key, hash) = made(store, now, id, kind, name, until_ms).await?;
    if person(store, id).await?.is_some_and(|p| p.role.is_some()) { return Ok(Some((key, hash))) }
    ended(store, &hash).await.map(|()| None)
}

/// Why a person can be given no more keys, if so.
async fn too_many(store: &dyn Store, now: u64, person: &str) -> Result<Option<Response>> {
    let n = keys(store).await?.iter().filter(|(_, k)| k.person == person && now < k.until_ms).count();
    Ok((n >= KEYS_EACH).then(|| error(409, &format!("That would be more than {KEYS_EACH} keys. End one no longer used first."))))
}

/// `POST /keys`: a read or run key for whoever asks: `{ kind, name, days }`; or the team's dashboard's own (`server`, its
/// name where it is), for a computer signed in to the CI's cloud or that dashboard itself. The key is in the answer, this
/// once.
pub async fn make_key(store: &dyn Store, now: u64, raw: &[u8], who: &Asker) -> Result<Response> {
    let v = body(raw);
    if v["kind"] == "server" {
        if who.by != By::Device { return Ok(error(403, "A dashboard's key is made by a computer signed in to the CI's cloud")) }
        let name = line(&v["name"], 100);
        if name.is_empty() { return Ok(error(400, "Where is the dashboard?")) }
        if let Some(full) = too_many(store, now, "").await? { return Ok(full) }
        let until = now + KEY_DAYS.1 * DAY_MS;
        let (key, hash) = made(store, now, "", Kind::Server, &name, until).await?;
        return ok(json!({ "id": key_id(&hash), "key": key, "name": name, "kind": Kind::Server, "until_ms": until }))
    }
    if who.by != By::Person { return Ok(error(403, "A key is made by a person who is signed in")) }
    let kind = match v["kind"].as_str() { Some("read") => Kind::Read, Some("run") => Kind::Run, _ => return Ok(error(400, "A key reads (read), or also starts runs (run)")) };
    if kind == Kind::Run && who.role < Role::Operator { return Ok(error(403, "Only an Operator or an Admin can make a key that starts runs.")) }
    let name = line(&v["name"], 40);
    if name.is_empty() { return Ok(error(400, "What is the key for?")) }
    let days = match &v["days"] { Value::Null => 30, d => match d.as_u64().filter(|d| (1..=KEY_DAYS.0).contains(d)) { Some(d) => d, None => return Ok(error(400, &format!("A key lasts 1 to {} days", KEY_DAYS.0))) } };
    if let Some(full) = too_many(store, now, &who.id).await? { return Ok(full) }
    let until = now + days * DAY_MS;
    let Some((key, hash)) = made_for(store, now, &who.id, kind, &name, until).await? else { return Ok(error(403, "You are not one of this CI's people any more.")) };
    ok(json!({ "id": key_id(&hash), "key": key, "name": name, "kind": kind, "until_ms": until }))
}

/// The keys of the CI's people: everyone's for an Admin, else one's own.
pub async fn keys_of(store: &dyn Store, now: u64, who: &Asker) -> Result<Vec<Value>> {
    let mut theirs: Vec<(String, Key)> = keys(store).await?.into_iter().filter(|(_, k)| now < k.until_ms && (who.role == Role::Admin || k.person == who.id)).collect();
    theirs.sort_by_key(|(h, k)| (std::cmp::Reverse(k.made_ms), h.clone()));
    let (names, seen): (Vec<String>, Vec<String>) = theirs.iter().map(|(h, k)| (at(&k.person), format!("pseen:{h}"))).unzip();
    let (names, seen) = (store.get_many(&names).await?, store.get_many(&seen).await?);
    Ok(theirs.iter().zip(names).zip(seen).map(|(((h, k), p), s)| json!({ "id": key_id(h), "name": k.name, "kind": k.kind, "person": k.person, "person_name": p.and_then(|p| serde_json::from_str::<Person>(&p).ok()).map(|p| p.name),
        "made_ms": k.made_ms, "until_ms": k.until_ms, "last_ms": s.and_then(|s| s.parse::<u64>().ok()) })).collect())
}

/// `DELETE /keys/ID`: a key ended: one's own, or anyone's by an Admin.
pub async fn end_key(store: &dyn Store, id: &str, who: &Asker) -> Result<Response> {
    let its = keys(store).await?.into_iter().find(|(h, k)| id.len() == 16 && key_id(h) == id && (who.role == Role::Admin || k.person == who.id));
    // (Another's key is not said to be there.)
    let Some((hash, _)) = its else { return Ok(error(404, "No such key of yours")) };
    ended(store, &hash).await?;
    ok(json!({ "ok": true }))
}

fn pjoin(code: &str) -> String { format!("pjoin:{code}") }

/// `POST /join`: a teammate's computer asks to work as them: it is given a code to show and a secret to ask with, and,
/// where the team has a dashboard, the page a person types the code on. `network`: where it asks from, and `given`: the
/// key it came with, if any. (The team's dashboard passes on what computers ask it, and says where each asks from.)
/// `nobody_yet`: what is said where the CI has no people.
pub async fn join(store: &dyn Store, now: u64, raw: &[u8], network: &str, given: &str, nobody_yet: &str) -> Result<Response> {
    let name = line(&body(raw)["name"], 60);
    if name.is_empty() { return Ok(error(400, "Say the computer's name")) }
    // (A CI with no people has nobody to join as: nothing waits there.)
    if !all(store).await?.iter().any(|p| p.role.is_some()) { return Ok(error(404, nobody_yet)) }
    let passed_on = with_key(store, now, given).await?.is_some_and(|(who, _)| who.by == By::Device);
    let from = crate::hosts::mark_of(&if passed_on { line(&body(raw)["from"], 60) } else { network.to_string() });
    let waiting: Vec<Join> = store.list("pjoin:").await?.into_iter().filter_map(|(_, v)| serde_json::from_str::<Join>(&v).ok()).filter(|j| now < j.at_ms + crate::hosts::JOIN_MS).collect();
    if crate::hosts::full(waiting.iter().map(|j| j.from.as_str()), &from) { return Ok(error(429, "Too many computers are waiting to be approved: try again in a few minutes")) }
    let secret: String = random_bytes(32).iter().map(|b| format!("{b:02x}")).collect();
    let j = Join { code: crate::hosts::new_code(), secret_hash: sha256_hex(secret.as_bytes()), name, at_ms: now, approved: None, from };
    if !store.swap_until(&pjoin(&j.code), None, crate::io::json(&j), Some(now + crate::hosts::JOIN_MS)).await? { return Ok(error(503, "Try again")) }
    ok(json!({ "code": j.code, "secret": secret, "poll_s": crate::hosts::POLL_S, "until_ms": now + crate::hosts::JOIN_MS, "at": access(store).await?.at.map(|at| format!("{at}/join")) }))
}

async fn waiting(store: &dyn Store, now: u64, code: &str) -> Result<Option<(String, Join)>> {
    let Some(kept) = store.get(&pjoin(code)).await? else { return Ok(None) };
    Ok(serde_json::from_str::<Join>(&kept).ok().filter(|j| now < j.at_ms + crate::hosts::JOIN_MS).map(|j| (kept, j)))
}

const NOT_WAITING: &str = "This code is not waiting: ask for another";

/// `POST /join/poll`: it asks again with its code and secret: not yet (202), over (404), or its key, once.
pub async fn poll(store: &dyn Store, now: u64, raw: &[u8]) -> Result<Response> {
    let v = body(raw);
    let (Some(code), Some(secret)) = (v["code"].as_str().and_then(crate::hosts::code_of), v["secret"].as_str()) else { return Ok(error(400, "Say the code and the secret it came with")) };
    let Some((kept, j)) = waiting(store, now, &code).await?.filter(|(_, j)| safe_eq(sha256_hex(secret.as_bytes()).as_bytes(), j.secret_hash.as_bytes())) else { return Ok(error(404, NOT_WAITING)) };
    let Some((id, until)) = j.approved else { return Ok(Response::json(&json!({ "waiting": true, "poll_s": crate::hosts::POLL_S })).with_status(202)) };
    // (Taken once: a second ask, at the same moment, finds it gone.)
    if !store.swap(&pjoin(&code), Some(&kept), "{}".into()).await? { return Ok(error(404, NOT_WAITING)) }
    store.delete(&pjoin(&code)).await?;
    let Some(p) = person(store, &id).await?.filter(|p| p.role.is_some()) else { return Ok(error(404, NOT_WAITING)) };
    let Some((key, _)) = made_for(store, now, &p.id, Kind::Device, &j.name, until).await? else { return Ok(error(404, NOT_WAITING)) };
    ok(json!({ "key": key, "until_ms": until, "person": shown(&p) }))
}

/// A key for the computer of somebody who signed in at this control plane itself (`signin`): one of the CI's people, or
/// nobody. `called`: what they signed in with.
pub async fn signed_in(store: &dyn Store, now: u64, who: &crate::signin::Who, called: &str, name: &str, until: u64) -> Result<Response> {
    let Some(p) = person(store, &who.id).await?.filter(|p| p.role.is_some()) else {
        return Ok(error(403, &format!("{} ({} on {called}) is not one of this CI's people. An Admin adds them first", who.name, who.login)))
    };
    if let Some(full) = too_many(store, now, &p.id).await? { return Ok(full) }
    let Some((key, _)) = made_for(store, now, &p.id, Kind::Device, name, until).await? else { return Ok(error(403, "You are not one of this CI's people any more.")) };
    here(store, now, &p.id).await?;
    ok(json!({ "key": key, "until_ms": until, "person": shown(&p) }))
}

/// `POST /join/approve`: whoever is signed in says that the computer showing this code is theirs: `{ code, days }`; with
/// `look`, only what that computer calls itself. Where the team has no dashboard to sign in on, a computer signed in to
/// the CI's cloud says whose it is (`person`: their id).
pub async fn approve(store: &dyn Store, now: u64, raw: &[u8], who: &Asker) -> Result<Response> {
    let v = body(raw);
    let whose = if who.by == By::Device { v["person"].as_str().unwrap_or_default() } else { who.id.as_str() };
    // (On a page, by the person: a key of theirs approves no other computer.)
    if who.key.is_some() { return Ok(error(403, "A computer is approved on the team's dashboard, not with a key")) }
    if v["look"] != true && person(store, whose).await?.is_none_or(|p| p.role.is_none()) { return Ok(error(404, "Say whose computer it is: one of this CI's people")) }
    let Some(code) = v["code"].as_str().and_then(crate::hosts::code_of) else { return Ok(error(400, "A code is eight letters, as the computer shows it (BCDF-GHJK)")) };
    let Some((kept, mut j)) = waiting(store, now, &code).await?.filter(|(_, j)| j.approved.is_none()) else { return Ok(error(404, "No computer is waiting with this code")) };
    if v["look"] == true { return ok(json!({ "code": code, "name": j.name })) }
    let days = v["days"].as_u64().unwrap_or(KEY_DAYS.1).clamp(1, KEY_DAYS.1);
    if let Some(full) = too_many(store, now, whose).await? { return Ok(full) }
    j.approved = Some((whose.to_string(), now + days * DAY_MS));
    if !store.swap(&pjoin(&code), Some(&kept), crate::io::json(&j)).await? { return Ok(error(409, "This code is approved already")) }
    ok(json!({ "ok": true, "name": j.name }))
}

/// What is kept here of the CI's people, which goes along when the CI moves to another control plane: who they are, who
/// comes in by themselves, and their keys.
pub async fn carried(store: &dyn Store) -> Result<Vec<(String, String)>> {
    // (Whoever is gone stays behind.)
    let people = store.list("person:").await?.into_iter().filter(|(_, v)| v != GONE).collect();
    let mut out = [people, store.list("pkey:").await?, store.list("pseen:").await?, store.list(HERE).await?].concat();
    if let Some(v) = store.get("access").await? { out.push(("access".into(), v)) }
    Ok(out)
}

/// Whether a record that came along is one of those (see `carried`), and when it goes by itself.
pub fn carried_until(key: &str, value: &str) -> Option<Option<u64>> {
    let v: Value = serde_json::from_str(value).ok()?;
    match key.split_once(':') {
        None => (key == "access").then_some(None),
        Some(("person", id)) => valid_id(id).then_some(None),
        Some(("pkey", _)) => Some(Some(v["until_ms"].as_u64()? + DAY_MS)),
        Some(("pseen", _)) => Some(Some(v.as_u64()? + SEEN_MS)),
        Some(("phere", id)) => valid_id(id).then_some(Some(v.as_u64()? + SEEN_MS)),
        _ => None,
    }
}
