//! Signing in with GitHub, GitLab or Gitea: who somebody is there, and nothing else of theirs.
//!
//! First, an application made at one of the three (`Application`), asked who came back from it. A team's dashboard and a
//! control plane both ask so.
//!
//! Then, a control plane on a server of somebody's own (`Config::keeps`), which lets a computer in by it, in place of a
//! code from its server: the computer listens on itself, opens `GET /signin/WAY` here with the port it listens on and what
//! it will prove itself by (PKCE, as RFC 8252 has it for programs), and its person signs in. They come back here (`GET
//! /signin/done`), where it is asked who they are and that token is let go of at once; the browser goes on to the computer
//! with a code, good once and for a minute, and the computer has a key for it (`POST /signin/key`): that person's own
//! (`people::Kind::Device`), which does what their role does from one request to the next, and ends with them. Nobody comes in by
//! this who is not one of the CI's people.
//!
//! Nothing here is a page: what there is to say is said by the computer that asked, to which the browser goes back with it.
//! Computers of other versions ask this too: what is here only grows.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::crypto::{b64url, random_bytes, safe_eq, sha256, sha256_hex};
use crate::github;
use crate::io::{Http, Request, Response, Result, Store};
use crate::people::{self, error};
use crate::plane::Config;

// ---- An application, and who it says somebody is

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum With { #[default] GitHub, GitLab, Gitea }

pub const WITH: [With; 3] = [With::GitHub, With::GitLab, With::Gitea];

impl With {
    pub fn word(self) -> &'static str { match self { With::GitHub => "github", With::GitLab => "gitlab", With::Gitea => "gitea" } }
    pub fn called(self) -> &'static str { match self { With::GitHub => "GitHub", With::GitLab => "GitLab", With::Gitea => "Gitea" } }
    pub fn of(word: &str) -> Option<With> { WITH.into_iter().find(|w| w.word() == word) }
    /// The setting a control plane keeps its application in.
    pub fn setting(self) -> &'static str { match self { With::GitHub => "SIGN_IN_GITHUB", With::GitLab => "SIGN_IN_GITLAB", With::Gitea => "SIGN_IN_GITEA" } }
}

/// One made at GitHub, GitLab or a Gitea.
#[derive(Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Application {
    #[serde(default)] pub with: With,
    /// Where: GitHub's and GitLab's host (`github.com`), a Gitea's address (`https://git.acme.dev`).
    pub at: String,
    /// What GitHub calls it in its addresses.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub slug: String,
    pub client_id: String,
    pub client_secret: String,
}

/// Somebody, by what they signed in with.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, Default)]
pub struct Who { pub id: String, pub name: String, pub login: String, pub picture: String }

/// What one is asked with: the code somebody came back with, or what an earlier answer gave. (GitHub sends somebody on by
/// itself from installing an App: then there is nothing to verify.)
pub enum By<'a> { Code { code: &'a str, verifier: Option<&'a str> }, Renewal(&'a str) }

/// Why it did not say who somebody is: it no longer takes what it was asked with; it is busy, or does not answer, and the
/// same question is as good a moment later; or something else.
#[derive(Debug, PartialEq)]
pub enum Not { Ended, Busy(String), Said(String) }
impl From<String> for Not { fn from(e: String) -> Not { Not::Said(e) } }
/// In words, for whoever is told.
impl From<Not> for String { fn from(e: Not) -> String { match e { Not::Busy(e) | Not::Said(e) => e, Not::Ended => "It does not take what it came back with: start again.".into() } } }
impl Not {
    pub fn busy(who: &str, status: Option<u16>) -> Not { Not::Busy(status.map_or_else(|| format!("{who} does not answer just now."), |s| format!("{who} is busy (it answered {s}), and lets nobody in for a moment."))) }
    pub fn of(status: u16, said: String) -> Not { if busy(status) { Not::Busy(said) } else { Not::Said(said) } }
}
/// Whether a question was turned away with nothing said of what it asks: too many of them, counted by the address they come
/// from (which a server may have in common with others), or trouble there.
pub fn busy(status: u16) -> bool { status == 429 || status >= 500 }

