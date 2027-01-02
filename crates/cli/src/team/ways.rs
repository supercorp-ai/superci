//! What people sign in with, asked who somebody is: GitHub, through an App of the team's own; GitLab or Gitea, through an
//! application made there by hand; Tailscale, whose word comes along with each request. What each says is one thing
//! (`Came`); what that person may do here is the control plane's to say (`superci_core::people::seen`).
use std::collections::BTreeSet;

use futures::executor::block_on;
use serde_json::{json, Value};
use superci_core::crypto::{b64url, sha256};
use superci_core::github::{self, Owner};
use superci_core::io::{Http, Request};

use super::kept::{GitHub, Group};
use crate::people::github_id;
use crate::Result;

/// Where each sends people back to.
pub const GITHUB_MADE: &str = "/signin/github/made";
pub const GITHUB_DONE: &str = "/signin/github/done";
pub const GITLAB_DONE: &str = "/signin/gitlab/done";
pub const GITEA_DONE: &str = "/signin/gitea/done";

/// Somebody, as what they signed in with says.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Came {
    pub id: String,
    pub name: String,
    pub login: String,
    pub picture: String,
    /// Where they come in from by themselves (`github:acme`), and whether they own that. None: from nowhere.
    pub from: Option<String>,
    pub owner: bool,
    /// What they do first to come from there, where it is one thing.
    pub first: Option<String>,
    /// What asks again later (GitLab's and Gitea's alone).
    pub renews: Option<String>,
}

impl Came {
    /// As the control plane is told of them. `here`: they are there themselves.
    pub fn seen(&self, here: bool) -> Value { json!({ "id": self.id, "name": self.name, "login": self.login, "picture": self.picture, "from": self.from, "owner": self.owner, "here": here }) }
}

/// What a server answered, and what it said: JSON, or nothing that can be read.
fn asked(http: &dyn Http, r: Request) -> Result<(u16, Value)> {
    let r = block_on(http.send(r.with_header("accept", "application/json").with_header("user-agent", "superci")))?;
    Ok((r.status, serde_json::from_slice(&r.body).unwrap_or_default()))
}
fn read(http: &dyn Http, url: &str, token: &str) -> Result<(u16, Value)> { asked(http, Request::new("GET", url).with_header("authorization", &format!("Bearer {token}"))) }
fn sent(http: &dyn Http, url: &str, form: &[(&str, &str)]) -> Result<(u16, Value)> {
    let body = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form).finish();
    asked(http, Request::new("POST", url).with_header("content-type", "application/x-www-form-urlencoded").with_body(body))
}
fn link(to: &str, query: &[(&str, &str)]) -> String { format!("{to}?{}", url::form_urlencoded::Serializer::new(String::new()).extend_pairs(query).finish()) }
fn challenge(verifier: &str) -> String { b64url(&sha256(verifier.as_bytes())) }
fn text(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or_default().trim().to_string() }
/// Why, as it said itself.
fn why(v: &Value) -> String { ["error_description", "message", "error"].iter().map(|k| text(v, k)).find(|t| !t.is_empty()).unwrap_or_else(|| "it did not say why".into()).chars().take(200).collect() }

// ---- GitHub

/// What the App is called: the CI's name is cut before "sign-in" is, or a long one would leave the App its repositories
/// are connected with the same name, and GitHub gives a name out once.
fn sign_in_name(called: &str, login: &str) -> String {
    let rest = github::app_name("", login).chars().count() + " sign-in".len();
    let called: String = called.chars().take(34usize.saturating_sub(rest)).collect();
    github::app_name(&format!("{} sign-in", called.trim_end()), login)
}

/// The App people sign in with, as GitHub is asked to make it: it reads who is in the organization, and nothing else.
pub fn manifest(at: &str, called: &str, owner: &Owner) -> Value {
    json!({
        "name": sign_in_name(called, &owner.login),
        "url": at,
        "description": "Signs people in to the team's SuperCI. It reads who is in the organization, and nothing else.",
        "redirect_url": format!("{at}{GITHUB_MADE}"),
        "callback_urls": [format!("{at}{GITHUB_DONE}")],
        "request_oauth_on_install": true,
        // (One of an organization is for its members alone; GitHub lets nobody but its owner sign in with a private one
        // of a person's.)
        "public": !owner.org,
        "default_permissions": if owner.org { json!({ "members": "read" }) } else { json!({}) },
        "default_events": [],
    })
}

/// The App GitHub made, from the code it came back with.
pub fn made(http: &dyn Http, host: Option<&str>, code: &str) -> std::result::Result<GitHub, Not> {
    if !(8..=100).contains(&code.len()) || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) { return Err(Not::Said("GitHub came back with no App.".into())) }
    let (status, v) = asked(http, Request::new("POST", &format!("{}/app-manifests/{code}/conversions", github::api_base(host)))).map_err(|_| Not::busy("GitHub", None))?;
    if busy(status) { return Err(Not::busy("GitHub", Some(status))) }
    if status >= 300 { return Err(Not::Said(format!("GitHub did not give the App it made: {}.", why(&v).trim_end_matches('.')))) }
    let said = |k: &str| Some(text(&v, k)).filter(|t| !t.is_empty()).ok_or_else(|| format!("GitHub made the App and did not say its {k}. Delete it there and try again."));
    Ok(GitHub { host: host.map(str::to_string), owner: text(&v["owner"], "login"), owner_id: v["owner"]["id"].as_u64().ok_or_else(|| "GitHub made the App and did not say whose it is. Delete it there and try again.".to_string())?, owner_is_org: v["owner"]["type"] == "Organization", id: v["id"].as_u64().ok_or_else(|| "GitHub made the App and did not say its id. Delete it there and try again.".to_string())?, slug: said("slug")?, client_id: said("client_id")?, client_secret: said("client_secret")?, pem: said("pem")? })
}

impl GitHub {
    pub fn api(&self) -> String { github::api_base(self.host.as_deref()) }
    fn web(&self) -> String { github::web_base(self.host.as_deref()) }

    /// Where someone's browser goes to sign in with it.
    pub fn link(&self, at: &str, state: &str, verifier: &str) -> String {
        link(&format!("{}/login/oauth/authorize", self.web()), &[("client_id", &self.client_id), ("redirect_uri", &format!("{at}{GITHUB_DONE}")), ("state", state), ("code_challenge", &challenge(verifier)), ("code_challenge_method", "S256")])
    }
    /// And to install it where its people are (they come back signed in).
    pub fn install_link(&self, state: &str) -> String { link(&github::install_link(self.host.as_deref(), &self.slug), &[("state", state)]) }

