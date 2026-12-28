//! People with accounts on GitHub and GitLab, as the two say who somebody is to an App or an application a team made: who
//! signs in to it, who is in the organization or the group, and who has left. The test plays the person at their browser:
//! `signs_in`, `installs` and `makes` each say where GitHub's or GitLab's page sends the browser on to.
//!
//! What they answer is as their documentation gives it (docs.github.com/apps/creating-github-apps, /rest/orgs/members,
//! docs.gitlab.com/integration/openid_connect_provider), and a refusal in the words each uses.
use std::collections::BTreeMap;

use serde_json::{json, Value};
use superci_core::crypto::{b64url, sha256};
use superci_core::io::{Request, Response};

use crate::github::{APP_ID, INSTALLATION, OWNER};
use crate::{GitHub, GitLab};

/// The application a team makes on GitLab by hand: its id and its secret.
pub const APPLICATION: (&str, &str) = ("a5c5c0ffee00000000000000000000000000000000000000000000000000beef", "gloas-secret-for-tests");

/// Somebody with an account. `role`: what they are in the organization (`admin`, `member`), or in the group (`owner`,
/// `maintainer`, `developer`); none, not in it. `invited`: to the organization, and not in it yet.
#[derive(Clone, Debug)]
pub struct Someone { pub id: u64, pub login: String, pub name: String, pub role: Option<String>, pub invited: bool }

/// What a browser came back with, until it is asked about: whose it is, and what it was begun with.
struct Code { login: String, client: String, back: String, challenge: Option<String> }

#[derive(Default)]
pub struct People {
    all: Vec<Someone>,
    /// The Apps made from a dashboard's form, by the code each came back with; and as they are.
    made: BTreeMap<String, Value>,
    codes: BTreeMap<String, Code>,
    /// Whose each token is, and what asks again later (GitLab's: each good once).
    tokens: BTreeMap<String, String>,
    renewals: BTreeMap<String, String>,
    /// What the group is called (nothing: `acme`), and who owns another of a name, by theirs.
    group: String,
    owns: BTreeMap<String, String>,
    next: u64,
}

impl People {
    fn of(&self, login: &str) -> Option<&Someone> { self.all.iter().find(|s| s.login.eq_ignore_ascii_case(login)) }
    fn new(&mut self, begins: &str) -> String { self.next += 1; format!("{begins}{:016}", self.next) }
    fn is(&mut self, id: u64, login: &str, name: &str, role: Option<&str>) {
        self.all.retain(|s| s.id != id);
        self.all.push(Someone { id, login: login.into(), name: name.into(), role: role.map(str::to_string), invited: false });
    }
    /// A code for whoever signs in at this link, and the address their browser goes on to with it.
    fn comes_back(&mut self, link: &str, login: &str) -> String {
        assert!(self.of(login).is_some(), "nobody is called {login}");
        let u = url::Url::parse(link).unwrap();
        let q: BTreeMap<String, String> = u.query_pairs().into_owned().collect();
        let code = self.new("c0de");
        let back = q["redirect_uri"].clone();
        self.codes.insert(code.clone(), Code { login: login.into(), client: q["client_id"].clone(), back: back.clone(), challenge: q.get("code_challenge").cloned() });
        with(&back, &[("code", &code), ("state", &q["state"])])
    }
    /// Whose this code is, if it is asked about as it was begun: once.
    fn whose(&mut self, form: &BTreeMap<String, String>) -> Option<String> {
        let c = self.codes.remove(form.get("code")?)?;
        let verified = c.challenge.as_ref().is_none_or(|c| form.get("code_verifier").is_some_and(|v| *c == b64url(&sha256(v.as_bytes()))));
        (verified && form.get("client_id") == Some(&c.client) && form.get("redirect_uri") == Some(&c.back)).then_some(c.login)
    }
}