/// What a server answered, and what it said: JSON, or nothing that can be read.
pub async fn asked(http: &dyn Http, r: Request) -> Result<(u16, Value)> {
    let r = http.send(r.with_header("accept", "application/json").with_header("user-agent", "superci")).await?;
    Ok((r.status, serde_json::from_slice(&r.body).unwrap_or_default()))
}
pub async fn read(http: &dyn Http, url: &str, token: &str) -> Result<(u16, Value)> { asked(http, Request::new("GET", url).with_header("authorization", &format!("Bearer {token}"))).await }
async fn sent(http: &dyn Http, url: &str, form: &[(&str, &str)]) -> Result<(u16, Value)> {
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
    asked(http, Request::new("POST", url).with_header("content-type", "application/x-www-form-urlencoded").with_body(body)).await
}
pub fn link(to: &str, query: &[(&str, &str)]) -> String { format!("{to}?{}", url::form_urlencoded::Serializer::new(String::new()).extend_pairs(query).finish()) }
/// What is said of a verifier before it is shown (PKCE's S256).
pub fn challenge(verifier: &str) -> String { b64url(&sha256(verifier.as_bytes())) }
/// One nobody guesses.
pub fn verifier() -> String { b64url(&random_bytes(32)) }
pub fn text(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or_default().trim().to_string() }
/// Why, as it said itself.
pub fn why(v: &Value) -> String { ["error_description", "message", "error"].iter().map(|k| text(v, k)).find(|t| !t.is_empty()).unwrap_or_else(|| "it did not say why".into()).chars().take(200).collect::<String>().trim_end_matches('.').to_string() }

/// Where a Gitea is, without how it is reached (`git.acme.dev`, `acme.dev/git`).
pub fn place_of(url: &str) -> &str { url.split_once("://").map_or(url, |(_, at)| at).trim_end_matches('/') }
/// Who somebody is for good, by the number each has them by (`people::Person::id`).
pub fn github_id(host: &str, id: u64) -> String { if host == "github.com" { format!("gh:{id}") } else { format!("gh:{host}:{id}") } }
pub fn gitlab_id(host: &str, id: u64) -> String { format!("gl:{host}:{id}") }
/// (A Gitea may be at a path of its host, and an id has no slash.)
pub fn gitea_id(place: &str, id: u64) -> String { format!("gt:{}:{id}", place.replace('/', "_")) }

/// What each is asked for: who somebody is (and, by a team's dashboard, which groups they are in), and nothing else. Without
/// `read:user` a token of Gitea's may do everything its person may, code and administration too, and Gitea says so to them.
/// (Tried with 1.26.2 and 29.0.0.)
const OF_GITLAB: &str = "openid profile";
const OF_GITEA: &str = "openid profile groups read:user";

/// What its refusal of a code or a renewal means, as each says it. (Gitea says "unauthorized_client" of an application's
/// secret too: taken for the person's, everybody would be signed out once that is changed there.)
#[derive(PartialEq)]
enum Refused { Ended, Secret, Unknown, Other }

impl Application {
    fn host(&self) -> Option<&str> { Some(self.at.as_str()).filter(|h| *h != "github.com") }
    /// Where it is, as people read it.
    pub fn place(&self) -> &str { place_of(&self.at) }
    fn called(&self) -> &'static str { self.with.called() }

    /// Where a browser goes to sign in with it. `back`: where it comes back to.
    pub fn link(&self, back: &str, state: &str, verifier: &str) -> String {
        let its = challenge(verifier);
        let proof = [("state", state), ("code_challenge", its.as_str()), ("code_challenge_method", "S256")];
        let scoped = |to: String, scope: &str| link(&to, &[&[("client_id", self.client_id.as_str()), ("redirect_uri", back), ("response_type", "code"), ("scope", scope)], &proof[..]].concat());
        match self.with {
            With::GitHub => link(&format!("{}/login/oauth/authorize", github::web_base(self.host())), &[&[("client_id", self.client_id.as_str()), ("redirect_uri", back)], &proof[..]].concat()),
            With::GitLab => scoped(format!("https://{}/oauth/authorize", self.at), OF_GITLAB),
            With::Gitea => scoped(format!("{}/login/oauth/authorize", self.at), OF_GITEA),
        }
    }