    /// Who came back with this code. `verifier`: none, where GitHub sent them on by itself, from installing it.
    pub fn came(&self, http: &dyn Http, at: &str, code: &str, verifier: Option<&str>, now_ms: u64) -> std::result::Result<Came, Not> {
        let back = format!("{at}{GITHUB_DONE}");
        let mut form = vec![("client_id", self.client_id.as_str()), ("client_secret", &self.client_secret), ("code", code), ("redirect_uri", &back)];
        if let Some(v) = verifier { form.push(("code_verifier", v)) }
        // (GitHub refuses with 200 too, saying why.)
        let (status, v) = sent(http, &format!("{}/login/oauth/access_token", self.web()), &form).map_err(|_| Not::busy("GitHub", None))?;
        if busy(status) { return Err(Not::busy("GitHub", Some(status))) }
        let Some(token) = v["access_token"].as_str().filter(|t| !t.is_empty()) else { return Err(Not::Said(format!("GitHub did not sign you in: {}.", why(&v).trim_end_matches('.')))) };
        thrice(|| self.whose(http, token, now_ms))
    }

    /// Whose a token is, and whether they are in the organization.
    fn whose(&self, http: &dyn Http, token: &str, now_ms: u64) -> std::result::Result<Came, Not> {
        let (status, me) = read(http, &format!("{}/user", self.api()), token).map_err(Not::Busy)?;
        let (Some(id), 200) = (me["id"].as_u64(), status) else { return Err(Not::of(status, format!("GitHub did not say who you are: {}.", why(&me).trim_end_matches('.')))) };
        let login = text(&me, "login");
        let named = Some(text(&me, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| login.clone());
        let mut came = Came { id: github_id(self.host.as_deref().unwrap_or("github.com"), id), name: named, picture: text(&me, "avatar_url"), login, ..Came::default() };
        if !self.owner_is_org {
            if id == self.owner_id { (came.from, came.owner) = (Some(self.from()), true) }
            return Ok(came)
        }
        let (status, m) = read(http, &format!("{}/user/memberships/orgs/{}", self.api(), self.owner), token).map_err(Not::Busy)?;
        // (One that took the name after it was given up is not this one.)
        let its = m["organization"]["id"].as_u64() == Some(self.owner_id);
        match (status, m) {
            (200, m) if its && m["state"] == "active" => (came.from, came.owner) = (Some(self.from()), m["role"] == "admin"),
            // (Invited, and not in yet.)
            (200, _) if its => came.first = Some(format!("Accept the invitation to {} on GitHub first, then sign in again.", self.owner)),
            // (Said of an organization its App is not on too, or that has another name by now: the App itself is asked, and
            // an error is no answer. Whoever is not in it any more is out.)
            (200 | 404 | 403, _) => if let Some(owns) = self.asks(http, now_ms).and_then(|its| its.membership(&came.login)).map_err(Not::Busy)? { (came.from, came.owner) = (Some(self.from()), owns) },
            (s, v) => return Err(Not::of(s, format!("GitHub does not say whether you are in {}: {s}, {}.", self.owner, why(&v).trim_end_matches('.')))),
        }
        Ok(came)
    }

    /// The organization, asked by the App itself, as installed there.
    pub fn asks<'a>(&'a self, http: &'a dyn Http, now_ms: u64) -> Result<Organization<'a>> {
        let app = self.app();
        let its = block_on(github::installations(http, &app, now_ms)).map_err(|e| format!("GitHub does not say who is in {}: {e}", self.owner))?.into_iter().find(|i| i.account_id == self.owner_id);
        let its = its.ok_or_else(|| format!("GitHub does not say who is in {}: the App {} is not installed there. An owner of it installs it again: {}", self.owner, self.slug, github::install_link(self.host.as_deref(), &self.slug)))?;
        let token = block_on(github::installation_token(http, &app, its.id, now_ms)).map_err(|e| format!("GitHub does not say who is in {}: {e}", self.owner))?;
        Ok(Organization { of: self, called: its.account, http, token })
    }
}

/// An organization, as the App on it may ask, and what it is called now.
pub struct Organization<'a> { of: &'a GitHub, called: String, http: &'a dyn Http, token: String }

impl Organization<'_> {
    /// Somebody's name there now, by their id (a name may be somebody else's by now). None: nobody has that id any more.
    pub fn login(&self, id: u64) -> Result<Option<String>> {
        match read(self.http, &format!("{}/user/{id}", self.of.api()), &self.token)? { (200, u) => Ok(Some(text(&u, "login")).filter(|l| !l.is_empty())), (404, _) => Ok(None), (s, v) => Err(format!("GitHub answered {s}: {}", why(&v))) }
    }
    /// Whether somebody is in it, and owns it. None: they are not in it.
    pub fn membership(&self, login: &str) -> Result<Option<bool>> {
        if !github::valid_login(login) { return Ok(None) }
        match read(self.http, &format!("{}/orgs/{}/memberships/{login}", self.of.api(), self.called), &self.token)? {
            (200, m) => Ok((m["state"] == "active").then_some(m["role"] == "admin")),
            (404, _) => Ok(None),
            (s, v) => Err(format!("GitHub answered {s}: {}", why(&v))),
        }
    }
    /// Everyone in it, those who own it and the others, by their ids: as many of them as GitHub lists.
    pub fn everyone(&self) -> Result<(BTreeSet<u64>, BTreeSet<u64>)> {
        let list = |role: &str| -> Result<BTreeSet<u64>> { Ok(block_on(github::pages(self.http, &self.of.api(), &self.token, &format!("/orgs/{}/members?role={role}&per_page=100", self.called), None))?.iter().filter_map(|m| m["id"].as_u64()).collect()) };
        Ok((list("admin")?, list("member")?))
    }
    pub fn token(&self) -> &str { &self.token }
}

/// Why GitHub, GitLab or Gitea did not say who somebody is: it no longer takes what it was asked with; it is busy, or does not
/// answer, and the same question is as good a moment later; or something else.
#[derive(Debug, PartialEq)]
pub enum Not { Ended, Busy(String), Said(String) }
impl From<String> for Not { fn from(e: String) -> Not { Not::Said(e) } }
impl Not {
    fn busy(who: &str, status: Option<u16>) -> Not { Not::Busy(status.map_or_else(|| format!("{who} does not answer just now."), |s| format!("{who} is busy (it answered {s}), and lets nobody in for a moment."))) }
    fn of(status: u16, said: String) -> Not { if busy(status) { Not::Busy(said) } else { Not::Said(said) } }
}

/// Whether a question was turned away with nothing said of what it asks: too many of them, counted by the address they come
/// from (which a server may have in common with others), or trouble there.
fn busy(status: u16) -> bool { status == 429 || status >= 500 }

