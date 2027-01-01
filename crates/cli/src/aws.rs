//! AWS from the dashboard with nothing installed: you sign in with AWS in the browser (AWS Sign-In's OAuth flow for
//! local developer tools, the one `aws login` uses: PKCE, a redirect back to 127.0.0.1, DPoP-bound tokens), and the
//! dashboard gets short-lived credentials (15 minutes, renewed for up to 12 hours) with your console permissions. With
//! them it creates what the control plane needs in your account through AWS's own APIs.
use sha2::{Digest, Sha256};

use superci_core::aws::{self, Credentials};
use superci_core::images;
use superci_core::crypto::{b64url, random_token, SigningKeyStore};
use superci_core::io::{self, Http, Request, Response};

use crate::host::{net, programs, thread, time};
use crate::Result;

/// AWS's public client for developer tools on the same machine as the browser.
const CLIENT_ID: &str = "arn:aws:signin:::devtools/same-device";
/// The same for a browser on another computer: AWS's page shows a code in place of coming back (as `aws login --remote`).
const CLIENT_ID_APART: &str = "arn:aws:signin:::devtools/cross-device";

fn signin_base(region: &str) -> String { format!("https://{region}.signin.aws.amazon.com") }

fn now_ms() -> u64 { time::SystemTime::now().duration_since(time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0) }

/// The blocking HTTP client behind core's async calls.
pub struct Blocking(net::Agent);

impl Blocking {
    pub fn new() -> Self { Blocking(net::Agent::config_builder().http_status_as_error(false).timeout_global(Some(std::time::Duration::from_secs(60))).build().into()) }
}

#[async_trait::async_trait(?Send)]
impl Http for Blocking {
    async fn send(&self, r: Request) -> io::Result<Response> {
        #[cfg(debug_assertions)]
        let r = to_stand_in(r);
        let mut builder = net::http::Request::builder().method(r.method.as_str()).uri(r.url.as_str());
        for (k, v) in &r.headers { builder = builder.header(k.as_str(), v.as_str()) }
        let request = builder.body(r.body.clone()).map_err(|e| e.to_string())?;
        let mut response = self.0.run(request).map_err(|e| format!("{} {}: {e}", r.method, r.url))?;
        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response.headers().iter().filter_map(|(k, v)| Some((k.as_str().to_string(), v.to_str().ok()?.to_string()))).collect();
        let body = response.body_mut().read_to_vec().map_err(|e| e.to_string())?;
        #[cfg(debug_assertions)]
        record(&r, status, &headers, &body);
        Ok(Response { status, headers, body })
    }
}

/// In a debug build with `SUPERCI_RECORD=FILE`: every exchange with AWS (and Cloudflare's API) is appended to that file, a line each (the
/// address, what was asked, the status, the answer's telling headers and the whole answer), to make test fixtures of what a real account answers.
/// No header is kept (the credentials are in them) but those that say which client asked (`SENT_KEPT`), nor a sign-in's exchange unless `SUPERCI_RECORD_SIGN_INS=1` too (for
/// fixtures of sign-ins and renewals: their tokens are real). The answers name the account: they are sanitized before
/// they are kept anywhere (`scripts/sanitize-recording.py`).
/// The headers a recording keeps of what was sent: which client asked (none holds a credential).
#[cfg(debug_assertions)]
const SENT_KEPT: [&str; 3] = ["x-modal-client-type", "x-modal-client-version", "x-modal-libmodal-version"];

#[cfg(debug_assertions)]
pub(crate) fn record(r: &Request, status: u16, headers: &[(String, String)], body: &[u8]) {
    let Some(file) = std::env::var_os("SUPERCI_RECORD").filter(|f| !f.is_empty()) else { return };
    if (r.url.contains("signin.") || r.url.contains("/oauth")) && std::env::var_os("SUPERCI_RECORD_SIGN_INS").is_none() { return }
    let target = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("x-amz-target")).map(|(_, v)| v.clone()).unwrap_or_default();
    // (Of the answer's headers, those that say something: what kind of error, where to, which version.)
    let said: Vec<(&String, &String)> = headers.iter().filter(|(k, _)| ["x-amzn-errortype", "location", "etag", "content-type", "content-range"].contains(&k.to_ascii_lowercase().as_str())).map(|(k, v)| (k, v)).collect();
    // (Of what was sent, only what says which client asked: Modal holds a client to it, and the test kit does too.)
    let sent: serde_json::Map<String, serde_json::Value> = r.headers.iter().filter(|(k, _)| SENT_KEPT.contains(&k.to_ascii_lowercase().as_str())).map(|(k, v)| (k.to_ascii_lowercase(), v.clone().into())).collect();
    let mut line = serde_json::json!({ "method": r.method, "url": r.url, "target": target, "asked": String::from_utf8_lossy(&r.body), "status": status, "headers": said, "answer": String::from_utf8_lossy(body) });
    if !sent.is_empty() { line["sent"] = sent.into() }
    use std::io::Write;
    // (One line at a time: questions are asked side by side.)
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) { let _ = f.write_all(format!("{line}\n").as_bytes()); }
}

/// In a debug build with `SUPERCI_STAND_IN=URL`: what is asked of AWS, GitHub's API, where GitHub keeps logs, gitlab.com and Cloudflare's API, goes to a
/// stand-in for them there instead (`superci_testkit`'s), as `URL/<the host>/<path>`.
#[cfg(debug_assertions)]
fn to_stand_in(mut r: Request) -> Request {
    let to = stand_in(&r.url);
    if to != r.url { r.url = to; r.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("host")); }
    r
}

/// An outside address, or (in a debug build with `SUPERCI_STAND_IN`) the stand-in's for it.
pub fn stand_in(url: &str) -> String {
    // (A control plane on this server is reached on this computer.)
    #[cfg(feature = "computer")]
    let url = &crate::plane_here::reached(url);
    superci_core::io::stand_in(url)
}