    fn token_at(&self) -> String {
        match self.with { With::GitHub => format!("{}/login/oauth/access_token", github::web_base(self.host())), With::GitLab => format!("https://{}/oauth/token", self.at), With::Gitea => format!("{}/login/oauth/access_token", self.at) }
    }
    fn refused(&self, v: &Value) -> Refused {
        match (self.with, v["error"].as_str()) {
            (With::GitHub, Some("bad_verification_code")) | (_, Some("invalid_grant")) => Refused::Ended,
            (With::Gitea, Some("unauthorized_client")) if text(v, "error_description").contains("client secret") => Refused::Secret,
            (With::Gitea, Some("unauthorized_client")) => Refused::Ended,
            (With::GitHub, Some("incorrect_client_credentials")) | (With::GitLab, Some("invalid_client")) => Refused::Secret,
            (With::Gitea, Some("invalid_client")) | (With::GitHub, Some("Not Found")) => Refused::Unknown,
            _ => Refused::Other,
        }
    }

    /// What it gives for a code or a renewal: a token, and what is asked with next. (A renewal of GitLab's is good once: what
    /// comes in its place is kept before anything more is asked.)
    pub async fn gives(&self, http: &dyn Http, back: &str, by: By<'_>) -> std::result::Result<(String, Option<String>), Not> {
        let mut form = vec![("client_id", self.client_id.as_str()), ("client_secret", &self.client_secret), ("redirect_uri", back)];
        let renews = self.with == With::GitLab && matches!(by, By::Renewal(_));
        // (GitHub knows one kind of what is asked, and has no word for it.)
        let kind = |k| (self.with != With::GitHub).then_some(("grant_type", k));
        match by {
            By::Code { code, verifier } => { form.extend(kind("authorization_code")); form.push(("code", code)); form.extend(verifier.map(|v| ("code_verifier", v))) }
            By::Renewal(token) => { form.extend(kind("refresh_token")); form.push(("refresh_token", token)) }
        }
        let mut said = sent(http, &self.token_at(), &form).await;
        // (GitLab fails at renewing for somebody who is blocked or deleted there, and what it was asked with is spent by that:
        // it says so when it is asked once more.)
        if renews && matches!(said, Ok((500, _))) { said = sent(http, &self.token_at(), &form).await }
        let (status, v) = said.map_err(|_| Not::busy(self.called(), None))?;
        if busy(status) { return Err(Not::busy(self.called(), Some(status))) }
        // (GitHub refuses with 200 too, saying why.)
        let Some(token) = v["access_token"].as_str().filter(|t| !t.is_empty() && status < 300) else {
            return Err(if self.with != With::GitHub && self.refused(&v) == Refused::Ended { Not::Ended } else { Not::Said(format!("{} did not sign you in: {}.", self.called(), why(&v))) })
        };
        Ok((token.to_string(), v["refresh_token"].as_str().map(str::to_string)))
    }