/// Asked three times while it is busy: what somebody came back with is spent by now, so whoever fails here begins again.
fn thrice(mut asks: impl FnMut() -> std::result::Result<Came, Not>) -> std::result::Result<Came, Not> {
    let mut asked = 1;
    loop {
        match asks() {
            Err(Not::Busy(_)) if asked < 3 => { crate::aws::pause(400 * asked); asked += 1 }
            Err(Not::Busy(e)) => return Err(Not::Said(e)),
            said => return said,
        }
    }
}

// ---- GitLab and Gitea

/// What one of them is asked with: the code someone came back with, or what an earlier answer gave.
pub enum With<'a> { Code { code: &'a str, verifier: &'a str }, Renewal(&'a str) }

/// What Gitea is asked for: who somebody is, and nothing else. Without `read:user` a token of its may do everything its
/// person may, code and administration too, and Gitea says so to them. (Tried with 1.26.2 and 29.0.0.)
const OF_GITEA: &str = "openid profile groups read:user";

/// What its refusal of a code or a renewal means, as each says it. (Gitea says "unauthorized_client" of an application's
/// secret too: taken for the person's, everybody would be signed out once that is changed there.)
#[derive(PartialEq)]
enum Refused { Ended, Secret, Unknown, Other }

impl Group {
    /// Where it sends people back to.
    pub fn done(&self) -> &'static str { match self { Group::GitLab(_) => GITLAB_DONE, Group::Gitea(_) => GITEA_DONE } }
    fn client(&self) -> (&str, &str) { match self { Group::GitLab(g) => (&g.client_id, &g.client_secret), Group::Gitea(g) => (&g.client_id, &g.client_secret) } }
    fn token_at(&self) -> String { match self { Group::GitLab(g) => format!("https://{}/oauth/token", g.host), Group::Gitea(g) => format!("{}/login/oauth/access_token", g.url) } }
    fn refused(&self, v: &Value) -> Refused {
        match (self, v["error"].as_str()) {
            (_, Some("invalid_grant")) => Refused::Ended,
            (Group::Gitea(_), Some("unauthorized_client")) if text(v, "error_description").contains("client secret") => Refused::Secret,
            (Group::Gitea(_), Some("unauthorized_client")) => Refused::Ended,
            (Group::GitLab(_), Some("invalid_client")) => Refused::Secret,
            (Group::Gitea(_), Some("invalid_client")) => Refused::Unknown,
            _ => Refused::Other,
        }
    }

    pub fn link(&self, at: &str, state: &str, verifier: &str) -> String {
        let (to, scope) = match self { Group::GitLab(g) => (format!("https://{}/oauth/authorize", g.host), "openid profile"), Group::Gitea(g) => (format!("{}/login/oauth/authorize", g.url), OF_GITEA) };
        link(&to, &[("client_id", self.client().0), ("redirect_uri", &format!("{at}{}", self.done())), ("response_type", "code"), ("scope", scope), ("state", state), ("code_challenge", &challenge(verifier)), ("code_challenge_method", "S256")])
    }

    pub fn came(&self, http: &dyn Http, at: &str, with: With) -> std::result::Result<Came, Not> {
        let (token, renews) = self.gives(http, at, with)?;
        thrice(|| self.whose(http, &token, renews.clone()))
    }

    /// What it gives for a code or a renewal: a token, and what is asked with next. (A renewal of GitLab's is good once: what
    /// comes in its place is kept before anything more is asked.)
    pub fn gives(&self, http: &dyn Http, at: &str, with: With) -> std::result::Result<(String, Option<String>), Not> {
        let back = format!("{at}{}", self.done());
        let (id, secret) = self.client();
        let mut form = vec![("client_id", id), ("client_secret", secret), ("redirect_uri", &back)];
        match with {
            With::Code { code, verifier } => form.extend([("grant_type", "authorization_code"), ("code", code), ("code_verifier", verifier)]),
            With::Renewal(token) => form.extend([("grant_type", "refresh_token"), ("refresh_token", token)]),
        }
        let (status, v) = sent(http, &self.token_at(), &form).map_err(|_| Not::busy(self.called(), None))?;
        if busy(status) { return Err(Not::busy(self.called(), Some(status))) }
        let Some(token) = v["access_token"].as_str().filter(|t| !t.is_empty() && status < 300) else {
            return Err(if self.refused(&v) == Refused::Ended { Not::Ended } else { Not::Said(format!("{} did not sign you in: {}.", self.called(), why(&v).trim_end_matches('.'))) })
        };
        Ok((token.to_string(), v["refresh_token"].as_str().map(str::to_string)))
    }

    /// Whose a token is, and whether they are in the group.
    pub fn whose(&self, http: &dyn Http, token: &str, renews: Option<String>) -> std::result::Result<Came, Not> {
        let at = match self { Group::GitLab(g) => format!("https://{}/oauth/userinfo", g.host), Group::Gitea(g) => format!("{}/login/oauth/userinfo", g.url) };
        let (status, me) = read(http, &at, token).map_err(Not::Busy)?;
        let id = text(&me, "sub");
        // (Whom an administrator of a Gitea keeps from signing in: a page that says so, in place of an answer.)
        if matches!(self, Group::Gitea(_)) && status == 200 && me.is_null() { return Err(Not::Ended) }
        let number = id.parse::<u64>().ok().filter(|_| id.bytes().all(|b| b.is_ascii_digit()));
        let (200, Some(number)) = (status, number) else { return Err(Not::of(status, format!("{} did not say who you are: {}.", self.called(), why(&me).trim_end_matches('.')))) };
        let login = Some(text(&me, "preferred_username")).filter(|l| !l.is_empty()).unwrap_or_else(|| text(&me, "nickname"));
        let says = |claim: &str, what: &str| me[claim].as_array().is_some_and(|all| all.iter().any(|g| g.as_str().is_some_and(|g| g.eq_ignore_ascii_case(what))));
        let owner = match self { Group::GitLab(g) => says("https://gitlab.org/claims/groups/owner", &g.group), Group::Gitea(g) => says("groups", &format!("{}:owners", g.group)) };
        let id = match self { Group::GitLab(g) => format!("gl:{}:{id}", g.host), Group::Gitea(_) => crate::people::gitea_id(self.place(), number) };
        Ok(Came { id, name: Some(text(&me, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| login.clone()), login, picture: text(&me, "picture"),
            from: says("groups", self.group()).then(|| self.from()), owner, first: None, renews })
    }

    /// Whether it knows this application and its secret: asked with a code nobody was given, which it refuses either way,
    /// saying which of them is wrong.
    pub fn is_known(&self, http: &dyn Http, at: &str) -> Result<()> {
        let (back, made_up, (id, secret)) = (format!("{at}{}", self.done()), "0".repeat(64), self.client());
        let form = [("client_id", id), ("client_secret", secret), ("redirect_uri", &back), ("grant_type", "authorization_code"), ("code", &made_up), ("code_verifier", &made_up)];
        let (status, v) = sent(http, &self.token_at(), &form)?;
        match self.refused(&v) {
            Refused::Ended => Ok(()),
            Refused::Secret | Refused::Unknown => Err(format!("{} does not know this application with this secret. Copy both again from the application's page there.", self.place())),
            Refused::Other => Err(format!("{} did not answer as {} does: {status}, {}.", self.place(), self.called(), why(&v).trim_end_matches('.'))),
        }
    }
}

/// A group as GitLab's addresses have it: `acme`, `acme/platform`.
pub fn valid_group(g: &str) -> bool { (1..=200).contains(&g.len()) && g.split('/').all(|p| !p.is_empty() && !p.starts_with(['-', '.']) && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))) }