/// Waits `ms` before asking a cloud again what it may answer otherwise in a moment (a role just made, an image being
/// prepared). In a debug build with `SUPERCI_PAUSE_MS=N`, N milliseconds instead: the tests', whose answers are in hand.
pub fn pause(ms: u64) {
    #[cfg(debug_assertions)]
    let ms = std::env::var("SUPERCI_PAUSE_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(ms);
    thread::sleep(std::time::Duration::from_millis(ms))
}

/// How an error starts when AWS says a sign-in is over (see `Session::credentials`).
pub const ENDED: &str = "Your AWS sign-in has ended";

/// A sign-in on its way: sent to AWS's page, waiting for its redirect back.
pub struct Pending { client: &'static str, verifier: String, pub state: String, key: SigningKeyStore, region: String, redirect: String }

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Session {
    pub region: String,
    pub account_id: String,
    /// Who signed in (an ARN), shown on the dashboard.
    pub who: String,
    creds: Credentials,
    refresh_token: String,
    dpop: SigningKeyStore,
    /// Whom AWS gave it to (only they may renew it): none said, SuperCI on the computer whose browser signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    client: Option<String>,
}

/// AWS's sign-in page for this dashboard; it redirects back to `redirect` (http://127.0.0.1:<port>/oauth/callback).
pub fn authorize(region: &str, redirect: &str) -> (String, Pending) { asked_as(CLIENT_ID, region, redirect) }

/// The same where the browser is on another computer: its last page shows a code to bring back (base64 of a query with
/// `state` and `code`).
pub fn authorize_apart(region: &str) -> (String, Pending) { asked_as(CLIENT_ID_APART, region, &format!("{}/v1/sessions/confirmation", signin_base(region))) }

fn asked_as(client: &'static str, region: &str, redirect: &str) -> (String, Pending) {
    // As the AWS CLI does: a 64-character verifier from the unreserved set, and a UUID for state.
    let verifier = random_token(48);
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let state = uuid_v4();
    let q = url::form_urlencoded::Serializer::new(String::new()).extend_pairs([
        ("response_type", "code"), ("client_id", client), ("state", &state), ("code_challenge_method", "SHA-256"), ("scope", "openid"),
        ("redirect_uri", redirect), ("code_challenge", &challenge),
    ]).finish();
    (format!("{}/v1/authorize?{q}", signin_base(region)), Pending { client, verifier, state: state.clone(), key: SigningKeyStore::generate(), region: region.into(), redirect: redirect.into() })
}

/// The same sign-in, by way of AWS's sign-out: AWS's sign-in answers "400 Bad Request" when the browser still holds a
/// console session that has ended on AWS's side (aws/aws-cli#10186), and signing out clears it. AWS's sign-out goes on
/// to an address of AWS's own, here the sign-in.
pub fn signed_out_first(link: &str) -> String {
    format!("https://signin.aws.amazon.com/oauth?Action=logout&redirect_uri={}", url::form_urlencoded::byte_serialize(link.as_bytes()).collect::<String>())
}

fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).expect("randomness");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

/// What to send whoever looks after the AWS account when a sign-in may not be used by developer tools: what is asked
/// for, why, and the other way, their setting it up themselves.
pub const AWS_ADMIN_NOTE: &str = "We are setting up our CI to run in our own AWS account with SuperCI (superci.dev). It signs in to AWS the way the AWS CLI's `aws login` does, which needs the AWS managed policy SignInLocalDevelopmentAccess on my user or role. Could you attach it in IAM? Or run `npx @superci/cli dashboard` yourself and put the control plane in our account.";

/// The token endpoint, with a DPoP proof from the key this sign-in is bound to.
fn token_call(region: &str, key: &SigningKeyStore, body: serde_json::Value) -> Result<serde_json::Value> {
    let url = format!("{}/v1/token", signin_base(region));
    let proof = key.dpop(&url, now_ms() / 1000)?;
    let req = Request::new("POST", &url).with_header("content-type", "application/json").with_header("dpop", &proof).with_body(body.to_string());
    let r = futures::executor::block_on(Blocking::new().send(req))?;
    let v: serde_json::Value = serde_json::from_slice(&r.body).unwrap_or_default();
    if r.status >= 300 {
        let kind = v["error"].as_str().unwrap_or_default();
        if kind == "INSUFFICIENT_PERMISSIONS" {
            return Err(format!("AWS says this sign-in may not be used by developer tools: your user or role needs the SignInLocalDevelopmentAccess policy (an administrator can add it in IAM). A note to send them: \"{}\"", AWS_ADMIN_NOTE).into());
        }
        return Err(format!("AWS sign-in: {} {}", r.status, if v.is_null() { r.body_text() } else { v.to_string() }));
    }
    Ok(v)
}

fn session_from(region: &str, key: SigningKeyStore, v: &serde_json::Value, previous: Option<&Session>) -> Result<Session> {
    let t = &v["accessToken"];
    let s = |x: &serde_json::Value, k: &str| x[k].as_str().map(str::to_string).ok_or_else(|| format!("AWS sign-in answer without {k}"));
    let creds = Credentials { access_key_id: s(t, "accessKeyId")?, secret_access_key: s(t, "secretAccessKey")?, session_token: Some(s(t, "sessionToken")?),
        expires_at_ms: now_ms() + v["expiresIn"].as_u64().unwrap_or(900) * 1000 };
    let who = match (v["idToken"].as_str(), previous) {
        (Some(id), _) => {
            let payload = id.split('.').nth(1).ok_or("malformed id token")?;
            use base64::Engine;
            let claims: serde_json::Value = serde_json::from_slice(&base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
            claims["sub"].as_str().unwrap_or_default().to_string()
        }
        (None, Some(p)) => p.who.clone(),
        (None, None) => String::new(),
    };
    let account_id = who.split(':').nth(4).map(str::to_string).filter(|a| a.len() == 12).or_else(|| previous.map(|p| p.account_id.clone())).unwrap_or_default();
    Ok(Session { region: region.into(), account_id, who, creds, refresh_token: s(v, "refreshToken").or_else(|_| previous.map(|p| p.refresh_token.clone()).ok_or("no refresh token"))?, dpop: key, client: previous.and_then(|p| p.client.clone()) })
}

/// The redirect's code becomes a session.
pub fn exchange(p: Pending, code: &str) -> Result<Session> {
    let v = token_call(&p.region, &p.key, serde_json::json!({ "clientId": p.client, "grantType": "authorization_code", "code": code, "codeVerifier": p.verifier, "redirectUri": p.redirect }))?;
    session_from(&p.region, p.key, &v, None).map(|s| Session { client: (p.client != CLIENT_ID).then(|| p.client.to_string()), ..s })
}

/// Why AWS refused a sign-in's last step, in its own words, as far as it said any.
pub fn why_not(e: &str) -> String { e.split("\"message\":\"").nth(1).and_then(|m| m.split('"').next()).unwrap_or(e).trim_end_matches('.').to_string() }

/// Whether AWS refused a call because the credentials it was made with are over. A sign-in lives as long as the
/// AWS console session it was made from (twelve hours from when that one began, which may be most of them ago), and
/// AWS can end its credentials before they say they end.
pub fn expired(e: &str) -> bool {
    ["ExpiredToken", "RequestExpired"].iter().any(|code| e.starts_with(code) || e.contains(&format!(": {code}")) || e.contains(&format!("{code}:"))) || e.contains("security token included in the request is expired")
}

impl Session {
    /// An account reached with credentials given, not signed in to by anyone here (a role's, say): there is nothing to
    /// renew them with.
    pub fn given(account_id: &str, region: &str, creds: Credentials) -> Self {
        Session { region: region.into(), account_id: account_id.into(), who: String::new(), creds, refresh_token: String::new(), dpop: SigningKeyStore { private_b64: String::new(), kid: String::new() }, client: None }
    }

    /// The credentials in hand are taken as over (AWS said so): the next use renews them, or finds the sign-in ended.
    pub fn expire(&mut self) { self.creds.expires_at_ms = 0 }

    /// The credentials in hand end within two minutes: the next use renews them.
    pub fn due(&self) -> bool { self.creds.expires_at_ms < now_ms() + 120_000 }

    /// Credentials good for at least two more minutes, renewing them when needed.
    pub fn credentials(&mut self) -> Result<Credentials> {
        if self.due() {
            // (Given, with nothing to renew them with: over is over.)
            if self.dpop.private_b64.is_empty() { return Err(format!("{ENDED} (what was given for account {} is over)", self.account_id)) }
            let v = token_call(&self.region, &self.dpop, serde_json::json!({ "clientId": self.client.as_deref().unwrap_or(CLIENT_ID), "grantType": "refresh_token", "refreshToken": self.refresh_token }))
                // AWS answering that the sign-in is over (its refresh token lasts as long as the console session, twelve
                // hours at most) is said as that; AWS not answering leaves the sign-in as it is.
                .map_err(|e| if e.starts_with("AWS sign-in: 4") || e.starts_with("AWS says") { format!("{ENDED} ({e})") } else { e })?;
            *self = session_from(&self.region.clone(), self.dpop.clone(), &v, Some(self))?;
        }
        Ok(self.creds.clone())
    }
}

/// What a Cloudflare-hosted control plane needs in AWS: its identity provider, the role that trusts only it, the role's
/// launch-and-stop policy, and Spot's service role. Safe to repeat. Returns the role's ARN.
pub fn connect_runners(creds: &Credentials, account_id: &str, plane_url: &str, plane_id: &str, audience: &str) -> Result<String> {
    let http = Blocking::new();
    let host = url::Url::parse(plane_url).ok().and_then(|u| u.host_str().map(str::to_string)).ok_or("bad control plane URL")?;
    let iam = |action: &str, params: serde_json::Value| futures::executor::block_on(aws::iam(&http, creds, action, params, now_ms()));
    let exists = |r: Result<String>| match r { Err(e) if e.starts_with("EntityAlreadyExists") => Ok(()), Err(e) => Err(e), Ok(_) => Ok(()) };
    let provider_arn = format!("arn:aws:iam::{account_id}:oidc-provider/{host}");
    exists(iam("CreateOpenIDConnectProvider", serde_json::json!({ "Url": plane_url, "ClientIDList": { "member": [audience] },
        "Tags": { "member": [{ "Key": "superci-plane", "Value": plane_id }] } })))?;
    let role = format!("superci-plane-{plane_id}");
    let trust = aws::trust_policy(&provider_arn, &host, plane_id, audience).to_string();
    match iam("CreateRole", serde_json::json!({ "RoleName": role, "AssumeRolePolicyDocument": trust, "MaxSessionDuration": 3600,
        "Description": format!("Assumed by the SuperCI control plane {plane_url} (OpenID Connect) to run GitHub Actions jobs."),
        "Tags": { "member": [{ "Key": "superci-plane", "Value": plane_id }] } })) {
        Err(e) if e.starts_with("EntityAlreadyExists") => { iam("UpdateAssumeRolePolicy", serde_json::json!({ "RoleName": role, "PolicyDocument": trust }))?; }
        r => { r?; }
    }
    iam("PutRolePolicy", serde_json::json!({ "RoleName": role, "PolicyName": "runner-machines", "PolicyDocument": aws::runner_policy(account_id, plane_id).to_string() }))?;
    match iam("CreateServiceLinkedRole", serde_json::json!({ "AWSServiceName": "spot.amazonaws.com" })) {
        Err(e) if e.starts_with("InvalidInput") || e.starts_with("EntityAlreadyExists") => {} // it exists already
        r => { r?; }
    }
    Ok(format!("arn:aws:iam::{account_id}:role/{role}"))
}

/// What a control plane's runner role (`superci-plane-<id>`, made by `connect_runners` or with an AWS control plane)
/// lacks of what this version asks for (`permissions::AWS_RUNNER`), read from IAM; and its own network, if a region
/// its machines use has none.
pub fn runner_role_missing(creds: &Credentials, account_id: &str, plane_id: &str, regions: &[String]) -> Result<Vec<&'static superci_core::permissions::Need>> {
    let http = Blocking::new();
    let have = futures::executor::block_on(aws::iam(&http, creds, "GetRolePolicy", serde_json::json!({ "RoleName": format!("superci-plane-{plane_id}"), "PolicyName": "runner-machines" }), now_ms()));
    let have = match have { Ok(xml) => policy_document(&xml), Err(e) if e.starts_with("NoSuchEntity") => None, Err(e) => return Err(e) };
    let mut missing = superci_core::permissions::aws_runner_missing(have.as_ref(), account_id, plane_id);
    if regions.iter().any(|r| matches!(futures::executor::block_on(aws::find_network(&http, r, creds, plane_id, now_ms())), Ok(None))) {
        missing.push(&superci_core::permissions::AWS_NETWORK);
    }
    Ok(missing)
}

/// Gives a control plane's runner role what this version asks for, and its own network in each region.
pub fn give_runner_role(creds: &Credentials, account_id: &str, plane_id: &str, regions: &[String]) -> Result<()> {
    let http = Blocking::new();
    futures::executor::block_on(aws::iam(&http, creds, "PutRolePolicy", serde_json::json!({ "RoleName": format!("superci-plane-{plane_id}"), "PolicyName": "runner-machines",
        "PolicyDocument": aws::runner_policy(account_id, plane_id).to_string() }), now_ms()))?;
    make_networks(creds, plane_id, regions)
}

/// `superci-cache` for AWS machines (Linux by architecture, and Windows), put in each region's cache bucket.
const CACHE_PROGRAMS: [(&str, &[u8]); 3] = programs::CACHE;

/// The control plane's own network in each region (`aws::make_network`), the regions at once, and its cache bucket
/// there with this version's `superci-cache` (see `superci_core::cache`). Without the bucket (an account that may
/// not make one) jobs use GitHub's own cache, as before: that is no reason for the rest not to be made.
pub fn make_networks(creds: &Credentials, plane_id: &str, regions: &[String]) -> Result<()> {
    let made: Vec<Result<()>> = thread::scope(|s| {
        let each: Vec<_> = regions.iter().map(|r| s.spawn(move || {
            let http = Blocking::new();
            futures::executor::block_on(aws::make_network(&http, r, creds, plane_id, now_ms())).map_err(|e| format!("{r}: {e}"))?;
            if let Err(e) = make_cache(&http, r, creds, plane_id) { eprintln!("The cache in {r} was not set up: {e}") }
            images_in(creds, r);
            Ok(())
        })).collect();
        each.into_iter().map(|h| h.join().unwrap_or(Err("making a network stopped".into()))).collect()
    });
    made.into_iter().collect()
}

/// The control plane's own network in each region of a further account: no cache bucket there. A CI has one cache, in
/// its first AWS account, and a bucket's name is the same in every account: one made here would keep the first out.
pub fn make_further_networks(creds: &Credentials, plane_id: &str, regions: &[String]) -> Result<()> {
    let made: Vec<Result<()>> = thread::scope(|s| {
        let each: Vec<_> = regions.iter().map(|r| s.spawn(move || {
            futures::executor::block_on(aws::make_network(&Blocking::new(), r, creds, plane_id, now_ms())).map_err(|e| format!("{r}: {e}"))?;
            images_in(creds, r);
            Ok(())
        })).collect();
        each.into_iter().map(|h| h.join().unwrap_or(Err("making a network stopped".into()))).collect()
    });
    made.into_iter().collect()
}

/// A region's runner images, seen to as its network is, with the person's sign-in (the control plane makes no
/// copies): where its maker does not publish the kind jobs boot now, the account's own copy of it; and of each kind
/// the account has copies of there, the build this version boots. What was asked for is said, and anything AWS refused
/// (the region's row then says the image is not there, with Copy). Copies of older builds stay until the new one is
/// there (`tidy_copies`).
fn images_in(creds: &Credentials, region: &str) {
    match copy_images_in(creds, region) {
        Ok(kinds) => kinds.iter().for_each(|k| eprintln!("Copying the runner image ({k}) into {region}: about seven minutes.")),
        Err(e) => eprintln!("The runner image was not copied into {region}: {e}"),
    }
}

/// The kinds of runner image `images_in` asked to be copied into a region.
pub fn copy_images_in(creds: &Credentials, region: &str) -> Result<Vec<String>> {
    let copies: Vec<images::Copy> = copied_images(creds, region)?.into_iter().filter(images::Copy::live).collect();
    let default = default_kind();
    let mut kinds: Vec<String> = vec![];
    copies.iter().for_each(|c| if !kinds.iter().any(|k| k == c.kind()) { kinds.push(c.kind().to_string()) });
    if !kinds.contains(&default) {
        let config = superci_core::plane::Config::new(String::new());
        // (Its maker's, there: nothing to copy.)
        match futures::executor::block_on(aws::latest_image(&Blocking::new(), region, creds, &config.image_owner, &default_image(), now_ms())) {
            Err(e) if e.starts_with("no image ") => kinds.push(default),
            r => { r.map_err(|e| format!("{region}: {e}"))?; }
        }
    }
    let mut asked = vec![];
    for kind in kinds {
        let pinned = aws::pinned_build(&kind).unwrap_or_default();
        if copies.iter().any(|c| c.kind() == kind && build_of(&c.name) >= pinned) { continue }
        copy_image_into(creds, region, &kind, &copy_source_for(region, &kind, None)?)?;
        asked.push(kind);
    }
    Ok(asked)
}

/// The cache bucket in each of these regions, in the first account (a further account's machines start there too).
pub fn make_caches(creds: &Credentials, plane_id: &str, regions: &[String]) -> Result<()> {
    let http = Blocking::new();
    regions.iter().try_for_each(|r| make_cache(&http, r, creds, plane_id).map_err(|e| format!("{r}: {e}")))
}

/// A further account's role given what this version asks for, and its networks (no cache there: see `make_further_networks`).
pub fn give_further_role(creds: &Credentials, account_id: &str, plane_id: &str, regions: &[String]) -> Result<()> {
    let http = Blocking::new();
    futures::executor::block_on(aws::iam(&http, creds, "PutRolePolicy", serde_json::json!({ "RoleName": format!("superci-plane-{plane_id}"), "PolicyName": "runner-machines",
        "PolicyDocument": aws::runner_policy(account_id, plane_id).to_string() }), now_ms()))?;
    make_further_networks(creds, plane_id, regions)
}

/// Removes the control plane's machines and networks in a further account's regions (its cache is the first account's).
pub fn delete_further_networks(creds: &Credentials, plane_id: &str, regions: &[&str]) -> Result<()> {
    let sleep = |ms: u64| thread::sleep(std::time::Duration::from_millis(ms));
    let others: Vec<String> = connected_planes(creds)?.into_iter().map(|p| p.plane_id).filter(|p| p != plane_id).collect();
    let others = &others;
    let done: Vec<Result<()>> = thread::scope(|s| {
        let each: Vec<_> = regions.iter().map(|r| s.spawn(move || {
            match futures::executor::block_on(aws::delete_network(&Blocking::new(), r, creds, plane_id, others, &now_ms, &sleep)) {
                Err(e) if kept_out_by_organization(&e) => Ok(()),
                done => done.map_err(|e| format!("{r}: {e}")),
            }
        })).collect();
        each.into_iter().map(|h| h.join().unwrap_or(Err("removing a network stopped".into()))).collect()
    });
    done.into_iter().collect()
}

fn make_cache(http: &Blocking, region: &str, creds: &Credentials, plane_id: &str) -> Result<()> {
    futures::executor::block_on(aws::make_bucket(http, region, creds, plane_id, now_ms()))?;
    crate::place::here().put_programs(http, region, creds, plane_id)
}

/// The programs a job's machine there fetches (the cache's, the job's own, the layer store's), for each kind of processor,
/// put in a region's bucket (see `place`).
pub fn put_programs(http: &Blocking, region: &str, creds: &Credentials, plane_id: &str) -> Result<()> {
    let cache = CACHE_PROGRAMS.iter().map(|(arch, program)| (superci_core::cache::program_key(arch), *program));
    let job = programs::JOB.iter().map(|(arch, program)| (superci_core::cache::job_key(arch), *program));
    let layers = programs::LAYERS.iter().map(|(arch, program)| (superci_core::cache::layers_key(arch), *program));
    cache.chain(job).chain(layers).try_for_each(|(key, program)| futures::executor::block_on(aws::put_once(http, region, creds, plane_id, &key, program, now_ms())))
}


/// Removes the control plane's machines, networks and cache buckets in these regions (all SuperCI offers, when it is
/// deleted); the network SuperCI's control planes share, only with the last of them. A
/// region the account's organization keeps it out of has nothing of the control plane's (nothing could be made
/// there), and is no network left behind.
pub fn delete_networks(creds: &Credentials, plane_id: &str, regions: &[&str]) -> Result<()> {
    let sleep = |ms: u64| thread::sleep(std::time::Duration::from_millis(ms));
    // The network SuperCI's control planes share goes once none of the others in the account uses it (one elsewhere
    // whose machines run here has a role here too).
    let others: Vec<String> = connected_planes(creds)?.into_iter().map(|p| p.plane_id).filter(|p| p != plane_id).collect();
    let others = &others;
    let done: Vec<Result<()>> = thread::scope(|s| {
        let each: Vec<_> = regions.iter().map(|r| s.spawn(move || {
            let http = Blocking::new();
            match futures::executor::block_on(aws::delete_network(&http, r, creds, plane_id, others, &now_ms, &sleep)) {
                Err(e) if kept_out_by_organization(&e) => return Ok(()),
                done => done.map_err(|e| format!("{r}: {e}"))?,
            }
            // Its cache bucket there, with all it keeps.
            match crate::place::here().delete_bucket(&http, r, creds, plane_id) {
                Err(e) if kept_out_by_organization(&e) => Ok(()),
                done => done.map_err(|e| format!("{r}: the cache bucket: {e}")),
            }
        })).collect();
        each.into_iter().map(|h| h.join().unwrap_or(Err("removing a network stopped".into()))).collect()
    });
    done.into_iter().collect()
}

/// Whether AWS refused something by a rule of the account's organization (and so for the whole account there).
pub fn kept_out_by_organization(e: &str) -> bool {
    aws::refusal(e).is_some_and(|r| matches!(r.by, aws::By::Organization | aws::By::OrganizationResources))
}

/// What AWS answered when asked whether something may be done in an account.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Allowed,
    /// Refused for want of permission: by whom, and by which policy when AWS says.
    Refused(aws::Refusal),
    /// AWS answered something else (said as it said it): not known either way.
    Unknown(String),
}