    /// Whose a token is, with all it says of them.
    pub async fn whose(&self, http: &dyn Http, token: &str) -> std::result::Result<(Who, Value), Not> {
        let at = match self.with { With::GitHub => format!("{}/user", github::api_base(self.host())), With::GitLab => format!("https://{}/oauth/userinfo", self.at), With::Gitea => format!("{}/login/oauth/userinfo", self.at) };
        let (status, me) = read(http, &at, token).await.map_err(Not::Busy)?;
        // (Whom an administrator of a Gitea keeps from signing in: a page that says so, in place of an answer.)
        if self.with == With::Gitea && status == 200 && me.is_null() { return Err(Not::Ended) }
        let number = match self.with { With::GitHub => me["id"].as_u64(), _ => Some(text(&me, "sub")).filter(|id| id.bytes().all(|b| b.is_ascii_digit())).and_then(|id| id.parse().ok()) };
        let (200, Some(id)) = (status, number) else { return Err(Not::of(status, format!("{} did not say who you are: {}.", self.called(), why(&me)))) };
        let first = |keys: &[&str]| keys.iter().map(|k| text(&me, k)).find(|t| !t.is_empty()).unwrap_or_default();
        let (id, login, picture) = match self.with {
            With::GitHub => (github_id(&self.at, id), text(&me, "login"), text(&me, "avatar_url")),
            With::GitLab => (gitlab_id(&self.at, id), first(&["preferred_username", "nickname"]), text(&me, "picture")),
            With::Gitea => (gitea_id(self.place(), id), first(&["preferred_username", "nickname"]), text(&me, "picture")),
        };
        Ok((Who { id, name: Some(text(&me, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| login.clone()), login, picture }, me))
    }

    /// Whether it is known there with this secret, where it was made by hand (at GitLab or a Gitea): asked with a code nobody
    /// was given, which is refused either way, saying which of them is wrong.
    pub async fn is_known(&self, http: &dyn Http, back: &str) -> Result<()> {
        let made_up = "0".repeat(64);
        let form = [("client_id", self.client_id.as_str()), ("client_secret", &self.client_secret), ("redirect_uri", back), ("code", &made_up), ("code_verifier", &made_up), ("grant_type", "authorization_code")];
        let (status, v) = sent(http, &self.token_at(), &form).await?;
        match self.refused(&v) {
            Refused::Ended => Ok(()),
            Refused::Secret | Refused::Unknown => Err(format!("{} does not know this application with this secret. Copy both again from the application's page there.", self.place())),
            Refused::Other => Err(format!("{} did not answer as {} does: {status}, {}.", self.place(), self.called(), why(&v))),
        }
    }
}

// ---- GitHub's, made for the asking

/// What the App is called: the CI's name is cut before "sign-in" is, or a long one would leave the App its repositories
/// are connected with the same name, and GitHub gives a name out once.
fn app_name(called: &str, login: &str) -> String {
    let rest = github::app_name("", login).chars().count() + " sign-in".len();
    let called: String = called.chars().take(34usize.saturating_sub(rest)).collect();
    github::app_name(&format!("{} sign-in", called.trim_end()), login)
}

/// The App people sign in with, as GitHub is asked to make it (`github::manifest_target`). `at`: where they sign in; `made`:
/// where GitHub comes back to with it; `back`: where it sends whoever signs in; `members`: whether it also reads who is in the
/// organization, which it is installed there for.
pub fn manifest(at: &str, called: &str, owner: &github::Owner, made: &str, back: &str, members: bool) -> Value {
    json!({
        "name": app_name(called, &owner.login),
        "url": at,
        "description": if members { "Signs people in to the team's SuperCI. It reads who is in the organization, and nothing else." } else { "Signs people in to SuperCI. It reads who they are, and nothing else." },
        "redirect_url": made,
        "callback_urls": [back],
        "request_oauth_on_install": members,
        // (One of an organization is for its members alone; GitHub lets nobody but its owner sign in with a private one
        // of a person's.)
        "public": !owner.org,
        "default_permissions": if members && owner.org { json!({ "members": "read" }) } else { json!({}) },
        "default_events": [],
    })
}

/// The App GitHub made, as it says it, from the code it came back with.
pub async fn made(http: &dyn Http, host: Option<&str>, code: &str) -> std::result::Result<Value, Not> {
    if !(8..=100).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) { return Err(Not::Said("GitHub came back with no App.".into())) }
    let (status, v) = asked(http, Request::new("POST", &format!("{}/app-manifests/{code}/conversions", github::api_base(host)))).await.map_err(|_| Not::busy("GitHub", None))?;
    if busy(status) { return Err(Not::busy("GitHub", Some(status))) }
    if status >= 300 { return Err(Not::Said(format!("GitHub did not give the App it made: {}.", why(&v)))) }
    Ok(v)
}
/// What it says of it under that name.
pub fn said_of(v: &Value, k: &str) -> std::result::Result<String, Not> {
    Some(text(v, k)).filter(|t| !t.is_empty()).ok_or_else(|| Not::Said(format!("GitHub made the App and did not say its {k}. Delete it there and try again.")))
}

// ---- Letting a computer in by it

/// Where each sends people back to: the address said to it as its redirect or callback URL.
pub const DONE: &str = "/signin/done";
/// What a computer is sent back to, at the port it listens on: where a dashboard there takes other sign-ins too.
pub const BACK: &str = "/oauth/callback";

/// How long somebody may take to sign in, and how long what they come back to their computer with is good for.
const SIGNS_IN_MS: u64 = 600_000;
const CODE_MS: u64 = 60_000;
/// How long the key a computer gets lasts: as long as one a team's dashboard gives.
const KEY_MS: u64 = 90 * 86_400_000;

/// The applications a control plane has: each from its setting, where it says all it needs.
pub fn applications<'a>(get: impl Fn(&str) -> Option<&'a str>) -> Vec<Application> {
    WITH.into_iter().filter_map(|with| {
        let a = Application { with, ..serde_json::from_str(get(with.setting())?).ok()? };
        a.good().then_some(a)
    }).collect()
}

