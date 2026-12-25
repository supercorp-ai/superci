//! A route job, answered by the control plane itself: a small job in front of the one it routes, which GitHub hands to
//! a runner the control plane registers and is, with no machine. The control plane takes the job as GitHub's runner
//! takes one (its token, a session at GitHub's broker, the job's message from GitHub's run service), says where the
//! routed job goes in the job's output, and ends it. A second or so, no minutes billed (GitHub counts it a
//! self-hosted runner's), nothing of anyone's code run.
//!
//! What GitHub's runner does for this, from its own code (actions/runner: `BrokerHttpClient`, `RunServiceHttpClient`,
//! `VssOAuthJwtBearerClientCredential`): a JWT signed with the runner's key for a token at its authorization address;
//! `POST session`, `GET message` (a job request: `runner_request_id` and the run service's address), `POST acknowledge`
//! at the broker; `POST acquirejob`, `POST completejob` at the run service; `DELETE session`.
use serde_json::{json, Value};

use crate::io::{Http, Request, Result};

/// What a workflow writes to use a route (`uses:`): the reusable workflow, at the tag each release moves.
pub const USES: &str = "supercorp-ai/superci/.github/workflows/route.yml@v0";

/// The runner version said to GitHub, which refuses runners that are too old: the latest release is asked for first
/// (see `latest_version`), this when that cannot be read.
pub const RUNNER_VERSION: &str = "2.339.0";

/// What takes a job here says of itself to GitHub: its runner's version and machine, in GitHub's words for them
/// ("Linux", "X64"), a line about it, and what the job is called in an error ("the route job").
#[derive(Debug, Clone, PartialEq)]
pub struct Me { pub version: String, pub os: String, pub arch: String, pub about: String, pub what: String }

impl Me {
    /// The control plane, for a route job: no machine at all, so any will do.
    pub fn route(version: &str) -> Me { Me { version: version.into(), os: "Linux".into(), arch: "X64".into(), about: "SuperCI route".into(), what: "the route job".into() } }
}

/// What a just-in-time runner's configuration (`encoded_jit_config`) holds of what the route needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Jit {
    pub agent_id: u64,
    pub name: String,
    /// The broker's address (`ServerUrlV2`).
    pub broker: String,
    pub client_id: String,
    pub authorization_url: String,
    pub key: rsa::RsaPrivateKey,
}

fn b64_json(s: &str) -> Result<Value> {
    use base64::Engine;
    let raw = base64::engine::general_purpose::STANDARD.decode(s.trim()).map_err(|e| format!("runner configuration: {e}"))?;
    // (.NET writes some with a byte-order mark.)
    let raw = raw.strip_prefix("\u{feff}".as_bytes()).unwrap_or(&raw);
    serde_json::from_slice(raw).map_err(|e| format!("runner configuration: {e}"))
}

fn big(v: &Value) -> Result<rsa::BigUint> {
    use base64::Engine;
    let s = v.as_str().ok_or("runner key: a part is missing")?;
    Ok(rsa::BigUint::from_bytes_be(&base64::engine::general_purpose::STANDARD.decode(s).map_err(|e| format!("runner key: {e}"))?))
}