impl Answer {
    pub fn allowed(&self) -> bool { matches!(self, Answer::Allowed) }
    /// Refused by a policy of the account's organization, which nothing inside the account can lift.
    pub fn by_organization(&self) -> Option<&aws::Refusal> { match self { Answer::Refused(r) if r.by == aws::By::Organization => Some(r), _ => None } }
    fn of(result: Result<()>) -> Answer {
        match result { Ok(()) => Answer::Allowed, Err(e) => match aws::refusal(&e) { Some(r) => Answer::Refused(r), None => Answer::Unknown(e) } }
    }
}

/// What kind of account this is for SuperCI, from what it allows.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Nothing SuperCI needs is refused.
    Open,
    /// AWS said nothing of any region (it did not answer, or the sign-in was over): not known.
    Unanswered,
    /// A project of AWS's new sign-up: its organization pins it to one region. Until its owner activates AWS's
    /// "advanced features", AWS refuses spot there too; after (`activated`), spot is allowed. SuperCI works with
    /// what such an account allows as it is: it asks for no rule to be changed.
    Project { region: String, activated: bool },
    /// Its organization's policies (or the sign-in's own permissions) refuse some regions, or spot.
    Restricted,
}

/// The regions AWS's new sign-up puts projects in (by the contact address: the Americas, Europe with Africa and the
/// Middle East, Asia Pacific).
pub const PROJECT_REGIONS: [&str; 3] = ["us-east-2", "eu-north-1", "ap-southeast-2"];

/// What an AWS account allows of what SuperCI does there: asked with reads and dry runs only, so nothing is made,
/// started or changed.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Look {
    /// Each region the account has turned on, as AWS lists them (where it would not list them, the ones every account
    /// has that SuperCI offers): whether machines' networks can be read there (the first thing a set-up does).
    pub regions: Vec<(String, Answer)>,
    /// The regions AWS has that the account has not turned on (opt-in regions, as Spain's): nothing is asked there.
    pub not_enabled: Vec<String>,
    /// The region the questions below were asked in: the first one allowed.
    pub asked_in: Option<String>,
    /// Whether a spot machine and an on-demand one of the default size could be started.
    pub spot: Option<Answer>,
    pub on_demand: Option<Answer>,
    /// How many vCPUs of each the account may run at once there.
    pub spot_cpus: Option<u32>,
    pub on_demand_cpus: Option<u32>,
    /// The regions allowed, each with whether the image jobs run on is there (published, or the account's own copy;
    /// not known: AWS did not say).
    pub images: Vec<(String, Option<bool>)>,
    /// The AWS organization the account is in, when it is in one: its id and its management account.
    pub organization_id: Option<String>,
    pub management_account: Option<String>,
}

impl Look {
    pub fn allowed_regions(&self) -> Vec<&str> { self.regions.iter().filter(|(_, a)| a.allowed()).map(|(r, _)| r.as_str()).collect() }

    /// The regions to offer for this account, in the order they are offered in: the ones it has turned on, and the
    /// ones it has not (shown, and not to be chosen until it has).
    pub fn offered(&self) -> Vec<String> {
        let mut all: Vec<String> = self.regions.iter().map(|(r, _)| r.clone()).chain(self.not_enabled.iter().cloned()).collect();
        superci_core::page::sort_regions(&mut all);
        all
    }

    /// The regions jobs can run in as things are: allowed, and with the image jobs run on.
    pub fn usable_regions(&self) -> Vec<&str> { self.images.iter().filter(|(_, there)| *there == Some(true)).map(|(r, _)| r.as_str()).collect() }

    /// The regions allowed where the image jobs run on is missing: a control plane there could start no job until
    /// the image is copied in.
    /// The regions a control plane or runners can be set up in: those jobs can run in now, and those its runner image
    /// is copied into as they are set up (see `copy_images_in`), in the order they were looked at.
    pub fn settable_regions(&self) -> Vec<&str> { self.images.iter().filter(|(_, there)| there.is_some()).map(|(r, _)| r.as_str()).collect() }

    pub fn regions_without_image(&self) -> Vec<&str> { self.images.iter().filter(|(_, there)| *there == Some(false)).map(|(r, _)| r.as_str()).collect() }

    /// The organization's refusal, when there is one (a region's, else spot's): it names the policy and the
    /// organization's management account.
    pub fn organization(&self) -> Option<&aws::Refusal> {
        self.regions.iter().filter_map(|(_, a)| a.by_organization()).chain(self.spot.iter().filter_map(|a| a.by_organization())).find(|r| !r.policy.is_empty())
            .or_else(|| self.regions.iter().filter_map(|(_, a)| a.by_organization()).chain(self.spot.iter().filter_map(|a| a.by_organization())).next())
    }

    /// The account's limit of vCPUs at once where it holds jobs back (fewer than 32: a new account's), with where to
    /// ask AWS for more: the limit of what its jobs run on (spot, or on-demand where spot is refused).
    pub fn low_limit(&self) -> Option<(u32, String)> {
        let region = self.asked_in.as_deref()?;
        let spot_refused = matches!(self.spot, Some(Answer::Refused(_)));
        let (cpus, code) = if spot_refused { (self.on_demand_cpus?, aws::ON_DEMAND_CPU_QUOTA) } else { (self.spot_cpus?, aws::SPOT_CPU_QUOTA) };
        (cpus < 32).then(|| (cpus, aws::quota_link(region, code)))
    }

    /// What AWS said in place of an answer, when it said of no region whether the account may work there (the
    /// sign-in was over, or AWS did not answer): nothing is known of the account then.
    pub fn unanswered(&self) -> Option<&str> {
        let said: Option<Vec<&str>> = self.regions.iter().map(|(_, a)| match a { Answer::Unknown(e) => Some(e.as_str()), _ => None }).collect();
        said?.first().copied()
    }

    pub fn kind(&self) -> Kind {
        if self.unanswered().is_some() { return Kind::Unanswered }
        let allowed = self.allowed_regions();
        let refused = |region: &str| self.regions.iter().any(|(r, a)| r == region && a.by_organization().is_some());
        let spot_refused = self.spot.as_ref().is_some_and(|a| a.by_organization().is_some());
        // The new sign-up's mark: us-east-1 refused for what is regional and one home region of its three allowed, by
        // the organization's policy. No spot either, by another: not activated. (Activating takes that one away.)
        if let [only] = allowed.as_slice() {
            if PROJECT_REGIONS.contains(only) && refused("us-east-1") && (spot_refused || self.spot == Some(Answer::Allowed)) { return Kind::Project { region: only.to_string(), activated: !spot_refused } }
        }
        // (An account that manages its own organization, or is in none, with nothing refused, is open.)
        let any_refused = self.regions.iter().any(|(_, a)| matches!(a, Answer::Refused(_))) || matches!(self.spot, Some(Answer::Refused(_))) || matches!(self.on_demand, Some(Answer::Refused(_)));
        if any_refused { Kind::Restricted } else { Kind::Open }
    }
}

/// Asks an AWS account what it allows (see `Look`): which regions it has, a read in each of them at once, then, in
/// the first region allowed, whether a spot and an on-demand machine could be started (dry runs) and how many vCPUs
/// it may run.
pub fn look_at(creds: &Credentials) -> Look { look_with(&Blocking::new, creds) }

/// As `look_at`, over whatever answers for AWS (`http` makes a client for each question, asked side by side).
pub fn look_with<H: Http>(http: &(dyn Fn() -> H + Sync), creds: &Credentials) -> Look {
    // The regions the account has, as AWS lists them; where it would not, the ones every account has.
    let (asked, not_enabled) = match futures::executor::block_on(aws::regions(&http(), creds, now_ms())) {
        Ok(listed) => account_regions(&listed),
        Err(_) => (superci_core::page::REGIONS.iter().map(|r| r.to_string()).collect(), vec![]),
    };
    let regions: Vec<(String, Answer)> = thread::scope(|s| {
        let each: Vec<_> = asked.iter().map(|r| s.spawn(move || {
            let read = futures::executor::block_on(aws::ec2(&http(), r, creds, "DescribeVpcs", serde_json::json!({ "MaxResults": 5 }), now_ms())).map(|_| ());
            (r.clone(), Answer::of(read))
        })).collect();
        each.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut look = Look { regions, not_enabled, asked_in: None, spot: None, on_demand: None, spot_cpus: None, on_demand_cpus: None, images: vec![], organization_id: None, management_account: None };
    // The organization it is in, if any (a member may read this much of it; never its policies).
    if let Ok(org) = futures::executor::block_on(aws::json_call(&http(), "POST", "https://organizations.us-east-1.amazonaws.com/", "us-east-1", "organizations", Some("AWSOrganizationsV20161128.DescribeOrganization"), "application/x-amz-json-1.1", Some(&serde_json::json!({})), creds, now_ms())) {
        look.organization_id = org["Organization"]["Id"].as_str().map(str::to_string);
        look.management_account = org["Organization"]["MasterAccountId"].as_str().map(str::to_string);
    }
    let config = superci_core::plane::Config::new(String::new());
    // The image jobs run on (see `default_image`), in each region allowed.
    let image = default_image();
    let allowed: Vec<String> = look.allowed_regions().into_iter().map(str::to_string).collect();
    let found: Vec<(String, Result<String>)> = thread::scope(|s| {
        let each: Vec<_> = allowed.iter().map(|r| { let (config, image) = (&config, &image); s.spawn(move || (r.clone(), futures::executor::block_on(aws::latest_image(&http(), r, creds, &config.image_owner, image, now_ms())))) }).collect();
        each.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    look.images = found.iter().map(|(r, image)| (r.clone(), match image { Ok(_) => Some(true), Err(e) if e.starts_with("no image ") => Some(false), Err(_) => None })).collect();
    // The rest is asked in one region: the first that has the image, else the first allowed.
    let Some(region) = look.usable_regions().first().or(allowed.first().map(String::as_str).as_ref()).map(|r| r.to_string()) else { return look };
    let ours = found.into_iter().find(|(r, _)| *r == region).map(|(_, image)| image).unwrap_or(Err("not asked".into()));
    let kind = superci_core::spec::aws_instance_types(&superci_core::spec::Spec::default()).into_iter().next().unwrap_or("c8a.xlarge".into());
    // A dry run has to name an image that exists: where ours is not, Amazon's own Linux (its id is a public
    // parameter in every region).
    let image = match ours {
        Ok(id) => Some(id),
        Err(_) => futures::executor::block_on(aws::json_call(&http(), "POST", &format!("https://ssm.{region}.amazonaws.com/"), &region, "ssm", Some("AmazonSSM.GetParameter"), "application/x-amz-json-1.1",
            Some(&serde_json::json!({ "Name": "/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-x86_64" })), creds, now_ms())).ok().and_then(|v| v["Parameter"]["Value"].as_str().map(str::to_string)),
    };
    look.asked_in = Some(region.clone());
    let Some(image) = image else { return look };
    thread::scope(|s| {
        let spot = s.spawn(|| Answer::of(futures::executor::block_on(aws::could_run(&http(), &region, creds, &image, &kind, true, now_ms()))));
        let on_demand = s.spawn(|| Answer::of(futures::executor::block_on(aws::could_run(&http(), &region, creds, &image, &kind, false, now_ms()))));
        let spot_cpus = s.spawn(|| futures::executor::block_on(aws::cpu_quota(&http(), &region, creds, aws::SPOT_CPU_QUOTA, now_ms())).ok());
        let on_demand_cpus = s.spawn(|| futures::executor::block_on(aws::cpu_quota(&http(), &region, creds, aws::ON_DEMAND_CPU_QUOTA, now_ms())).ok());
        (look.spot, look.on_demand) = (spot.join().ok(), on_demand.join().ok());
        (look.spot_cpus, look.on_demand_cpus) = (spot_cpus.join().ok().flatten(), on_demand_cpus.join().ok().flatten());
    });
    look
}

/// AWS's list of regions split into the ones the account has turned on and the ones it has not, each in the order
/// they are offered in.
fn account_regions(listed: &[(String, bool)]) -> (Vec<String>, Vec<String>) {
    let of = |enabled: bool| listed.iter().filter(|(_, e)| *e == enabled).map(|(region, _)| region.clone()).collect::<Vec<String>>();
    let (mut on, mut off) = (of(true), of(false));
    superci_core::page::sort_regions(&mut on);
    superci_core::page::sort_regions(&mut off);
    (on, off)
}

/// Whether a control plane with runners can be set up in a region, asked before anything is made there: the region
/// is the account's to use (the read a set-up starts with).
pub fn region_ready(creds: &Credentials, region: &str) -> Result<()> {
    let http = Blocking::new();
    // (A region without the runner image is set up too: the image is copied in with its network, see `images_in`.)
    futures::executor::block_on(aws::ec2(&http, region, creds, "DescribeVpcs", serde_json::json!({ "MaxResults": 5 }), now_ms())).map(|_| ()).map_err(|e| format!("{region}: {e}"))
}

/// Where the image's maker lists each build's images, by region (public, read with no sign-in).
pub const IMAGE_LIST: &str = "https://api.github.com/repos/runs-on/runner-images-for-aws/releases?per_page=12";

/// The image a job that names none boots now (`runs-on: superci`: x64, the Ubuntu GitHub's `ubuntu-latest` is), as
/// its maker names it: what a region must have for such jobs to start there.
pub fn default_image() -> String {
    superci_core::plane::image_pattern(&superci_core::plane::Config::new(String::new()).image_name, &superci_core::spec::Spec::default(), now_ms())
}

/// Its kind, as its maker lists it (`ubuntu26-full-x64`).
pub fn default_kind() -> String { aws::image_flavor(&default_image()).to_string() }

/// The kinds of image a job may ask for (see `aws::IMAGE_BUILDS`).
pub fn image_kinds() -> Vec<&'static str> { aws::IMAGE_BUILDS.iter().map(|(k, _)| *k).collect() }

/// The build of a kind of image that a copy is made of, as its maker lists it: the build's stamp, and the image's id
/// in each region it is published in. This is how a copy learns its source from an account that can ask no other
/// region. The release the kind's pinned build came of (`aws::pinned_build`: a release is tagged a little before its
/// images are made, the same day, so the one tagged last before the build on its day), under the build's own stamp,
/// which names the copy as its maker's image is named; once it is no longer listed, the oldest newer one listed, as
/// jobs take where the image is published (`aws::pick_image`); with none newer, the newest.
pub fn published_image<H: Http>(http: &H, kind: &str) -> Result<(String, Vec<(String, String)>)> {
    let request = Request::new("GET", IMAGE_LIST).with_header("user-agent", "superci").with_header("accept", "application/vnd.github+json");
    let answer = futures::executor::block_on(http.send(request)).map_err(|e| format!("The list of runner images could not be read from GitHub: {e}"))?;
    if answer.status != 200 { return Err(format!("The list of runner images could not be read from GitHub (it answered {}).", answer.status)) }
    let releases: serde_json::Value = serde_json::from_slice(&answer.body).map_err(|e| format!("The list of runner images from GitHub could not be read: {e}"))?;
    // (Newest first, as GitHub lists them.)
    let listed: Vec<(String, Vec<(String, String)>)> = releases.as_array().into_iter().flatten().filter_map(|r| {
        let published = aws::published_images(r["body"].as_str()?, kind);
        let tag = r["tag_name"].as_str()?;
        let stamp = tag.rsplit('-').next().unwrap_or(tag).to_string();
        (!published.is_empty() && stamp.len() >= 8 && stamp.bytes().all(|b| b.is_ascii_digit())).then_some((stamp, published))
    }).collect();
    let build = aws::pinned_build(kind).unwrap_or_default();
    if let Some((_, published)) = listed.iter().find(|(stamp, _)| stamp.as_str() <= build && stamp.get(..8) == build.get(..8)) { return Ok((build.to_string(), published.clone())) }
    let newer = listed.iter().rfind(|(stamp, _)| stamp.as_str() > build);
    newer.or(listed.first()).cloned().ok_or_else(|| format!("The maker's list of runner images has no {kind} image now. Name one yourself: --from=REGION:ami-…"))
}

/// The name a copy of a kind of image gets: the name its maker's images have, with the build's stamp, so that it is
/// found as theirs are, and so that everyone who copies a build into a region asks for the one image.
pub fn copy_name(kind: &str, stamp: &str) -> String {
    let config = superci_core::plane::Config::new(String::new());
    format!("{}{stamp}", config.image_name.replace(aws::image_flavor(&config.image_name), kind).trim_end_matches('*'))
}

/// The account's own copies of runner images in a region, of every kind (see `images::copies`).
pub fn copied_images(creds: &Credentials, region: &str) -> Result<Vec<images::Copy>> {
    futures::executor::block_on(images::copies(&Blocking::new(), region, creds, now_ms())).map_err(|e| format!("{region}: {e}"))
}

/// Where a copy of a kind of image into a region would come from: the build's stamp, the region and the image there.
/// From its maker's list, or (`from`) a region and an image named instead. Nothing is changed by asking.
pub fn copy_source_for(region: &str, kind: &str, from: Option<(&str, &str)>) -> Result<(String, String, String)> {
    match from {
        Some((r, i)) => Ok((amz_stamp(), r.to_string(), i.to_string())),
        None => {
            let (stamp, published) = published_image(&Blocking::new(), kind)?;
            let (r, i) = aws::copy_source(&published, region).ok_or("The image is published in no other region to copy it from.")?.clone();
            Ok((stamp, r, i))
        }
    }
}

/// Starts copying a kind of image into a region, from a source `copy_source_for` gave: the copy's id (empty while EC2
/// does not list it yet). Whoever asks for the same build there within ten minutes, from here or another computer,
/// gets the one image (see `images::want`).
pub fn copy_image_into(creds: &Credentials, region: &str, kind: &str, (stamp, from_region, from_image): &(String, String, String)) -> Result<String> {
    Ok(match futures::executor::block_on(images::want(&Blocking::new(), region, creds, (from_region, from_image), &copy_name(kind, stamp), now_ms())).map_err(|e| format!("{region}: {e}"))? {
        images::Wanted::There(c) | images::Wanted::Coming(c) => c.id,
        images::Wanted::Asked(id) => id.unwrap_or_default(),
    })
}

/// Removes the account's own copies in a region, of every kind or of one, with their snapshots. How many, and how
/// many are left for being made still (see `images::remove`).
pub fn delete_copied_images(creds: &Credentials, region: &str, kind: Option<&str>) -> Result<(usize, usize)> {
    let http = Blocking::new();
    let copies: Vec<images::Copy> = copied_images(creds, region)?.into_iter().filter(|c| kind.is_none_or(|k| c.kind() == k)).collect();
    let mut removed = 0;
    for copy in &copies { removed += futures::executor::block_on(images::remove(&http, region, creds, copy, now_ms())).map_err(|e| format!("{region}: {e}"))? as usize; }
    Ok((removed, copies.len() - removed))
}

pub use superci_core::aws::build_of;

/// The build the account's copies of a kind hold, when its maker has a newer one out (the image is rebuilt every week
/// or two, and a copy stays what it was): the newest build among the copies.
pub fn behind<'a>(copies: &'a [images::Copy], kind: &str, newest: &str) -> Option<&'a str> {
    let have = copies.iter().filter(|c| c.kind() == kind).map(|c| build_of(&c.name)).filter(|b| !b.is_empty()).max()?;
    (have < newest).then_some(have)
}

/// A build's day, as people say it: 20261006080949 is 6 October 2026.
pub fn build_day(stamp: &str) -> String {
    const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    match (stamp.get(0..4), stamp.get(4..6).and_then(|m| m.parse::<usize>().ok()).filter(|m| (1..=12).contains(m)), stamp.get(6..8).and_then(|d| d.parse::<u32>().ok())) {
        (Some(year), Some(month), Some(day)) => format!("{day} {} {year}", MONTHS[month - 1]),
        _ => stamp.to_string(),
    }
}

/// The build to copy of each kind last read, and when.
static NEWEST: std::sync::Mutex<Vec<(String, u64, String)>> = std::sync::Mutex::new(Vec::new());

/// The build a copy of a kind is made of (see `published_image`), as its maker lists it (asked at most every six
/// hours: the list is GitHub's, read with no sign-in).
pub fn build_to_copy(kind: &str) -> Option<String> {
    let mut known = NEWEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, _, stamp)) = known.iter().find(|(k, at, _)| k == kind && now_ms() < at + 6 * 3_600_000) { return Some(stamp.clone()) }
    let stamp = published_image(&Blocking::new(), kind).ok()?.0;
    known.retain(|(k, ..)| k != kind);
    known.push((kind.to_string(), now_ms(), stamp.clone()));
    Some(stamp)
}

