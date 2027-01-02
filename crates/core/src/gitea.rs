//! Gitea Actions (your own Gitea, or Gitea Cloud), next to GitHub and GitLab: a connection of its own, as GitLab's is. A
//! repository's webhook sends its job events here (`workflow_job`), signed with the connection's secret; a job whose
//! `runs-on` is this control plane's label gets a machine. The control plane registers the runner itself, for the job's
//! repository and for one job (an ephemeral runner, which Gitea deletes once its job is over), and the machine is given
//! that runner's own credentials alone: the registration token, which registers any number of runners until someone
//! resets it, stays here. Jobs run in Docker, in their `container:` or Gitea's own job image.
//!
//! Gitea sends each event once and never again, cancels whole runs only (from 28.0), and hands a waiting job to any
//! runner with its label: so waiting jobs are asked for too (`jobs`), and in a queue with rules the runner reaches Docker
//! through a gate that asks here first (`GATE`).
use serde::{Deserialize, Serialize};

use crate::io::{Http, Request, Result};

/// The connection: where Gitea is, a person's token (scopes `write:repository` and `read:user`) and the secret its
/// webhooks are signed with.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Gitea {
    pub url: String, pub token: String, pub hook_secret: String,
    /// Which of a control plane's Gitea connections this is: nothing for the first, a short name for each further one.
    #[serde(default, skip_serializing_if = "String::is_empty")] pub id: String,
}

/// The lowest Gitea there is a runner for (its own runner asks for it), and the API this needs.
pub const LOWEST: (u32, u32, u32) = (1, 26, 2);

/// A version as Gitea says it ("1.26.4", "28.5.0", "29.0.0+dev-12-gabc"), or none for what is no version.
pub fn version_of(said: &str) -> Option<(u32, u32, u32)> {
    let core = said.trim().trim_start_matches('v').split(['+', '-', ' ']).next().unwrap_or_default();
    let mut n = core.split('.').map(|p| p.parse::<u32>());
    match (n.next(), n.next(), n.next().unwrap_or(Ok(0))) { (Some(Ok(a)), Some(Ok(b)), Ok(c)) => Some((a, b, c)), _ => None }
}

/// Why a Gitea of that version cannot be connected (none: it can). A Forgejo ("17.0.5+gitea-1.22.0") cannot, whatever
/// its number: it sends no event for a job under Gitea's name, so nothing would run.
pub fn too_old(said: &str) -> Option<String> {
    if let Some((own, _)) = said.split_once("+gitea-") { return Some(format!("this is Forgejo {}, not a Gitea; SuperCI does not support Forgejo yet", own.chars().take(60).collect::<String>())) }
    let (a, b, c) = LOWEST;
    match version_of(said) {
        Some(v) if v >= LOWEST => None,
        Some(_) => Some(format!("this Gitea is {said}; SuperCI needs {a}.{b}.{c} or newer, as Gitea's own runner does")),
        None => Some(format!("its address answered with no Gitea version ({})", said.chars().take(60).collect::<String>())),
    }
}

/// A Gitea's address as kept: https, no path's end, nothing a shell or a header would read. (A debug build's stand-in
/// on this computer too.)
pub fn address(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/');
    let host = url.strip_prefix("https://").or_else(|| crate::io::local_test_address(url).then(|| url.trim_start_matches("http://")))?;
    (host.len() <= 200 && !host.starts_with('/') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b":/._-".contains(&b))).then(|| url.to_string())
}

/// Whether that is a repository's path (`owner/name`) as Gitea writes one: it goes into addresses.
pub fn repo_path(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let fine = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.len() <= 100 && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)));
    fine(parts.next()) && fine(parts.next()) && parts.next().is_none()
}

/// Whether an event is really this connection's Gitea's: the HMAC-SHA256 of its body with the secret, in hexadecimal.
pub fn signed(secret: &str, body: &[u8], signature: Option<&str>) -> bool {
    signature.is_some_and(|s| secret.len() >= 16 && crate::crypto::safe_eq(crate::crypto::hex(&crate::crypto::hmac_sha256(secret.as_bytes(), body)).as_bytes(), s.trim().as_bytes()))
}

/// A job as Gitea says it, in an event and in its API alike. `status`: `queued` waits for a runner; `waiting` (up to
/// 1.27) or `pending` waits for other jobs or for an approval; `in_progress`; `completed`, with its `conclusion`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GiteaJob {
    pub id: u64, pub run_id: u64, pub repo: String, pub name: String, pub labels: Vec<String>, pub status: String, pub conclusion: String,
    /// The runner that took it (none yet).
    pub runner_id: Option<u64>, pub created_ms: Option<u64>, pub started_ms: Option<u64>, pub ended_ms: Option<u64>, pub sha: String, pub branch: String,
    /// Its run's page, as Gitea says the job's (a run is numbered there otherwise than by its id).
    pub page: String,
}

/// A job of Gitea's in `repo`, if that is one. (Gitea writes a time that has not come as the year one, and a runner
/// that has not come as 0.)
pub fn job_of(v: &serde_json::Value, repo: &str) -> Option<GiteaJob> {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let at = |k: &str| v[k].as_str().and_then(crate::aws::parse_iso_ms).filter(|t| (1..1 << 53).contains(t));
    if !repo_path(repo) { return None }
    Some(GiteaJob { id: v["id"].as_u64().filter(|i| *i > 0)?, run_id: v["run_id"].as_u64()?, repo: repo.to_string(), name: s("name"), labels: v["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(str::to_string)).collect(),
        status: v["status"].as_str()?.to_string(), conclusion: s("conclusion"), runner_id: v["runner_id"].as_u64().filter(|r| *r > 0),
        created_ms: at("created_at"), started_ms: at("started_at"), ended_ms: at("completed_at"), sha: s("head_sha"), branch: s("head_branch"),
        page: v["html_url"].as_str().filter(|u| u.starts_with("https://") || u.starts_with("http://")).and_then(|u| u.split_once("/jobs/")).map(|(run, _)| run.to_string()).unwrap_or_default() })
}

/// A job's event, if the body is one.
pub fn job_event(body: &[u8]) -> Option<GiteaJob> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    job_of(&v["workflow_job"], v["repository"]["full_name"].as_str()?)
}