/// An address with more in its query.
fn with(address: &str, query: &[(&str, &str)]) -> String { let mut u = url::Url::parse(address).unwrap(); u.query_pairs_mut().extend_pairs(query); u.to_string() }
fn form(r: &Request) -> BTreeMap<String, String> { url::form_urlencoded::parse(&r.body).into_owned().collect() }
fn bearer(r: &Request) -> &str { r.header("authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or_default() }
fn said(status: u16, v: Value) -> Option<Response> { Some(Response::new(status, "application/json; charset=utf-8", v.to_string())) }
fn unescaped(s: &str) -> String { s.replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&") }
fn between<'a>(text: &'a str, from: &str, to: &str) -> &'a str { let rest = text.split_once(from).unwrap_or_else(|| panic!("no {from} in: {text}")).1; rest.split_once(to).unwrap().0 }

/// A picture: one dot of a colour, as a PNG.
pub fn dot() -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGPwqv3/HwAFoQLGyKhj2wAAAABJRU5ErkJggg==").unwrap()
}

impl GitHub {
    /// Somebody with an account on GitHub, and what they are in the organization from now on (`admin`, `member`; none:
    /// not in it, or not any more).
    pub fn somebody(&self, id: u64, login: &str, name: &str, role: Option<&str>) { self.people.lock().unwrap().is(id, login, name, role) }

    /// They are invited to the organization, and have not said yes.
    pub fn invited(&self, login: &str) { if let Some(s) = self.people.lock().unwrap().all.iter_mut().find(|s| s.login == login) { (s.role, s.invited) = (Some("member".into()), true) } }

    /// Somebody's account under another name.
    pub fn renamed(&self, login: &str, to: &str) { if let Some(s) = self.people.lock().unwrap().all.iter_mut().find(|s| s.login == login) { s.login = to.into() } }

    /// Where GitHub's page sends the browser on to, once whoever is signed in there as `login` says yes to `link`.
    pub fn signs_in(&self, link: &str, login: &str) -> String {
        assert!(link.starts_with("https://github.com/login/oauth/authorize?"), "{link}");
        self.people.lock().unwrap().comes_back(link, login)
    }

    /// Where it sends the browser once GitHub has made the App a page of a dashboard's asks for (`html`: that page, whose
    /// form goes to GitHub by itself).
    pub fn makes(&self, html: &str) -> String {
        let to = unescaped(between(html, r#"action=""#, "\""));
        assert!(to.starts_with(&format!("https://github.com/organizations/{OWNER}/settings/apps/new?state=")) || to.starts_with("https://github.com/settings/apps/new?state="), "{to}");
        let manifest: Value = serde_json::from_str(&unescaped(between(html, r#"name="manifest" value=""#, "\""))).unwrap();
        let mut p = self.people.lock().unwrap();
        let code = p.new("manifest");
        let state = url::Url::parse(&to).unwrap().query_pairs().find(|(k, _)| k == "state").map(|(_, v)| v.into_owned()).unwrap();
        let back = with(manifest["redirect_url"].as_str().unwrap(), &[("code", &code), ("state", &state)]);
        p.made.insert(code, manifest);
        back
    }

    /// Somebody ends their account there: nobody has that number any more.
    pub fn ends(&self, id: u64) { self.people.lock().unwrap().all.retain(|s| s.id != id) }

    /// Where it sends the browser once `login`, who owns the organization, has installed the App whose page `link` is.
    pub fn installs(&self, link: &str, login: &str) -> String {
        let (state, slug) = (between(&format!("{link}&"), "state=", "&").to_string(), between(link, "https://github.com/apps/", "/installations/new").to_string());
        self.set_installed(false, false);
        let mut p = self.people.lock().unwrap();
        let app = p.made.values().find(|a| a["slug"] == slug.as_str()).cloned().unwrap_or_else(|| panic!("no App {slug} was made"));
        let back = app["callback_urls"][0].as_str().unwrap().to_string();
        let code = p.new("c0de");
        p.codes.insert(code.clone(), Code { login: login.into(), client: app["client_id"].as_str().unwrap().into(), back: back.clone(), challenge: None });
        with(&back, &[("code", &code), ("installation_id", &INSTALLATION.to_string()), ("setup_action", "install"), ("state", &state)])
    }

    /// What GitHub answers of people. None: not of that.
    pub(crate) fn of_people(&self, r: &Request) -> Option<Response> {
        let url = url::Url::parse(&r.url).ok()?;
        let segs: Vec<&str> = url.path().trim_matches('/').split('/').collect();
        let nobody = || said(404, json!({ "message": "Not Found", "documentation_url": "https://docs.github.com/rest", "status": "404" }));
        let mut p = self.people.lock().unwrap();
        let simple = |s: &Someone| json!({ "login": s.login, "id": s.id, "node_id": "MDQ6VXNlcjE=", "avatar_url": format!("https://avatars.githubusercontent.com/u/{}?v=4", s.id), "html_url": format!("https://github.com/{}", s.login), "type": "User", "site_admin": false });
        let whole = |s: &Someone| { let mut v = simple(s); v["name"] = json!(s.name); v["company"] = Value::Null; v };
        let membership = |s: &Someone| json!({ "url": format!("https://api.github.com/orgs/{OWNER}/memberships/{}", s.login), "state": if s.invited { "pending" } else { "active" }, "role": s.role, "organization": { "login": OWNER, "id": 9_919 }, "user": simple(s) });
        match (url.host_str()?, r.method.as_str(), segs.as_slice()) {
            ("avatars.githubusercontent.com", "GET", ["u", _]) | ("secure.gravatar.com", "GET", ["avatar", _]) => Some(Response::new(200, "image/png", dot())),
            ("github.com", "POST", ["login", "oauth", "access_token"]) => {
                let f = form(r);
                let refused = |kind: &str, why: &str| said(200, json!({ "error": kind, "error_description": why, "error_uri": "https://docs.github.com/apps/managing-oauth-apps/troubleshooting-oauth-app-access-token-request-errors/" }));
                if !p.made.values().any(|a| Some(a["client_id"].as_str().unwrap_or_default()) == f.get("client_id").map(String::as_str) && Some(a["client_secret"].as_str().unwrap_or_default()) == f.get("client_secret").map(String::as_str)) {
                    return refused("incorrect_client_credentials", "The client_id and/or client_secret passed are incorrect.")
                }
                let Some(login) = p.whose(&f) else { return refused("bad_verification_code", "The code passed is incorrect or expired.") };
                let token = p.new("ghu_");
                p.tokens.insert(token.clone(), login);
                said(200, json!({ "access_token": token, "expires_in": 28800, "refresh_token": "ghr_for-tests", "refresh_token_expires_in": 15897600, "scope": "", "token_type": "bearer" }))
            }
            // The App a dashboard's form asked for (docs.github.com/rest/apps/apps#create-a-github-app-from-a-manifest), once.
            ("api.github.com", "POST", ["app-manifests", code, "conversions"]) if p.made.get(*code).is_some_and(|a| a.get("slug").is_none()) => {
                let org = p.made[*code]["public"] != true;
                let id = APP_ID + 1 + p.made.len() as u64;
                let a = p.made.get_mut(*code)?;
                let name = a["name"].as_str().unwrap().to_string();
                (a["slug"], a["client_id"], a["client_secret"]) = (name.to_lowercase().replace(' ', "-").into(), format!("Iv1.{id:016}").into(), format!("secret-of-{id}").into());
                said(201, json!({ "id": id, "slug": a["slug"], "node_id": "A_kwDOAAAA", "owner": { "login": if org { OWNER } else { "octocat" }, "id": 9_919, "type": if org { "Organization" } else { "User" } }, "name": name, "description": a["description"],
                    "external_url": a["url"], "html_url": format!("https://github.com/apps/{}", a["slug"].as_str().unwrap()), "created_at": "2026-12-01T10:00:00Z", "updated_at": "2026-12-01T10:00:00Z",
                    "permissions": a["default_permissions"], "events": [], "client_id": a["client_id"], "client_secret": a["client_secret"], "webhook_secret": null, "pem": Self::app()["pem"] }))
            }
            // Whose this token is, and what they are in the organization, as they may ask themselves.
            ("api.github.com", "GET", ["user"]) => match p.tokens.get(bearer(r)).and_then(|l| p.of(l)) { Some(s) => said(200, whole(s)), None => said(401, json!({ "message": "Bad credentials", "documentation_url": "https://docs.github.com/rest", "status": "401" })) },
            ("api.github.com", "GET", ["user", "memberships", "orgs", OWNER]) => match p.tokens.get(bearer(r)).and_then(|l| p.of(l)) { Some(s) if s.role.is_some() => said(200, membership(s)), _ => nobody() },
            ("api.github.com", "GET", ["user", id]) => match p.all.iter().find(|s| s.id.to_string() == *id) { Some(s) => said(200, whole(s)), None => nobody() },
            ("api.github.com", "GET", ["users", login]) if p.of(login).is_some() => said(200, whole(p.of(login)?)),
            // As an App on the organization may ask.
            ("api.github.com", "GET", ["orgs", OWNER, "memberships", login]) => match p.of(login).filter(|s| s.role.is_some()) { Some(s) => said(200, membership(s)), None => nobody() },
            ("api.github.com", "GET", ["orgs", OWNER, "members"]) => {
                let role = url.query_pairs().find(|(k, _)| k == "role").map(|(_, v)| v.into_owned()).unwrap_or_else(|| "all".into());
                said(200, Value::Array(p.all.iter().filter(|s| !s.invited && s.role.as_ref().is_some_and(|r| role == "all" || *r == role)).map(simple).collect()))
            }
            _ => None,
        }
    }
}

impl GitLab {
    /// Somebody with an account on GitLab, and what they are in the group `acme` from now on (`owner`, `maintainer`,
    /// `developer`; none: not in it, or not any more).
    pub fn somebody(&self, id: u64, login: &str, name: &str, role: Option<&str>) { self.people.lock().unwrap().is(id, login, name, role) }

    /// Where GitLab's page sends the browser on to, once whoever is signed in there as `login` says yes to `link`.
    pub fn signs_in(&self, link: &str, login: &str) -> String {
        assert!(link.starts_with("https://gitlab.com/oauth/authorize?"), "{link}");
        self.people.lock().unwrap().comes_back(link, login)
    }

    /// The group has another name from now on; and somebody makes one of their own under a name nobody has.
    pub fn group_is_called(&self, name: &str) { self.people.lock().unwrap().group = name.into() }
    pub fn makes_a_group(&self, login: &str, name: &str) { self.people.lock().unwrap().owns.insert(login.into(), name.into()); }

    /// Somebody takes the application's access away on GitLab: nothing it was given is good any more.
    pub fn takes_away(&self, login: &str) { let mut p = self.people.lock().unwrap(); p.renewals.retain(|_, l| l != login); p.tokens.retain(|_, l| l != login) }

    /// What GitLab answers of people. None: not of that.
    pub(crate) fn of_people(&self, r: &Request) -> Option<Response> {
        let url = url::Url::parse(&r.url).ok()?;
        let mut p = self.people.lock().unwrap();
        match (r.method.as_str(), url.path()) {
            ("POST", "/oauth/token") => {
                let f = form(r);
                // (Recorded, 2026-12-26: what gitlab.com says to an application it does not know.)
                if (f.get("client_id").map(String::as_str), f.get("client_secret").map(String::as_str)) != (Some(APPLICATION.0), Some(APPLICATION.1)) {
                    return said(401, json!({ "error": "invalid_client", "error_description": "Client authentication failed due to unknown client, no client authentication included, or unsupported authentication method." }))
                }
                let login = if f.get("grant_type").is_some_and(|g| g == "refresh_token") { f.get("refresh_token").and_then(|t| p.renewals.remove(t)) } else { p.whose(&f) };
                let Some(login) = login else {
                    return said(400, json!({ "error": "invalid_grant", "error_description": "The provided authorization grant is invalid, expired, revoked, does not match the redirection URI used in the authorization request, or was issued to another client." }))
                };
                let (token, renewal) = (p.new("access"), p.new("renews"));
                p.tokens.retain(|_, l| *l != login);
                p.tokens.insert(token.clone(), login.clone());
                p.renewals.insert(renewal.clone(), login);
                said(200, json!({ "access_token": token, "token_type": "Bearer", "expires_in": 7200, "refresh_token": renewal, "scope": "openid profile", "created_at": 1_797_000_000 }))
            }
            ("GET", "/oauth/userinfo") => match p.tokens.get(bearer(r)).and_then(|l| p.of(l)) {
                Some(s) => {
                    let group = if p.group.is_empty() { "acme" } else { &p.group };
                    let mut groups: Vec<String> = if s.role.is_some() { vec![group.into(), format!("{group}/platform")] } else { vec![] };
                    groups.extend(p.owns.get(&s.login).cloned());
                    let mut v = json!({ "sub": s.id.to_string(), "name": s.name, "nickname": s.login, "preferred_username": s.login, "picture": format!("https://secure.gravatar.com/avatar/{}?s=80&d=identicon", s.id), "profile": format!("https://gitlab.com/{}", s.login),
                        "groups": groups });
                    if let Some(role) = &s.role { v[format!("https://gitlab.org/claims/groups/{role}")] = json!([group]) }
                    if let Some(own) = p.owns.get(&s.login) { v["https://gitlab.org/claims/groups/owner"] = json!([own]) }
                    said(200, v)
                }
                None => said(401, json!({ "error": "invalid_token", "error_description": "The access token is invalid" })),
            },
            ("GET", "/api/v4/users") if r.header("private-token").is_none() => {
                let login = url.query_pairs().find(|(k, _)| k == "username").map(|(_, v)| v.into_owned())?;
                said(200, Value::Array(p.of(&login).map(|s| json!({ "id": s.id, "username": s.login, "name": s.name, "state": "active", "locked": false, "avatar_url": format!("https://secure.gravatar.com/avatar/{}?s=80&d=identicon", s.id), "web_url": format!("https://gitlab.com/{}", s.login) })).into_iter().collect()))
            }
            _ => None,
        }
    }
}