/// Removes the account's older copies of each kind in a region once a newer one of the kind is there (a copy that
/// replaced them), a second copy of a name (two asked for at once: see `images::surplus`), and one AWS failed to make.
/// The kind of each older one removed.
pub fn tidy_copies(creds: &Credentials, region: &str) -> Result<Vec<String>> {
    let http = Blocking::new();
    let copies = copied_images(creds, region)?;
    let newest = |kind: &str| copies.iter().filter(|c| c.kind() == kind && c.state == "available").map(|c| build_of(&c.name)).filter(|b| !b.is_empty()).max();
    let older: Vec<&images::Copy> = copies.iter().filter(|c| { let b = build_of(&c.name); !b.is_empty() && newest(c.kind()).is_some_and(|n| b < n) }).collect();
    for copy in older.iter().chain(&images::surplus(&copies)).chain(&copies.iter().filter(|c| !c.live()).collect::<Vec<_>>()) { futures::executor::block_on(images::remove(&http, region, creds, copy, now_ms())).map_err(|e| format!("{region}: {e}"))?; }
    Ok(older.iter().map(|c| c.kind().to_string()).collect())
}

/// A stamp of now, as the maker's builds have them (20261006080949).
fn amz_stamp() -> String { aws::amz_date(now_ms()).chars().filter(|c| c.is_ascii_digit()).take(14).collect() }

/// The policy in an IAM GetRolePolicy answer (URL-encoded JSON in XML).
fn policy_document(xml: &str) -> Option<serde_json::Value> {
    let encoded = aws::xml_tag(xml, "PolicyDocument")?;
    let decoded: String = url::form_urlencoded::parse(format!("d={}", encoded.replace('+', "%2B")).as_bytes()).map(|(_, v)| v).collect();
    serde_json::from_str(&decoded).ok()
}

/// Removes what `connect_runners` made for a control plane elsewhere: its role (with its policy) and the identity
/// provider that trusts it. Safe to repeat.
pub fn disconnect_runners(creds: &Credentials, account_id: &str, plane_url: &str, plane_id: &str) -> Result<()> {
    let http = Blocking::new();
    let host = url::Url::parse(plane_url).ok().and_then(|u| u.host_str().map(str::to_string)).ok_or("bad control plane URL")?;
    let iam = |action: &str, params: serde_json::Value| futures::executor::block_on(aws::iam(&http, creds, action, params, now_ms()));
    let gone = |r: Result<String>| match r { Err(e) if e.starts_with("NoSuchEntity") => Ok(()), Err(e) => Err(e), Ok(_) => Ok(()) };
    let role = format!("superci-plane-{plane_id}");
    gone(iam("DeleteRolePolicy", serde_json::json!({ "RoleName": role, "PolicyName": "runner-machines" })))?;
    gone(iam("DeleteRole", serde_json::json!({ "RoleName": role })))?;
    gone(iam("DeleteOpenIDConnectProvider", serde_json::json!({ "OpenIDConnectProviderArn": format!("arn:aws:iam::{account_id}:oidc-provider/{host}") })))
}

/// A control plane found through its role in this account: one running here (a Lambda function, with its region and
/// runs-on label), or one elsewhere whose machines run here (a role it assumes by OpenID Connect).
pub struct FoundPlane { pub plane_id: String, pub url: String, pub lambda: Option<(String, String)> }

/// The control planes this account runs or starts machines for: roles named `superci-plane-<id>`, described with
/// the control plane's URL.
pub fn connected_planes(creds: &Credentials) -> Result<Vec<FoundPlane>> {
    let http = Blocking::new();
    let (mut planes, mut marker) = (Vec::new(), None::<String>);
    loop {
        let xml = futures::executor::block_on(aws::iam(&http, creds, "ListRoles", serde_json::json!({ "MaxItems": 1000, "Marker": marker }), now_ms()))?;
        for role in xml.split("<member>").skip(1) {
            // (A plane's id is letters and digits: `superci-plane-<id>-convert` is its converter's.)
            let Some(id) = aws::xml_tag(role, "RoleName").and_then(|n| n.strip_prefix("superci-plane-")).filter(|id| id.bytes().all(|b| b.is_ascii_alphanumeric())) else { continue };
            let description = aws::xml_tag(role, "Description").unwrap_or_default();
            let url = description.split("SuperCI control plane ").nth(1).and_then(|r| r.split(' ').next()).unwrap_or_default().to_string();
            // "Runs the SuperCI control plane <url> (Lambda, <region>, runs-on <label>)."
            let lambda = description.starts_with("Runs the").then(|| {
                let inner = description.split("(Lambda, ").nth(1).unwrap_or_default().trim_end_matches(").");
                let mut parts = inner.split(", runs-on ");
                (parts.next().unwrap_or_default().to_string(), parts.next().unwrap_or("superci").to_string())
            });
            planes.push(FoundPlane { plane_id: id.to_string(), url, lambda });
        }
        marker = (aws::xml_tag(&xml, "IsTruncated") == Some("true")).then(|| aws::xml_tag(&xml, "Marker").map(str::to_string)).flatten();
        if marker.is_none() { return Ok(planes) }
    }
}

#[cfg(test)]
impl Session {
    /// A sign-in that never reaches AWS, for rendering pages in tests.
    /// The same, its credentials good until `expires_at_ms` (renewed, say, by another SuperCI).
    pub fn for_test_until(account_id: &str, expires_at_ms: u64) -> Self { let mut s = Self::for_test(account_id); s.creds.expires_at_ms = expires_at_ms; s.refresh_token = format!("renewed-{expires_at_ms}"); s }

    /// One whose own key cannot be read: it is not renewed now, which says nothing of its having ended.
    pub fn for_test_not_renewed(account_id: &str) -> Self { let mut s = Self::for_test(account_id); s.dpop.private_b64 = "no key".into(); s }

    pub fn for_test(account_id: &str) -> Self {
        Session { region: "us-east-1".into(), account_id: account_id.into(), who: String::new(), refresh_token: String::new(), dpop: SigningKeyStore::generate(), client: None,
            creds: Credentials { access_key_id: String::new(), secret_access_key: String::new(), session_token: None, expires_at_ms: 0 } }
    }
}

#[cfg(test)]
mod policy_tests {
    #[test]
    fn reads_the_policy_iam_gives_back() {
        let want = superci_core::aws::runner_policy("123456789012", "abc");
        let encoded: String = url::form_urlencoded::byte_serialize(want.to_string().as_bytes()).collect::<String>().replace('+', "%20");
        let xml = format!("<GetRolePolicyResponse><GetRolePolicyResult><PolicyName>runner-machines</PolicyName><PolicyDocument>{encoded}</PolicyDocument></GetRolePolicyResult></GetRolePolicyResponse>");
        assert_eq!(super::policy_document(&xml), Some(want));
    }
}

#[cfg(test)]
mod live_network {
    use superci_core::aws;

    fn creds() -> super::Credentials {
        let profile = std::env::var("SUPERCI_LIVE_AWS_PROFILE").unwrap();
        let out = std::process::Command::new("aws").args(["configure", "export-credentials", "--profile", &profile, "--format", "process"]).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        super::Credentials { access_key_id: v["AccessKeyId"].as_str().unwrap().into(), secret_access_key: v["SecretAccessKey"].as_str().unwrap().into(), session_token: v["SessionToken"].as_str().map(str::to_string), expires_at_ms: u64::MAX }
    }