/// The parts of a just-in-time configuration as GitHub gives it.
pub fn decode(encoded: &str) -> Result<Jit> {
    let all = b64_json(encoded)?;
    let part = |k: &str| all[k].as_str().ok_or_else(|| format!("runner configuration: no {k}")).and_then(b64_json);
    let (runner, creds, params) = (part(".runner")?, part(".credentials")?, part(".credentials_rsaparams")?);
    let text = |v: &Value, keys: &[&str]| keys.iter().find_map(|k| v[*k].as_str().filter(|s| !s.is_empty()).map(str::to_string));
    let broker = text(&runner, &["ServerUrlV2", "serverUrlV2"]).ok_or("runner configuration: no broker address (ServerUrlV2)")?;
    let agent_id = match &runner["AgentId"] { Value::String(s) => s.parse().unwrap_or_default(), v => v.as_u64().unwrap_or_default() };
    let key = rsa::RsaPrivateKey::from_components(big(&params["modulus"])?, big(&params["exponent"])?, big(&params["d"])?, vec![big(&params["p"])?, big(&params["q"])?])
        .map_err(|e| format!("runner key: {e}"))?;
    Ok(Jit {
        agent_id,
        name: text(&runner, &["AgentName"]).unwrap_or_default(),
        broker,
        client_id: text(&creds["Data"], &["ClientId", "clientId"]).ok_or("runner configuration: no client id")?,
        authorization_url: text(&creds["Data"], &["AuthorizationUrl", "authorizationUrl"]).ok_or("runner configuration: no authorization address")?,
        key,
    })
}

/// The files of a just-in-time configuration, as GitHub's runner puts them beside itself (`.runner`, `.credentials`).
pub fn files(encoded: &str) -> Result<Vec<(String, Vec<u8>)>> {
    use base64::Engine;
    b64_json(encoded)?.as_object().into_iter().flatten().map(|(k, v)| {
        if !k.starts_with('.') || k.contains(['/', '\\']) { return Err(format!("runner configuration: {k} is no file of a runner's")) }
        base64::engine::general_purpose::STANDARD.decode(v.as_str().unwrap_or_default()).map(|b| (k.clone(), b)).map_err(|e| format!("runner configuration: {k}: {e}"))
    }).collect()
}

/// `relative` against `base` as .NET's `new Uri(base, relative)`: after the base's last `/` (a base without a trailing
/// slash loses its last segment, as the runner's does).
pub fn join(base: &str, relative: &str) -> String {
    let path_start = base.find("://").map(|i| i + 3).and_then(|i| base[i..].find('/').map(|j| i + j));
    match path_start {
        Some(p) => format!("{}{relative}", &base[..p + base[p..].rfind('/').unwrap_or(0) + 1]),
        None => format!("{base}/{relative}"),
    }
}

/// The runner's assertion for its token: an RS256 JWT, issued by and about its client id, for its authorization address.
pub fn assertion(jit: &Jit, now_secs: u64) -> String {
    use rsa::signature::{SignatureEncoding, Signer};
    let enc = |v: &Value| crate::crypto::b64url(v.to_string().as_bytes());
    let claims = json!({ "iss": jit.client_id, "sub": jit.client_id, "aud": jit.authorization_url, "nbf": now_secs, "iat": now_secs, "exp": now_secs + 300, "jti": crate::runner_service::guid() });
    let unsigned = format!("{}.{}", enc(&json!({ "alg": "RS256", "typ": "JWT" })), enc(&claims));
    let sig = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(jit.key.clone()).sign(unsigned.as_bytes()).to_vec();
    format!("{unsigned}.{}", crate::crypto::b64url(&sig))
}