async fn ask(http: &dyn Http, g: &Gitea, method: &str, path: &str, body: Option<serde_json::Value>) -> Result<crate::io::Response> {
    let mut r = Request::new(method, &format!("{}/api/v1{path}", g.url.trim_end_matches('/'))).with_header("authorization", &format!("token {}", g.token)).with_header("accept", "application/json").with_header("user-agent", "superci");
    if let Some(body) = body { r = r.with_header("content-type", "application/json").with_body(body.to_string()) }
    http.send(r).await
}

fn refused(method: &str, path: &str, r: &crate::io::Response) -> String { format!("Gitea {method} {path}: {} {}", r.status, r.body_text().chars().take(200).collect::<String>()) }

async fn api(http: &dyn Http, g: &Gitea, method: &str, path: &str, body: Option<serde_json::Value>) -> Result<serde_json::Value> {
    let r = ask(http, g, method, path, body).await?;
    if r.status >= 300 { return Err(refused(method, path, &r)) }
    if r.body.is_empty() { return Ok(serde_json::Value::Null) }
    serde_json::from_slice(&r.body).map_err(|e| format!("Gitea {path}: {e}"))
}

/// Takes something away at Gitea; gone already is as good.
async fn remove(http: &dyn Http, g: &Gitea, path: &str) -> Result<()> {
    let r = ask(http, g, "DELETE", path, None).await?;
    if r.status >= 300 && r.status != 404 { return Err(refused("DELETE", path, &r)) }
    Ok(())
}

/// Gitea's version, as it says it.
pub async fn version(http: &dyn Http, g: &Gitea) -> Result<String> { Ok(api(http, g, "GET", "/version", None).await?["version"].as_str().unwrap_or_default().to_string()) }

/// Who the token is.
pub async fn whoami(http: &dyn Http, g: &Gitea) -> Result<String> { Ok(api(http, g, "GET", "/user", None).await?["login"].as_str().unwrap_or_default().to_string()) }

/// A repository the token may set webhooks in, and whether its jobs come here (`unread`: Gitea did not say).
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Repo { pub path: String, pub enabled: bool, pub unread: bool }

/// How many pages of fifty are read of anything at most.
const PAGES: u32 = 10;

/// The repositories the token's person is an administrator of (the first two hundred, whose webhooks are asked for ten
/// at a time).
pub async fn repos(http: &dyn Http, g: &Gitea, hook_url: &str) -> Result<Vec<Repo>> {
    let mut paths: Vec<String> = vec![];
    for page in 1..=4 {
        let list = api(http, g, "GET", &format!("/user/repos?limit=50&page={page}"), None).await?;
        let list = list.as_array().cloned().unwrap_or_default();
        paths.extend(list.iter().filter(|r| r["permissions"]["admin"] == true && r["archived"] != true).filter_map(|r| r["full_name"].as_str()).filter(|p| repo_path(p)).map(str::to_string));
        if list.len() < 50 { break }
    }
    let mut out = vec![];
    for some in paths.chunks(10) {
        let hooks = futures::future::join_all(some.iter().map(|p| our_hooks(http, g, p, hook_url))).await;
        out.extend(some.iter().zip(hooks).map(|(path, h)| Repo { path: path.clone(), enabled: h.as_ref().is_ok_and(|h| !h.is_empty()), unread: h.is_err() }));
    }
    Ok(out)
}

/// A repository's webhooks that point here, by id.
async fn our_hooks(http: &dyn Http, g: &Gitea, repo: &str, hook_url: &str) -> Result<Vec<u64>> {
    Ok(api(http, g, "GET", &format!("/repos/{repo}/hooks?limit=50"), None).await?.as_array().into_iter().flatten().filter(|h| h["config"]["url"] == hook_url).filter_map(|h| h["id"].as_u64()).collect())
}

/// Sends a repository's job events here, or stops. (Gitea changes no webhook's secret: one that is there is replaced, the
/// new one made first, so that no event falls between.)
pub async fn set_repo(http: &dyn Http, g: &Gitea, repo: &str, hook_url: &str, enabled: bool) -> Result<()> {
    if !repo_path(repo) { return Err("that is no repository's path (owner/name)".into()) }
    let before = our_hooks(http, g, repo, hook_url).await?;
    if enabled {
        api(http, g, "POST", &format!("/repos/{repo}/hooks"), Some(serde_json::json!({ "type": "gitea", "active": true, "events": ["workflow_job"], "config": { "url": hook_url, "content_type": "json", "secret": g.hook_secret } }))).await?;
    }
    for id in before { remove(http, g, &format!("/repos/{repo}/hooks/{id}")).await? }
    Ok(())
}

/// A job as Gitea has it now.
pub async fn job(http: &dyn Http, g: &Gitea, repo: &str, id: u64) -> Result<GiteaJob> {
    job_of(&api(http, g, "GET", &format!("/repos/{repo}/actions/jobs/{id}"), None).await?, repo).ok_or_else(|| "Gitea gave no job".into())
}

/// A repository's jobs of one status (`queued`, `in_progress`), or those of one of its runs.
pub async fn jobs(http: &dyn Http, g: &Gitea, repo: &str, status: Option<&str>, run: Option<u64>) -> Result<Vec<GiteaJob>> {
    let at = match run { Some(r) => format!("/repos/{repo}/actions/runs/{r}/jobs"), None => format!("/repos/{repo}/actions/jobs") };
    let mut out = vec![];
    for page in 1..=PAGES {
        let v = api(http, g, "GET", &format!("{at}?limit=50&page={page}{}", status.map(|s| format!("&status={s}")).unwrap_or_default()), None).await?;
        let list = v["jobs"].as_array().cloned().unwrap_or_default();
        out.extend(list.iter().filter_map(|j| job_of(j, repo)));
        if list.len() < 50 { break }
    }
    Ok(out)
}

/// The job a runner has now (none: it has taken none).
pub async fn runner_job(http: &dyn Http, g: &Gitea, repo: &str, runner: u64) -> Result<Option<GiteaJob>> {
    Ok(jobs(http, g, repo, Some("in_progress"), None).await?.into_iter().find(|j| j.runner_id == Some(runner)))
}