    /// A control plane's own network made twice (the second changes nothing), a spot machine started in it that reaches
    /// the internet (its console says so), then the machine and the network removed (SUPERCI_LIVE_AWS_PROFILE; a cent or so).
    #[test]
    #[ignore]
    fn live_aws_network() {
        let (c, region, http) = (creds(), "us-east-1", super::Blocking::new());
        let plane = format!("livetest{}", superci_core::crypto::random_id(6).to_lowercase());
        let t = std::time::Instant::now();
        super::make_networks(&c, &plane, &[region.to_string()]).unwrap();
        eprintln!("made in {:?}", t.elapsed());
        let n = futures::executor::block_on(aws::find_network(&http, region, &c, &plane, super::now_ms())).unwrap().expect("found");
        eprintln!("{n:?}");
        assert!(n.subnets.len() >= 3, "a subnet per zone");
        super::make_networks(&c, &plane, &[region.to_string()]).unwrap();
        assert_eq!(futures::executor::block_on(aws::find_network(&http, region, &c, &plane, super::now_ms())).unwrap().as_ref(), Some(&n), "made once");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let image = futures::executor::block_on(aws::latest_image(&http, region, &c, "099720109477", "ubuntu/images/hvm-ssd-gp3/ubuntu-noble-24.04-amd64-server-*", super::now_ms())).unwrap();
            let user_data = "#!/bin/bash\necho \"superci-internet: $(curl -s -o /dev/null -w '%{http_code}' https://api.github.com)\" > /dev/console\nshutdown -h +5\n";
            let types = ["c7a.large".to_string(), "m7a.large".into(), "c7i.large".into()];
            let tags = [("superci-plane".to_string(), plane.clone()), ("Name".to_string(), "SuperCI live network test".to_string())];
            let started = futures::executor::block_on(aws::run_instance(&http, &c, &aws::Launch { region, network: Some(&n), image: &image, types: &types, user_data, disk_gb: 8, disk_mibs: 125, disk_iops: 3000, clock: None, skip: &[], tags: &tags, spot: true, os: "linux", avoid: &[], timer: None, jitter_ms: 0, fleet: false, store_disk: None }, super::now_ms(), &mut superci_core::aws::Told::default())).unwrap();
            eprintln!("started {} ({}) in {}", started.id, started.kind, started.zone);
            assert!(n.subnets.iter().any(|(z, _)| *z == started.zone));
            let described = futures::executor::block_on(aws::ec2(&http, region, &c, "DescribeInstances", serde_json::json!({ "InstanceId": [started.id] }), super::now_ms())).unwrap();
            assert!(described.contains(&format!("<vpcId>{}</vpcId>", n.vpc)) && described.contains(&format!("<groupId>{}</groupId>", n.security_group)));
            // Its console, once it has written it (a few minutes).
            for _ in 0..30 {
                std::thread::sleep(std::time::Duration::from_secs(20));
                let out = futures::executor::block_on(aws::ec2(&http, region, &c, "GetConsoleOutput", serde_json::json!({ "InstanceId": started.id, "Latest": "true" }), super::now_ms())).unwrap_or_default();
                let text = aws::xml_tag(&out, "output").and_then(|o| { use base64::Engine; base64::engine::general_purpose::STANDARD.decode(o.trim()).ok() }).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
                if let Some(line) = text.lines().find(|l| l.contains("superci-internet:")) { eprintln!("{line}"); assert!(line.contains("200")); return }
            }
            panic!("no console line in 10 minutes");
        }));
        let t = std::time::Instant::now();
        super::delete_networks(&c, &plane, &[region]).unwrap();
        eprintln!("removed in {:?}", t.elapsed());
        assert_eq!(futures::executor::block_on(aws::find_network(&http, region, &c, &plane, super::now_ms())).unwrap(), None);
        result.unwrap();
    }
}

mod live_role {
    /// Reads a control plane's runner role as the dashboard does (SUPERCI_LIVE_AWS_PROFILE; a role that is not there reads as
    /// lacking everything).
    #[test]
    #[ignore]
    fn live_runner_role_missing() {
        let profile = std::env::var("SUPERCI_LIVE_AWS_PROFILE").unwrap();
        let out = std::process::Command::new("aws").args(["configure", "export-credentials", "--profile", &profile, "--format", "process"]).output().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let creds = super::Credentials { access_key_id: v["AccessKeyId"].as_str().unwrap().into(), secret_access_key: v["SecretAccessKey"].as_str().unwrap().into(), session_token: v["SessionToken"].as_str().map(str::to_string), expires_at_ms: u64::MAX };
        let t = std::time::Instant::now();
        let missing = super::runner_role_missing(&creds, &std::env::var("SUPERCI_LIVE_AWS_ACCOUNT").unwrap(), "doesnotexist", &["us-east-1".to_string()]);
        eprintln!("{:?} in {:?}", missing.as_ref().map(|m| m.len()), t.elapsed());
        assert!(t.elapsed() < std::time::Duration::from_secs(20));
    }
}

/// AWS as it answered once: a recording of a real account (sanitized, see `scripts/sanitize-recording.py`) played
/// back, so that tests meet exactly what the service says. A question that was not recorded is no answer at all (a
/// status of 599), which fails whatever asked it.
#[cfg(test)]
pub mod replay {
    use super::*;

    #[derive(Clone)]
    pub struct Replay(std::sync::Arc<Vec<serde_json::Value>>, Option<std::sync::Arc<std::sync::Mutex<Vec<bool>>>>);

    impl Replay {
        /// The same, each recorded answer given once and in the order it was recorded: for a series of steps that
        /// ask the same thing before and after a change.
        pub fn in_order(recording: &str) -> Replay { let r = Replay::of(recording); let used = vec![false; r.0.len()]; Replay(r.0, Some(std::sync::Arc::new(std::sync::Mutex::new(used)))) }
        /// How many recorded answers were not asked for (in order: all of them should be).
        pub fn left(&self) -> usize { self.1.as_ref().map(|u| u.lock().unwrap().iter().filter(|u| !**u).count()).unwrap_or(0) }
        pub fn of(recording: &str) -> Replay { Replay(std::sync::Arc::new(recording.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).expect("a recording is a JSON object a line")).collect()), None) }
    }

    #[async_trait::async_trait(?Send)]
    impl Http for Replay {
        async fn send(&self, r: Request) -> io::Result<Response> {
            let target = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("x-amz-target")).map(|(_, v)| v.as_str()).unwrap_or_default();
            let asked = String::from_utf8_lossy(&r.body);
            let mut used = self.1.as_ref().map(|u| u.lock().unwrap());
            let at = self.0.iter().enumerate().position(|(i, x)| used.as_ref().is_none_or(|u| !u[i]) && x["method"] == r.method.as_str() && x["url"] == r.url.as_str() && x["target"] == target && x["asked"] == asked.as_ref());
            if let (Some(u), Some(i)) = (used.as_mut(), at) { u[i] = true }
            let found = at.map(|i| &self.0[i]);
            Ok(match found {
                Some(x) => Response { status: x["status"].as_u64().unwrap_or(0) as u16, headers: vec![], body: x["answer"].as_str().unwrap_or_default().as_bytes().to_vec() },
                None => Response { status: 599, headers: vec![], body: format!("<Response><Errors><Error><Code>NotRecorded</Code><Message>{} {} {target} {asked}</Message></Error></Errors></Response>", r.method, r.url).into_bytes() },
            })
        }
    }
}

/// Clouds answering as a test has them, on this computer, for code that reaches them over HTTP itself (Cloudflare's
/// API, registries, a control plane's address): a server answering each request with what `answer` makes of it, and
/// every outside address sent there (`SUPERCI_STAND_IN`) while `with` runs. Where they go is the process's, so one
/// such test at a time.
#[cfg(test)]
pub mod clouds {
    use std::io::{Read, Write};

    /// A whole HTTP answer: its status and body (JSON, by its first character; else text).
    pub fn answer(status: u16, body: &str) -> Vec<u8> {
        let kind = if body.starts_with('{') || body.starts_with('[') { "application/json" } else { "text/plain" };
        format!("HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).into_bytes()
    }

    /// An answer cut off midway: it says more is coming than comes before its connection closes.
    pub fn cut(status: u16) -> Vec<u8> { format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: 100\r\nconnection: close\r\n\r\n{{\"part").into_bytes() }

    /// Cloudflare's envelope around a result.
    pub fn cf(result: serde_json::Value) -> Vec<u8> { answer(200, &serde_json::json!({ "success": true, "errors": [], "result": result }).to_string()) }

    /// A server answering each request (its method, address and body) with what `answer` makes of it. Its address.
    pub fn serve(answer: impl Fn(&str, &str, &[u8]) -> Vec<u8> + Send + Sync + 'static) -> String { listen(move |method, path, _, body| answer(method, path, body)) }

    /// AWS as a test has it: each call answered with what `answer` makes of what it asks (its target, its action, or
    /// its method and address for an API by address, Lambda's) and its body.
    pub fn serve_aws(answer: impl Fn(&str, &[u8]) -> Vec<u8> + Send + Sync + 'static) -> String {
        listen(move |method, path, head, body| {
            let target = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("x-amz-target")).map(|(_, t)| t.trim().to_string()));
            let action = String::from_utf8_lossy(body).split('&').find_map(|kv| kv.strip_prefix("Action=").map(str::to_string));
            answer(&target.or(action).unwrap_or_else(|| format!("{method} {path}")), body)
        })
    }

    /// AWS's error for a JSON API (`kind`), or for a query API (IAM's) when `kind` is said with `query:`.
    pub fn aws_error(kind: &str) -> Vec<u8> {
        match kind.strip_prefix("query:") {
            Some(code) => answer(400, &format!("<ErrorResponse><Error><Code>{code}</Code><Message>Refused.</Message></Error></ErrorResponse>")),
            None => answer(400, &serde_json::json!({ "__type": kind, "message": "Refused." }).to_string()),
        }
    }

    fn listen(answer: impl Fn(&str, &str, &str, &[u8]) -> Vec<u8> + Send + Sync + 'static) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let answer = std::sync::Arc::new(answer);
        std::thread::spawn(move || for mut s in listener.incoming().flatten() {
            let answer = answer.clone();
            std::thread::spawn(move || {
                let mut got = vec![];
                let mut buf = [0u8; 65536];
                let head = loop {
                    let Ok(n) = s.read(&mut buf) else { return };
                    if n == 0 { return }
                    got.extend_from_slice(&buf[..n]);
                    if let Some(at) = got.windows(4).position(|w| w == b"\r\n\r\n") { break at + 4 }
                };
                let text = String::from_utf8_lossy(&got[..head]).to_string();
                let length: usize = text.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0))).unwrap_or(0);
                while got.len() < head + length { let Ok(n) = s.read(&mut buf) else { return }; if n == 0 { break } got.extend_from_slice(&buf[..n]); }
                let mut first = text.split_whitespace();
                let (method, path) = (first.next().unwrap_or_default().to_string(), first.next().unwrap_or_default().to_string());
                let _ = s.write_all(&answer(&method, &path, &text, &got[head..]));
            });
        });
        url
    }

    /// An address nobody answers at.
    pub fn closed() -> String {
        // (A port held for the whole run by a connection of this process's own, which nothing listens at: connecting
        // there is refused, and no other test is given it. One let go could be another test's server a moment later,
        // answering for a cloud that was to answer nothing.)
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let held = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let port = held.local_addr().unwrap().port();
        std::mem::forget((held, listener.accept().unwrap().0));
        format!("http://127.0.0.1:{port}")
    }

    /// `f` run with every outside address sent to `at` (and no pause between tries), one such test at a time.
    pub fn with<T>(at: &str, f: impl FnOnce() -> T) -> T {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("SUPERCI_STAND_IN", at);
        std::env::set_var("SUPERCI_PAUSE_MS", "0");
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
        std::env::remove_var("SUPERCI_STAND_IN");
        std::env::remove_var("SUPERCI_PAUSE_MS");
        out.unwrap_or_else(|p| std::panic::resume_unwind(p))
    }
}

#[cfg(test)]
mod answers {
    use super::clouds::{self, answer, aws_error, cut, with};
    use super::replay::Replay;
    use super::*;

    fn creds() -> Credentials { Credentials { access_key_id: "AKIDEXAMPLE".into(), secret_access_key: "secret".into(), session_token: None, expires_at_ms: 0 } }

    /// The maker's list of builds, with one image published only in `region`.
    fn releases(region: &str) -> String {
        serde_json::json!([{ "tag_name": "v2.2-20261006080949" }, { "body": "no tag" },
            { "tag_name": "v2.2-20261006080949", "body": format!("### `ubuntu24-full-x64`\n| Region | AMI |\n| --- | --- |\n| {region} | `ami-0123456789abcdef0` |\n") }]).to_string()
    }

    #[test]
    fn a_request_that_cannot_be_made_or_whose_answer_is_cut_off_is_an_error_and_an_answers_telling_headers_are_recorded() {
        assert!(futures::executor::block_on(Blocking::new().send(Request::new("GET", "http://no where/"))).is_err());
        assert!(futures::executor::block_on(Blocking::new().send(Request::new("GET", &clouds::serve(|_, _, _| cut(200))))).is_err());
        // (A header's value that is not text is left out; one that tells what kind of error, kept.)
        let at = clouds::serve(|_, _, _| {
            let mut a = b"HTTP/1.1 400 X\r\nx-amzn-errortype: ThrottlingException\r\nx-odd: ".to_vec();
            a.extend_from_slice(b"\xe9\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}");
            a
        });
        let file = std::env::temp_dir().join(format!("superci-record-{}", superci_core::crypto::random_id(6)));
        let r = with(&at, || {
            std::env::set_var("SUPERCI_RECORD", &file);
            let r = futures::executor::block_on(Blocking::new().send(Request::new("POST", &format!("{at}/")).with_header("x-amz-target", "AmazonSSM.GetParameter").with_body("{}")));
            std::env::remove_var("SUPERCI_RECORD");
            r
        });
        assert_eq!(r.unwrap().header("x-odd"), None);
        let line: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!((&line["headers"], &line["target"]), (&serde_json::json!([["x-amzn-errortype", "ThrottlingException"]]), &serde_json::json!("AmazonSSM.GetParameter")));
        let _ = std::fs::remove_file(&file);
    }