/// An organization as Gitea's addresses have it: `acme`, and no path.
pub fn valid_organization(g: &str) -> bool { valid_group(g) && !g.contains('/') }

// ---- Tailscale

/// Domains anybody can have an address at: nobody's team.
const ANYBODYS: [&str; 14] = ["gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "icloud.com", "me.com", "mac.com", "yahoo.com", "proton.me", "protonmail.com", "gmx.de", "fastmail.com", "aol.com"];

/// Whoever Tailscale says asks (`tailscale serve` adds it to each request, and takes off what a browser says it is). To be
/// asked only of a request that came from this computer.
pub fn tailscale(header: impl Fn(&str) -> Option<String>) -> Option<Came> {
    let login = header("tailscale-user-login").map(|l| decoded(&l).to_lowercase())?;
    let id = format!("ts:{login}");
    if !superci_core::people::valid_id(&id) { return None }
    let (who, at) = login.split_once('@')?;
    if who.is_empty() || at.is_empty() || at.contains('@') { return None }
    let name = header("tailscale-user-name").map(|n| decoded(&n)).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| who.to_string());
    // (`ann@github`, `ann@passkey`: what they sign in to Tailscale with, and no domain of a team's.)
    let from = (at.contains('.') && !ANYBODYS.contains(&at)).then(|| format!("tailscale:{at}"));
    Some(Came { id, name, picture: header("tailscale-user-profile-pic").unwrap_or_default(), login: login.clone(), from, ..Came::default() })
}