pub(crate) fn form(pairs: &[(&str, &str)]) -> String {
    let enc = |s: &str| s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

pub(crate) fn said(r: &crate::io::Response) -> String { r.body_text().chars().take(300).collect() }

pub(crate) async fn send_json(http: &dyn Http, method: &str, url: &str, token: &str, body: Option<&Value>) -> Result<crate::io::Response> {
    let mut req = Request::new(method, url).with_header("authorization", &format!("Bearer {token}")).with_header("accept", "application/json").with_header("user-agent", "SuperCI-route");
    if let Some(b) = body { req = req.with_header("content-type", "application/json; charset=utf-8").with_body(b.to_string()) }
    http.send(req).await
}

/// The runner's token, for the broker and the run service.
pub async fn token(http: &dyn Http, jit: &Jit, me: &Me, now_secs: u64) -> Result<String> {
    let body = form(&[("grant_type", "client_credentials"), ("client_assertion_type", "urn:ietf:params:oauth:client-assertion-type:jwt-bearer"), ("client_assertion", &assertion(jit, now_secs))]);
    let r = http.send(Request::new("POST", &jit.authorization_url).with_header("content-type", "application/x-www-form-urlencoded").with_header("accept", "application/json").with_body(body)).await?;
    if r.status != 200 { return Err(format!("GitHub gave {}'s runner no token: {} {}", me.what, r.status, said(&r))) }
    let v: Value = serde_json::from_slice(&r.body).map_err(|e| format!("runner token: {e}"))?;
    v["access_token"].as_str().map(str::to_string).ok_or_else(|| "runner token: none in GitHub's answer".into())
}

/// A session at the broker, as the runner opens one (its id).
pub async fn session(http: &dyn Http, jit: &Jit, token: &str, me: &Me) -> Result<String> {
    let body = json!({
        "sessionId": "00000000-0000-0000-0000-000000000000",
        "ownerName": jit.name,
        "agent": { "id": jit.agent_id, "name": jit.name, "version": me.version, "osDescription": me.about, "ephemeral": true, "status": "online", "provisioningState": "Provisioned" },
        "useFipsEncryption": false,
    });
    let r = send_json(http, "POST", &join(&jit.broker, "session"), token, Some(&body)).await?;
    if r.status / 100 != 2 { return Err(format!("GitHub's broker opened no session for {}: {} {}", me.what, r.status, said(&r))) }
    let v: Value = serde_json::from_slice(&r.body).map_err(|e| format!("broker session: {e}"))?;
    // (An encrypted session would send each message so: the runner reads them with a key only it has. Asked for none.)
    if v["encryptionKey"]["value"].as_str().is_some_and(|k| !k.is_empty()) { return Err(format!("GitHub's broker would encrypt {}'s messages, which it cannot read yet", me.what)) }
    v["sessionId"].as_str().map(str::to_string).ok_or_else(|| "broker session: no id".into())
}

fn query(session: &str, status: &str, me: &Me) -> String {
    format!("sessionId={session}&status={status}&runnerVersion={}&os={}&architecture={}&disableUpdate=true", me.version, me.os, me.arch)
}

/// A job GitHub handed the route job's runner: where to take it from.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JobRequest { pub runner_request_id: String, pub run_service_url: String, pub billing_owner_id: Option<String> }

/// What the broker says next.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    /// Nothing yet (it answered so, after waiting), or that the runner moved to another broker.
    Nothing,
    Job(JobRequest),
    /// The job taken is cancelled, and has so many seconds to end.
    Cancelled(u64),
    /// The token ran out: another is asked for (`token`).
    SignedOut,
    /// Something else, by its name (that a newer runner is out, say).
    Other(String),
}

/// The next message for the runner: a job (`Some`), or none yet (the broker answered with nothing, after waiting).
/// A message moving the runner to another broker is followed (`broker` is changed).
pub async fn message(http: &dyn Http, broker: &mut String, token: &str, session: &str, me: &Me) -> Result<Option<JobRequest>> {
    match hear(http, broker, token, session, me, false).await? {
        Heard::Nothing => Ok(None),
        Heard::Job(j) => Ok(Some(j)),
        // (A token that ran out is said so only to one that has a job.)
        Heard::Cancelled(_) | Heard::SignedOut => Err(format!("GitHub's broker sent {} a JobCancellation message, not a job", me.what)),
        Heard::Other(kind) => Err(format!("GitHub's broker sent {} a {kind} message, not a job", me.what)),
    }
}

/// The seconds of a time as .NET writes one: `0.00:05:00.0000`, `00:05:00`.
fn seconds(text: &str) -> Option<u64> {
    let parts: Vec<&str> = text.split(':').collect();
    let [hours, minutes, seconds] = parts[..] else { return None };
    let (days, hours) = hours.split_once('.').unwrap_or(("0", hours));
    let n = |s: &str| s.parse::<u64>().ok();
    Some(n(days)? * 86_400 + n(hours)? * 3600 + n(minutes)? * 60 + n(seconds.split('.').next().unwrap_or_default())?)
}