    /// AWS's sign-in answering without the credentials, with an id token that is not one, or without what renews
    /// it: refused, but for what renews it, which a renewal may leave as it was.
    #[test]
    fn a_sign_in_answer_without_its_credentials_or_with_a_broken_id_token_is_refused() {
        use base64::Engine;
        let b64 = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        let full = || serde_json::json!({ "accessToken": { "accessKeyId": "ASIAX", "secretAccessKey": "s", "sessionToken": "t" }, "refreshToken": "r" });
        let from = |v: &serde_json::Value, previous: Option<&Session>| session_from("us-east-1", SigningKeyStore::generate(), v, previous);
        for missing in ["accessKeyId", "secretAccessKey", "sessionToken"] {
            let mut v = full();
            v["accessToken"].as_object_mut().unwrap().remove(missing);
            assert_eq!(from(&v, None).err().unwrap(), format!("AWS sign-in answer without {missing}"));
        }
        for id in ["no-dots".to_string(), "a.!!!.c".to_string(), format!("a.{}.c", b64("not json"))] {
            let mut v = full();
            v["idToken"] = id.clone().into();
            assert!(from(&v, None).is_err(), "{id}");
        }
        // Nobody named, nothing before: no account; nothing to renew with is refused unless one was there before.
        let first = from(&full(), None).unwrap();
        assert_eq!((first.who.as_str(), first.account_id.as_str()), ("", ""));
        let mut v = full();
        v.as_object_mut().unwrap().remove("refreshToken");
        assert_eq!(from(&v, None).err().unwrap(), "no refresh token");
        assert_eq!(from(&v, Some(&first)).unwrap().refresh_token, "r");
    }

    /// A renewal AWS does not answer, or answers without credentials: an error, and the sign-in not taken as ended.
    #[test]
    fn a_renewal_aws_does_not_answer_or_answers_without_credentials_is_an_error() {
        let session = || Session { region: "us-east-1".into(), account_id: "111111111111".into(), who: String::new(), creds: creds(), refresh_token: "r".into(), dpop: SigningKeyStore::generate(), client: None };
        with(&clouds::closed(), || assert!(!session().credentials().unwrap_err().starts_with(ENDED)));
        with(&clouds::serve(|_, _, _| answer(200, "{}")), || assert_eq!(session().credentials().unwrap_err(), "AWS sign-in answer without accessKeyId"));
    }

    /// Credentials given to a program that serves the dashboard, not signed in for by anyone there: used as they are, and
    /// once they are over that is a sign-in that ended (AWS, which does not answer here, is not asked to renew them).
    #[test]
    fn credentials_given_are_used_until_they_are_over() {
        let mut s = Session::given("111111111111", "eu-central-1", Credentials { expires_at_ms: now_ms() + 3_600_000, ..creds() });
        assert_eq!((s.region.as_str(), s.account_id.as_str()), ("eu-central-1", "111111111111"));
        assert_eq!(s.credentials().unwrap().access_key_id, creds().access_key_id);
        s.expire();
        with(&clouds::closed(), || assert_eq!(s.credentials().err().unwrap(), format!("{ENDED} (what was given for account 111111111111 is over)")));
    }

    #[test]
    fn a_control_plane_address_that_is_none_connects_and_disconnects_nothing() {
        assert_eq!(connect_runners(&creds(), "111111111111", "no address", "p1", "aud").unwrap_err(), "bad control plane URL");
        assert_eq!(disconnect_runners(&creds(), "111111111111", "no address", "p1").unwrap_err(), "bad control plane URL");
    }

    #[test]
    fn a_runner_role_there_already_whose_trust_cannot_be_updated_is_an_error() {
        let at = clouds::serve_aws(|what, _| match what {
            "CreateRole" => aws_error("query:EntityAlreadyExists"),
            "UpdateAssumeRolePolicy" => aws_error("query:ServiceFailure"),
            _ => answer(200, "<Ok/>"),
        });
        with(&at, || assert!(connect_runners(&creds(), "111111111111", "https://plane.example", "p1", "aud").unwrap_err().starts_with("ServiceFailure")));
    }

    #[test]
    fn a_low_limit_is_not_known_without_the_on_demand_limit_where_spot_is_refused_and_no_region_is_no_answer() {
        let refused = aws::Refusal { action: "ec2:RunInstances".into(), by: aws::By::Identity, policy: String::new() };
        let look = Look { regions: vec![], not_enabled: vec![], asked_in: Some("us-east-1".into()), spot: Some(Answer::Refused(refused)), on_demand: None, spot_cpus: Some(5), on_demand_cpus: None, images: vec![], organization_id: None, management_account: None };
        assert_eq!((look.low_limit(), look.unanswered()), (None, None));
    }

    /// The maker's list of builds: not JSON, or with no build of the image, is said as that; a build without its
    /// notes or its tag is passed over.
    #[test]
    fn the_makers_list_is_read_for_the_build_to_copy_of_the_image() {
        let listed = |status: u16, body: &str| Replay::of(&serde_json::json!({ "method": "GET", "url": IMAGE_LIST, "target": "", "asked": "", "status": status, "answer": body }).to_string());
        assert!(published_image(&listed(200, "not json"), "ubuntu24-full-x64").unwrap_err().starts_with("The list of runner images from GitHub could not be read"));
        assert!(published_image(&listed(200, "[]"), "ubuntu24-full-x64").unwrap_err().starts_with("The maker's list of runner images has no ubuntu24-full-x64 image now"));
        assert_eq!(published_image(&listed(200, &releases("us-east-1")), "ubuntu24-full-x64").unwrap(), ("20261006080949".to_string(), vec![("us-east-1".to_string(), "ami-0123456789abcdef0".to_string())]));
        // The release the pinned build came of, not a newer one (a copy of it is named as its maker names that build);
        // once it is no longer listed, the oldest newer one. Each kind by its own build: a release between the pinned one
        // and Ubuntu 24.04 for arm64's own build is arm64's.
        let release = |stamp: &str, ami: &str| serde_json::json!({ "tag_name": format!("linux-{stamp}"), "body": format!("### `ubuntu24-full-x64`\n| Region | AMI |\n| --- | --- |\n| eu-west-1 | `{ami}` |\n") });
        let (pinned, newer, newest) = (aws::IMAGE_RELEASE.to_string(), "20261218000000".to_string(), "29991231235959".to_string());
        let of = |list: Vec<serde_json::Value>| published_image(&listed(200, &serde_json::Value::from(list).to_string()), "ubuntu24-full-x64").unwrap().0;
        assert_eq!(of(vec![release(&newest, "ami-0000000000000000c"), release(&pinned, "ami-0000000000000000a"), release("20250101000000", "ami-0000000000000000d")]), aws::pinned_build("ubuntu24-full-x64").unwrap());
        let arm = |stamp: &str, ami: &str| serde_json::json!({ "tag_name": format!("linux-{stamp}"), "body": format!("### `ubuntu24-full-arm64`\n| Region | AMI |\n| --- | --- |\n| eu-west-1 | `{ami}` |\n") });
        let arms = serde_json::Value::from(vec![arm("20261217142900", "ami-0000000000000000f"), arm(&pinned, "ami-0000000000000000e")]).to_string();
        assert_eq!(published_image(&listed(200, &arms), "ubuntu24-full-arm64").unwrap(), (aws::pinned_build("ubuntu24-full-arm64").unwrap().to_string(), vec![("eu-west-1".to_string(), "ami-0000000000000000f".to_string())]));
        assert_eq!(copy_name("ubuntu26-full-arm64", aws::pinned_build("ubuntu26-full-arm64").unwrap()), format!("runs-on-v2.2-ubuntu26-full-arm64-{}", aws::pinned_build("ubuntu26-full-arm64").unwrap()));
        assert_eq!(of(vec![release(&newest, "ami-0000000000000000c"), release(&newer, "ami-0000000000000000b"), release("20250101000000", "ami-0000000000000000d")]), newer);
        // Published only where the copy would go: nowhere to copy it from.
        with(&clouds::serve(|_, _, _| answer(200, &releases("us-east-1"))), || assert_eq!(copy_source_for("us-east-1", "ubuntu24-full-x64", None).unwrap_err(), "The image is published in no other region to copy it from."));
    }

    /// A region's runner images seen to as it is set up: nothing where its maker publishes the kind jobs boot and the
    /// account has no copies; the kind jobs boot where it is not published; the pinned build of each kind it holds an
    /// older copy of (and nothing of one at the pinned build). What AWS refuses is said.
    #[test]
    fn a_regions_images_are_copied_in_as_it_is_set_up() {
        use std::sync::{Arc, Mutex};
        let (x64, arm) = (aws::pinned_build("ubuntu26-full-x64").unwrap(), aws::pinned_build("ubuntu26-full-arm64").unwrap());
        let table = |kind: &str, ami: &str| format!("### `{kind}`\n| Region | AMI |\n| --- | --- |\n| eu-west-1 | `{ami}` |\n");
        let list = serde_json::json!([{ "tag_name": format!("linux-{}", aws::IMAGE_RELEASE), "body": format!("{}{}{}", table("ubuntu26-full-x64", "ami-0000000000000000a"), table("ubuntu26-full-arm64", "ami-0000000000000000b"), table("ubuntu24-full-x64", "ami-0000000000000000c")) }]).to_string();
        let item = |id: &str, name: &str| format!("<item><imageId>{id}</imageId><imageState>available</imageState><creationDate>2026-11-25T10:55:00.000Z</creationDate><name>{name}</name></item>");
        // (The account's copies there, what its maker publishes there, and what each copy asked for was named.)
        let at = |copies: String, published: &'static str, fail: Option<&'static str>| {
            let asked = Arc::new(Mutex::new(vec![]));
            let (kept, list) = (asked.clone(), list.clone());
            let url = clouds::serve_aws(move |what, body| {
                let body = String::from_utf8_lossy(body).to_string();
                if fail.is_some_and(|f| body.contains(f)) { return aws_error("query:InternalError") }
                match what {
                    w if w.starts_with("GET /api.github.com/repos/runs-on/runner-images-for-aws/releases") => answer(200, &list),
                    "DescribeImages" if body.contains("tag%3Asuperci") => answer(200, &format!("<DescribeImagesResponse><imagesSet>{copies}</imagesSet></DescribeImagesResponse>")),
                    "DescribeImages" => answer(200, &format!("<DescribeImagesResponse><imagesSet>{published}</imagesSet></DescribeImagesResponse>")),
                    "CopyImage" => { kept.lock().unwrap().push(body.split('&').find_map(|kv| kv.strip_prefix("Name=")).unwrap_or_default().to_string()); answer(200, "<CopyImageResponse><imageId>ami-0c00000000000000a</imageId></CopyImageResponse>") }
                    other => panic!("{other}"),
                }
            });
            (url, asked)
        };
        let published: &'static str = format!("<item><imageId>ami-0123456789abcdef0</imageId><imageState>available</imageState><creationDate>2026-11-25T10:55:00.000Z</creationDate><name>runs-on-v2.2-ubuntu26-full-x64-{x64}</name></item>").leak();
        // Published there, no copies: nothing to copy.
        let (url, asked) = at(String::new(), published, None);
        with(&url, || assert_eq!(copy_images_in(&creds(), "eu-west-1").unwrap(), Vec::<String>::new()));
        assert!(asked.lock().unwrap().is_empty());
        // Not published: the kind jobs boot, of its pinned build, from the nearest region it is in.
        let (url, asked) = at(String::new(), "", None);
        with(&url, || { assert_eq!(copy_images_in(&creds(), "eu-north-1").unwrap(), [default_kind()]); images_in(&creds(), "eu-north-1") });
        assert_eq!(asked.lock().unwrap()[0], format!("runs-on-v2.2-ubuntu26-full-x64-{x64}"));
        // A copy of the kind jobs boot at its pinned build, and one of arm64 of an older build: arm64's pinned build.
        // (Two older arm64 builds there are one kind to see to.)
        let (url, asked) = at(format!("{}{}{}", item("ami-0c000000000000001", &format!("runs-on-v2.2-ubuntu26-full-x64-{x64}")), item("ami-0c000000000000002", "runs-on-v2.2-ubuntu26-full-arm64-20261001000000"), item("ami-0c000000000000003", "runs-on-v2.2-ubuntu26-full-arm64-20260901000000")), "", None);
        with(&url, || assert_eq!(copy_images_in(&creds(), "eu-north-1").unwrap(), ["ubuntu26-full-arm64"]));
        assert_eq!(asked.lock().unwrap().as_slice(), [format!("runs-on-v2.2-ubuntu26-full-arm64-{arm}")]);
        // A region set up by 0.20.5: its copy of Ubuntu 24.04, the kind jobs booted then, of an older build (tagged as
        // the image alone, its snapshot not). An update keeps that kind, at the build this version boots, and copies
        // in the kind jobs boot now; the old copy stays until the new one is there.
        let (url, asked) = at(item("ami-0c000000000000024", "runs-on-v2.2-ubuntu24-full-x64-20261006080949"), "", None);
        with(&url, || assert_eq!(copy_images_in(&creds(), "eu-north-1").unwrap(), ["ubuntu24-full-x64".to_string(), default_kind()]));
        assert_eq!(asked.lock().unwrap().as_slice(), [format!("runs-on-v2.2-ubuntu24-full-x64-{}", aws::pinned_build("ubuntu24-full-x64").unwrap()), format!("runs-on-v2.2-ubuntu26-full-x64-{x64}")]);
        // A copy asked for of a build there already: that copy, and nothing copied.
        let (url, asked) = at(item("ami-0c000000000000001", &format!("runs-on-v2.2-ubuntu26-full-x64-{x64}")), "", None);
        with(&url, || assert_eq!(copy_image_into(&creds(), "eu-north-1", "ubuntu26-full-x64", &(x64.to_string(), "eu-west-1".to_string(), "ami-0000000000000000a".to_string())).unwrap(), "ami-0c000000000000001"));
        assert!(asked.lock().unwrap().is_empty());
        // What AWS refuses: listing the copies, finding the maker's, copying. Said, with the region.
        for failing in ["tag%3Asuperci", "Filter.1.Value.1=runs-on", "Action=CopyImage"] {
            let (url, _) = at(String::new(), "", Some(failing));
            with(&url, || { assert!(copy_images_in(&creds(), "eu-north-1").unwrap_err().starts_with("eu-north-1: InternalError"), "{failing}"); images_in(&creds(), "eu-north-1") });
        }
    }

    /// The newest build: not known while GitHub does not answer; once read, kept for six hours.
    #[test]
    fn the_build_to_copy_is_kept_once_read() {
        NEWEST.lock().unwrap().clear();
        with(&clouds::closed(), || assert_eq!(build_to_copy("ubuntu24-full-x64"), None));
        with(&clouds::serve(|_, _, _| answer(200, &releases("eu-west-1"))), || assert_eq!(build_to_copy("ubuntu24-full-x64").as_deref(), Some("20261006080949")));
        // (Each kind's own: another kind's is not known from it.)
        with(&clouds::closed(), || assert_eq!((build_to_copy("ubuntu24-full-x64").as_deref(), build_to_copy("ubuntu26-full-arm64")), (Some("20261006080949"), None)));
        // Six hours on it is read again: not known while GitHub does not answer.
        NEWEST.lock().unwrap()[0].1 = now_ms() - 6 * 3_600_000;
        with(&clouds::closed(), || assert_eq!(build_to_copy("ubuntu24-full-x64"), None));
    }