impl Application {
    /// Whether it says all it has to, and where it is is an address people's browsers and this may go to.
    pub fn good(&self) -> bool {
        let host = || !self.at.is_empty() && self.at.len() <= 200 && self.at.bytes().all(|b| b.is_ascii_alphanumeric() || b".:-".contains(&b));
        !self.client_id.is_empty() && !self.client_secret.is_empty() && match self.with { With::Gitea => crate::gitea::address(&self.at).as_deref() == Some(self.at.as_str()), _ => host() }
    }
}

/// Somebody on their way: to where, and for which computer. `cookie`: what their browser has to come back with.
#[derive(Serialize, Deserialize)]
struct Going { with: With, verifier: String, port: u16, state: String, challenge: String, cookie: String, from: String, until_ms: u64 }
/// Somebody back: who they are, for the computer that can say what this is the challenge of.
#[derive(Serialize, Deserialize)]
struct Back { who: Who, with: With, challenge: String, until_ms: u64 }
/// A record of either, while it is good: a store removes one that has ended in its own time.
fn good<T: serde::de::DeserializeOwned>(kept: Option<&str>, until: impl Fn(&T) -> u64, now: u64) -> Option<T> { serde_json::from_str(kept?).ok().filter(|r| until(r) > now) }
/// Takes it: once, whoever comes with it again finds it gone.
async fn taken(store: &dyn Store, key: &str, kept: Option<&str>, until: u64) -> Result<bool> {
    if !store.swap_until(key, kept, "{}".into(), Some(until)).await? { return Ok(false) }
    store.delete(key).await.map(|()| true)
}

fn going(state: &str) -> String { format!("psign:{}", sha256_hex(state.as_bytes())) }
fn back(code: &str) -> String { format!("pback:{}", sha256_hex(code.as_bytes())) }
const COOKIE: &str = "superci_signin";
fn token() -> String { b64url(&random_bytes(32)) }

/// `GET /signin`: what a computer may sign in to this control plane with. (None: with a code from its server.)
pub fn ways(c: &Config) -> Response {
    Response::json(&json!({ "ways": c.sign_ins.iter().filter(|_| c.keeps.is_some()).map(|a| json!({ "with": a.with.word(), "at": a.place() })).collect::<Vec<_>>() }))
}

/// Said as text: whoever reads it came by no computer's asking, or too late for it.
fn said(status: u16, what: &str) -> Response { Response::text(status, what).with_header("cache-control", "no-store") }
fn sends(to: &str) -> Response { Response::redirect(to).with_header("cache-control", "no-store").with_header("referrer-policy", "no-referrer") }

/// `GET /signin/WAY?port=&state=&challenge=`: on to GitHub, GitLab or Gitea. `at`: where this control plane is; `network`:
/// where whoever asks is.
pub async fn goes(c: &Config, store: &dyn Store, now: u64, at: &str, way: &str, q: &BTreeMap<String, String>, network: &str) -> Result<Response> {
    let Some(a) = c.sign_ins.iter().filter(|_| c.keeps.is_some()).find(|a| a.with.word() == way) else { return Ok(said(404, "Nobody signs in with that here.")) };
    let of = |k: &str| q.get(k).map(String::as_str).unwrap_or_default();
    let word = |t: &str, least: usize| (least..=128).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
    let port = of("port").parse::<u16>().ok().filter(|p| *p >= 1024);
    let (Some(port), true, true) = (port, word(of("state"), 16), word(of("challenge"), 43)) else { return Ok(said(400, "A computer begins this: superci join, and this address.")) };
    let from = crate::hosts::mark_of(network);
    let on_their_way: Vec<Going> = store.list("psign:").await?.into_iter().filter_map(|(_, v)| good(Some(&v), |g: &Going| g.until_ms, now)).collect();
    if crate::hosts::full(on_their_way.iter().map(|g| g.from.as_str()), &from) { return Ok(said(429, "Too many people are signing in just now. Try again in a few minutes.")) }
    let (state, verifier, cookie) = (token(), verifier(), token());
    let g = Going { with: a.with, verifier: verifier.clone(), port, state: of("state").into(), challenge: of("challenge").into(), cookie: sha256_hex(cookie.as_bytes()), from, until_ms: now + SIGNS_IN_MS };
    store.put_until(&going(&state), crate::io::json(&g), g.until_ms).await?;
    let secure = if at.starts_with("https://") { "; Secure" } else { "" };
    Ok(sends(&a.link(&format!("{at}{DONE}"), &state, &verifier)).with_header("set-cookie", &format!("{COOKIE}={cookie}; Path={DONE}; Max-Age={}; HttpOnly; SameSite=Lax{secure}", SIGNS_IN_MS / 1000)))
}