/// What the broker says next; `busy`: a job was taken, so a cancel is what may come.
pub async fn hear(http: &dyn Http, broker: &mut String, token: &str, session: &str, me: &Me, busy: bool) -> Result<Heard> {
    let r = send_json(http, "GET", &format!("{}?{}", join(broker, "message"), query(session, if busy { "Busy" } else { "Online" }, me)), token, None).await?;
    if r.status == 202 || r.status == 204 || (r.status == 200 && r.body.iter().all(u8::is_ascii_whitespace)) { return Ok(Heard::Nothing) }
    if r.status == 401 && busy { return Ok(Heard::SignedOut) }
    if r.status != 200 { return Err(format!("GitHub's broker gave {} no message: {} {}", me.what, r.status, said(&r))) }
    let m: Value = serde_json::from_slice(&r.body).map_err(|e| format!("broker message: {e}"))?;
    if m["iv"].as_str().is_some_and(|s| !s.is_empty()) { return Err(format!("GitHub's broker sent {} an encrypted message", me.what)) }
    let body: Value = m["body"].as_str().and_then(|b| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
    match m["messageType"].as_str().unwrap_or_default() {
        // (Five minutes, when it does not say: as long as GitHub gives.)
        "JobCancellation" => Ok(Heard::Cancelled(body["timeout"].as_str().and_then(seconds).unwrap_or(300))),
        "RunnerJobRequest" => Ok(Heard::Job(JobRequest {
            runner_request_id: body["runner_request_id"].as_str().ok_or("job request: no runner_request_id")?.to_string(),
            run_service_url: body["run_service_url"].as_str().ok_or("job request: no run_service_url")?.to_string(),
            billing_owner_id: body["billing_owner_id"].as_str().map(str::to_string),
        })),
        "BrokerMigration" => {
            *broker = body["brokerBaseUrl"].as_str().ok_or("broker migration: no address")?.to_string();
            Ok(Heard::Nothing)
        }
        other => Ok(Heard::Other(other.into())),
    }
}

/// Tells the broker the job request was seen (as the runner does before it takes the job). Not needed by every
/// broker: an error here is the caller's to weigh.
pub async fn acknowledge(http: &dyn Http, broker: &str, token: &str, session: &str, me: &Me, req: &JobRequest) -> Result<()> {
    let r = send_json(http, "POST", &format!("{}?{}", join(broker, "acknowledge"), query(session, "Busy", me)), token, Some(&json!({ "runnerRequestId": req.runner_request_id }))).await;
    r.and_then(|r| if r.status / 100 == 2 { Ok(()) } else { Err(format!("{} {}", r.status, said(&r))) })
}

/// The job's message from the run service.
pub async fn acquire(http: &dyn Http, token: &str, me: &Me, req: &JobRequest) -> Result<Value> {
    let mut body = json!({ "jobMessageId": req.runner_request_id, "runnerOS": me.os });
    if let Some(b) = &req.billing_owner_id { body["billingOwnerId"] = json!(b) }
    let r = send_json(http, "POST", &join(&req.run_service_url, "acquirejob"), token, Some(&body)).await?;
    if r.status / 100 != 2 { return Err(format!("GitHub's run service did not hand over {}: {} {}", me.what, r.status, said(&r))) }
    serde_json::from_slice(&r.body).map_err(|e| format!("job message: {e}"))
}

/// The job's own connection to the run service, as its message gives it (`SystemVssConnection`): its address and
/// token. The runner ends the job with these, not with its own token (refused: "Not authorized for this job").
pub fn job_connection(job: &Value) -> Option<(String, String)> {
    let e = job["resources"]["endpoints"].as_array()?.iter().find(|e| e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("SystemVssConnection")))?;
    let p = &e["authorization"]["parameters"];
    let token = p["AccessToken"].as_str().or(p["accessToken"].as_str())?;
    Some((e["url"].as_str()?.to_string(), token.to_string()))
}