    /// Once a newer build of a kind is there, the older copies of it go (0.20.5's among them), with their snapshots
    /// (theirs untagged, so removed with the image); so do a second copy of a name and one AWS failed to make. One
    /// still being made, and the newest, stay.
    #[test]
    fn older_copies_go_once_the_new_one_is_there() {
        use std::sync::{Arc, Mutex};
        let pinned = aws::pinned_build("ubuntu24-full-x64").unwrap();
        let item = |id: &str, name: &str, state: &str, at: &str| format!("<item><imageId>{id}</imageId><imageState>{state}</imageState><creationDate>{at}</creationDate><name>{name}</name></item>");
        let listed = format!("<DescribeImagesResponse><imagesSet>{}{}{}{}{}</imagesSet></DescribeImagesResponse>",
            item("ami-0c000000000000001", "runs-on-v2.2-ubuntu24-full-x64-20261006080949", "available", "2026-10-07T10:00:00.000Z"),
            item("ami-0c000000000000002", &format!("runs-on-v2.2-ubuntu24-full-x64-{pinned}"), "available", "2026-11-26T10:00:00.000Z"),
            item("ami-0c000000000000003", &format!("runs-on-v2.2-ubuntu24-full-x64-{pinned}"), "available", "2026-11-26T11:00:00.000Z"),
            item("ami-0c000000000000004", "runs-on-v2.2-ubuntu26-full-arm64-20261001000000", "failed", "2026-10-02T10:00:00.000Z"),
            item("ami-0c000000000000005", "runs-on-v2.2-ubuntu26-full-x64-20261001000000", "pending", "2026-10-02T10:00:00.000Z"));
        let removed = Arc::new(Mutex::new(vec![]));
        let kept = removed.clone();
        let at = clouds::serve_aws(move |what, body| {
            let body = String::from_utf8_lossy(body).to_string();
            match what {
                "DescribeImages" => answer(200, &listed),
                "DeregisterImage" => {
                    assert!(body.contains("DeleteAssociatedSnapshots=true"), "{body}");
                    kept.lock().unwrap().push(body.split('&').find_map(|kv| kv.strip_prefix("ImageId=")).unwrap_or_default().to_string());
                    answer(200, "<DeregisterImageResponse><return>true</return></DeregisterImageResponse>")
                }
                other => panic!("{other}"),
            }
        });
        with(&at, || assert_eq!(tidy_copies(&creds(), "eu-west-1").unwrap(), ["ubuntu24-full-x64"]));
        let mut gone = removed.lock().unwrap().clone();
        gone.sort();
        assert_eq!(gone, ["ami-0c000000000000001", "ami-0c000000000000003", "ami-0c000000000000004"]);
    }

    #[test]
    fn copies_aws_does_not_list_or_remove_are_an_error() {
        let listed = "<DescribeImagesResponse><imagesSet><item><imageId>ami-0123456789abcdef0</imageId><name>runs-on-v2.2-ubuntu24-full-x64-20261006080949</name><imageState>available</imageState></item></imagesSet></DescribeImagesResponse>";
        for failing in ["DescribeImages", "DeregisterImage"] {
            let at = clouds::serve_aws(move |what, _| if what == failing { aws_error("query:InternalError") } else { answer(200, listed) });
            with(&at, || assert!(delete_copied_images(&creds(), "eu-west-1", None).unwrap_err().starts_with("eu-west-1: InternalError"), "{failing}"));
        }
        let at = clouds::serve_aws(|_, _| aws_error("query:InternalError"));
        with(&at, || assert!(tidy_copies(&creds(), "eu-west-1").unwrap_err().starts_with("eu-west-1: InternalError")));
    }

    #[test]
    fn a_role_policy_answer_without_its_document_has_none() { assert_eq!(policy_document("<GetRolePolicyResponse/>"), None) }
}

#[cfg(test)]
mod look_tests {
    use super::replay::Replay;
    use super::*;

    fn creds() -> Credentials { Credentials { access_key_id: "AKIDEXAMPLE".into(), secret_access_key: "secret".into(), session_token: Some("token".into()), expires_at_ms: 0 } }

    #[test]
    fn a_look_aws_did_not_answer_is_not_taken_for_an_account_with_nothing_refused() {
        // As AWS answered every region once the sign-in's credentials were over (13 October 2026).
        let said = "RequestExpired: Request has expired.";
        let look = Look { regions: superci_core::page::REGIONS.iter().map(|r| (r.to_string(), Answer::Unknown(said.into()))).collect(), not_enabled: vec![], asked_in: None, spot: None, on_demand: None, spot_cpus: None, on_demand_cpus: None, images: vec![], organization_id: None, management_account: None };
        assert_eq!((look.kind(), look.unanswered()), (Kind::Unanswered, Some(said)));
        assert!(look.allowed_regions().is_empty());
        // That answer, and the one other services give, mean the credentials are over; a refusal does not.
        for over in [said, "ExpiredToken: The security token included in the request is expired", "us-east-1: RequestExpired: Request has expired."] { assert!(expired(over), "{over}") }
        for other in ["UnauthorizedOperation: You are not authorized to perform this operation.", "AWS did not answer in time", ""] { assert!(!expired(other), "{other}") }
        let lines = crate::commands::aws_look_lines("111111111111", "", &look);
        assert_eq!(lines[1], "Kind          not known: AWS did not answer (RequestExpired: Request has expired.)");
    }

    #[test]
    fn a_copy_of_an_older_build_is_known_as_behind() {
        let copy = |name: &str, state: &str| images::Copy { id: "ami-00000000000000001".into(), name: name.into(), state: state.into(), snapshots: vec![], created_ms: 0, launched_ms: None };
        let behind = |copies: &[images::Copy], newest: &str| behind(copies, "ubuntu24-full-x64", newest).map(str::to_string);
        assert_eq!((build_of("runs-on-v2.2-ubuntu24-full-x64-20261006080949"), build_of("runs-on-v2.2-ubuntu24-full-x64"), build_of("")), ("20261006080949", "", ""));
        let copies = [copy("runs-on-v2.2-ubuntu24-full-x64-20261006080949", "available")];
        // A newer build is out: the copy is behind, by the build it holds. The same build, or none known: it is not.
        assert_eq!((behind(&copies, "20261013070000"), behind(&copies, "20261006080949"), behind(&copies, ""), behind(&[], "20261013070000")), (Some("20261006080949".to_string()), None, None, None));
        // With the newer one already being copied in, the account holds that build.
        assert_eq!(behind(&[copies[0].clone(), copy("runs-on-v2.2-ubuntu24-full-x64-20261013070000", "pending")], "20261013070000"), None);
        // Each kind by its own copies: a newer copy of another kind is not this kind's.
        let kinds = [copies[0].clone(), copy("runs-on-v2.2-ubuntu24-full-arm64-20261013070000", "available")];
        assert_eq!((behind(&kinds, "20261013070000"), super::behind(&kinds, "ubuntu24-full-arm64", "20261013070000"), super::behind(&kinds, "ubuntu26-full-x64", "20261013070000")), (Some("20261006080949".to_string()), None, None));
        assert_eq!((build_day("20261006080949"), build_day("20261113"), build_day("soon")), ("6 October 2026".to_string(), "13 November 2026".to_string(), "soon".to_string()));
    }