/// A job's log.
pub async fn job_log(http: &dyn Http, g: &Gitea, repo: &str, id: u64) -> Result<Vec<u8>> {
    let path = format!("/repos/{repo}/actions/jobs/{id}/logs");
    let r = ask(http, g, "GET", &path, None).await?;
    if r.status >= 300 { return Err(format!("Gitea would not give its log: {} {}", r.status, r.body_text().chars().take(200).collect::<String>())) }
    Ok(r.body)
}

/// A run, as the rules of a queue read it, and whether its ref is a tag. Gitea says a run's file by its name and its ref in
/// full (`ci.yml@refs/heads/main`); a pull request's ref names it, and the pull request says where it came from. What is
/// not said for certain to be of the repository itself counts as a fork's: a run of `pull_request_target`, whose code is
/// the repository's and whose pull request may be anyone's, and one with a ref that is none of these.
pub async fn run_facts(http: &dyn Http, g: &Gitea, repo: &str, run: u64) -> Result<(crate::github::RunFacts, bool)> {
    let v = api(http, g, "GET", &format!("/repos/{repo}/actions/runs/{run}"), None).await?;
    let (Some(event), Some((file, git_ref))) = (v["event"].as_str().filter(|e| !e.is_empty()), v["path"].as_str().and_then(|p| p.split_once('@'))) else { return Err("Gitea did not say what the job's run is for".into()) };
    let mut facts = crate::github::RunFacts { event: event.to_string(), branch: String::new(), sha: v["head_sha"].as_str().unwrap_or_default().to_string(), path: file.to_string(), fork: event == "pull_request_target" };
    if let Some(tag) = git_ref.strip_prefix("refs/tags/") { facts.branch = tag.to_string(); return Ok((facts, true)) }
    if let Some(branch) = git_ref.strip_prefix("refs/heads/") { facts.branch = branch.to_string(); return Ok((facts, false)) }
    let Some(pull) = git_ref.strip_prefix("refs/pull/").and_then(|r| r.split('/').next()).and_then(|n| n.parse::<u64>().ok()) else { facts.fork = true; facts.branch = git_ref.to_string(); return Ok((facts, false)) };
    let p = api(http, g, "GET", &format!("/repos/{repo}/pulls/{pull}"), None).await?;
    // (A repository deleted since is said to be none of them, by 0 or less: whoever's it was, it is not this one.)
    let head = p["head"]["repo_id"].as_i64().filter(|i| *i > 0);
    facts.fork |= head.is_none() || head != p["base"]["repo_id"].as_i64();
    facts.branch = p["head"]["ref"].as_str().unwrap_or_default().to_string();
    Ok((facts, false))
}

/// A run's file as a queue's rules name one (`.gitea/workflows/ci.yml`): Gitea says its name alone, and reads one folder
/// of a repository's, so it is the one of that name among `named`, else Gitea's own folder's.
pub fn workflow_path(file: &str, named: &[String]) -> String {
    named.iter().find(|n| [".gitea/workflows/", ".github/workflows/"].iter().any(|d| n.strip_prefix(d) == Some(file))).cloned().unwrap_or_else(|| format!(".gitea/workflows/{file}"))
}

/// A runner registered for one job: what its machine is given (the runner's own file, as the runner reads it).
#[derive(Debug, Clone, PartialEq)]
pub struct Registered { pub id: u64, pub file: String }

/// Registers a runner for one job of a repository, with one label, whose jobs run in Docker in `image`. The registration
/// token is asked for and used here alone. Gitea must say that the runner is for one job: any other would be given jobs
/// without end by whoever read its token, so it is taken away again.
pub async fn register(http: &dyn Http, g: &Gitea, repo: &str, name: &str, label: &str, image: &str) -> Result<Registered> {
    let base = g.url.trim_end_matches('/');
    let token = api(http, g, "POST", &format!("/repos/{repo}/actions/runners/registration-token"), None).await?;
    let token = token["token"].as_str().filter(|t| !t.is_empty()).ok_or("Gitea gave no registration token")?;
    let r = http.send(Request::new("POST", &format!("{base}/api/actions/runner.v1.RunnerService/Register")).with_header("content-type", "application/json").with_header("user-agent", "superci")
        .with_body(serde_json::json!({ "name": name, "token": token, "version": format!("v{RUNNER}"), "labels": [label], "ephemeral": true }).to_string())).await?;
    // (Never what it answered as it is: an error may say the token back.)
    if r.status >= 300 { return Err(format!("Gitea registering a runner: {} {}", r.status, r.body_text().replace(token, "…").chars().take(200).collect::<String>())) }
    let v: serde_json::Value = serde_json::from_slice(&r.body).map_err(|_| "Gitea registering a runner: no answer it gives")?;
    let v = &v["runner"];
    // (A 64-bit number is text in this protocol's JSON.)
    let id = v["id"].as_u64().or_else(|| v["id"].as_str().and_then(|i| i.parse().ok())).filter(|i| *i > 0).ok_or("Gitea made no runner")?;
    let (Some(uuid), Some(own)) = (v["uuid"].as_str().filter(|u| !u.is_empty()), v["token"].as_str().filter(|t| !t.is_empty())) else { let _ = delete_runner(http, g, repo, id).await; return Err("Gitea gave its runner no token".into()) };
    if v["ephemeral"] != true {
        let _ = delete_runner(http, g, repo, id).await;
        return Err("this Gitea registers no runners for one job alone".into())
    }
    let file = serde_json::json!({ "WARNING": "This file is automatically generated by act-runner. Do not edit it manually unless you know what you are doing. Removing this file will cause act runner to re-register as a new runner.",
        "id": id, "uuid": uuid, "name": name, "token": own, "address": base, "labels": [format!("{label}:docker://{image}")], "ephemeral": true });
    Ok(Registered { id, file: file.to_string() })
}

/// Whether a runner has a job now (none: Gitea knows it no more, its job over).
pub async fn runner_busy(http: &dyn Http, g: &Gitea, repo: &str, id: u64) -> Result<Option<bool>> {
    let path = format!("/repos/{repo}/actions/runners/{id}");
    let r = ask(http, g, "GET", &path, None).await?;
    if r.status == 404 { return Ok(None) }
    if r.status >= 300 { return Err(refused("GET", &path, &r)) }
    Ok(Some(serde_json::from_slice::<serde_json::Value>(&r.body).map_err(|e| format!("Gitea {path}: {e}"))?["busy"] == true))
}