/// The most notices of one job: GitHub shows ten of a step's.
const NOTICES: usize = 10;

/// Ends the job: succeeded with `outputs` (each a text), or failed with `failure` said as its error, and `notices` as
/// such (GitHub shows both on the run's page). What GitHub would not take is left out, and the job ended without it.
pub async fn complete(http: &dyn Http, req: &JobRequest, job: &Value, outputs: &[(&str, &str)], failure: Option<&str>, notices: &[String]) -> Result<()> {
    let said: Vec<Value> = failure.map(|why| json!({ "level": "failure", "title": "SuperCI could not route this job", "message": why })).into_iter()
        .chain(notices.iter().take(NOTICES).map(|n| json!({ "level": "notice", "title": "SuperCI", "message": n }))).collect();
    if !said.is_empty() && send_complete(http, "the route job", req, job, outputs, if failure.is_none() { "succeeded" } else { "failed" }, Some(said.into())).await.is_ok() { return Ok(()) }
    send_complete(http, "the route job", req, job, outputs, if failure.is_none() { "succeeded" } else { "failed" }, None).await
}

/// Ends the job as failed before any of its steps: `why` is shown on the run's page, at a line of a file of the
/// job's own repository when it is about one (`file`), as a compiler's error is. `log`: what was written until then, for
/// a control plane that is told in GitHub's place (GitHub itself takes none).
pub async fn fail(http: &dyn Http, req: &JobRequest, job: &Value, title: &str, why: &str, file: Option<(&str, usize)>, log: Option<&str>) -> Result<()> {
    let mut said = json!({ "level": "failure", "title": title, "message": why });
    if let Some(log) = log { said["log"] = json!(log) }
    if let Some((path, line)) = file { for (k, v) in [("path", json!(path)), ("startLine", json!(line)), ("endLine", json!(line))] { said[k] = v } }
    if send_complete(http, "the job", req, job, &[], "failed", Some(json!([said]))).await.is_ok() { return Ok(()) }
    send_complete(http, "the job", req, job, &[], "failed", None).await
}

/// Ends the job as cancelled, before any of its steps.
pub async fn cancel(http: &dyn Http, req: &JobRequest, job: &Value) -> Result<()> { send_complete(http, "the job", req, job, &[], "canceled", None).await }

async fn send_complete(http: &dyn Http, what: &str, req: &JobRequest, job: &Value, outputs: &[(&str, &str)], conclusion: &str, annotations: Option<Value>) -> Result<()> {
    let plan = job["plan"]["planId"].as_str().ok_or("job message: no plan id")?;
    let id = job["jobId"].as_str().ok_or("job message: no job id")?;
    let (url, token) = job_connection(job).ok_or("job message: no SystemVssConnection")?;
    let outs: serde_json::Map<String, Value> = outputs.iter().map(|(k, v)| (k.to_string(), json!({ "value": v, "isSecret": false }))).collect();
    let mut body = json!({ "planId": plan, "jobId": id, "conclusion": conclusion, "outputs": outs, "stepResults": [] });
    if let Some(b) = &req.billing_owner_id { body["billingOwnerId"] = json!(b) }
    if let Some(a) = annotations { body["annotations"] = a }
    let r = send_json(http, "POST", &join(&url, "completejob"), &token, Some(&body)).await?;
    if r.status / 100 != 2 { return Err(format!("GitHub's run service did not end {what}: {} {}", r.status, said(&r))) }
    Ok(())
}

/// Closes the session (the runner, just-in-time, is gone with its one job). Whatever GitHub answers, the job was
/// ended: a session left open closes itself.
pub async fn end_session(http: &dyn Http, broker: &str, token: &str, session: &str) {
    let _ = send_json(http, "DELETE", &format!("{}?sessionId={session}", join(broker, "session")), token, None).await;
}