/// A header's text as it was before it was put into letters a header may hold (RFC 2047, as Tailscale writes a name that is
/// not in English letters: `=?utf-8?q?Ann_=C5=BD?=`).
fn decoded(said: &str) -> String {
    let word = |w: &str| -> Option<String> {
        let mut parts = w.strip_prefix("=?")?.strip_suffix("?=")?.splitn(3, '?');
        let (_, how, of) = (parts.next().filter(|c| c.eq_ignore_ascii_case("utf-8"))?, parts.next()?, parts.next()?);
        let bytes = if how.eq_ignore_ascii_case("b") { use base64::Engine; base64::engine::general_purpose::STANDARD.decode(of).ok()? } else {
            let (mut out, b, mut i) = (vec![], of.as_bytes(), 0);
            while i < b.len() {
                match b[i] { b'_' => out.push(b' '), b'=' => { out.push(u8::from_str_radix(of.get(i + 1..i + 3)?, 16).ok()?); i += 2 } c => out.push(c) }
                i += 1;
            }
            out
        };
        String::from_utf8(bytes).ok()
    };
    // (One after another belong together: what is between them is no space of the name's.)
    let (mut out, mut before) = (String::new(), false);
    for (n, w) in said.split(' ').enumerate() {
        match word(w) { Some(t) => { if n > 0 && !before { out.push(' ') } out.push_str(&t); before = true } None => { if n > 0 { out.push(' ') } out.push_str(w); before = false } }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use superci_core::io::Response;

    /// Answers by a part of the address, each what the service's own documentation shows, and notes what it was asked.
    struct Says { answers: Vec<(&'static str, u16, Value)>, asked: RefCell<Vec<String>> }
    impl Says { fn new(answers: Vec<(&'static str, u16, Value)>) -> Says { Says { answers, asked: RefCell::default() } } }
    #[async_trait::async_trait(?Send)]
    impl Http for Says {
        async fn send(&self, r: Request) -> Result<Response> {
            self.asked.borrow_mut().push(format!("{} {} {}", r.method, r.url, String::from_utf8_lossy(&r.body)));
            let (_, status, v) = self.answers.iter().find(|(part, ..)| r.url.contains(part)).unwrap_or_else(|| panic!("not asked for: {}", r.url));
            Ok(Response::json(v).with_status(*status))
        }
    }
    fn app() -> GitHub { GitHub { host: None, owner: "acme".into(), owner_id: 9, owner_is_org: true, id: 7, slug: "acmeci-sign-in-acme".into(), client_id: "Iv1.a".into(), client_secret: "shh".into(), pem: String::new() } }
    fn ann() -> Value { json!({ "login": "ann", "id": 11, "name": "Ann Smith", "avatar_url": "https://avatars.githubusercontent.com/u/11" }) }

    /// (Many on GitHub say no name: they are called what they sign in as.)
    #[test]
    fn someone_with_no_name_on_github_is_called_as_they_sign_in() {
        for name in [Value::Null, json!("")] {
            let http = Says::new(vec![("access_token", 200, json!({ "access_token": "ghu_x" })), ("/user/memberships/orgs/acme", 200, json!({ "state": "active", "role": "member", "organization": { "login": "acme", "id": 9 } })), ("/user", 200, json!({ "login": "ann", "id": 11, "name": name }))]);
            assert_eq!(app().came(&http, "https://ci.acme.dev", "c0de", None, 1_000).unwrap().name, "ann");
        }
    }

    #[test]
    fn someone_from_github_is_who_it_says_and_from_the_organization_only_when_in_it() {
        let came = |status: u16, membership: Value| {
            let http = Says::new(vec![("access_token", 200, json!({ "access_token": "ghu_x", "token_type": "bearer", "scope": "" })), ("/user/memberships/orgs/acme", status, membership), ("/user", 200, ann())]);
            app().came(&http, "https://ci.acme.dev", "c0de", Some("v"), 1_000).map(|c| (c, http.asked.take()))
        };
        let (c, asked) = came(200, json!({ "state": "active", "role": "admin", "organization": { "login": "acme", "id": 9 } })).unwrap();
        assert_eq!((c.id.as_str(), c.name.as_str(), c.login.as_str(), c.from.as_deref(), c.owner), ("gh:11", "Ann Smith", "ann", Some("github:acme"), true));
        assert_eq!(asked[0], "POST https://github.com/login/oauth/access_token client_id=Iv1.a&client_secret=shh&code=c0de&redirect_uri=https%3A%2F%2Fci.acme.dev%2Fsignin%2Fgithub%2Fdone&code_verifier=v");
        assert_eq!(c.seen(true)["here"], true);
        let (c, _) = came(200, json!({ "state": "active", "role": "member", "organization": { "login": "acme", "id": 9 } })).unwrap();
        assert_eq!((c.from.as_deref(), c.owner), (Some("github:acme"), false));
        // Only invited: they come from nowhere yet, and read what to do. GitHub does not say: nobody is taken for gone.
        let (c, _) = came(200, json!({ "state": "pending", "role": "member", "organization": { "login": "acme", "id": 9 } })).unwrap();
        assert!(c.from.is_none() && c.first.unwrap().contains("invitation"));
        assert_eq!(came(500, json!({ "message": "Server Error" })).unwrap_err(), Not::Said("GitHub does not say whether you are in acme: 500, Server Error.".into()));
    }

    #[test]
    fn github_refuses_in_its_own_words() {
        let http = Says::new(vec![("access_token", 200, json!({ "error": "bad_verification_code", "error_description": "The code passed is incorrect or expired." }))]);
        assert_eq!(app().came(&http, "https://ci.acme.dev", "x", None, 1_000).unwrap_err(), Not::Said("GitHub did not sign you in: The code passed is incorrect or expired.".into()));
        assert!(!http.asked.borrow()[0].contains("code_verifier"));
        let http = Says::new(vec![("access_token", 200, json!({ "access_token": "t" })), ("/user", 401, json!({ "message": "Bad credentials" }))]);
        assert_eq!(app().came(&http, "https://ci.acme.dev", "x", None, 1_000).unwrap_err(), Not::Said("GitHub did not say who you are: Bad credentials.".into()));
    }

    /// Turned away with nothing said of what was asked: that is told from a no, as long as the code is still good; after
    /// it, the same is asked three times.
    #[test]
    fn a_service_that_is_busy_is_told_from_one_that_says_no() {
        let busy = |who: &str, status: u16| Not::Busy(format!("{who} is busy (it answered {status}), and lets nobody in for a moment."));
        for status in [429, 500, 503] {
            let http = Says::new(vec![("access_token", status, Value::Null), ("conversions", status, Value::Null), ("/oauth/token", status, json!({ "access_token": "a", "message": "Down" }))]);
            assert_eq!(app().came(&http, "https://ci.acme.dev", "x", None, 1_000).unwrap_err(), busy("GitHub", status));
            assert_eq!(made(&http, None, "abcdefgh12").err(), Some(busy("GitHub", status)));
            assert_eq!(lab().came(&http, "https://ci.acme.dev", With::Renewal("r")).unwrap_err(), busy("GitLab", status));
            assert_eq!(http.asked.borrow().len(), 3);
            let http = Says::new(vec![("access_token", 200, json!({ "access_token": "t" })), ("/oauth/token", 200, json!({ "access_token": "a" })), ("/user", status, json!({ "message": "Down" })), ("/oauth/userinfo", status, json!({ "message": "Down" }))]);
            assert_eq!(app().came(&http, "https://ci.acme.dev", "x", None, 1_000).unwrap_err(), Not::Said("GitHub did not say who you are: Down.".into()));
            assert_eq!(lab().came(&http, "https://ci.acme.dev", With::Renewal("r")).unwrap_err(), Not::Said("GitLab did not say who you are: Down.".into()));
            assert_eq!(http.asked.borrow().len(), 8, "a code and a renewal once, whose they are three times each");
        }
    }

    /// An App of a person's own account: only that person comes from it, under any name, and nobody who took theirs.
    #[test]
    fn a_persons_own_account_is_theirs_alone() {
        let of = |owner: &str, owner_id: u64| { let http = Says::new(vec![("access_token", 200, json!({ "access_token": "t" })), ("/user", 200, ann())]); GitHub { owner: owner.into(), owner_id, owner_is_org: false, ..app() }.came(&http, "https://ci.acme.dev", "x", None, 1_000).unwrap() };
        assert_eq!((of("Ann", 11).from.as_deref(), of("Ann", 11).owner, of("ann-before", 11).owner, of("ann", 12).from, of("ann", 12).owner), (Some("github:Ann"), true, true, None, false));
    }

    /// An organization that has another name now is still the one its people come from; whoever took the name it had is
    /// nobody here, owner though they are of what is called so.
    #[test]
    fn an_organization_is_itself_under_another_name_and_its_old_one_is_no_way_in() {
        let came = |of_the_name: (u16, Value), of_it: (u16, Value)| {
            // (The App asks for a token of its own too, at another address that says `access_token`.)
            let http = Says::new(vec![("/login/oauth/access_token", 200, json!({ "access_token": "ghu_x" })), ("/user/memberships/orgs/acme", of_the_name.0, of_the_name.1), ("/user", 200, ann()),
                ("/installations/5/access_tokens", 201, json!({ "token": "ghs_x", "expires_at": "2099-01-01T00:00:00Z" })), ("/app/installations", 200, json!([{ "id": 5, "account": { "login": "acme-inc", "id": 9 } }])), ("/orgs/acme-inc/memberships/ann", of_it.0, of_it.1)]);
            app().came(&http, "https://ci.acme.dev", "c0de", Some("v"), 1_000).unwrap()
        };
        let anothers = || (200, json!({ "state": "active", "role": "admin", "organization": { "login": "acme", "id": 666 } }));
        let gone = || (404, json!({ "message": "Not Found" }));
        assert_eq!((came(anothers(), gone()).from, came(anothers(), gone()).owner), (None, false));
        for name in [anothers(), gone()] {
            let c = came(name, (200, json!({ "state": "active", "role": "member" })));
            assert_eq!((c.from.as_deref(), c.owner), (Some("github:acme"), false));
        }
    }

    #[test]
    fn the_app_asked_for_reads_who_is_in_the_organization_and_nothing_else() {
        let m = manifest("https://ci.acme.dev", "AcmeCI", &Owner { org: true, login: "acme".into() });
        assert_eq!((m["name"].as_str(), &m["default_permissions"], &m["public"], &m["request_oauth_on_install"]), (Some("AcmeCI sign-in acme"), &json!({ "members": "read" }), &json!(false), &json!(true)));
        assert_eq!((&m["callback_urls"], &m["redirect_url"]), (&json!(["https://ci.acme.dev/signin/github/done"]), &json!("https://ci.acme.dev/signin/github/made")));
        assert!(m.get("hook_attributes").is_none());
        // However long the names are, it is not the one of the App its repositories are connected with.
        for (called, login, name) in [("AcmeCI hosted test", "acme-platform-team", "AcmeCI hos sign-in acme-platf-"), ("AcmeCI hosted test", "acme-platforms1", "AcmeCI hos sign-in acme-platforms1"), ("AcmeCI hosted test", "acme", "AcmeCI hosted test sign-in acme")] {
            let (signs_in, runs) = (sign_in_name(called, login), github::app_name(called, login));
            assert!(signs_in.starts_with(name) && signs_in.chars().count() <= 34 && signs_in != runs, "{signs_in} beside {runs}");
        }
        let m = manifest("https://ci.acme.dev", "SuperCI", &Owner { org: false, login: "ann".into() });
        assert_eq!((&m["default_permissions"], &m["public"]), (&json!({}), &json!(true)));
    }

    #[test]
    fn the_app_github_made_is_kept_whole_or_not_at_all() {
        let all = json!({ "id": 7, "slug": "acmeci-sign-in-acme", "client_id": "Iv1.a", "client_secret": "shh", "pem": "-----BEGIN", "webhook_secret": null, "owner": { "login": "acme", "id": 9, "type": "Organization" } });
        let g = made(&Says::new(vec![("/app-manifests/abcdefgh12/conversions", 201, all.clone())]), None, "abcdefgh12").unwrap();
        assert_eq!((g.id, g.owner_id, g.owner_is_org, g.from().as_str(), g.client_secret.as_str()), (7, 9, true, "github:acme", "shh"));
        let mut less = all;
        less["client_secret"] = Value::Null;
        assert!(made(&Says::new(vec![("conversions", 201, less)]), None, "abcdefgh12").is_err_and(|e| matches!(e, Not::Said(why) if why.contains("client_secret"))));
        assert!(made(&Says::new(vec![("conversions", 404, json!({ "message": "Not Found" }))]), None, "abcdefgh12").is_err_and(|e| matches!(e, Not::Said(why) if why.ends_with("Not Found."))));
        assert!(made(&Says::new(vec![]), None, "../../user").is_err());
        // (One's own GitHub server is asked at its own address.)
        let http = Says::new(vec![("https://ghe.acme.dev/api/v3/app-manifests/", 404, json!({}))]);
        assert!(made(&http, Some("ghe.acme.dev"), "abcdefgh12").is_err());
    }

    /// An application it does not know is refused as it is set up, not to the first person who signs in.
    #[test]
    fn gitlab_says_whether_it_knows_the_application() {
        let known = |status: u16, v: Value| lab().is_known(&Says::new(vec![("https://gitlab.acme.dev/oauth/token", status, v)]), "https://ci.acme.dev");
        assert_eq!(known(400, json!({ "error": "invalid_grant", "error_description": "The provided authorization grant is invalid, expired, revoked…" })), Ok(()));
        assert!(known(401, json!({ "error": "invalid_client", "error_description": "Client authentication failed due to unknown client…" })).is_err_and(|e| e.contains("does not know this application")));
        assert_eq!(known(404, Value::Null).unwrap_err(), "gitlab.acme.dev did not answer as GitLab does: 404, it did not say why.");
    }

    fn lab() -> Group { Group::GitLab(crate::team::kept::GitLab { host: "gitlab.acme.dev".into(), group: "acme/platform".into(), client_id: "id".into(), client_secret: "shh".into() }) }
    fn tea() -> Group { Group::Gitea(crate::team::kept::Gitea { url: "https://acme.dev/git".into(), group: "acme".into(), client_id: "id".into(), client_secret: "shh".into() }) }

    /// As 1.26.2 and 29.0.0 answer (recorded).
    #[test]
    fn someone_from_gitea_comes_from_the_organization_only_when_in_it() {
        let came = |me: Value| {
            let http = Says::new(vec![("/login/oauth/access_token", 200, json!({ "access_token": "a", "token_type": "bearer", "expires_in": 3600, "refresh_token": "r2" })), ("/login/oauth/userinfo", 200, me)]);
            (tea().came(&http, "https://ci.acme.dev", With::Code { code: "c", verifier: "v" }), http.asked.take())
        };
        let ben = |groups: Value| json!({ "sub": "2", "name": "ben", "preferred_username": "ben", "email": "ben@acme.dev", "picture": "https://acme.dev/git/avatars/ee48", "groups": groups });
        let (c, asked) = came(ben(json!(["Acme", "Acme:owners"])));
        let c = c.unwrap();
        // (A Gitea at a path of its host: an id has no slash.)
        assert_eq!((c.id.as_str(), c.from.as_deref(), c.owner, c.renews.as_deref()), ("gt:acme.dev_git:2", Some("gitea:acme.dev/git/acme"), true, Some("r2")));
        assert!(superci_core::people::valid_id(&c.id));
        assert!(asked[0].starts_with("POST https://acme.dev/git/login/oauth/access_token ") && asked[0].contains("redirect_uri=https%3A%2F%2Fci.acme.dev%2Fsignin%2Fgitea%2Fdone&grant_type=authorization_code&code=c&code_verifier=v"), "{}", asked[0]);
        let of = |groups: Value| { let c = came(ben(groups)).0.unwrap(); (c.from.is_some(), c.owner) };
        assert_eq!((of(json!(["Acme", "Acme:builders"])), of(json!(["acme-old", "acme-old:owners"])), of(Value::Null)), ((true, false), (false, false), (false, false)));
        // Whom its administrator keeps from signing in: it answers with a page.
        assert_eq!(came(Value::Null).0.unwrap_err(), Not::Ended);
        let l = tea().link("https://ci.acme.dev", "st", "v");
        assert!(l.starts_with("https://acme.dev/git/login/oauth/authorize?client_id=id&redirect_uri=https%3A%2F%2Fci.acme.dev%2Fsignin%2Fgitea%2Fdone&response_type=code&scope=openid+profile+groups+read%3Auser&state=st&"), "{l}");
        assert!(valid_organization("acme") && !valid_organization("acme/platform") && !valid_organization(""));
    }

    /// Gitea says the same word of a code that is over and of a secret that is not the application's: nobody is signed out for
    /// the second.
    #[test]
    fn what_gitea_no_longer_takes_is_told_from_a_secret_it_does_not_know() {
        let says = |status: u16, error: &str, why: &str| { let v = if error.is_empty() { Value::Null } else { json!({ "error": error, "error_description": why }) };
            (tea().came(&Says::new(vec![("access_token", status, v.clone())]), "https://ci.acme.dev", With::Renewal("r1")).unwrap_err(), tea().is_known(&Says::new(vec![("access_token", status, v)]), "https://ci.acme.dev")) };
        let not_known = || Err("acme.dev/git does not know this application with this secret. Copy both again from the application's page there.".to_string());
        assert_eq!(says(400, "unauthorized_client", "client is not authorized"), (Not::Ended, Ok(())));
        assert_eq!(says(400, "invalid_grant", "user is not allowed to sign in"), (Not::Ended, Ok(())));
        assert_eq!(says(400, "unauthorized_client", "invalid client secret"), (Not::Said("Gitea did not sign you in: invalid client secret.".into()), not_known()));
        assert_eq!(says(400, "invalid_client", "cannot load client with client id: 'x'"), (Not::Said("Gitea did not sign you in: cannot load client with client id: 'x'.".into()), not_known()));
        assert_eq!(says(404, "", ""), (Not::Said("Gitea did not sign you in: it did not say why.".into()), Err("acme.dev/git did not answer as Gitea does: 404, it did not say why.".into())));
    }

    #[test]
    fn someone_from_gitlab_comes_from_the_group_only_when_in_that_very_one() {
        let came = |groups: Value, owns: Value| {
            let http = Says::new(vec![("/oauth/token", 200, json!({ "access_token": "a", "refresh_token": "r2", "token_type": "Bearer", "expires_in": 7200 })),
                ("/oauth/userinfo", 200, json!({ "sub": "5", "name": "Ben", "nickname": "ben", "preferred_username": "ben", "picture": "https://gitlab.acme.dev/a.png", "groups": groups, "https://gitlab.org/claims/groups/owner": owns }))]);
            (lab().came(&http, "https://ci.acme.dev", With::Code { code: "c", verifier: "v" }).unwrap(), http.asked.take())
        };
        let (c, asked) = came(json!(["acme", "acme/platform"]), json!(["acme/platform"]));
        assert_eq!((c.id.as_str(), c.from.as_deref(), c.owner, c.renews.as_deref()), ("gl:gitlab.acme.dev:5", Some("gitlab:gitlab.acme.dev/acme/platform"), true, Some("r2")));
        assert!(asked[0].starts_with("POST https://gitlab.acme.dev/oauth/token ") && asked[0].contains("grant_type=authorization_code&code=c&code_verifier=v"), "{}", asked[0]);
        assert_eq!(came(json!(["acme", "acme/platform-old"]), Value::Null).0.from, None);
        assert_eq!(came(Value::Null, Value::Null).0.from, None);
    }

    #[test]
    fn what_gitlab_no_longer_takes_is_told_from_what_it_could_not_answer() {
        let not = |status: u16, v: Value| lab().came(&Says::new(vec![("/oauth/token", status, v)]), "https://ci.acme.dev", With::Renewal("r1")).unwrap_err();
        assert_eq!(not(400, json!({ "error": "invalid_grant", "error_description": "The provided authorization grant is invalid" })), Not::Ended);
        assert_eq!(not(401, json!({ "error": "invalid_client", "error_description": "Client authentication failed" })), Not::Said("GitLab did not sign you in: Client authentication failed.".into()));
        assert_eq!(not(404, Value::Null), Not::Said("GitLab did not sign you in: it did not say why.".into()));
    }

    /// A service that does not answer from its `last`th call on.
    struct Until<'a> { http: &'a Says, last: usize }
    #[async_trait::async_trait(?Send)]
    impl Http for Until<'_> {
        async fn send(&self, r: Request) -> Result<Response> { if self.http.asked.borrow().len() == self.last { return Err("nobody answers".into()) } self.http.send(r).await }
    }
    /// `does` with each of its calls in turn not answered, until all of them are: how many that is, and what it then says.
    fn whole<T, E: std::fmt::Debug>(answers: impl Fn() -> Vec<(&'static str, u16, Value)>, does: impl Fn(&dyn Http) -> std::result::Result<T, E>, says: impl Fn(E) -> bool) -> (usize, T) {
        for last in 0..12 {
            let http = Says::new(answers());
            match does(&Until { http: &http, last }) { Ok(t) => return (last, t), Err(e) => assert!(says(e), "call {last}") }
        }
        panic!("it never ends")
    }

    /// Nobody is somebody, or gone, because a service did not answer: whichever call that is, it is said.
    #[test]
    fn a_call_not_answered_is_said_and_never_taken_for_a_no() {
        let said = |e: String| e.contains("nobody answers");
        let not = |e: Not| match e { Not::Said(why) => why.contains("nobody answers"), Not::Busy(why) => why.ends_with(" does not answer just now."), Not::Ended => false };
        let of_it = || vec![("/login/oauth/access_token", 200, json!({ "access_token": "ghu_x" })), ("/user/memberships/orgs/acme", 404, json!({ "message": "Not Found" })), ("/user/11", 200, ann()), ("/user", 200, ann()),
            ("/installations/5/access_tokens", 201, json!({ "token": "ghs_x", "expires_at": "2099-01-01T00:00:00Z" })), ("/app/installations", 200, json!([{ "id": 5, "account": { "login": "acme", "id": 9 } }])),
            ("/orgs/acme/memberships/ann", 200, json!({ "state": "active", "role": "admin" })), ("role=admin", 200, json!([{ "id": 11 }])), ("role=member", 200, json!([{ "id": 12 }, { "login": "no id" }]))];
        let (calls, c) = whole(of_it, |http| app().came(http, "https://ci.acme.dev", "c", None, 1_000), not);
        assert_eq!((calls, c.from.as_deref(), c.owner), (6, Some("github:acme"), true));
        let (calls, (login, all)) = whole(of_it, |http| { let a = app(); let o = a.asks(http, 1_000)?; Ok::<_, String>((o.login(11)?, o.everyone()?)) }, said);
        assert_eq!((calls, login.as_deref(), all), (5, Some("ann"), (BTreeSet::from([11]), BTreeSet::from([12]))));
        let manifest = || vec![("conversions", 201, json!({ "id": 7, "slug": "s", "client_id": "Iv1.a", "client_secret": "shh", "pem": "-----BEGIN", "owner": { "login": "acme", "id": 9, "type": "User" } }))];
        assert!(!whole(manifest, |http| made(http, None, "abc-efgh_12"), not).1.owner_is_org);
        let gitlab = || vec![("/oauth/token", 200, json!({ "access_token": "a" })), ("/oauth/userinfo", 200, json!({ "sub": "5", "nickname": "ben" }))];
        let (calls, c) = whole(gitlab, |http| lab().came(http, "https://ci.acme.dev", With::Renewal("r")), not);
        // (Called by their name there, where that is all GitLab says.)
        assert_eq!((calls, c.login.as_str(), c.name.as_str(), c.from, c.renews), (2, "ben", "ben", None, None));
        whole(|| vec![("/oauth/token", 400, json!({ "error": "invalid_grant" }))], |http| lab().is_known(http, "https://ci.acme.dev"), said);
    }

    /// What the App hears of somebody in its organization: a no is a no, and anything else is said.
    #[test]
    fn an_organization_tells_who_is_gone_from_what_it_could_not_answer() {
        let of = |part: &'static str, status: u16, v: Value| Says::new(vec![(part, status, v)]);
        let (a, broken) = (app(), || json!({ "message": "Server Error" }));
        fn on<'a>(of: &'a GitHub, http: &'a Says) -> Organization<'a> { Organization { of, called: "acme".into(), http, token: "ghs_x".into() } }
        assert_eq!(on(&a, &of("/user/11", 404, json!({}))).login(11), Ok(None));
        assert_eq!(on(&a, &of("/user/11", 200, json!({}))).login(11), Ok(None));
        assert_eq!(on(&a, &of("/user/11", 500, broken())).login(11), Err("GitHub answered 500: Server Error".into()));
        assert_eq!(on(&a, &of("/memberships/ann", 500, broken())).membership("ann"), Err("GitHub answered 500: Server Error".into()));
        assert_eq!(on(&a, &of("/memberships/ann", 200, json!({ "state": "pending", "role": "admin" }))).membership("ann"), Ok(None));
        // (What is no name on GitHub is asked of nobody.)
        assert_eq!(on(&a, &Says::new(vec![])).membership("../ann"), Ok(None));
        assert_eq!(on(&a, &Says::new(vec![])).token(), "ghs_x");
        // Not installed there any more: said, with where to put it back.
        let http = Says::new(vec![("/app/installations", 200, json!([{ "id": 5, "account": { "login": "other", "id": 8 } }]))]);
        assert!(a.asks(&http, 1_000).err().is_some_and(|e| e.contains("is not installed there") && e.ends_with("https://github.com/apps/acmeci-sign-in-acme/installations/new")));
    }

    #[test]
    fn an_answer_that_lacks_what_is_needed_makes_nothing() {
        let all = json!({ "id": 7, "slug": "s", "client_id": "Iv1.a", "client_secret": "shh", "pem": "-----BEGIN", "owner": { "login": "acme", "id": 9, "type": "Organization" } });
        for lacks in ["id", "slug", "client_id", "client_secret", "pem", "owner"] {
            let mut less = all.clone();
            less[lacks] = Value::Null;
            assert!(made(&Says::new(vec![("conversions", 201, less)]), None, "abcdefgh12").is_err_and(|e| matches!(e, Not::Said(why) if why.contains("Delete it there and try again."))), "{lacks}");
        }
        assert!(made(&Says::new(vec![]), None, "short").is_err());
        // Who GitLab says somebody is goes by the number it has them by.
        let not = |status: u16, me: Value| lab().came(&Says::new(vec![("/oauth/token", 200, json!({ "access_token": "a" })), ("/oauth/userinfo", status, me)]), "https://ci.acme.dev", With::Renewal("r")).unwrap_err();
        for (status, me) in [(401, json!({ "sub": "5", "error": "invalid_token" })), (200, json!({ "error": "invalid_token" })), (200, json!({ "sub": "5/../6", "error": "invalid_token" }))] { assert_eq!(not(status, me), Not::Said("GitLab did not say who you are: invalid_token.".into())) }
        let refused = |status: u16, v: Value| lab().came(&Says::new(vec![("/oauth/token", status, v)]), "https://ci.acme.dev", With::Renewal("r")).unwrap_err();
        for (status, v) in [(400, json!({ "access_token": "a", "message": "Down" })), (200, json!({ "access_token": "", "message": "Down" }))] { assert_eq!(refused(status, v), Not::Said("GitLab did not sign you in: Down.".into())) }
    }

    #[test]
    fn a_sign_in_link_says_who_asks_and_where_to_come_back() {
        let l = app().link("https://ci.acme.dev", "st", "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(l, "https://github.com/login/oauth/authorize?client_id=Iv1.a&redirect_uri=https%3A%2F%2Fci.acme.dev%2Fsignin%2Fgithub%2Fdone&state=st&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256");
        assert_eq!(app().install_link("st"), "https://github.com/apps/acmeci-sign-in-acme/installations/new?state=st");
        assert!(lab().link("https://ci.acme.dev", "st", "v").starts_with("https://gitlab.acme.dev/oauth/authorize?client_id=id&redirect_uri=https%3A%2F%2Fci.acme.dev%2Fsignin%2Fgitlab%2Fdone&response_type=code&scope=openid+profile&state=st&"));
        assert!(valid_group("acme/platform") && !valid_group("acme//x") && !valid_group("") && !valid_group("../x") && !valid_group("a b"));
    }

    #[test]
    fn tailscale_says_who_asks_in_a_header() {
        let of = |all: &'static [(&'static str, &'static str)]| tailscale(|n| all.iter().find(|(k, _)| *k == n).map(|(_, v)| v.to_string()));
        let c = of(&[("tailscale-user-login", "Ann@acme.dev"), ("tailscale-user-name", "=?utf-8?q?Ann_=C5=BDemait=C4=97?="), ("tailscale-user-profile-pic", "https://lh3.googleusercontent.com/a")]).unwrap();
        assert_eq!((c.id.as_str(), c.name.as_str(), c.from.as_deref(), c.owner), ("ts:ann@acme.dev", "Ann Žemaitė", Some("tailscale:acme.dev"), false));
        // Whom a domain says nothing of: added by an Admin alone.
        for login in [&[("tailscale-user-login", "ann@github")][..], &[("tailscale-user-login", "ann@gmail.com")]] { let c = of(login).unwrap(); assert!(c.from.is_none() && c.name == "ann") }
        assert!(of(&[]).is_none() && of(&[("tailscale-user-login", "")]).is_none() && of(&[("tailscale-user-login", "ann")]).is_none() && of(&[("tailscale-user-login", "a b@acme.dev")]).is_none());
        for login in ["@acme.dev", "ann@", "ann@acme@dev"] { assert!(tailscale(|n| (n == "tailscale-user-login").then(|| login.to_string())).is_none(), "{login}") }
        // (A name written in another way than is known is left as it came.)
        for as_it_is in ["=?utf-8?q?A", "=?iso-8859-1?q?A?=", "=?utf-8?=", "=?utf-8?q?=", "=?utf-8?b?!?=", "=?utf-8?q?A=5?=", "=?utf-8?b?/w==?="] { assert_eq!(decoded(as_it_is), as_it_is) }
        assert_eq!((decoded("=?utf-8?q??="), decoded("Ann =?utf-8?q?B?= C"), decoded("=?UTF-8?B?QQ==?= B =?utf-8?q?C?=")), (String::new(), "Ann B C".into(), "A B C".into()));
        assert_eq!((decoded("Ann Smith"), decoded("=?utf-8?q?A?= =?utf-8?q?nn?= B"), decoded("=?utf-8?b?xb0=?="), decoded("=?utf-8?q?=ZZ?=")), ("Ann Smith".into(), "Ann B".into(), "Ž".into(), "=?utf-8?q?=ZZ?=".to_string()));
    }
}