    fn look(recording: &'static str) -> Look { let aws = Replay::of(recording); look_with(&|| aws.clone(), &creds()) }

    /// The same project minutes after its owner activated AWS's advanced features, with no policy edited yet: the
    /// spot rule is gone, the region rule is another policy than before, and from inside the organization still
    /// cannot be read.
    #[test]
    fn an_activated_project_allows_spot_and_is_still_kept_to_its_region() {
        let l = look(include_str!("../fixtures/aws/project-activated/look.jsonl"));
        assert_eq!(l.allowed_regions(), ["eu-north-1"]);
        assert_eq!(l.kind(), Kind::Project { region: "eu-north-1".into(), activated: true });
        let refused: Vec<&aws::Refusal> = l.regions.iter().filter_map(|(_, a)| a.by_organization()).collect();
        assert_eq!(refused.len(), 11);
        assert!(refused.iter().all(|r| r.action == "ec2:DescribeVpcs" && r.policy_id() == Some("p-example1") && r.management_account() == Some("222222222222")), "{refused:?}");
        assert_eq!((&l.spot, &l.on_demand), (&Some(Answer::Allowed), &Some(Answer::Allowed)));
        assert_eq!((l.asked_in.as_deref(), l.spot_cpus, l.on_demand_cpus), (Some("eu-north-1"), Some(32), Some(16)));
        // (The account's own copy of the runner image is there by now.)
        assert_eq!(l.images, [("eu-north-1".to_string(), Some(true))]);
        assert_eq!(l.usable_regions(), ["eu-north-1"]);
        assert_eq!((l.organization_id.as_deref(), l.management_account.as_deref()), (Some("o-example001"), Some("222222222222")));
        let lines = crate::commands::aws_look_lines("111111111111", "", &l);
        // It is said as it is: where it works and what is allowed there. Nothing is asked to be changed.
        assert_eq!(lines[1], "Kind          an AWS project (AWS's new sign-up): it works in eu-north-1 only, with spot machines");
        assert_eq!(lines[4], "Spot          allowed (asked in eu-north-1)");
    }

    /// A project of AWS's new sign-up, on its paid plan, before its advanced features are activated (recorded on
    /// 12 October 2026 in a project AWS had put in Stockholm).
    #[test]
    fn a_project_of_the_new_sign_up_is_known_by_what_it_allows() {
        let l = look(include_str!("../fixtures/aws/project-paid/look.jsonl"));
        assert_eq!(l.allowed_regions(), ["eu-north-1"]);
        assert_eq!(l.kind(), Kind::Project { region: "eu-north-1".into(), activated: false });
        // Every other region is refused by one policy of the organization, spot by another; on-demand is allowed.
        let refused: Vec<&aws::Refusal> = l.regions.iter().filter_map(|(_, a)| a.by_organization()).collect();
        assert_eq!(refused.len(), 11);
        assert!(refused.iter().all(|r| r.action == "ec2:DescribeVpcs" && r.policy_id() == Some("p-example1") && r.management_account() == Some("222222222222")), "{refused:?}");
        let spot = l.spot.as_ref().and_then(|a| a.by_organization()).expect("spot is refused by the organization");
        assert_eq!((spot.action.as_str(), spot.policy_id()), ("ec2:RunInstances", Some("p-example2")));
        assert_eq!(l.on_demand, Some(Answer::Allowed));
        assert_eq!((l.asked_in.as_deref(), l.spot_cpus, l.on_demand_cpus), (Some("eu-north-1"), Some(5), Some(5)));
        // The image jobs run on is not published in Stockholm; the account is a member of an organization it does
        // not manage.
        assert_eq!(l.images, [("eu-north-1".to_string(), Some(false))]);
        assert!(l.usable_regions().is_empty() && l.regions_without_image() == ["eu-north-1"]);
        assert_eq!((l.organization_id.as_deref(), l.management_account.as_deref()), (Some("o-example001"), Some("222222222222")));
        assert_eq!(crate::commands::aws_look_lines("111111111111", "arn:aws:sts::111111111111:assumed-role/AccountFullAccessRole/someone", &l), [
            "AWS account   111111111111 · signed in as arn:aws:sts::111111111111:assumed-role/AccountFullAccessRole/someone",
            "Kind          an AWS project (AWS's new sign-up): it works in eu-north-1 only, and spot machines are refused",
            "Regions       allowed: eu-north-1",
            "              refused by your AWS organization's policy p-example1 (management account 222222222222): us-east-1, us-east-2, us-west-2, ca-central-1, eu-west-1, eu-west-2, eu-central-1, ap-south-1, ap-northeast-1, ap-southeast-1, ap-southeast-2",
            "Spot          refused by your AWS organization's policy p-example2 (management account 222222222222) (asked in eu-north-1)",
            "On-demand     allowed (asked in eu-north-1)",
            "At once       spot 5 vCPUs · on-demand 5 vCPUs",
            "              5 vCPUs is one job of the default size at a time. Ask AWS for more: https://eu-north-1.console.aws.amazon.com/servicequotas/home/services/ec2/quotas/L-1216C47A",
            "Runner image  not in eu-north-1: jobs cannot start there until it is copied in",
            "Organization  o-example001, managed from account 222222222222: its policies are not this account's to read or change",
        ]);
    }

    /// An account from AWS's standard sign-up, in no organization (recorded the same day).
    #[test]
    fn an_account_of_its_own_allows_everything() {
        let l = look(include_str!("../fixtures/aws/classic/look.jsonl"));
        assert_eq!(l.allowed_regions().len(), 12);
        assert_eq!(l.kind(), Kind::Open);
        assert_eq!((l.spot.clone(), l.on_demand.clone()), (Some(Answer::Allowed), Some(Answer::Allowed)));
        assert_eq!((l.asked_in.as_deref(), l.spot_cpus, l.on_demand_cpus), (Some("us-east-1"), Some(96), Some(64)));
        // The image jobs run on is published in ten of the twelve regions SuperCI offers.
        assert_eq!(l.usable_regions(), ["us-east-1", "us-east-2", "us-west-2", "eu-west-1", "eu-west-2", "eu-central-1", "ap-south-1", "ap-northeast-1", "ap-southeast-1", "ap-southeast-2"]);
        assert_eq!(l.regions_without_image(), ["ca-central-1", "eu-north-1"]);
        assert!(l.organization_id.is_none() && l.organization().is_none());
        assert_eq!(crate::commands::aws_look_lines("111111111111", "arn:aws:iam::111111111111:root", &l), [
            "AWS account   111111111111 · signed in as arn:aws:iam::111111111111:root",
            "Kind          open: nothing SuperCI does is refused",
            "Regions       allowed: us-east-1, us-east-2, us-west-2, ca-central-1, eu-west-1, eu-west-2, eu-central-1, eu-north-1, ap-south-1, ap-northeast-1, ap-southeast-1, ap-southeast-2",
            "Spot          allowed (asked in us-east-1)",
            "On-demand     allowed (asked in us-east-1)",
            "At once       spot 96 vCPUs · on-demand 64 vCPUs",
            "Runner image  not in ca-central-1, eu-north-1: jobs cannot start there until it is copied in",
        ]);
    }

    /// The same account having turned Spain on (a region AWS keeps off until the account's owner turns it on), and
    /// not Milan: the regions asked about are the ones AWS lists for it, Spain in its place among them, where the
    /// runner image is to be copied in; Milan is said as not turned on, and nothing is asked there.
    #[test]
    fn the_regions_asked_about_are_the_ones_aws_lists_for_the_account() {
        let classic = include_str!("../fixtures/aws/classic/look.jsonl");
        // (Spain answering as Stockholm did: the account's to use, with no runner image published there. AWS's list cut
        // to the regions recorded, in no order of SuperCI's.)
        let spain: String = classic.lines().filter(|l| l.contains("https://ec2.eu-north-1.amazonaws.com/")).map(|l| l.replace("eu-north-1", "eu-south-2") + "\n").collect();
        let item = |name: &str, status: &str| format!("<item><regionName>{name}</regionName><regionEndpoint>ec2.{name}.amazonaws.com</regionEndpoint><optInStatus>{status}</optInStatus></item>");
        let listed: String = superci_core::page::REGIONS.iter().rev().map(|r| item(r, "opt-in-not-required")).chain([item("eu-south-2", "opted-in"), item("eu-south-1", "not-opted-in")]).collect();
        let answer = format!(r#"<?xml version="1.0" encoding="UTF-8"?><DescribeRegionsResponse xmlns="http://ec2.amazonaws.com/doc/2016-11-15/"><requestId>00000000-0000-4000-8000-000000000000</requestId><regionInfo>{listed}</regionInfo></DescribeRegionsResponse>"#);
        let regions = serde_json::json!({ "method": "POST", "url": "https://ec2.us-east-1.amazonaws.com/", "target": "", "asked": "Action=DescribeRegions&Version=2016-11-15&AllRegions=true", "status": 200, "answer": answer });
        let l = look(format!("{classic}\n{spain}{regions}\n").leak());
        assert_eq!(l.regions.iter().map(|(r, _)| r.as_str()).collect::<Vec<_>>(), ["us-east-1", "us-east-2", "us-west-2", "ca-central-1", "eu-west-1", "eu-west-2", "eu-central-1", "eu-north-1", "eu-south-2", "ap-south-1", "ap-northeast-1", "ap-southeast-1", "ap-southeast-2"]);
        assert_eq!((l.not_enabled.as_slice(), l.kind(), l.allowed_regions().len()), (&["eu-south-1".to_string()][..], Kind::Open, 13));
        assert_eq!(l.regions_without_image(), ["ca-central-1", "eu-north-1", "eu-south-2"]);
        assert_eq!(&l.offered()[6..10], ["eu-central-1", "eu-north-1", "eu-south-1", "eu-south-2"]);
        let said = crate::commands::aws_look_lines("111111111111", "arn:aws:iam::111111111111:root", &l);
        assert!(said.contains(&"              not turned on in this account: eu-south-1 (AWS's console: Account → AWS Regions)".to_string()), "{said:#?}");
    }

    /// AWS's list of regions as a real account answered it (29 November 2026, Spain turned on): split into the ones it
    /// has turned on and the ones it has not, each region it lists named by SuperCI.
    #[test]
    fn a_real_accounts_list_of_regions_is_split_into_the_ones_it_has_turned_on_and_the_others() {
        let listed = futures::executor::block_on(aws::regions(&Replay::of(include_str!("../fixtures/aws/regions/describe-regions.jsonl")), &creds(), 0)).unwrap();
        let (on, off) = account_regions(&listed);
        assert_eq!(on, ["us-east-1", "us-east-2", "us-west-1", "us-west-2", "ca-central-1", "sa-east-1", "eu-west-1", "eu-west-2", "eu-west-3", "eu-central-1", "eu-north-1", "eu-south-2", "ap-south-1", "ap-northeast-1", "ap-northeast-2", "ap-northeast-3", "ap-southeast-1", "ap-southeast-2"]);
        assert_eq!(off, ["ca-west-1", "mx-central-1", "eu-central-2", "eu-south-1", "il-central-1", "me-south-1", "me-central-1", "af-south-1", "ap-south-2", "ap-east-1", "ap-east-2", "ap-southeast-3", "ap-southeast-4", "ap-southeast-5", "ap-southeast-6", "ap-southeast-7"]);
        assert!(listed.iter().all(|(r, _)| superci_core::page::AWS_REGIONS.iter().any(|n| n.id == r)), "{listed:?}");
    }

    /// The image maker's public list as GitHub served it on 12 October 2026: the newest build of the image jobs run
    /// on, with its id in each of the eleven regions it is published in.
    #[test]
    fn the_image_to_copy_is_read_from_its_makers_public_list() {
        let github = Replay::of(include_str!("../fixtures/aws/public/image-list.jsonl"));
        let (stamp, published) = published_image(&github, "ubuntu24-full-x64").unwrap();
        assert_eq!(stamp, "20261006080844");
        assert_eq!(published.len(), 11);
        assert!(published.contains(&("eu-west-1".to_string(), "ami-0b8d70b1c8eb9af4a".to_string())) && !published.iter().any(|(r, _)| r == "eu-north-1" || r == "ca-central-1"));
        // Stockholm's copy comes from Ireland, Canada's from N. Virginia; the copy is named as the maker's are.
        assert_eq!(aws::copy_source(&published, "eu-north-1"), Some(&("eu-west-1".to_string(), "ami-0b8d70b1c8eb9af4a".to_string())));
        assert_eq!(aws::copy_source(&published, "ca-central-1").map(|(r, _)| r.as_str()), Some("us-east-1"));
        assert_eq!(copy_name("ubuntu24-full-x64", &stamp), "runs-on-v2.2-ubuntu24-full-x64-20261006080844");
        // GitHub not answering, or answering something else, is said; nothing is guessed.
        assert!(published_image(&Replay::of(""), "ubuntu24-full-x64").unwrap_err().starts_with("The list of runner images could not be read from GitHub (it answered 599)"));
    }

    /// What the project answered to further questions, each as AWS worded it.
    #[test]
    fn a_region_the_organization_keeps_the_account_out_of_holds_nothing_to_remove() {
        // As the project answered a read in a region its organization refuses (the recording): no leftover there.
        let recording = include_str!("../fixtures/aws/project-paid/look.jsonl");
        let refused = recording.lines().map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap()).find(|x| x["status"] == 403 && x["url"].as_str().is_some_and(|u| u.contains("us-east-1"))).expect("a refused region in the recording");
        let said = format!("UnauthorizedOperation: {}", aws::xml_tag(refused["answer"].as_str().unwrap(), "Message").unwrap());
        assert!(kept_out_by_organization(&said), "{said}");
        // What a role's own permissions refuse, or anything else AWS says, is still an error to report.
        assert!(!kept_out_by_organization("UnauthorizedOperation: User: arn:aws:sts::111111111111:assumed-role/dev/me is not authorized to perform: ec2:DeleteVpc because no identity-based policy allows the ec2:DeleteVpc action"));
        assert!(!kept_out_by_organization("DependencyViolation: The vpc has dependencies and cannot be deleted."));
    }

    #[test]
    fn what_a_project_refuses_is_read_as_aws_says_it() {
        let aws = Replay::of(include_str!("../fixtures/aws/project-paid/more.jsonl"));
        let asked = |region: &str, action: &str, params: serde_json::Value| futures::executor::block_on(aws::ec2(&aws, region, &creds(), action, params, 0));
        let image = "ami-04c267a6ca05944f8";
        // On-demand machines of any size pass the policies (the account's limit of five vCPUs is met only at a real start).
        for kind in ["t3.micro", "c8a.xlarge", "c8a.8xlarge", "g4dn.xlarge"] {
            let e = asked("eu-north-1", "RunInstances", serde_json::json!({ "DryRun": "true", "ImageId": image, "InstanceType": kind, "MinCount": "1", "MaxCount": "1" })).unwrap_err();
            assert!(e.starts_with("DryRunOperation") && aws::refusal(&e).is_none(), "{kind}: {e}");
        }
        // A spot request of the older kind is refused as a spot launch is.
        let e = asked("eu-north-1", "RequestSpotInstances", serde_json::json!({ "DryRun": "true", "InstanceCount": "1", "LaunchSpecification.ImageId": image, "LaunchSpecification.InstanceType": "c8a.xlarge" })).unwrap_err();
        let r = aws::refusal(&e).unwrap();
        assert_eq!((r.action.as_str(), r.by, r.policy_id()), ("ec2:RequestSpotInstances", aws::By::Organization, Some("p-example2")));
        // The runner image could be copied into the project's region from one that has it.
        let e = asked("eu-north-1", "CopyImage", serde_json::json!({ "DryRun": "true", "SourceRegion": "eu-west-1", "SourceImageId": "ami-0ea113836c24cdf49", "Name": "superci-probe" })).unwrap_err();
        assert!(e.starts_with("DryRunOperation"), "{e}");
        // A member account cannot read its organization's policies: what they say is known only by what they refuse.
        let e = futures::executor::block_on(aws::json_call(&aws, "POST", "https://organizations.us-east-1.amazonaws.com/", "us-east-1", "organizations", Some("AWSOrganizationsV20161128.DescribePolicy"),
            "application/x-amz-json-1.1", Some(&serde_json::json!({ "PolicyId": "p-example1" })), &creds(), 0)).unwrap_err();
        assert!(e.starts_with("AccessDeniedException"), "{e}");
        assert_eq!(aws::refusal(&e).map(|r| r.by), Some(aws::By::Unsaid));
        // Stockholm has the older machine families and not the newest.
        let offered = asked("eu-north-1", "DescribeInstanceTypeOfferings", serde_json::json!({ "LocationType": "region", "Filter.1.Name": "instance-type", "Filter.1.Value.1": "c8a.xlarge", "Filter.1.Value.2": "c7a.xlarge",
            "Filter.1.Value.3": "m7a.xlarge", "Filter.1.Value.4": "c7i.xlarge", "Filter.1.Value.5": "c8g.xlarge", "Filter.1.Value.6": "c7g.xlarge", "Filter.1.Value.7": "m8a.xlarge" })).unwrap();
        assert!(offered.contains("<instanceType>c7a.xlarge</instanceType>") && !offered.contains("<instanceType>c8a.xlarge</instanceType>"));
        // A question nobody recorded has no answer: a test cannot pass on a guess.
        assert!(asked("eu-north-1", "DescribeSubnets", serde_json::json!({})).unwrap_err().starts_with("NotRecorded"));
    }
}

/// The recordings kept as fixtures name no real account: whatever is the account's own was replaced by a stand-in
/// when the fixture was made, and this holds every fixture to it.
#[cfg(test)]
mod fixture_tests {
    const FIXTURES: [(&str, &str); 6] = [
        ("budget", crate::aws_budget::tests::RECORDED),
        ("project-activated/look", include_str!("../fixtures/aws/project-activated/look.jsonl")),
        ("public/image-list", include_str!("../fixtures/aws/public/image-list.jsonl")),
        ("project-paid/look", include_str!("../fixtures/aws/project-paid/look.jsonl")),
        ("project-paid/more", include_str!("../fixtures/aws/project-paid/more.jsonl")),
        ("classic/look", include_str!("../fixtures/aws/classic/look.jsonl")),
    ];

    /// Every run of `len` or more characters that `is` holds for, with what stands right before it.
    fn runs<'a>(text: &'a str, len: usize, is: impl Fn(u8) -> bool) -> Vec<(&'a str, &'a str)> {
        let (bytes, mut out, mut i) = (text.as_bytes(), vec![], 0);
        while i < bytes.len() {
            if is(bytes[i]) {
                let start = i;
                while i < bytes.len() && is(bytes[i]) { i += 1 }
                if i - start >= len { out.push((&text[start.saturating_sub(12)..start], &text[start..i])) }
            } else { i += 1 }
        }
        out
    }

    #[test]
    fn fixtures_name_no_real_account() {
        for (name, text) in FIXTURES {
            // Account numbers: twelve digits. Only stand-ins (one digit twelve times), the public owner of the
            // runner image, and the counters that stand in for request ids.
            for (before, digits) in runs(text, 12, |b| b.is_ascii_digit()) {
                let stand_in = digits.len() == 12 && (digits.bytes().all(|b| b == digits.as_bytes()[0]) || digits == "135269210855" || digits.starts_with("0000000"));
                // (A number's digits after its point are no account.)
                assert!(stand_in || digits.len() != 12 || before.ends_with('.'), "{name}: {before}{digits}");
            }
            // Organizations, policies, request and session ids, addresses, and AWS's sealed message.
            for id in text.split("o-").skip(1).filter(|rest| rest.len() > 10 && rest.as_bytes()[..10].iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())) { assert!(id.starts_with("example"), "{name}: o-{}", &id[..10]) }
            for id in text.split("service_control_policy/").skip(1) { assert!(id.starts_with("p-example"), "{name}: {}", &id[..12.min(id.len())]) }
            for at in text.split('@').skip(1) { assert!(at.starts_with("example.com"), "{name}: @{}", &at[..16.min(at.len())]) }
            for sealed in text.split("Encoded authorization failure message: ").skip(1) { assert!(sealed.starts_with("(removed)"), "{name}: a sealed message was kept") }
            for (_, uuid) in runs(text, 36, |b| b.is_ascii_hexdigit() || b == b'-').into_iter().filter(|(_, u)| u.len() == 36 && u.as_bytes()[8] == b'-') { assert!(uuid.starts_with("00000000-0000-4000-8000-"), "{name}: {uuid}") }
            // No long opaque token is left (a key, a sealed message under another name).
            for (_, token) in runs(text, 80, |b| b.is_ascii_alphanumeric() || b"+/_=-".contains(&b)) {
                // (Words of a form's text, joined by its pluses, are no token.)
                assert!(token.contains("ami-amazon-linux") || token.contains("AccountFullAccessRole") || token.matches('+').count() >= 5, "{name}: {}…", &token[..30])
            }
        }
    }
}