/// The runner's latest release (its tag without the `v`), from GitHub's public API.
pub async fn latest_version(http: &dyn Http, api: &str) -> Option<String> {
    let r = http.send(Request::new("GET", &format!("{api}/repos/actions/runner/releases/latest")).with_header("accept", "application/vnd.github+json").with_header("user-agent", "SuperCI")).await.ok()?;
    let v: Value = serde_json::from_slice(&r.body).ok()?;
    v["tag_name"].as_str().map(|t| t.trim_start_matches('v').to_string()).filter(|t| !t.is_empty())
}

/// Plain JSON from the runner's context data (see `runner_service::context`, its inverse).
pub fn plain(v: &Value) -> Value {
    match v {
        Value::Object(m) => match m.get("t").and_then(Value::as_u64) {
            Some(1) => Value::Array(m.get("a").and_then(Value::as_array).into_iter().flatten().map(plain).collect()),
            Some(2) => Value::Object(m.get("d").and_then(Value::as_array).into_iter().flatten().filter_map(|e| Some((e["k"].as_str()?.to_string(), plain(&e["v"])))).collect()),
            Some(3) => m.get("b").cloned().unwrap_or(Value::Null),
            Some(4) => m.get("n").cloned().unwrap_or(Value::Null),
            _ => m.get("s").cloned().unwrap_or(Value::Null),
        },
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_data_reads_as_plain_json() {
        let c = json!({ "t": 2, "d": [{ "k": "repository", "v": "o/r" }, { "k": "event", "v": { "t": 2, "d": [{ "k": "private", "v": { "t": 3, "b": true } }] } }, { "k": "list", "v": { "t": 1, "a": [1.0] } }, { "k": "n", "v": { "t": 4, "n": 2.0 } }, { "k": "s", "v": { "t": 0, "s": "x" } }] });
        assert_eq!(plain(&c), json!({ "repository": "o/r", "event": { "private": true }, "list": [1.0], "n": 2.0, "s": "x" }));
    }

    #[test]
    fn a_time_is_read_as_dotnet_writes_it() {
        assert_eq!([seconds("0.00:05:00.0000"), seconds("00:05:00"), seconds("1.02:03:04"), seconds("5"), seconds("a:b:c"), seconds("x.1:2:3")], [Some(300), Some(300), Some(93_784), None, None, None]);
    }

    #[test]
    fn a_job_ends_through_its_own_connection() {
        let job = json!({ "resources": { "endpoints": [{ "name": "other", "url": "x" }, { "name": "SystemVssConnection", "url": "https://run.example/j/", "authorization": { "parameters": { "AccessToken": "t" } } }] } });
        assert_eq!(job_connection(&job), Some(("https://run.example/j/".into(), "t".into())));
        assert_eq!(job_connection(&json!({})), None);
    }

    #[test]
    fn join_is_as_dotnet_has_it() {
        assert_eq!(join("https://broker.actions.githubusercontent.com/", "session"), "https://broker.actions.githubusercontent.com/session");
        assert_eq!(join("https://run.example/abc/", "acquirejob"), "https://run.example/abc/acquirejob");
        assert_eq!(join("https://run.example/abc", "acquirejob"), "https://run.example/acquirejob");
        assert_eq!(join("https://run.example", "x"), "https://run.example/x");
        // (A short address: its path found after its host, not further on.)
        assert_eq!(join("https://a.io/x", "y"), "https://a.io/y");
    }

    #[test]
    fn a_runner_configuration_gives_its_broker_client_and_key() {
        let jit = crate::runner_service::jit_config("https://plane.example/r/t", "route-1");
        // (The runner service's own is its broker too; GitHub's has another.)
        assert_eq!(decode(&jit).unwrap().broker, "https://plane.example/r/t/");
        let all = b64_json(&jit).unwrap();
        let mut runner = b64_json(all[".runner"].as_str().unwrap()).unwrap();
        runner["ServerUrlV2"] = json!("https://broker.actions.githubusercontent.com/");
        let mut all = all.clone();
        all[".runner"] = json!(crate::crypto::b64(runner.to_string().as_bytes()));
        let d = decode(&crate::crypto::b64(all.to_string().as_bytes())).unwrap();
        assert_eq!((d.broker.as_str(), d.name.as_str(), d.agent_id), ("https://broker.actions.githubusercontent.com/", "route-1", 1));
        assert_eq!(d.authorization_url, "https://plane.example/r/t/_apis/v1/auth/");
        let jwt = assertion(&d, 1_000);
        assert_eq!(jwt.split('.').count(), 3);
        // Its files as the runner keeps them; a name that leads elsewhere is none of a runner's.
        assert_eq!(files(&jit).unwrap().iter().map(|(n, b)| (n.as_str(), b.is_empty())).collect::<Vec<_>>(), [(".credentials", false), (".credentials_rsaparams", false), (".runner", false)]);
        let named = |name: &str, v: Value| files(&crate::crypto::b64(json!({ name: v }).to_string().as_bytes()));
        for bad in ["runner", "../x", ".a/b", ".a\\b"] { assert!(named(bad, json!("e30=")).unwrap_err().contains("is no file of a runner's"), "{bad}") }
        assert!(named(".x", json!("!")).unwrap_err().contains(".x: ") && files("!").is_err());
        assert_eq!(named(".x", json!(5)).unwrap(), [(".x".to_string(), vec![])]);
        assert_eq!(["0.00:05:00.0000", "00:05:00", "1.01:00:01", "5:00", "x:0:0", "0:x:0", "0:0:x", "x.0:0:0"].map(seconds), [Some(300), Some(300), Some(90_001), None, None, None, None, None]);
        // Each part missing or broken, said; an agent id as text, and JSON after a byte-order mark, read.
        let with = |f: &dyn Fn(&mut Value, &mut Value, &mut Value, &mut Value)| {
            let (mut all, mut runner) = (all.clone(), runner.clone());
            let (mut creds, mut params) = (b64_json(all[".credentials"].as_str().unwrap()).unwrap(), b64_json(all[".credentials_rsaparams"].as_str().unwrap()).unwrap());
            f(&mut all, &mut runner, &mut creds, &mut params);
            for (k, v) in [(".runner", &runner), (".credentials", &creds), (".credentials_rsaparams", &params)] {
                if all.get(k).is_some_and(Value::is_string) { all[k] = json!(crate::crypto::b64(v.to_string().as_bytes())) }
            }
            decode(&crate::crypto::b64(all.to_string().as_bytes()))
        };
        assert!(with(&|a, _, _, _| { a.as_object_mut().unwrap().remove(".credentials"); }).unwrap_err().contains("no .credentials"));
        assert!(with(&|_, r, _, _| { r.as_object_mut().unwrap().remove("ServerUrlV2"); }).unwrap_err().contains("ServerUrlV2"));
        assert!(with(&|_, _, _, p| { p.as_object_mut().unwrap().remove("d"); }).unwrap_err().contains("a part is missing"));
        assert!(with(&|_, _, _, p| p["d"] = json!("!")).unwrap_err().contains("runner key:"));
        assert!(with(&|_, _, _, p| p["p"] = json!("AQ==")).unwrap_err().contains("runner key:"));
        assert!(with(&|_, _, c, _| c["Data"] = json!({})).unwrap_err().contains("no client id"));
        assert!(with(&|_, _, c, _| { c["Data"].as_object_mut().unwrap().retain(|k, _| k.eq_ignore_ascii_case("clientid")); }).unwrap_err().contains("no authorization address"));
        assert_eq!(with(&|_, r, _, _| r["AgentId"] = json!("12")).unwrap().agent_id, 12);
        let mut bom = "\u{feff}".as_bytes().to_vec();
        bom.extend(json!({ "a": 1 }).to_string().as_bytes());
        assert_eq!(b64_json(&crate::crypto::b64(&bom)).unwrap(), json!({ "a": 1 }));
    }
}
