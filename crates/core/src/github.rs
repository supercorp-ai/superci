//! The GitHub side of a control plane: the private App it creates for itself (manifest flow), App and installation tokens,
//! just-in-time runner registrations, and which `workflow_job` events are its own. Organizations get org-level runners
//! (the narrow `organization_self_hosted_runners` permission); personal accounts can only have repository-level
//! runners, which need `administration: write`.
use serde::{Deserialize, Serialize};

use crate::spec::Spec;
use crate::crypto::rs256_jwt;
use crate::io::{Http, Request, Result};

/// A runner registers before placement. Describe the machine that actually took the job
/// in GitHub's Set up job log, keeping the registration stable across fallbacks.
pub const SETUP_INFO: &str = include_str!("setup.sh");

/// Where GitHub is: github.com (no host), a GitHub Enterprise Server ("github.example.com"), or GitHub Enterprise
/// Cloud with data residency ("acme.ghe.com"). Its API: api.github.com, HOST/api/v3, or api.SUBDOMAIN.ghe.com.
pub fn api_base(host: Option<&str>) -> String {
    match host {
        None => "https://api.github.com".into(),
        Some(h) if h.ends_with(".ghe.com") => format!("https://api.{h}"),
        Some(h) => format!("https://{h}/api/v3"),
    }
}

/// Its pages (an App's settings, a job).
pub fn web_base(host: Option<&str>) -> String { format!("https://{}", host.unwrap_or("github.com")) }

/// Where an App is installed from: GitHub Enterprise Server keeps Apps' pages under /github-apps.
pub fn install_link(host: Option<&str>, slug: &str) -> String {
    let apps = match host { Some(h) if !h.ends_with(".ghe.com") => "github-apps", _ => "apps" };
    format!("{}/{apps}/{slug}/installations/new", web_base(host))
}

/// A GitHub host as typed ("https://GitHub.example.com/" too): its name alone, or none for github.com itself. An
/// error for what is not a host name.
pub fn host_of(typed: &str) -> Result<Option<String>> {
    let h = typed.trim().trim_start_matches("https://").trim_end_matches('/').to_ascii_lowercase();
    if h.is_empty() || h == "github.com" || h == "www.github.com" { return Ok(None) }
    let ok = h.len() <= 253 && h.contains('.') && !h.starts_with(['.', '-']) && !h.ends_with(['.', '-']) && !h.contains("..")
        && h.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    if ok { Ok(Some(h)) } else { Err(format!("{typed} is not a host name (like github.example.com)")) }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Owner {
    pub org: bool,
    pub login: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct App {
    pub id: u64,
    pub slug: String,
    /// Its private key. Empty where the runtime keeps it elsewhere (a key service that signs and never gives it out):
    /// what is asked as the App then goes to the runtime's `Http` with no authorization, which signs it.
    pub pem: String,
    pub webhook_secret: String,
    pub owner: String,
    pub owner_is_org: bool,
    /// Where its GitHub is, when not github.com (see `api_base`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl App {
    pub fn api(&self) -> String { api_base(self.host.as_deref()) }
}

pub fn valid_login(login: &str) -> bool {
    !login.is_empty() && login.len() <= 39 && login.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') && !login.starts_with('-')
}

/// The App a control plane asks GitHub to create: private, webhook to the control plane, only the permissions runners need.
/// The App's name starts with what the control plane is called (SuperCI, or its own name: AcmeCI acme …); the person
/// can change it on GitHub's page before it is made.
pub fn app_manifest(plane_url: &str, owner: &Owner, called: &str, label: &str) -> serde_json::Value {
    let name = app_name(called, &owner.login);
    let permissions = if owner.org {
        serde_json::json!({ "organization_self_hosted_runners": "write", "actions": "write", "metadata": "read" })
    } else {
        serde_json::json!({ "administration": "write", "actions": "write", "metadata": "read" })
    };
    serde_json::json!({
        "name": name,
        // The App's page links to SuperCI's site, so an owner reading the organization's Apps can see what it is.
        "url": "https://superci.dev",
        "description": format!("Runs GitHub Actions jobs labelled `{label}` on your own clouds (plane: {plane_url}). SuperCI, open source: superci.dev"),
        "hook_attributes": { "url": format!("{plane_url}/webhook"), "active": true },
        "redirect_url": format!("{plane_url}/github/callback"),
        "setup_url": format!("{plane_url}/github/installed"),
        "setup_on_update": true,
        "public": false,
        "default_permissions": permissions,
        "default_events": ["workflow_job"],
    })
}

/// What the App is called on GitHub: the CI's name and whose jobs it is for ("AcmeCI acme"). It is what owners read
/// in the organization's list of Apps, and what a job run again by SuperCI says ran it (`acmeci-acme[bot]`). Names
/// are unique across all of GitHub and 34 characters at most. This one can only be taken by an App of the same CI
/// for the same account (one from before, never deleted there): GitHub then says so on the page where the App is
/// created, and another name typed there does as well (the App is known here by its id).
pub fn app_name(called: &str, login: &str) -> String {
    // (`called` is the CI's name: SuperCI unless named.)
    let brand = called;
    // A long login is cut, with a mark of the whole of it (two organizations may begin alike).
    let login = if login.len() > 15 { format!("{}-{}", login.chars().take(10).collect::<String>(), &crate::crypto::sha256_hex(login.to_ascii_lowercase().as_bytes())[..4]) } else { login.to_string() };
    let brand: String = brand.chars().take(33usize.saturating_sub(login.chars().count())).collect();
    format!("{} {login}", brand.trim_end())
}

/// Where the manifest form is posted: the organization's or the user's own App settings.
pub fn manifest_target(host: Option<&str>, owner: &Owner, state: &str) -> String {
    let web = web_base(host);
    let base = if owner.org { format!("{web}/organizations/{}/settings/apps/new", owner.login) } else { format!("{web}/settings/apps/new") };
    format!("{base}?state={state}")
}

pub async fn gh(http: &dyn Http, api: &str, method: &str, path: &str, token: &str, body: Option<serde_json::Value>) -> Result<serde_json::Value> {
    gh_said(path, &gh_sent(http, api, method, path, token, body).await?)
}

/// What GitHub answered, as JSON (null: nothing).
fn gh_said(path: &str, r: &crate::io::Response) -> Result<serde_json::Value> {
    if r.status == 204 || r.body.is_empty() { return Ok(serde_json::Value::Null); }
    serde_json::from_slice(&r.body).map_err(|e| format!("GitHub {path}: {e}"))
}

/// GitHub asked, and its answer whole; a refusal is an error.
async fn gh_sent(http: &dyn Http, api: &str, method: &str, path: &str, token: &str, body: Option<serde_json::Value>) -> Result<crate::io::Response> {
    let r = gh_answer(http, api, method, path, token, body).await?;
    if r.status >= 300 { return Err(gh_refused(method, path, &r)) }
    Ok(r)
}

fn gh_refused(method: &str, path: &str, r: &crate::io::Response) -> String { format!("GitHub {method} {path}: {} {}", r.status, r.body_text().chars().take(300).collect::<String>()) }

/// GitHub asked, and its answer as it is, a refusal too.
async fn gh_answer(http: &dyn Http, api: &str, method: &str, path: &str, token: &str, body: Option<serde_json::Value>) -> Result<crate::io::Response> {
    let mut req = Request::new(method, &format!("{api}{path}"))
        .with_header("accept", "application/vnd.github+json")
        .with_header("user-agent", "superci-plane")
        .with_header("x-github-api-version", "2022-11-28");
    // (None: the App's own call, its key kept by the runtime, see `App::pem`.)
    if !token.is_empty() { req = req.with_header("authorization", &format!("Bearer {token}")); }
    if let Some(b) = body { req = req.with_header("content-type", "application/json").with_body(b.to_string()); }
    http.send(req).await
}

/// A call made with the App's own key (a JWT of it, good for minutes).
async fn as_app(http: &dyn Http, app: &App, method: &str, path: &str, now_ms: u64, body: Option<serde_json::Value>) -> Result<serde_json::Value> {
    let r = with_app_token(http, app, &app_token(app, now_ms)?, method, path, body).await?;
    if r.status >= 300 { return Err(gh_refused(method, path, &r)) }
    gh_said(path, &r)
}

/// What the App's own calls say that they are its: a JWT of its key, good for minutes (signing one is slow: many calls one
/// after the other share it); nothing where the runtime keeps the key.
pub fn app_token(app: &App, now_ms: u64) -> Result<String> { if app.pem.is_empty() { Ok(String::new()) } else { app_jwt(app, now_ms) } }

/// A call of the App's with that, and GitHub's answer as it is.
async fn with_app_token(http: &dyn Http, app: &App, token: &str, method: &str, path: &str, body: Option<serde_json::Value>) -> Result<crate::io::Response> {
    if !token.is_empty() { return gh_answer(http, &app.api(), method, path, token, body).await }
    // (Unsigned, it says which App it is: a control plane may have several at the same GitHub.)
    gh_answer(&Named(http, app.id), &app.api(), method, path, "", body).await
}

/// Requests of an App whose key the runtime keeps, each with the App's id for whoever signs it.
struct Named<'a>(&'a dyn Http, u64);

#[async_trait::async_trait(?Send)]
impl Http for Named<'_> {
    async fn send(&self, req: Request) -> Result<crate::io::Response> { self.0.send(req.with_header("x-superci-app", &self.1.to_string())).await }
}