/// `GET /signin/done`: back from there, in the browser that went: on to the computer, with a code for who they are, or with why
/// there is none.
pub async fn done(c: &Config, store: &dyn Store, http: &dyn Http, now: u64, at: &str, q: &BTreeMap<String, String>, cookies: &str) -> Result<Response> {
    const OVER: &str = "This sign-in is over. Start it again on your computer.";
    let of = |k: &str| q.get(k).map(String::as_str).unwrap_or_default();
    let key = going(of("state"));
    let kept = store.get(&key).await?;
    let g = good(kept.as_deref(), |g: &Going| g.until_ms, now);
    let cookie = cookies.split(';').find_map(|c| c.trim().strip_prefix(COOKIE)?.strip_prefix('=')).unwrap_or_default();
    let Some(g) = g.filter(|g| safe_eq(sha256_hex(cookie.as_bytes()).as_bytes(), g.cookie.as_bytes())) else { return Ok(said(400, OVER)) };
    if !taken(store, &key, kept.as_deref(), g.until_ms).await? { return Ok(said(400, OVER)) }
    let on = |k: &str, v: &str| sends(&link(&format!("http://127.0.0.1:{}{BACK}", g.port), &[(k, v), ("state", &g.state)]));
    let its = g.with.called();
    let Some(a) = c.sign_ins.iter().find(|a| a.with == g.with) else { return Ok(on("error", &format!("Nobody signs in with {its} here any more."))) };
    if of("code").is_empty() {
        let why = Some(of("error_description")).filter(|w| !w.is_empty()).unwrap_or(of("error"));
        return Ok(on("error", &if why.is_empty() { format!("{its} came back with nothing.") } else { format!("{its} said: {}.", why.chars().take(200).collect::<String>().trim_end_matches('.')) }))
    }
    let who = async {
        let (token, _) = a.gives(http, &format!("{at}{DONE}"), By::Code { code: of("code"), verifier: Some(&g.verifier) }).await?;
        a.whose(http, &token).await
    };
    let who = match who.await {
        Ok((who, _)) => who,
        Err(Not::Ended) => return Ok(on("error", &format!("{its} does not take what it came back with. Start again."))),
        Err(Not::Busy(why) | Not::Said(why)) => return Ok(on("error", &why)),
    };
    let code = token();
    store.put_until(&back(&code), crate::io::json(&Back { who, with: g.with, challenge: g.challenge.clone(), until_ms: now + CODE_MS }), now + CODE_MS).await?;
    Ok(on("code", &code))
}

/// `POST /signin/key`: `{ code, verifier, name }`: a key for the computer `name`, its person's own. Good once.
pub async fn key(c: &Config, store: &dyn Store, now: u64, raw: &[u8]) -> Result<Response> {
    let v: Value = serde_json::from_slice(raw).unwrap_or_default();
    let at = back(&text(&v, "code"));
    let kept = store.get(&at).await?;
    let its = good(kept.as_deref(), |b: &Back| b.until_ms, now).filter(|b| safe_eq(challenge(&text(&v, "verifier")).as_bytes(), b.challenge.as_bytes()));
    let (Some(b), true) = (its, c.keeps.is_some()) else { return Ok(error(404, "This sign-in is over, or was used already. Start it again")) };
    let name = people::line(&v["name"], 60);
    if name.is_empty() { return Ok(error(400, "Say the computer's name")) }
    if !taken(store, &at, kept.as_deref(), b.until_ms).await? { return Ok(error(404, "This sign-in is over, or was used already. Start it again")) }
    people::signed_in(store, now, &b.who, b.with.called(), &name, now + KEY_MS).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whoever is told why nobody was let in reads the words of the one that said no; and what to do, where it has none.
    #[test]
    fn why_nobody_is_let_in_is_said_in_words() {
        let words = |n: Not| String::from(n);
        assert_eq!(words(Not::busy("GitHub", Some(503))), "GitHub is busy (it answered 503), and lets nobody in for a moment.");
        assert_eq!(words("GitHub gave no App.".to_string().into()), "GitHub gave no App.");
        assert_eq!(words(Not::Ended), "It does not take what it came back with: start again.");
    }
}