/// Takes a runner out.
pub async fn delete_runner(http: &dyn Http, g: &Gitea, repo: &str, id: u64) -> Result<()> { remove(http, g, &format!("/repos/{repo}/actions/runners/{id}")).await }

/// How a run stands: how it ended (none: it goes on), and a newer one of its workflow on its branch that goes on.
pub async fn run_ended(http: &dyn Http, g: &Gitea, repo: &str, run: u64) -> Result<(Option<String>, Option<u64>)> {
    let v = api(http, g, "GET", &format!("/repos/{repo}/actions/runs/{run}"), None).await?;
    if v["status"] != "completed" { return Ok((None, None)) }
    let Some(branch) = v["path"].as_str().and_then(|p| p.split_once("@refs/heads/")).map(|(_, b)| b) else { return Ok((Some(v["conclusion"].as_str().unwrap_or_default().to_string()), None)) };
    let branch: String = url::form_urlencoded::byte_serialize(branch.as_bytes()).collect();
    let newest = api(http, g, "GET", &format!("/repos/{repo}/actions/runs?limit=50&branch={branch}"), None).await?;
    let newer = newest["workflow_runs"].as_array().into_iter().flatten().filter(|r| r["path"] == v["path"] && r["status"] != "completed").filter_map(|r| r["id"].as_u64()).find(|id| *id > run);
    Ok((Some(v["conclusion"].as_str().unwrap_or_default().to_string()), newer))
}

/// Runs a finished job again. (Gitea does once the whole run it is of is over.)
pub async fn rerun_job(http: &dyn Http, g: &Gitea, repo: &str, run: u64, id: u64) -> Result<()> { api(http, g, "POST", &format!("/repos/{repo}/actions/runs/{run}/jobs/{id}/rerun"), None).await.map(|_| ()) }

/// What became of a run that was to be cancelled for a job of its that nothing can run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cancelled { Done, /** The job waits there no more. */ Over, /** Others of its jobs run, or wait for a runner: they are let finish. */ Later, /** This Gitea cancels no runs by its API. */ Never }

/// Cancels the run of a job that nothing here can run, once nothing else of that run runs or waits for a runner (Gitea
/// cancels no single job).
pub async fn cancel_run_of(http: &dyn Http, g: &Gitea, repo: &str, run: u64, job: u64) -> Result<Cancelled> {
    let all = jobs(http, g, repo, None, Some(run)).await?;
    if !all.iter().any(|j| j.id == job && j.status == "queued") { return Ok(Cancelled::Over) }
    if all.iter().any(|j| j.id != job && ["queued", "in_progress"].contains(&j.status.as_str())) { return Ok(Cancelled::Later) }
    let path = format!("/repos/{repo}/actions/runs/{run}/cancel");
    let r = ask(http, g, "POST", &path, None).await?;
    match r.status { 404 | 405 => Ok(Cancelled::Never), s if s < 300 => Ok(Cancelled::Done), _ => Err(refused("POST", &path, &r)) }
}

/// The image a job runs in that names none: Gitea's own, by the Ubuntu its label asks for.
pub fn job_image(ubuntu: &str) -> &'static str { if ubuntu == "ubuntu24" { "docker.gitea.com/runner-images:ubuntu-24.04" } else { "docker.gitea.com/runner-images:ubuntu-26.04" } }

/// Gitea's runner, and the SHA-256 of its Linux programs as dl.gitea.com gives them.
pub const RUNNER: &str = "6.2.1";
const RUNNER_AMD64: &str = "86e379c4b012f747c764a1e675e53dde6f6b9cccd728d570296f30287b71064e";
const RUNNER_ARM64: &str = "d3da600a01553fb0cd26b9ff78768e7bf0d25e546d91a2c00a26964bf0b4a757";

/// What stands before Docker on a machine of a queue with rules (see its own words).
pub const GATE: &str = include_str!("gitea_gate.py");

/// Where a machine's script starts a Gitea job's runner: what is put before the runner goes before this line.
pub const START: &str = "gt=/var/lib/superci-gitea;";