pub fn app_jwt(app: &App, now_ms: u64) -> Result<String> {
    let iat = now_ms / 1000 - 60;
    rs256_jwt(&serde_json::json!({ "iat": iat, "exp": iat + 540, "iss": app.id.to_string() }), &app.pem)
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Installation {
    pub id: u64,
    pub account: String,
    /// The account's number at GitHub: its own for good, while a name that was given up is soon somebody else's.
    #[serde(default)]
    pub account_id: u64,
    pub selection: String,
    /// The permissions this installation was given (accepted): name to "read" or "write".
    #[serde(default)]
    pub permissions: serde_json::Value,
}

pub async fn installations(http: &dyn Http, app: &App, now_ms: u64) -> Result<Vec<Installation>> {
    let r = as_app(http, app, "GET", "/app/installations", now_ms, None).await?;
    Ok(r.as_array().map(|a| a.iter().map(|i| Installation {
        id: i["id"].as_u64().unwrap_or_default(),
        account: i["account"]["login"].as_str().unwrap_or_default().to_string(),
        account_id: i["account"]["id"].as_u64().unwrap_or_default(),
        selection: i["repository_selection"].as_str().unwrap_or_default().to_string(),
        permissions: i["permissions"].clone(),
    }).collect()).unwrap_or_default())
}

/// An organization's plan as GitHub names it ("free", "team", "enterprise"): told to an App with organization
/// administration (read); None when GitHub does not say.
pub async fn org_plan(http: &dyn Http, api: &str, token: &str, org: &str) -> Result<Option<String>> {
    Ok(gh(http, api, "GET", &format!("/orgs/{org}"), token, None).await?["plan"]["name"].as_str().map(str::to_string))
}

/// GitHub's own Actions minutes an organization's private repositories used in a month, as its included minutes
/// count them (a Linux minute one, Windows two, macOS ten; larger machines are never included and not counted; a
/// public repository's minutes are free and use none of them): from its billing usage by repository, which needs
/// organization administration (read). A repository not among its public ones (one deleted, too) counts.
pub async fn billing_minutes(http: &dyn Http, api: &str, token: &str, org: &str, year: i64, month: u32) -> Result<f64> {
    let public = public_repos(http, api, token, org).await?;
    let v = gh(http, api, "GET", &format!("/organizations/{org}/settings/billing/usage?year={year}&month={month}"), token, None).await?;
    Ok(v["usageItems"].as_array().into_iter().flatten().filter(|i| !public.iter().any(|p| i["repositoryName"].as_str().is_some_and(|r| r.eq_ignore_ascii_case(p)))).map(|i| {
        let factor = match i["sku"].as_str().unwrap_or_default() { "Actions Linux" => 1.0, "Actions Windows" => 2.0, "Actions macOS 3-core" => 10.0, _ => 0.0 };
        i["quantity"].as_f64().unwrap_or(0.0) * factor
    }).sum())
}

/// An organization's public repositories by name (without the owner).
async fn public_repos(http: &dyn Http, api: &str, token: &str, org: &str) -> Result<Vec<String>> {
    Ok(pages(http, api, token, &format!("/orgs/{org}/repos?type=public&per_page=100"), None).await?.iter().filter_map(|x| x["name"].as_str().map(str::to_string)).collect())
}

/// The Apps installed on an organization, by slug (a vendor's is how its machines take the organization's jobs), one
/// suspended there not among them (GitHub tells it nothing); beside one on chosen repositories only, the page they are
/// chosen on (which they are, GitHub tells nobody else): needs organization administration (read).
pub async fn org_apps(http: &dyn Http, api: &str, token: &str, org: &str) -> Result<Vec<(String, Option<String>)>> {
    let v = gh(http, api, "GET", &format!("/orgs/{org}/installations?per_page=100"), token, None).await?;
    let chosen_at = |i: &serde_json::Value| i["html_url"].as_str().filter(|_| i["repository_selection"] == "selected").map(str::to_string);
    Ok(v["installations"].as_array().into_iter().flatten().filter(|i| i["suspended_at"].is_null()).map(|i| (i["app_slug"].as_str().unwrap_or_default().to_string(), chosen_at(i))).collect())
}

/// A workflow started by hand (`workflow_dispatch`) on a branch, with its inputs: needs Actions (write).
pub async fn dispatch(http: &dyn Http, api: &str, token: &str, repo: &str, workflow: &str, branch: &str, inputs: serde_json::Value) -> Result<Option<u64>> {
    let reply = gh(http, api, "POST", &format!("/repos/{repo}/actions/workflows/{workflow}/dispatches"), token,
        Some(serde_json::json!({ "ref": branch, "inputs": inputs, "return_run_details": true }))).await?;
    // Older GitHub installations can still return 204.
    Ok(reply["workflow_run_id"].as_u64())
}

/// A slow queue or an unavailable API is not evidence that the carrier is finished.
pub async fn carrier_finished(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> bool {
    gh(http, api, "GET", &format!("/repos/{repo}/actions/runs/{run_id}"), token, None).await.is_ok_and(|r| r["status"] == "completed")
}

/// The repositories an installation can see: name, GitHub's id, and whether private (ten pages at most: a thousand).
pub async fn installation_repos(http: &dyn Http, api: &str, token: &str) -> Result<Vec<(String, u64, bool)>> {
    Ok(pages(http, api, token, "/installation/repositories?per_page=100", Some("repositories")).await?.iter().map(|x| (x["full_name"].as_str().unwrap_or_default().to_string(), x["id"].as_u64().unwrap_or_default(), x["private"] == true)).collect())
}

/// Every item of a list GitHub gives a hundred a page (in `field`, or the answer itself; ten pages at most: a thousand).
pub async fn pages(http: &dyn Http, api: &str, token: &str, path: &str, field: Option<&str>) -> Result<Vec<serde_json::Value>> {
    let (mut out, mut page) = (vec![], 0);
    loop {
        page += 1;
        let r = gh(http, api, "GET", &format!("{path}&page={page}"), token, None).await?;
        let items = field.map_or(&r, |f| &r[f]).as_array().cloned().unwrap_or_default();
        let got = items.len();
        out.extend(items);
        if got < 100 || page == 10 { return Ok(out) }
    }
}

/// An Actions variable deleted (`scope`: `repos/OWNER/NAME`); one already gone is no error.
pub async fn delete_variable(http: &dyn Http, api: &str, token: &str, scope: &str, name: &str) -> Result<()> {
    match gh(http, api, "DELETE", &format!("/{scope}/actions/variables/{name}"), token, None).await {
        Err(e) if e.contains(": 404 ") => Ok(()),
        r => r.map(|_| ()),
    }
}

/// The App as GitHub has it now: what it asks for, and its name and address (`slug`), which its owner can change on
/// GitHub at any time.
pub async fn app_now(http: &dyn Http, app: &App, now_ms: u64) -> Result<serde_json::Value> {
    as_app(http, app, "GET", "/app", now_ms, None).await
}

pub async fn installation_token(http: &dyn Http, app: &App, installation_id: u64, now_ms: u64) -> Result<String> {
    let r = as_app(http, app, "POST", &format!("/app/installations/{installation_id}/access_tokens"), now_ms, Some(serde_json::json!({}))).await?;
    r["token"].as_str().map(str::to_string).ok_or_else(|| "installation token missing".into())
}

/// A job's log, whole, as GitHub keeps it once the job has ended. GitHub answers with where it is (a link good for a
/// minute, to be fetched without the token); a client that follows by itself arrives with the log.
/// Where GitHub keeps a job's whole log: a link of its own, good for a minute or so (any size, nothing through here).
pub async fn job_log_link(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<String> {
    logs_link(http, &format!("{api}/repos/{repo}/actions/jobs/{job_id}/logs"), token).await
}

/// Where GitHub keeps the logs of a run's attempt (all of them: the latest), as a zip with a folder for each job and a
/// file for each step in it, named by the step's number and name: how steps run side by side are told apart.
pub async fn run_logs_link(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64, attempt: Option<u32>) -> Result<String> {
    let at = attempt.map(|n| format!("/attempts/{n}")).unwrap_or_default();
    logs_link(http, &format!("{api}/repos/{repo}/actions/runs/{run_id}{at}/logs"), token).await
}

async fn logs_link(http: &dyn Http, url: &str, token: &str) -> Result<String> {
    let ask = Request::new("GET", url)
        .with_header("accept", "application/vnd.github+json").with_header("user-agent", "superci-plane").with_header("x-github-api-version", "2022-11-28")
        .with_header("authorization", &format!("Bearer {token}")).without_following();
    let r = http.send(ask).await?;
    match r.status {
        301 | 302 | 303 | 307 | 308 => r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.clone()).ok_or("GitHub did not say where the log is".into()),
        404 => Err("GitHub has no log for it yet (a job's log is kept once it has ended), or no longer".into()),
        s => Err(format!("GitHub would not give its log: {s}")),
    }
}

pub async fn job_log(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<Vec<u8>> {
    let ask = Request::new("GET", &format!("{api}/repos/{repo}/actions/jobs/{job_id}/logs"))
        .with_header("accept", "application/vnd.github+json").with_header("user-agent", "superci-plane").with_header("x-github-api-version", "2022-11-28")
        .with_header("authorization", &format!("Bearer {token}")).without_following();
    let mut r = http.send(ask).await?;
    if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
        let at = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.clone()).ok_or("GitHub did not say where the log is")?;
        r = http.send(Request::new("GET", &at).with_header("user-agent", "superci-plane")).await?;
    }
    match r.status {
        200 => Ok(r.body),
        404 => Err("GitHub has no log for it yet (a job's log is kept once it has ended), or no longer".into()),
        s => Err(format!("GitHub would not give its log: {s} {}", r.body_text().chars().take(200).collect::<String>())),
    }
}

/// Whether an organization's default runner group (where SuperCI registers its runners) lets public repositories'
/// jobs reach them: GitHub's default for an organization is not. Needs self-hosted runners (read).
pub async fn default_group_public(http: &dyn Http, api: &str, token: &str, org: &str) -> Result<bool> {
    Ok(gh(http, api, "GET", &format!("/orgs/{org}/actions/runner-groups/1"), token, None).await?["allows_public_repositories"] == true)
}

/// An organization's default runner group as a repository of its may use it: none when the group does not include the
/// repository (GitHub then gives the repository's jobs to none of the runners in it). Needs self-hosted runners (read).
pub async fn default_group_of(http: &dyn Http, api: &str, token: &str, org: &str, repo: &str) -> Result<Option<serde_json::Value>> {
    let name = repo.rsplit('/').next().unwrap_or(repo);
    let r = gh(http, api, "GET", &format!("/orgs/{org}/actions/runner-groups?visible_to_repository={name}&per_page=100"), token, None).await?;
    Ok(r["runner_groups"].as_array().ok_or("GitHub did not list its runner groups")?.iter().find(|g| g["id"] == 1).cloned())
}

/// GitHub's page of an organization's default runner group: the repositories it includes, and whether public ones may use it.
pub fn default_group_page(org: &str) -> String { format!("https://github.com/organizations/{org}/settings/actions/runner-groups/1") }

/// The same, at an App's own GitHub (GitHub Enterprise Server's too).
pub fn default_group_page_of(app: &App) -> String { default_group_page(&app.owner).replacen("https://github.com", &web_base(app.host.as_deref()), 1) }

/// Why no runner gets the jobs of a repository the default runner group leaves out.
pub fn left_out_said(org: &str) -> String { format!("the Default runner group of {org} does not include this repository") }

/// A just-in-time runner for exactly one job: org-level for organizations (runner group 1 is the default group),
/// repository level for personal accounts. `work_folder`: where it checks out code (/home/runner/work, as on GitHub's
/// hosted runners).
pub async fn jit_config(http: &dyn Http, api: &str, token: &str, owner: &Owner, repo: &str, name: &str, labels: &[&str], work_folder: &str) -> Result<(String, u64)> {
    let path = if owner.org { format!("/orgs/{}/actions/runners/generate-jitconfig", owner.login) } else { format!("/repos/{repo}/actions/runners/generate-jitconfig") };
    let r = gh(http, api, "POST", &path, token, Some(serde_json::json!({ "name": name, "runner_group_id": 1, "labels": labels, "work_folder": work_folder }))).await?;
    Ok((r["encoded_jit_config"].as_str().ok_or("no runner config")?.to_string(), r["runner"]["id"].as_u64().unwrap_or_default()))
}

/// How many pages of deliveries one look reads at most: the newest five thousand.
const DELIVERY_PAGES: usize = 50;

/// An event GitHub could not hand to the control plane, as its last delivery was: that one's id (it is asked for again
/// by it), the event's own (each delivery of it has the same), and when that was.
#[derive(Debug, Clone, PartialEq)]
pub struct Undelivered { pub id: u64, pub guid: String, pub at_ms: u64 }

/// Whether what GitHub got for an answer says that the control plane never had the event. GitHub writes 502 where nothing
/// answers at the address, 504 where no answer comes in ten seconds; a host answers with its own errors (5xx, 408 as
/// Modal while its containers get no requests, 429 as AWS past the account's functions at once), a proxy with 404 while
/// nothing is behind it, a firewall with 403. A control plane refuses an event itself with 400 or 401, and no other.
fn not_let_in(status: u64) -> bool { matches!(status, 0 | 402..) }

/// The events of jobs GitHub could not hand to the control plane since a time (it restarted, its host let nothing in,
/// its address led nowhere), each as its last delivery was, the oldest first; and, where there are any, when GitHub last
/// handed it one. GitHub keeps deliveries three days. It is asked for the failed ones alone: a look that finds none costs
/// one call, however many events came. A GitHub Enterprise Server that cannot be asked so says 422, and is asked for all.
pub async fn undelivered(http: &dyn Http, app: &App, token: &str, since_ms: u64) -> Result<(Vec<Undelivered>, Option<u64>)> {
    let at = |d: &serde_json::Value| d["delivered_at"].as_str().and_then(crate::aws::parse_iso_ms).unwrap_or(0);
    let handed = |page: &[serde_json::Value]| page.iter().find(|d| matches!(d["status_code"].as_u64(), Some(200..=299))).map(at);
    let (mut all, mut cursor, mut only) = (vec![], String::new(), "&status=failure");
    for _ in 0..DELIVERY_PAGES {
        let path = format!("/app/hook/deliveries?per_page=100{only}{cursor}");
        let r = with_app_token(http, app, token, "GET", &path, None).await?;
        if r.status == 422 && !only.is_empty() { only = ""; continue }
        if r.status >= 300 { return Err(gh_refused("GET", &path, &r)) }
        let page = gh_said(&path, &r)?.as_array().cloned().unwrap_or_default();
        let older = page.last().is_none_or(|d| at(d) < since_ms);
        all.extend(page);
        match next_cursor(r.header("link")).filter(|_| !older) { Some(next) => cursor = format!("&cursor={next}"), None => break }
    }
    // (The newest first, so the first of an event here is its last delivery.)
    let mut seen = std::collections::HashSet::new();
    let mut failed: Vec<Undelivered> = all.iter().filter(|d| d["event"] == "workflow_job" && at(d) >= since_ms).filter(|d| seen.insert(d["guid"].as_str()))
        .filter(|d| not_let_in(d["status_code"].as_u64().unwrap_or(0))).filter_map(|d| Some(Undelivered { id: d["id"].as_u64()?, guid: d["guid"].as_str()?.into(), at_ms: at(d) })).collect();
    failed.reverse();
    if failed.is_empty() || only.is_empty() { return Ok((failed, handed(&all))) }
    // (GitHub lists a redirect among those that went well, and follows none.)
    let path = "/app/hook/deliveries?per_page=10&status=success";
    let r = with_app_token(http, app, token, "GET", path, None).await?;
    if r.status >= 300 { return Err(gh_refused("GET", path, &r)) }
    Ok((failed, handed(gh_said(path, &r)?.as_array().map(Vec::as_slice).unwrap_or_default())))
}

/// The next page's cursor, from an answer's `Link` header (docs.github.com/rest/apps/webhooks#list-deliveries-for-an-app-webhook).
fn next_cursor(link: Option<&str>) -> Option<&str> {
    link?.split(',').find(|l| l.contains("rel=\"next\""))?.split("cursor=").nth(1)?.split(['&', '>']).next()
}

/// A repository's jobs that wait for a runner, as GitHub lists them now (not as it told of them): each job as its
/// event would have carried it, and whether the repository is private. `started_too`: also the waiting jobs of runs
/// of which another job has started.
pub async fn waiting_jobs(http: &dyn Http, api: &str, token: &str, repo: &str, started_too: bool) -> Result<Vec<(serde_json::Value, bool)>> {
    let mut out = waiting_in(http, api, token, repo, "queued").await?;
    if started_too { out.extend(waiting_in(http, api, token, repo, "in_progress").await?) }
    Ok(out)
}

/// The jobs that wait for a runner in a repository's runs of a status.
async fn waiting_in(http: &dyn Http, api: &str, token: &str, repo: &str, status: &str) -> Result<Vec<(serde_json::Value, bool)>> {
    let mut out = vec![];
    let runs = gh(http, api, "GET", &format!("/repos/{repo}/actions/runs?status={status}&per_page=10"), token, None).await?;
    for run in runs["workflow_runs"].as_array().into_iter().flatten() {
        let Some(id) = run["id"].as_u64() else { continue };
        let jobs = gh(http, api, "GET", &format!("/repos/{repo}/actions/runs/{id}/jobs?per_page=50"), token, None).await?;
        out.extend(jobs["jobs"].as_array().into_iter().flatten().filter(|j| j["status"] == "queued").map(|job| (job.clone(), run["repository"]["private"] == true)));
    }
    Ok(out)
}

/// What GitHub says of the events it sent this App lately (the newest hundred): for each, what it was, when, where
/// it answered from (the status), and whether it was a second sending. With `id`: one of them whole, with the address
/// it was sent to and what was answered.
pub async fn deliveries(http: &dyn Http, app: &App, id: Option<u64>, now_ms: u64) -> Result<serde_json::Value> {
    match id {
        Some(id) => {
            let d = as_app(http, app, "GET", &format!("/app/hook/deliveries/{id}"), now_ms, None).await?;
            let job = &d["request"]["payload"]["workflow_job"];
            Ok(serde_json::json!({ "id": d["id"], "event": d["event"], "action": d["action"], "delivered_at": d["delivered_at"], "status": d["status"], "status_code": d["status_code"], "redelivery": d["redelivery"], "duration": d["duration"],
                "url": d["url"], "job": job["id"], "job_name": job["name"], "labels": job["labels"], "answer": d["response"]["payload"].as_str().map(|p| p.chars().take(600).collect::<String>()) }))
        }
        None => {
            let list = as_app(http, app, "GET", "/app/hook/deliveries?per_page=100", now_ms, None).await?;
            Ok(serde_json::Value::Array(list.as_array().into_iter().flatten().map(|d| serde_json::json!({ "id": d["id"], "event": d["event"], "action": d["action"], "delivered_at": d["delivered_at"], "status": d["status"], "status_code": d["status_code"], "redelivery": d["redelivery"], "duration": d["duration"] })).collect()))
        }
    }
}

/// Points the App's webhook at a control plane (moving to another one keeps the App and its installations).
pub async fn set_webhook_url(http: &dyn Http, app: &App, url: &str, now_ms: u64) -> Result<()> {
    as_app(http, app, "PATCH", "/app/hook/config", now_ms, Some(serde_json::json!({ "url": url, "content_type": "json" }))).await.map(|_| ())
}

/// Removes the App from an account it is installed on (stopping SuperCI: its jobs no longer come).
pub async fn delete_installation(http: &dyn Http, app: &App, installation_id: u64, now_ms: u64) -> Result<()> {
    as_app(http, app, "DELETE", &format!("/app/installations/{installation_id}"), now_ms, None).await.map(|_| ())
}

/// Asks GitHub to hand over an event once more. An error: it did not take that just now (no answer, an error of its own,
/// too many requests, which it also says with 403). One it no longer has (404), or will not send, is none: asked again,
/// it would say the same.
pub async fn redeliver(http: &dyn Http, app: &App, token: &str, delivery_id: u64) -> Result<()> {
    let path = format!("/app/hook/deliveries/{delivery_id}/attempts");
    let r = with_app_token(http, app, token, "POST", &path, None).await?;
    if matches!(r.status, 403 | 408 | 429 | 500..) { return Err(gh_refused("POST", &path, &r)) }
    Ok(())
}

/// A workflow run's status at GitHub ("queued", "in_progress", "completed"), its conclusion once completed
/// ("success", "failure", …), and a newer run of its workflow on its branch, for another commit (a newer push), that
/// is still going (queued or in progress), if one is.
pub async fn run_status(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> Result<(String, Option<String>, Option<u64>)> {
    let v = gh(http, api, "GET", &format!("/repos/{repo}/actions/runs/{run_id}"), token, None).await?;
    let status = v["status"].as_str().map(str::to_string).ok_or("no run status")?;
    let conclusion = v["conclusion"].as_str().map(str::to_string);
    let branch = v["head_branch"].as_str().unwrap_or_default();
    let newer = if branch.is_empty() { None } else {
        let query = format!("branch={}&event={}&per_page=50", url::form_urlencoded::byte_serialize(branch.as_bytes()).collect::<String>(), v["event"].as_str().unwrap_or_default());
        let runs = gh(http, api, "GET", &format!("/repos/{repo}/actions/runs?{query}"), token, None).await?;
        runs["workflow_runs"].as_array().into_iter().flatten()
            .find(|r| r["workflow_id"] == v["workflow_id"] && r["head_branch"] == v["head_branch"] && r["head_sha"] != v["head_sha"] && r["id"].as_u64().is_some_and(|id| id > run_id) && r["status"] != "completed")
            .and_then(|r| r["id"].as_u64())
    };
    Ok((status, conclusion, newer))
}

/// A workflow run's number in its repository (what GitHub shows as #N; a job's event does not carry it).
pub async fn run_number(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> Result<u64> {
    let v = gh(http, api, "GET", &format!("/repos/{repo}/actions/runs/{run_id}"), token, None).await?;
    v["run_number"].as_u64().ok_or_else(|| "no run number".to_string())
}

/// A repository's workflow files on its default branch, as GitHub lists them: each one's path and name, the ones
/// turned on (`active`) in `.github/workflows/` alone (GitHub's own, such as Dependabot's, are no file of its). Needs
/// Actions: read.
pub async fn workflows(http: &dyn Http, api: &str, token: &str, repo: &str) -> Result<Vec<(String, String)>> {
    let v = gh(http, api, "GET", &format!("/repos/{repo}/actions/workflows?per_page=100"), token, None).await?;
    let Some(all) = v["workflows"].as_array() else { return Err("no workflows listed".into()) };
    Ok(all.iter().filter(|w| w["state"] == "active").filter_map(|w| Some((w["path"].as_str()?.to_string(), w["name"].as_str()?.to_string())))
        .filter(|(path, _)| path.starts_with(".github/workflows/")).collect())
}

/// Runs one job of a finished run again (and the jobs that depend on it), as a new attempt. Needs Actions: write;
/// GitHub refuses while the run is still going.
pub async fn rerun_job(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<()> {
    gh(http, api, "POST", &format!("/repos/{repo}/actions/jobs/{job_id}/rerun"), token, Some(serde_json::json!({}))).await.map(|_| ())
}

/// A workflow run cancelled, as its Cancel button does (its jobs' runners are told to stop; those not started end).
pub async fn cancel_run(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> Result<()> {
    gh(http, api, "POST", &format!("/repos/{repo}/actions/runs/{run_id}/cancel"), token, Some(serde_json::json!({}))).await.map(|_| ())
}

/// Runs a finished run's failed jobs again (and the jobs that depend on them), as one new attempt: for a run with
/// several jobs to run again (GitHub takes one request per attempt).
pub async fn rerun_failed_jobs(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> Result<()> {
    gh(http, api, "POST", &format!("/repos/{repo}/actions/runs/{run_id}/rerun-failed-jobs"), token, Some(serde_json::json!({}))).await.map(|_| ())
}

/// Runs every job of a finished run again, as one new attempt: a route job among them routes anew.
pub async fn rerun_run(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> Result<()> {
    gh(http, api, "POST", &format!("/repos/{repo}/actions/runs/{run_id}/rerun"), token, Some(serde_json::json!({}))).await.map(|_| ())
}

/// A job's status at GitHub ("queued", "in_progress", "completed", …).
/// A repository as GitHub gives it (its id, its default branch, …).
pub async fn repository(http: &dyn Http, api: &str, token: &str, repo: &str) -> Result<serde_json::Value> {
    if repo.split('/').count() != 2 || !repo.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b)) { return Err("not a repository".into()) }
    gh(http, api, "GET", &format!("/repos/{repo}"), token, None).await
}

/// A repository by GitHub's id of it.
pub async fn repository_by_id(http: &dyn Http, api: &str, token: &str, id: &str) -> Result<serde_json::Value> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return Err("not a repository id".into()) }
    gh(http, api, "GET", &format!("/repositories/{id}"), token, None).await
}

/// A job's steps as GitHub has them now: each one's name, status ("queued", "in_progress", "completed"), conclusion,
/// and when it began and ended.
pub async fn job_steps(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<Vec<serde_json::Value>> {
    let v = job_json(http, api, token, repo, job_id).await?;
    Ok(v["steps"].as_array().cloned().unwrap_or_default().into_iter().map(|s| serde_json::json!({ "name": s["name"], "status": s["status"], "conclusion": s["conclusion"], "number": s["number"],
        "started_at": s["started_at"], "completed_at": s["completed_at"] })).collect())
}

/// A job as GitHub has it now, all it says.
pub async fn job_json(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<serde_json::Value> {
    gh(http, api, "GET", &format!("/repos/{repo}/actions/jobs/{job_id}"), token, None).await
}

pub async fn job_status(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<String> {
    job_state(http, api, token, repo, job_id).await.map(|(status, _)| status)
}

/// Whether GitHub holds a job back from every runner, though it has not ended: "waiting" (an environment's protection
/// rules, such as required reviewers or a wait timer), "pending" or "requested". It is "queued" once they let it go.
pub fn held(status: &str) -> bool { matches!(status, "waiting" | "pending" | "requested") }

/// A job's status ("queued", "in_progress", "completed", or one `held` names) and the runner it began on, if it has
/// begun.
pub async fn job_state(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<(String, Option<String>)> {
    let v = job(http, api, token, repo, job_id).await?;
    let status = v["status"].as_str().ok_or("no job status")?.to_string();
    Ok((status, v["runner_name"].as_str().filter(|n| !n.is_empty()).map(str::to_string)))
}

/// A job as GitHub has it now, as its events carry it.
pub async fn job(http: &dyn Http, api: &str, token: &str, repo: &str, job_id: u64) -> Result<serde_json::Value> {
    gh(http, api, "GET", &format!("/repos/{repo}/actions/jobs/{job_id}"), token, None).await
}

/// Whether a runner is running a job now. One GitHub no longer knows (it removes a just-in-time runner once its job
/// has ended) is not.
pub async fn runner_busy(http: &dyn Http, api: &str, token: &str, owner: &Owner, repo: &str, runner_id: u64) -> Result<bool> {
    runner_state(http, api, token, owner, repo, runner_id).await.map(|s| s.is_some_and(|(_, busy)| busy))
}

/// A runner as GitHub has it: whether it is online (its machine up and asking for work), and whether it is running a
/// job. None: GitHub no longer knows it.
pub async fn runner_state(http: &dyn Http, api: &str, token: &str, owner: &Owner, repo: &str, runner_id: u64) -> Result<Option<(bool, bool)>> {
    let path = if owner.org { format!("/orgs/{}/actions/runners/{runner_id}", owner.login) } else { format!("/repos/{repo}/actions/runners/{runner_id}") };
    match gh(http, api, "GET", &path, token, None).await {
        Ok(v) => Ok(Some((v["status"] == "online", v["busy"].as_bool().unwrap_or(false)))),
        Err(e) if e.contains(": 404 ") => Ok(None),
        Err(e) => Err(e),
    }
}

pub async fn delete_runner(http: &dyn Http, api: &str, token: &str, owner: &Owner, repo: &str, runner_id: u64) -> Result<()> {
    let path = if owner.org { format!("/orgs/{}/actions/runners/{runner_id}", owner.login) } else { format!("/repos/{repo}/actions/runners/{runner_id}") };
    gh(http, api, "DELETE", &path, token, None).await.map(|_| ())
}

#[derive(Debug, Clone, PartialEq)]
pub struct JobEvent {
    pub action: String,
    pub job_id: u64,
    pub run_id: u64,
    /// Which attempt of its run it is in (1, then 2 when the run or a job of it is run again).
    pub attempt: u32,
    /// When GitHub made the job (ms), as it says: how long it took to tell of it is seen by this.
    pub created_ms: Option<u64>,
    /// When it began (ms), as GitHub says once it has: a job's start when its own event of beginning comes after its
    /// end (GitHub sends its events in no set order), or not at all.
    pub started_ms: Option<u64>,
    pub repo: String,
    pub installation_id: u64,
    pub runner_name: Option<String>,
    /// How it ended ("success", "failure", "cancelled"), once it has.
    pub conclusion: Option<String>,
    /// The job's name and its workflow's, as the workflow file names them.
    pub name: String,
    pub workflow: String,
    /// The job's own label (`superci` or `superci/cpu=8-…`, as written): its runner registers under it.
    pub label: String,
    /// The machine that label asks for, or why it is not understood.
    pub spec: std::result::Result<Spec, String>,
    /// A public repository (or GitHub did not say it is private): anyone can open a pull request that runs code.
    pub public: bool,
    /// GitHub's id of its repository, the branch it runs for, and the repository's default branch (for the cache).
    pub repo_id: Option<u64>,
    pub branch: Option<String>,
    pub default_branch: Option<String>,
}

/// A `workflow_job` event this control plane should act on: in a repository of the App's owner, labelled with the control
/// plane's label or a machine of it (`superci/cpu=8/arch=arm64`; see spec.rs), plus only GitHub's own self-hosted, system and
/// architecture labels, which a job may also list.
pub fn our_job(payload: &serde_json::Value, base: &str, owner_login: &str) -> Option<JobEvent> { our_job_among(payload, &[base.to_string()], owner_login) }

/// The same, for a control plane that answers to several labels (its own, and ones it keeps answering to).
pub fn our_job_among(payload: &serde_json::Value, bases: &[String], owner_login: &str) -> Option<JobEvent> {
    let job = payload.get("workflow_job")?;
    let repo = payload["repository"]["full_name"].as_str()?;
    let installation_id = payload["installation"]["id"].as_u64()?;
    if !repo.split('/').next().unwrap_or_default().eq_ignore_ascii_case(owner_login) { return None; }
    let labels: Vec<&str> = job["labels"].as_array()?.iter().filter_map(|l| l.as_str()).collect();
    let mut ours = labels.iter().filter_map(|l| Spec::parse_among(l, bases).map(|s| (l.to_string(), s)));
    let (label, spec) = ours.next()?;
    if ours.next().is_some() { return None; }
    let github_own = ["self-hosted", "linux", "macos", "x64", "arm64"];
    if !labels.iter().all(|l| l.eq_ignore_ascii_case(&label) || github_own.contains(&l.to_ascii_lowercase().as_str())) { return None; }
    Some(JobEvent {
        action: payload["action"].as_str()?.to_string(),
        job_id: job["id"].as_u64()?,
        run_id: job["run_id"].as_u64().unwrap_or_default(),
        attempt: job["run_attempt"].as_u64().unwrap_or_default() as u32,
        created_ms: job["created_at"].as_str().and_then(crate::aws::parse_iso_ms),
        started_ms: job["started_at"].as_str().and_then(crate::aws::parse_iso_ms),
        repo: repo.to_string(),
        installation_id,
        // (Empty for a job no runner took, as GitHub says of one cancelled while it was queued: none, not one with no
        // name, or its cancelling is not known to a start under way, and its machine comes up for nobody.)
        runner_name: job["runner_name"].as_str().filter(|n| !n.is_empty()).map(str::to_string),
        conclusion: job["conclusion"].as_str().map(str::to_string),
        name: job["name"].as_str().unwrap_or_default().to_string(),
        workflow: job["workflow_name"].as_str().unwrap_or_default().to_string(),
        label,
        spec,
        public: payload["repository"]["private"] != true,
        repo_id: payload["repository"]["id"].as_u64(),
        branch: job["head_branch"].as_str().map(str::to_string),
        default_branch: payload["repository"]["default_branch"].as_str().map(str::to_string),
    })
}

/// Whether a workflow run's code may come from outside the repository: a pull request from a fork, or a
/// `pull_request_target` run (started by a pull request, with the repository's secrets). Asked of GitHub (Actions: read).
pub async fn run_from_outside(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> Result<Option<String>> {
    let f = run_facts(http, api, token, repo, run_id).await?;
    if f.fork { return Ok(Some("a pull request from a fork".into())) }
    if f.event == "pull_request_target" { return Ok(Some("a pull_request_target run".into())) }
    Ok(None)
}

/// What GitHub says of a run, as a queue's rules read it (`workflow_job` events say none of it): what started it, the
/// branch or tag it is of (a merge queue's: its temporary branch), its commit, its workflow's file, and whether it came
/// from a fork.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunFacts { pub event: String, pub branch: String, pub sha: String, pub path: String, pub fork: bool }

/// A run's facts, from GitHub's own record of it.
pub async fn run_facts(http: &dyn Http, api: &str, token: &str, repo: &str, run_id: u64) -> Result<RunFacts> {
    let r = gh(http, api, "GET", &format!("/repos/{repo}/actions/runs/{run_id}"), token, None).await?;
    let (base, head) = (r["repository"]["id"].as_u64(), r["head_repository"]["id"].as_u64());
    if base.is_none() { return Err("GitHub did not say where the run came from".into()) }
    let s = |k: &str| r[k].as_str().unwrap_or_default().to_string();
    Ok(RunFacts { event: s("event"), branch: s("head_branch"), sha: s("head_sha"), path: s("path"), fork: head != base })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_for_org_and_user() {
        let org = app_manifest("https://h.example.workers.dev", &Owner { org: true, login: "acme-corp".into() }, "SuperCI", "superci");
        assert_eq!(org["default_permissions"], serde_json::json!({ "organization_self_hosted_runners": "write", "actions": "write", "metadata": "read" }));
        assert_eq!(org["hook_attributes"]["url"], "https://h.example.workers.dev/webhook");
        assert_eq!(org["public"], false);
        // Its page says what it is: SuperCI's site, and the control plane it reports to.
        assert_eq!(org["url"], "https://superci.dev");
        assert_eq!(org["description"], "Runs GitHub Actions jobs labelled `superci` on your own clouds (plane: https://h.example.workers.dev). SuperCI, open source: superci.dev");
        // Named after the CI and whose jobs it is for, with nothing else: what owners read among their Apps.
        assert_eq!(org["name"], "SuperCI acme-corp");
        let user = app_manifest("https://h", &Owner { org: false, login: "a-very-long-user-name-that-goes-on-and-on".into() }, "Acme CI", "acme");
        assert_eq!(user["default_permissions"]["administration"], "write");
        // A long login is cut with a mark of the whole of it; the name is 34 characters at most, whatever the CI is called.
        assert_eq!(user["name"], format!("Acme CI a-very-lon-{}", &crate::crypto::sha256_hex(b"a-very-long-user-name-that-goes-on-and-on")[..4]));
        assert_eq!(app_name("A CI With A Very Long Name", "a-very-long-user-name-that-goes-on-and-on").chars().count(), 34);
        assert_eq!((app_name("SuperCI", "acme").as_str(), app_name("Acme CI", "acme").as_str()), ("SuperCI acme", "Acme CI acme"));
        assert_eq!(manifest_target(None, &Owner { org: true, login: "o".into() }, "s1"), "https://github.com/organizations/o/settings/apps/new?state=s1");
        assert_eq!(manifest_target(None, &Owner { org: false, login: "u".into() }, "s1"), "https://github.com/settings/apps/new?state=s1");
    }

    #[test]
    fn github_elsewhere_has_its_own_addresses() {
        // A GitHub Enterprise Server: its API under /api/v3, its Apps' pages under /github-apps.
        let ghes = Some("github.example.com");
        assert_eq!((api_base(ghes), web_base(ghes)), ("https://github.example.com/api/v3".to_string(), "https://github.example.com".to_string()));
        assert_eq!(install_link(ghes, "superci-acme"), "https://github.example.com/github-apps/superci-acme/installations/new");
        assert_eq!(manifest_target(ghes, &Owner { org: true, login: "o".into() }, "s1"), "https://github.example.com/organizations/o/settings/apps/new?state=s1");
        // GitHub Enterprise Cloud with data residency: api.SUBDOMAIN.ghe.com, pages as on github.com.
        let ghe = Some("acme.ghe.com");
        assert_eq!((api_base(ghe), install_link(ghe, "a")), ("https://api.acme.ghe.com".to_string(), "https://acme.ghe.com/apps/a/installations/new".to_string()));
        assert_eq!((api_base(None), install_link(None, "a")), ("https://api.github.com".to_string(), "https://github.com/apps/a/installations/new".to_string()));
        // As typed.
        assert_eq!(host_of(" https://GitHub.Example.com/ ").unwrap(), Some("github.example.com".to_string()));
        assert_eq!((host_of("").unwrap(), host_of("github.com").unwrap(), host_of("https://github.com/").unwrap()), (None, None, None));
        for bad in ["localhost", "github.example.com/path", "a b.com", "exa$mple.com", "-x.com", "x..com", "user@host.com"] { assert!(host_of(bad).is_err(), "{bad}") }
    }

    #[test]
    fn which_jobs_are_ours() {
        let event = |labels: serde_json::Value, repo: &str| serde_json::json!({ "action": "queued", "workflow_job": { "id": 7, "run_id": 3, "labels": labels, "runner_name": null }, "repository": { "full_name": repo }, "installation": { "id": 42 } });
        let ours = our_job(&event(serde_json::json!(["superci"]), "Acme/app"), "superci", "acme").unwrap();
        assert_eq!((ours.job_id, ours.installation_id, ours.repo.as_str(), ours.runner_name), (7, 42, "Acme/app", None));
        // A runner's name as GitHub gives it: empty for a job no runner took.
        let on = |runner: &str| { let mut e = event(serde_json::json!(["superci"]), "acme/app"); e["workflow_job"]["runner_name"] = runner.into(); our_job(&e, "superci", "acme").unwrap().runner_name };
        assert_eq!((on(""), on("superci-1-7").as_deref()), (None, Some("superci-1-7")));
        assert!(our_job(&event(serde_json::json!(["self-hosted", "SuperCI"]), "acme/app"), "superci", "acme").is_some());
        assert!(our_job(&event(serde_json::json!(["ubuntu-latest"]), "acme/app"), "superci", "acme").is_none());
        assert!(our_job(&event(serde_json::json!(["superci", "gpu"]), "acme/app"), "superci", "acme").is_none());
        let sized = our_job(&event(serde_json::json!(["self-hosted", "SuperCI/cpu=8/arch=arm64"]), "acme/app"), "superci", "acme").unwrap();
        assert_eq!(sized.label, "SuperCI/cpu=8/arch=arm64");
        assert_eq!(sized.spec.as_ref().unwrap().cpu, Some(8));
        assert!(our_job(&event(serde_json::json!(["superci/cores=8"]), "acme/app"), "superci", "acme").unwrap().spec.is_err());
        assert!(our_job(&event(serde_json::json!(["superci-8"]), "acme/app"), "superci", "acme").is_none(), "another label that begins alike is not this one");
        assert!(our_job(&event(serde_json::json!(["superci", "superci/cpu=8"]), "acme/app"), "superci", "acme").is_none());
        assert!(our_job(&event(serde_json::json!(["superci"]), "other/app"), "superci", "acme").is_none());
        assert!(valid_login("acme-corp") && !valid_login("-x") && !valid_login("a b") && !valid_login(""));
    }

    /// GitHub as a test has it answer each request: an answer, or a connection that failed.
    struct Answers(fn(&Request) -> Result<crate::io::Response>);
    #[async_trait::async_trait(?Send)]
    impl Http for Answers {
        async fn send(&self, r: Request) -> Result<crate::io::Response> { (self.0)(&r) }
    }
    fn answer(status: u16, body: serde_json::Value) -> Result<crate::io::Response> { Ok(crate::io::Response::new(status, "application/json", body.to_string())) }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }
    const API: &str = "https://api.github.com";

    #[test]
    fn only_a_later_run_can_supersede_the_current_one() {
        assert_eq!(app_name("SuperCI", "abcdefghijklmno"), "SuperCI abcdefghijklmno");
        let github = Answers(|r| {
            if r.url.ends_with("/runs/3") {
                answer(200, serde_json::json!({"status":"in_progress","workflow_id":2,"head_branch":"main","head_sha":"abc","event":"push"}))
            } else {
                answer(200, serde_json::json!({"workflow_runs":[
                    {"id":3,"workflow_id":2,"head_branch":"main","head_sha":"def","status":"queued"},
                    {"id":4,"workflow_id":2,"head_branch":"main","head_sha":"ghi","status":"queued"}]}))
            }
        });
        assert_eq!(run(run_status(&github, API, "t", "acme/app", 3)).unwrap().2, Some(4));
    }

    #[test]
    fn what_github_answers_amiss_is_said_as_that() {
        use rsa::pkcs1::EncodeRsaPrivateKey;
        let app = |pem: String| App { id: 1, slug: "a".into(), pem, webhook_secret: "s".into(), owner: "acme".into(), owner_is_org: true, host: None };
        // An App whose key is none signs nothing; an answer that is no JSON; a token that is not in it.
        assert!(run(installations(&Answers(|_| answer(200, serde_json::json!([]))), &app("not a key".into()), 1_790_000_000_000)).is_err());
        assert!(run(deliveries(&Answers(|_| answer(200, serde_json::json!([]))), &app("not a key".into()), Some(6), 1_790_000_000_000)).is_err());
        assert!(run(deliveries(&Answers(|_| answer(200, serde_json::json!([]))), &app("not a key".into()), None, 1_790_000_000_000)).is_err());
        assert_eq!(run(run_status(&Answers(|_| answer(200, serde_json::json!({}))), API, "t", "acme/app", 3)).unwrap_err(), "no run status");
        let key = rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 1024).unwrap().to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).unwrap().to_string();
        let real = app(key);
        assert!(run(installations(&Answers(|_| Ok(crate::io::Response::new(200, "application/json", "not json"))), &real, 1_790_000_000_000)).unwrap_err().starts_with("GitHub /app/installations: "));
        assert_eq!(run(installation_token(&Answers(|_| answer(201, serde_json::json!({}))), &real, 42, 1_790_000_000_000)).unwrap_err(), "installation token missing");
        // Deliveries without their ids are passed over.
        let failed = |http: &dyn Http, since: u64| run(undelivered(http, &real, "jwt", since));
        let of = |id: u64| Undelivered { id, guid: format!("g-{id}"), at_ms: 1_789_948_800_000 };
        assert_eq!(failed(&Answers(|r| answer(200, if r.url.ends_with("=success") { serde_json::json!([{ "status_code": 302, "delivered_at": "2026-09-21T00:00:02Z" }, { "status_code": 202, "delivered_at": "2026-09-21T00:00:01Z" }]) } else {
            serde_json::json!([{ "guid": "g-4", "event": "workflow_job", "status_code": 502, "delivered_at": "2026-09-21T00:00:00Z" }, { "id": 5, "event": "workflow_job", "status_code": 502, "delivered_at": "2026-09-21T00:00:00Z" },
                { "id": 6, "guid": "g-6", "event": "workflow_job", "status_code": 502, "delivered_at": "2026-09-21T00:00:00Z" }]) })), 0).unwrap(), (vec![of(6)], Some(1_789_948_801_000)));
        // A page that ends at the very moment that is asked for: the next may have more of it, and is read.
        let two = Answers(|r| if r.url.contains("cursor=v1_6") { answer(200, serde_json::json!([{ "id": 5, "guid": "g-5", "event": "workflow_job", "status_code": 502, "delivered_at": "2026-09-21T00:00:00Z" }])) } else {
            answer(200, serde_json::json!([{ "id": 6, "guid": "g-6", "event": "workflow_job", "status_code": 502, "delivered_at": "2026-09-21T00:00:00Z" }])).map(|a| a.with_header("link", "<https://api.github.com/app/hook/deliveries?per_page=100&cursor=v1_6>; rel=\"next\"")) });
        let all = failed(&two, 1_789_948_800_000).unwrap().0;
        assert_eq!(all.iter().map(|u| u.id).collect::<Vec<_>>(), [5, 6]);
        assert!(app_token(&app("not a key".into()), 1_790_000_000_000).is_err() && app_token(&app(String::new()), 1_790_000_000_000) == Ok(String::new()));
        assert!(failed(&Answers(|_| answer(502, serde_json::json!({ "message": "Server Error" }))), 0).unwrap_err().contains("502"));
        // (A server that takes neither question is asked once each way, and what it said is said.)
        static ASKED: std::sync::Mutex<Vec<bool>> = std::sync::Mutex::new(vec![]);
        let neither = Answers(|r| { ASKED.lock().unwrap().push(r.url.contains("status=failure")); answer(422, serde_json::json!({ "message": "Invalid request." })) });
        assert!(failed(&neither, 0).unwrap_err().contains("422"));
        assert_eq!(*ASKED.lock().unwrap(), [true, false]);
        assert!(failed(&Answers(|_| Ok(crate::io::Response::new(200, "application/json", "not json"))), 0).unwrap_err().starts_with("GitHub /app/hook/deliveries?per_page=100&status=failure: "));
        // Whether others came, not said: not known, as where GitHub answers nothing at all.
        for amiss in [Answers(|r| if r.url.ends_with("=success") { answer(500, serde_json::json!({})) } else { answer(200, serde_json::json!([{ "id": 6, "guid": "g-6", "event": "workflow_job", "status_code": 502, "delivered_at": "2026-09-21T00:00:00Z" }])) }),
            Answers(|r| if r.url.ends_with("=success") { Ok(crate::io::Response::new(200, "application/json", "not json")) } else { answer(200, serde_json::json!([{ "id": 6, "guid": "g-6", "event": "workflow_job", "status_code": 502, "delivered_at": "2026-09-21T00:00:00Z" }])) })] {
            assert!(failed(&amiss, 0).unwrap_err().contains("per_page=10&status=success"));
        }
        // An answer with nothing in it is nothing, whichever way GitHub says that it did what was asked.
        for (status, body) in [(204, ""), (202, ""), (204, "\n")] {
            assert_eq!(gh_said("/x", &crate::io::Response::new(status, "application/json", body)), Ok(serde_json::Value::Null), "{status}");
        }
        // Many events at once: page after page until one is from before the time asked about, fifty at most; the oldest
        // first, each event once, as its last delivery was. What the control plane refused itself is not among them.
        let many = Answers(|r| {
            if r.url.ends_with("=success") { return answer(200, serde_json::json!([])) }
            let n: u64 = r.url.split("cursor=v1_").nth(1).map_or(0, |c| c.parse().unwrap());
            let d = |id: u64, guid: u64, status: u64, at_s: u64| serde_json::json!({ "id": id, "guid": format!("g-{guid}"), "event": "workflow_job", "status_code": status, "delivered_at": crate::aws::amz_iso((1_790_000_000 - at_s) * 1000) });
            let mut said = answer(200, serde_json::json!([d(n * 10 + 1, n * 10 + 1, 408, n * 60), d(n * 10 + 2, n * 10 + 2, 401, n * 60), d(n * 10 + 3, n * 10 + 3, 400, n * 60), d(n * 10 + 4, 1, 502, n * 60 + 59)]))?;
            said.headers.push(("link".into(), format!("<https://api.github.com/x?per_page=100&status=failure&cursor=v1_9&x=1>; rel=\"prev\", <https://api.github.com/x?per_page=100&status=failure&cursor=v1_{}>; rel=\"next\"", n + 1)));
            Ok(said)
        });
        let ids = |since_s: u64| failed(&many, (1_790_000_000 - since_s) * 1000).unwrap().0.into_iter().map(|u| u.id).collect::<Vec<_>>();
        assert_eq!((ids(58), ids(59), ids(119)), (vec![1], vec![1], vec![11, 1]));
        assert_eq!(ids(1_000_000), (0..50).rev().map(|n| n * 10 + 1).collect::<Vec<_>>());
        assert_eq!([0, 200, 202, 302, 400, 401, 402, 403, 404, 408, 429, 500, 502, 504, 530].map(not_let_in), [true, false, false, false, false, false, true, true, true, true, true, true, true, true, true]);
        assert_eq!([None, Some("<https://a/x?cursor=v1_1>; rel=\"prev\""), Some("<https://a/x?page=2>; rel=\"next\""), Some("<https://a/x?cursor=v1_2>; rel=\"next\"")].map(next_cursor), [None, None, None, Some("v1_2")]);
        // What GitHub says of its deliveries, one and all; the App's webhook moved, an installation removed, a
        // delivery sent again.
        let deliveries_said = Answers(|r| answer(200, if r.url.ends_with("/deliveries/6") { serde_json::json!({ "id": 6, "request": { "payload": { "workflow_job": { "id": 7 } } } }) } else { serde_json::json!([{ "id": 6 }]) }));
        assert_eq!(run(deliveries(&deliveries_said, &real, Some(6), 1_790_000_000_000)).unwrap()["job"], 7);
        assert_eq!(run(deliveries(&deliveries_said, &real, None, 1_790_000_000_000)).unwrap()[0]["id"], 6);
        let fine = Answers(|_| answer(200, serde_json::json!({})));
        run(set_webhook_url(&fine, &real, "https://p/webhook", 1_790_000_000_000)).unwrap();
        run(delete_installation(&fine, &real, 42, 1_790_000_000_000)).unwrap();
        run(redeliver(&fine, &real, "jwt", 6)).unwrap();
        // A job's log: not reached, none yet, refused, or moved without saying where.
        let gone = |r: fn(&Request) -> Result<crate::io::Response>| run(job_log(&Answers(r), API, "t", "acme/app", 7));
        assert!(gone(|_| Err("connection reset".into())).is_err());
        assert!(gone(|_| answer(404, serde_json::json!({}))).unwrap_err().contains("no log for it yet"));
        assert!(gone(|_| Ok(crate::io::Response::new(302, "text/plain", ""))).unwrap_err().contains("did not say where"));
        let link = |r: fn(&Request) -> Result<crate::io::Response>| run(job_log_link(&Answers(r), API, "t", "acme/app", 7));
        assert!(link(|_| answer(404, serde_json::json!({}))).unwrap_err().contains("no log for it yet"));
        assert_eq!(link(|_| answer(500, serde_json::json!({}))).unwrap_err(), "GitHub would not give its log: 500");
        assert!(link(|_| Ok(crate::io::Response::new(302, "text/plain", ""))).unwrap_err().contains("did not say where"));
        // A runner made with no configuration; a job with no status.
        assert_eq!(run(jit_config(&Answers(|_| answer(201, serde_json::json!({}))), API, "t", &Owner { org: true, login: "acme".into() }, "acme/app", "r", &["superci"], "/w")).unwrap_err(), "no runner config");
        assert_eq!(run(job_state(&Answers(|_| answer(200, serde_json::json!({}))), API, "t", "acme/app", 7)).unwrap_err(), "no job status");
    }

    #[test]
    fn a_repositorys_waiting_jobs_and_public_repositories_are_read_page_after_page() {
        // A run listed without its id; a run with no job waiting.
        let waiting = run(waiting_jobs(&Answers(|r| if r.url.contains("/runs?") { answer(200, serde_json::json!({ "workflow_runs": [{ "name": "no id" }, { "id": 9 }] })) } else { answer(200, serde_json::json!({ "jobs": [{ "id": 1, "status": "in_progress" }] })) }), API, "t", "acme/app", true)).unwrap();
        assert!(waiting.is_empty());
        assert!(run(waiting_jobs(&Answers(|_| answer(200, serde_json::json!({ "workflow_runs": [] }))), API, "t", "acme/app", false)).unwrap().is_empty());
        // A thousand repositories at most, a hundred a page; fewer, the last page.
        let full = run(installation_repos(&Answers(|_| answer(200, serde_json::json!({ "repositories": vec![serde_json::json!({ "full_name": "acme/x", "private": false }); 100] }))), API, "t")).unwrap();
        assert_eq!(full.len(), 1000);
        assert_eq!(run(installation_repos(&Answers(|_| answer(200, serde_json::json!({ "repositories": [{ "full_name": "acme/x", "private": false, "id": 1 }, { "full_name": "acme/y", "private": true, "id": 2 }] }))), API, "t")).unwrap(), [("acme/x".to_string(), 1, false), ("acme/y".to_string(), 2, true)]);
    }

    #[test]
    fn an_event_missing_what_a_job_has_is_none_of_ours() {
        let full = serde_json::json!({ "action": "queued", "workflow_job": { "id": 7, "labels": ["superci"] }, "repository": { "full_name": "acme/app" }, "installation": { "id": 42 } });
        assert!(our_job(&full, "superci", "acme").is_some());
        for (at, field) in [(None, "workflow_job"), (Some("repository"), "full_name"), (None, "installation"), (Some("workflow_job"), "labels"), (None, "action"), (Some("workflow_job"), "id")] {
            let mut e = full.clone();
            match at { Some(a) => { e[a].as_object_mut().unwrap().remove(field); } None => { e.as_object_mut().unwrap().remove(field); } }
            assert!(our_job(&e, "superci", "acme").is_none(), "{at:?} {field}");
        }
    }
}