/// What a Linux machine runs as root for a Gitea job, once it has Docker: Gitea's runner, fetched and checked, with the
/// credentials of its one job's runner; then it ends. `check`: where the gate before Docker asks whether the job its
/// runner took may run (with it, nothing reaches Docker until that said so; and with no Python for the gate, nothing at all).
pub fn runner_script(file: &str, check: Option<&str>, max_minutes: u32) -> Result<String> {
    let b64 = |s: &str| crate::crypto::b64(s.as_bytes());
    if check.is_some_and(|l| !(l.starts_with("https://") || crate::io::local_test_address(l)) || !l.bytes().all(|b| b.is_ascii_alphanumeric() || b":/._-?=&".contains(&b))) { return Err("invalid check link".into()) }
    let docker = if check.is_some() { "/run/superci-docker.sock" } else { "/var/run/docker.sock" };
    let config = format!("runner:\n  timeout: {max_minutes}m\n  fetch_interval: 1s\ncontainer:\n  docker_host: unix://{docker}\n  docker_timeout: 2m\n");
    let gate = match check { Some(link) => format!("echo {}|base64 -d >$gt/gate.py\n(umask 077;python3 $gt/gate.py {docker} '{link}' >/var/log/superci-gate.log 2>&1 &)\n", b64(GATE)), None => String::new() };
    Ok(format!(r#"{START}mkdir -pm700 $gt
(umask 077;echo {file}|base64 -d >$gt/.runner;echo {config}|base64 -d >$gt/config.yaml)
{gate}a=amd64 s={RUNNER_AMD64};case "$(uname -m)" in aarch64|arm64)a=arm64 s={RUNNER_ARM64};;esac
if curl -fsSL --retry 4 --retry-all-errors -m 180 -o $gt/gitea-runner https://dl.gitea.com/gitea-runner/{RUNNER}/gitea-runner-{RUNNER}-linux-$a&&echo "$s  $gt/gitea-runner"|sha256sum -c -;then
chmod 755 $gt/gitea-runner
(cd $gt&&HOME=/root ./gitea-runner -c config.yaml daemon)||:
else echo "superci: Gitea's runner could not be fetched, or is not the one it should be";fi
"#, file = b64(file), config = b64(&config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gitea as a test has it answer each request.
    struct Answers<F>(F);
    #[async_trait::async_trait(?Send)]
    impl<F: Fn(&Request) -> (u16, serde_json::Value)> Http for Answers<F> {
        async fn send(&self, r: Request) -> Result<crate::io::Response> {
            let (status, body) = (self.0)(&r);
            Ok(crate::io::Response::new(status, "application/json", if body.is_null() { String::new() } else { body.to_string() }))
        }
    }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }
    fn at() -> Gitea { Gitea { url: "https://git.acme.dev/".into(), token: "t".into(), hook_secret: "0123456789abcdef".into(), id: String::new() } }

    #[test]
    fn a_version_is_read_as_gitea_says_it_and_one_too_old_is_refused() {
        assert_eq!([version_of("1.26.4"), version_of("v29.0.0+dev-12-gabc"), version_of("28.5"), version_of("1.27.0-rc1"), version_of("29"), version_of("main"), version_of("1.x.2"), version_of("1.2.x")],
            [Some((1, 26, 4)), Some((29, 0, 0)), Some((28, 5, 0)), Some((1, 27, 0)), None, None, None, None]);
        assert!(too_old("1.26.2").is_none() && too_old("28.0.0").is_none());
        assert!(too_old("1.26.1").unwrap().contains("needs 1.26.2 or newer") && too_old("").unwrap().contains("no Gitea version"));
        assert!(too_old("29.0.0+dev-12-gabc").is_none());
        // A Forgejo, by its own number and not the Gitea's it names: refused as one, an old one too.
        for (said, own) in [("17.0.5+gitea-1.22.0", "17.0.5"), ("17.0.0-190-c0ac754+gitea-1.22.0", "17.0.0-190-c0ac754"), ("18.0.0-dev-433-fcb4217c9f+gitea-1.22.0", "18.0.0-dev-433-fcb4217c9f"), ("1.21.0+gitea-1.21.0", "1.21.0")] {
            assert_eq!(too_old(said).unwrap(), format!("this is Forgejo {own}, not a Gitea; SuperCI does not support Forgejo yet"));
        }
        // What an address says is quoted only so far.
        let long = too_old(&format!("{}+gitea-1.22.0", "9".repeat(61))).unwrap();
        assert!(long.contains(&format!("Forgejo {},", "9".repeat(60))), "{long}");
    }

    #[test]
    fn an_address_and_a_repositorys_path_are_only_what_they_can_be() {
        assert_eq!(address(" https://git.acme.dev/gitea/ ").as_deref(), Some("https://git.acme.dev/gitea"));
        // (A debug build's stand-in.)
        assert_eq!(address("http://127.0.0.1:3000/").as_deref(), cfg!(debug_assertions).then_some("http://127.0.0.1:3000"));
        for bad in ["http://git.acme.dev", "https://", "https:///x", "https://git.acme.dev/$(id)", "git.acme.dev", "https://a b"] { assert_eq!(address(bad), None, "{bad}") }
        assert_eq!(address(&format!("https://{}", "a".repeat(201))), None);
        assert!(repo_path("acme/app") && repo_path("a.b/c_d-e"));
        for bad in ["acme", "acme/", "/app", "acme/app/x", "acme/..", "./app", "acme/a b", "acme/a?b"] { assert!(!repo_path(bad), "{bad}") }
        assert!(!repo_path(&format!("acme/{}", "a".repeat(101))));
    }

    #[test]
    fn an_event_is_its_connections_only_with_its_secrets_signature() {
        let sign = |secret: &str, body: &[u8]| crate::crypto::hex(&crate::crypto::hmac_sha256(secret.as_bytes(), body));
        let secret = "0123456789abcdef";
        assert!(signed(secret, b"{}", Some(&sign(secret, b"{}"))));
        assert!(!signed(secret, b"{} ", Some(&sign(secret, b"{}"))) && !signed(secret, b"{}", None) && !signed(secret, b"{}", Some("")));
        // (A secret that is none signs nothing.)
        assert!(!signed("", b"{}", Some(&sign("", b"{}"))));
    }

    #[test]
    fn a_job_is_read_as_gitea_says_it() {
        let v = serde_json::json!({ "action": "in_progress", "repository": { "full_name": "acme/app" }, "workflow_job": { "id": 7, "run_id": 3, "name": "tests", "labels": ["superci"], "status": "in_progress", "conclusion": "",
            "runner_id": 12, "created_at": "2027-01-01T10:00:00Z", "started_at": "2027-01-01T10:00:09Z", "completed_at": "0001-01-01T00:00:00Z", "head_sha": "abc", "head_branch": "main", "html_url": "https://git.acme.dev/acme/app/actions/runs/2/jobs/7" } });
        let j = job_event(v.to_string().as_bytes()).unwrap();
        assert!(j.id == 7 && j.run_id == 3 && j.repo == "acme/app" && j.labels == ["superci"] && j.runner_id == Some(12) && j.ended_ms.is_none() && j.started_ms.unwrap() == j.created_ms.unwrap() + 9000, "{j:?}");
        assert_eq!(j.page, "https://git.acme.dev/acme/app/actions/runs/2");
        // No runner yet; a page that is no address; no job at all.
        let but = |k: &str, to: serde_json::Value| { let mut v = v.clone(); v["workflow_job"][k] = to; job_event(v.to_string().as_bytes()) };
        assert!(but("runner_id", 0.into()).unwrap().runner_id.is_none() && but("html_url", "javascript:x/jobs/7".into()).unwrap().page.is_empty());
        for k in ["id", "run_id", "status"] { assert_eq!(but(k, serde_json::Value::Null), None, "{k}") }
        assert!(but("id", 0.into()).is_none() && job_event(b"no").is_none() && job_event(b"{}").is_none());
        assert!(job_of(&v["workflow_job"], "../x").is_none());
        assert_eq!(but("html_url", "http://git.acme.dev/acme/app/actions/runs/2/jobs/7".into()).unwrap().page, "http://git.acme.dev/acme/app/actions/runs/2");
    }

    /// Everything asked of Gitea, each request of it in turn not answered, refused, or answered with what is no JSON:
    /// said as an error each time, and nothing is made of it. (Something to take away that is gone is as good as taken.)
    #[test]
    fn whatever_gitea_does_not_answer_is_an_error() {
        /// A Gitea where all is well but its `at`-th request (none: 0), which goes as `how` says.
        struct Failing { at: usize, how: u16, asked: std::cell::Cell<usize> }
        #[async_trait::async_trait(?Send)]
        impl Http for Failing {
            async fn send(&self, r: Request) -> Result<crate::io::Response> {
                self.asked.set(self.asked.get() + 1);
                if self.asked.get() == self.at {
                    return match self.how { 0 => Err("dropped".into()), 200 => Ok(crate::io::Response::new(200, "text/html", "<p>a proxy's page</p>")), s => Ok(crate::io::Response::new(s, "application/json", r#"{"message":"no"}"#)) }
                }
                let job = serde_json::json!({ "id": 7, "run_id": 3, "name": "tests", "labels": ["superci"], "status": "queued", "runner_id": 0 });
                let (_, path) = r.url.split_once("/api/").unwrap();
                let body = match path.split('?').next().unwrap() {
                    "v1/version" => serde_json::json!({ "version": "28.0.0" }), "v1/user" => serde_json::json!({ "login": "octocat" }),
                    "v1/user/repos" => serde_json::json!([{ "full_name": "acme/app", "permissions": { "admin": true } }]),
                    "v1/repos/acme/app/hooks" if r.method == "GET" => serde_json::json!([{ "id": 4, "config": { "url": "https://plane.acme.dev/gitea/webhook" } }]),
                    "v1/repos/acme/app/actions/jobs/7" => job, "v1/repos/acme/app/actions/jobs" | "v1/repos/acme/app/actions/runs/3/jobs" => serde_json::json!({ "jobs": [job] }),
                    "v1/repos/acme/app/actions/runs/3" => serde_json::json!({ "event": "pull_request", "path": "ci.yml@refs/pull/5/head", "status": "completed", "conclusion": "failure" }),
                    "v1/repos/acme/app/actions/runs/4" => serde_json::json!({ "path": "ci.yml@refs/heads/main", "status": "completed", "conclusion": "failure" }),
                    "v1/repos/acme/app/actions/runners/registration-token" => serde_json::json!({ "token": "registers" }),
                    "actions/runner.v1.RunnerService/Register" => serde_json::json!({ "runner": { "id": "9", "uuid": "u", "token": "own", "ephemeral": true } }),
                    _ => serde_json::json!({}),
                };
                Ok(crate::io::Response::new(200, "application/json", body.to_string()))
            }
        }
        type Asks = fn(&Failing) -> Option<String>;
        // (`0`: what it asks. Then the answers it takes as they come: one it only reads the status of, or passes on.)
        fn said<T>(r: Result<T>) -> Option<String> { r.err() }
        const R: &str = "acme/app";
        let all: &[(&str, usize, &[(usize, u16)], Asks)] = &[
            ("version", 1, &[], |h| said(run(version(h, &at())))),
            ("whoami", 1, &[], |h| said(run(whoami(h, &at())))),
            // (A repository whose webhooks are not said is listed so.)
            ("repos", 2, &[(2, 0), (2, 500), (2, 200)], |h| said(run(repos(h, &at(), "https://plane.acme.dev/gitea/webhook")))),
            ("set_repo", 3, &[(3, 200)], |h| said(run(set_repo(h, &at(), R, "https://plane.acme.dev/gitea/webhook", true)))),
            ("job", 1, &[], |h| said(run(job(h, &at(), R, 7)))),
            ("jobs", 1, &[], |h| said(run(jobs(h, &at(), R, Some("queued"), None)))),
            ("runner_job", 1, &[], |h| said(run(runner_job(h, &at(), R, 9)))),
            ("job_log", 1, &[(1, 200)], |h| said(run(job_log(h, &at(), R, 7)))),
            ("run_facts", 2, &[], |h| said(run(run_facts(h, &at(), R, 3)))),
            ("register", 2, &[], |h| said(run(register(h, &at(), R, "superci-1", "superci", "image:1")))),
            ("runner_busy", 1, &[], |h| said(run(runner_busy(h, &at(), R, 9)))),
            ("delete_runner", 1, &[(1, 200)], |h| said(run(delete_runner(h, &at(), R, 9)))),
            ("run_ended", 2, &[], |h| said(run(run_ended(h, &at(), R, 4)))),
            ("rerun_job", 1, &[], |h| said(run(rerun_job(h, &at(), R, 3, 7)))),
            ("cancel_run_of", 2, &[(2, 200)], |h| said(run(cancel_run_of(h, &at(), R, 3, 7)))),
        ];
        for (name, asks, fine, f) in all {
            let well = Failing { at: 0, how: 0, asked: Default::default() };
            assert_eq!((f(&well), well.asked.get()), (None, *asks), "{name}");
            for at in 1..=*asks {
                for how in [0, 500, 200] {
                    let http = Failing { at, how, asked: Default::default() };
                    let said = f(&http);
                    assert_eq!(said.is_none(), fine.contains(&(at, how)), "{name}, request {at} answered {how}: {said:?}");
                    assert!(said.is_none_or(|s| how != 500 || s.contains("500")), "{name}, request {at}: its status is said");
                }
            }
        }
    }

    #[test]
    fn repositories_and_jobs_are_read_page_by_page() {
        let hook = "https://plane.acme.dev/gitea/webhook";
        let repo = |n: usize, but: serde_json::Value| { let mut r = serde_json::json!({ "full_name": format!("acme/app-{n}"), "permissions": { "admin": true } }); for (k, v) in but.as_object().unwrap() { r[k] = v.clone() } r };
        let http = Answers(|r: &Request| {
            let (path, query) = r.url.strip_prefix("https://git.acme.dev/api/v1").unwrap().split_once('?').unwrap();
            let page = |n: &str| query.contains(&format!("page={n}"));
            let none = serde_json::json!({});
            (200, match path {
                // One archived, one of someone else's, one with a path that is none, on a page of fifty; then one more.
                "/user/repos" if page("1") => (1..=50).map(|n| match n { 1 => repo(1, serde_json::json!({ "archived": true })), 2 => repo(2, serde_json::json!({ "permissions": { "admin": false } })), 3 => repo(3, serde_json::json!({ "full_name": "no path" })), _ => repo(n, none.clone()) }).collect(),
                "/user/repos" => serde_json::json!([repo(51, none)]),
                "/repos/acme/app-51/hooks" => serde_json::json!([{ "id": 1, "config": { "url": hook } }]),
                p if p.ends_with("/hooks") => serde_json::json!([{ "id": 1, "config": { "url": "https://elsewhere.dev" } }]),
                "/repos/acme/app/actions/jobs" => serde_json::json!({ "jobs": (0..if page("1") { 50 } else { 2 }).map(|n| serde_json::json!({ "id": n + 1, "run_id": 3, "status": "queued" })).collect::<Vec<_>>() }),
                _ => serde_json::Value::Null,
            })
        });
        let all = run(repos(&http, &at(), hook)).unwrap();
        assert!(all.len() == 48 && all[0].path == "acme/app-4" && all.iter().filter(|r| r.enabled).map(|r| r.path.as_str()).collect::<Vec<_>>() == ["acme/app-51"] && !all.iter().any(|r| r.unread), "{all:?}");
        assert_eq!(run(jobs(&http, &at(), "acme/app", Some("queued"), None)).unwrap().len(), 52);
        // A person who is an administrator of none; and a path that is none, of which nothing is asked.
        assert_eq!(run(repos(&Answers(|_: &Request| (200, serde_json::json!([]))), &at(), hook)), Ok(vec![]));
        assert!(run(set_repo(&http, &at(), "acme", hook, true)).unwrap_err().contains("owner/name"));
        assert_eq!(run(job(&Answers(|_: &Request| (200, serde_json::json!({}))), &at(), "acme/app", 7)).unwrap_err(), "Gitea gave no job");
    }

    #[test]
    fn how_a_runner_and_a_run_stand_is_read_as_gitea_says_it() {
        let busy = |status: u16, v: serde_json::Value| run(runner_busy(&Answers(move |_: &Request| (status, v.clone())), &at(), "acme/app", 9));
        assert_eq!((busy(200, serde_json::json!({ "busy": true })), busy(200, serde_json::json!({ "busy": false })), busy(404, serde_json::Value::Null)), (Ok(Some(true)), Ok(Some(false)), Ok(None)));
        // No registration token, which registers nothing.
        assert!(run(register(&Answers(|_: &Request| (200, serde_json::json!({ "token": "" }))), &at(), "acme/app", "n", "superci", "i")).unwrap_err().contains("no registration token"));
        // A tag has no newer run of its branch; of a branch's, the newer one that goes on, of the same workflow (and not
        // itself, should the list be a moment behind).
        let ended = |path: &str, status: &str| {
            let it = serde_json::json!({ "id": 3, "path": path, "status": status, "conclusion": "failure" });
            let runs = serde_json::json!({ "workflow_runs": [{ "id": 2, "path": path, "status": "in_progress" }, { "id": 3, "path": path, "status": "in_progress" }, { "id": 4, "path": "other.yml@refs/heads/main", "status": "in_progress" }, { "id": 5, "path": path, "status": "completed" }, { "id": 6, "path": path, "status": "queued" }] });
            run(run_ended(&Answers(move |r: &Request| (200, if r.url.contains("/runs/3") { it.clone() } else { runs.clone() })), &at(), "acme/app", 3))
        };
        assert_eq!(ended("ci.yml@refs/heads/main", "in_progress"), Ok((None, None)));
        assert_eq!(ended("ci.yml@refs/tags/v1", "completed"), Ok((Some("failure".into()), None)));
        assert_eq!(ended("ci.yml@refs/heads/main", "completed"), Ok((Some("failure".into()), Some(6))));
        // A run that is to be cancelled: its job over, another of its going on, this Gitea without that, done.
        let cancel = |status: &str, other: &str, answer: u16| {
            let list = serde_json::json!({ "jobs": [{ "id": 7, "run_id": 3, "status": status }, { "id": 8, "run_id": 3, "status": other }] });
            run(cancel_run_of(&Answers(move |r: &Request| if r.method == "GET" { (200, list.clone()) } else { (answer, serde_json::Value::Null) }), &at(), "acme/app", 3, 7))
        };
        assert_eq!([cancel("completed", "queued", 200), cancel("queued", "in_progress", 200), cancel("queued", "completed", 404), cancel("queued", "completed", 405), cancel("queued", "completed", 202)],
            [Ok(Cancelled::Over), Ok(Cancelled::Later), Ok(Cancelled::Never), Ok(Cancelled::Never), Ok(Cancelled::Done)]);
        for not in [500, 300] { assert!(cancel("queued", "waiting", not).unwrap_err().contains(&not.to_string())) }
        assert!(job_image("ubuntu24").ends_with("ubuntu-24.04") && job_image("ubuntu26").ends_with("ubuntu-26.04"));
    }

    /// Where a run's code comes from, which a queue's rules go by: what Gitea does not say for certain counts as a fork's.
    #[test]
    fn a_runs_facts_say_a_fork_whatever_is_not_surely_the_repositorys_own() {
        let http = Answers(|r: &Request| {
            let run = |event: &str, path: &str| (200, serde_json::json!({ "event": event, "path": path, "head_sha": "abc" }));
            match r.url.strip_prefix("https://git.acme.dev/api/v1/repos/acme/app/").unwrap() {
                "actions/runs/1" => run("push", "ci.yml@refs/heads/feature/x"), "actions/runs/2" => run("push", "ci.yml@refs/tags/v1"),
                "actions/runs/3" => run("pull_request", "ci.yml@refs/pull/5/head"), "actions/runs/4" => run("pull_request", "ci.yml@refs/pull/6/head"),
                "actions/runs/5" => run("pull_request_target", "ci.yml@refs/heads/main"), "actions/runs/6" => run("push", "ci.yml@refs/for/main"),
                "actions/runs/7" => run("pull_request", "ci.yml@refs/pull/7/head"), "actions/runs/8" => run("", "ci.yml@refs/heads/main"), "actions/runs/9" => run("push", "ci.yml"),
                "actions/runs/11" => run("pull_request", "ci.yml@refs/pull/8/head"), "actions/runs/12" => run("pull_request", "ci.yml@refs/pull/9/head"),
                "pulls/5" => (200, serde_json::json!({ "head": { "repo_id": 1, "ref": "fix" }, "base": { "repo_id": 1 } })),
                "pulls/6" => (200, serde_json::json!({ "head": { "repo_id": 2, "ref": "main" }, "base": { "repo_id": 1 } })),
                // (Its fork deleted since.)
                "pulls/7" => (200, serde_json::json!({ "head": { "repo_id": -1, "ref": "main" }, "base": { "repo_id": -1 } })),
                "pulls/8" => (200, serde_json::json!({ "head": { "repo_id": 0, "ref": "main" }, "base": { "repo_id": 0 } })),
                "pulls/9" => (200, serde_json::json!({ "head": { "ref": "main" }, "base": {} })),
                _ => (404, serde_json::Value::Null),
            }
        });
        let of = |run_id: u64| run(run_facts(&http, &at(), "acme/app", run_id)).map(|(f, tag)| (f.branch, f.fork, tag));
        assert_eq!(of(1), Ok(("feature/x".into(), false, false)));
        assert_eq!(of(2), Ok(("v1".into(), false, true)));
        assert_eq!(of(3), Ok(("fix".into(), false, false)));
        assert_eq!(of(4), Ok(("main".into(), true, false)));
        assert_eq!(of(5), Ok(("main".into(), true, false)));
        assert_eq!(of(6), Ok(("refs/for/main".into(), true, false)));
        for gone in [7, 11, 12] { assert_eq!(of(gone), Ok(("main".into(), true, false)), "{gone}") }
        assert!(of(8).is_err() && of(9).is_err() && of(10).is_err());
        assert_eq!(workflow_path("ci.yml", &[]), ".gitea/workflows/ci.yml");
        assert_eq!(workflow_path("ci.yml", &[".github/workflows/other.yml".into(), ".github/workflows/ci.yml".into()]), ".github/workflows/ci.yml");
    }

    /// A runner Gitea would give jobs without end is taken away again, and what registers others is never said back.
    #[test]
    fn a_runner_is_registered_for_one_job_or_not_at_all() {
        let asked = std::cell::RefCell::new(vec![]);
        let with = |status: u16, answer: serde_json::Value| {
            let http = Answers(|r: &Request| {
                asked.borrow_mut().push(format!("{} {}", r.method, r.url.trim_start_matches("https://git.acme.dev/api")));
                if r.url.ends_with("/registration-token") { (200, serde_json::json!({ "token": "the-registration-token" })) } else if r.method == "DELETE" { (204, serde_json::Value::Null) } else { (status, answer.clone()) }
            });
            run(register(&http, &at(), "acme/app", "superci-1", "superci", "image:1"))
        };
        let fine = serde_json::json!({ "runner": { "id": "9", "uuid": "u", "token": "own", "ephemeral": true } });
        let r = with(200, fine.clone()).unwrap();
        let file: serde_json::Value = serde_json::from_str(&r.file).unwrap();
        assert!(r.id == 9 && file["token"] == "own" && file["address"] == "https://git.acme.dev" && file["labels"][0] == "superci:docker://image:1" && !r.file.contains("the-registration-token"), "{r:?}");
        assert!(asked.borrow().iter().all(|a| !a.starts_with("DELETE")));
        for (k, to, why) in [("ephemeral", serde_json::json!(false), "for one job alone"), ("token", "".into(), "no token"), ("uuid", "".into(), "no token")] {
            asked.borrow_mut().clear();
            let mut v = fine.clone();
            v["runner"][k] = to;
            assert!(with(200, v).unwrap_err().contains(why));
            assert_eq!(asked.borrow().last().unwrap(), "DELETE /v1/repos/acme/app/actions/runners/9");
        }
        for none in [serde_json::json!({}), serde_json::json!({ "runner": { "id": "0", "uuid": "u", "token": "own", "ephemeral": true } })] { assert!(with(200, none).unwrap_err().contains("made no runner")) }
        let refused = with(403, serde_json::json!({ "message": "bad the-registration-token" })).unwrap_err();
        assert!(refused.contains("403") && !refused.contains("the-registration-token"), "{refused}");
    }

    /// What a machine runs: the runner's own file and program, and with a check, the gate before Docker, which then is all
    /// the runner knows of Docker. It fits into what AWS takes of a machine, with all that goes before the runner.
    #[test]
    fn a_machines_script_has_its_runner_and_with_rules_the_gate() {
        let file = format!(r#"{{"token":"{}"}}"#, "x".repeat(600));
        let plain = runner_script(&file, None, 360).unwrap();
        assert!(plain.starts_with(START) && plain.contains(&crate::crypto::b64(file.as_bytes())) && !plain.contains("gate.py"));
        let link = "https://plane.acme.dev/gitea/check?gt=7&t=abcdef0123456789";
        let gated = runner_script(&file, Some(link), 360).unwrap();
        let config = |docker: &str| crate::crypto::b64(format!("runner:\n  timeout: 360m\n  fetch_interval: 1s\ncontainer:\n  docker_host: unix://{docker}\n  docker_timeout: 2m\n").as_bytes());
        assert!(gated.contains(link) && gated.contains(&config("/run/superci-docker.sock")) && plain.contains(&config("/var/run/docker.sock")));
        for bad in ["http://plane.acme.dev/x", "https://plane.acme.dev/'x'", "https://plane.acme.dev/ x"] { assert!(runner_script(&file, Some(bad), 360).is_err(), "{bad}") }
        let work = crate::io::Work::Gitea { runner: file, check: Some(link.into()) };
        assert_eq!(work.json()["gitea"]["check"], link);
        let notice = "https://plane.acme.dev/interrupted?job=1&t=abcdef0123456789abcdef0123456789";
        let script = crate::aws::with_hello(crate::aws::runner_user_data_for(&work, 360, "linux", Some(notice)).unwrap(), "https://plane.acme.dev/hello?job=1&t=abcdef0123456789").unwrap();
        assert!(script.len() < 16_384, "{} bytes", script.len());
        // (What watches for the machine being taken back, and what says how its start went, before the runner.)
        let runner = script.find(START).unwrap();
        assert!(script.matches(START).count() == 1 && script.find(notice).unwrap() < runner && script.find("/hello?job=1").unwrap() < runner && script.contains("pkill -TERM -x gitea-runner"));
        // On a computer of one's own: nothing of GitHub's runner in it.
        let vm = crate::aws::vm_script(&work, 360).unwrap();
        assert!(vm.contains(START) && vm.contains("gate.py") && !vm.contains("run.sh"), "{vm}");
        assert!(crate::aws::runner_user_data_for(&work, 360, "windows", None).is_err());
    }
}
