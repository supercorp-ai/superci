//! The last release's control plane and this one, run side by side through the same jobs on every row, with the same
//! clouds answering (stand-ins that record what each is asked). Each scenario is a CI: its order (AWS spot and
//! on-demand, Cloudflare, Modal sandboxes and Functions, a runner service passed over, several rows, none set), own
//! computers joining and asking for work, route jobs placing a run's jobs at runner services, settings written a change
//! at a time. Compared, step by step:
//! - what each sends out: AWS's launch (its fields, and the script a machine boots with), the Cloudflare and Modal
//!   launchers' bodies, the work a computer is given, what a route job tells GitHub, every other call;
//! - what each answers: webhooks, settings written, computers' asks, then `/health`, `/status`, `/jobs`, `/runs`,
//!   `/hosts` and each job's page;
//! - what each keeps: its store after the jobs;
//! - what each reads of what the other kept: this one on the last release's store (an update), the last release on
//!   this one's (a rollback, or a newer CLI beside a control plane not yet updated);
//! - what Modal is asked to make for each job by both versions' Modal programs (Python, run against a stand-in for
//!   Modal), each on what its own control plane sends and on what the other's sends (one updated before the other);
//! - what jobs start in: Cloudflare's container start and its Docker; programs between SuperCI and the clouds changed
//!   since the last release's tag.
//!
//! In what is sent out, a value added, gone or changed differs (what it goes to may be older); in an answer or a record,
//! one gone or changed (what reads it reads what it knows). A difference fails unless `intended.json` lists it (`was`,
//! `now`, `why`, and `users`: how an existing user is moved, see tests/intended.rs), by its key or a pattern of keys
//! (`*`). A value long enough to be a script is listed by its fingerprint (`sha256:` and twelve hex digits), and the
//! failure shows the lines that differ. Values made at random (ids, codes, keys, tokens) and each version's number are
//! the same in both; prices and estimates are not compared (they may be fixed freely).

use serde_json::{json, Value};
use std::collections::BTreeMap;

const PLANE_ID: &str = "abc123def456";
const PLANE_URL: &str = "https://plane.acme.workers.dev";
const KEY: &str = "dashboard-session-key-1";
/// The moment both are asked at (fixed: some answers follow the date).
const NOW_MS: u64 = 1_797_638_400_000; // 2026-12-19

/// A request as both make it (`Request` is each version's own type).
#[derive(Clone, Debug)]
struct Asked { method: &'static str, path: String, headers: Vec<(String, String)>, body: String }

/// One CI's setup: what its settings say, and the jobs sent to it, each queued, taken by its runner, and ended.
struct Scenario { name: &'static str, settings: Value, labels: Vec<&'static str>, computers: bool, writes: Vec<Value> }

/// The rows and the labels each is tried with: every kind of machine a job may be given.
fn scenarios() -> Vec<Scenario> {
    let launchers = json!([{ "cloud": "cloudflare", "url": "https://runners.acme.workers.dev" }, { "cloud": "modal", "url": "https://acme--superci-runners.modal.run" }]);
    let order = |rows: &[&str]| json!({ "version": 1, "routing": { "order": rows.iter().map(|r| json!({ "cloud": r })).collect::<Vec<_>>() }, "launchers": launchers });
    let sizes = vec!["superci", "superci/cpu=2", "superci/cpu=4", "superci/cpu=8/ram=32", "superci/cpu=16", "superci/cpu=1/ram=8", "superci/arch=arm64", "superci/arch=arm64/cpu=8",
        "superci/disk=100", "superci/spot=false", "superci/image=ubuntu24", "superci/nested-virt=true", "superci/scratch=ramdisk", "superci/gpu=t4", "superci/family=m7g/cpu=4"];
    vec![
        Scenario { name: "aws", settings: order(&["aws"]), labels: sizes.clone(), computers: false, writes: vec![] },
        Scenario { name: "aws-on-demand", settings: order(&["aws-on-demand"]), labels: sizes.clone(), computers: false, writes: vec![] },
        Scenario { name: "cloudflare", settings: order(&["cloudflare"]), labels: sizes.clone(), computers: false, writes: vec![] },
        Scenario { name: "modal", settings: order(&["modal"]), labels: sizes.clone(), computers: false, writes: vec![] },
        Scenario { name: "modal-functions", settings: order(&["modal-functions"]), labels: sizes.clone(), computers: false, writes: vec![] },
        // (A runner service in the order, for jobs not routed: passed over, said why.)
        Scenario { name: "github passed over", settings: { let mut o = order(&["github"]); o["routing"]["public_repos"] = json!(["acme/app"]); o }, labels: sizes.clone(), computers: false, writes: vec![] },
        Scenario { name: "order", settings: order(&["cloudflare", "modal", "aws"]), labels: sizes.clone(), computers: false, writes: vec![] },
        // (Route jobs, `uses: …/route.yml`: each job they list placed by the order, runner services first; for a
        // private repository and a public one, which GitHub's own runners take free.)
        Scenario { name: "route", settings: order(&["blacksmith", "github", "cloudflare", "aws"]), labels: vec!["superci/route"], computers: false, writes: vec![] },
        Scenario { name: "route public", settings: { let mut o = order(&["github", "blacksmith", "cloudflare", "aws"]); o["routing"]["public_repos"] = json!(["acme/app"]); o }, labels: vec!["superci/route"], computers: false, writes: vec![] },
        // (Settings written as the dashboard and the CLI write them, a change at a time, then jobs under them.)
        Scenario { name: "settings written", settings: Value::Null, labels: vec!["superci", "superci/cpu=4", "superci/queue=release", "superci/cpu=8/queue=release", "superci/gpu=t4"], computers: false, writes: vec![
            json!([{ "op": "set", "path": ["launchers"], "value": launchers }]),
            json!([{ "op": "set", "path": ["routing", "order"], "value": [{ "cloud": "cloudflare" }, { "cloud": "modal" }, { "cloud": "aws" }, { "cloud": "aws-on-demand" }] }]),
            json!([{ "op": "set", "path": ["routing", "order", "aws", "max_jobs"], "value": 4 }, { "op": "set", "path": ["routing", "order", "cloudflare", "monthly_usd"], "value": 50 }]),
            json!([{ "op": "set", "path": ["routing", "order", "modal", "off"], "value": true, "from": null }]),
            json!([{ "op": "arrange", "path": ["routing", "order"], "keys": ["aws", "cloudflare", "modal", "aws-on-demand"] }]),
            json!([{ "op": "add", "path": ["routing", "public_repos"], "value": "acme/site" }]),
            json!([{ "op": "set", "path": ["queues"], "value": [{ "name": "standard", "order": ["aws", "cloudflare"] }, { "name": "release", "order": ["aws-on-demand"], "max_minutes": 60 }] }]),
            json!([{ "op": "set", "path": ["accounts"], "value": [{ "name": "computers", "provider": "machine" }] }, { "op": "set", "path": ["runners"], "value": [{ "name": "linux", "account": "computers" }] }]),
            // (Refused, as each says why: a change over one made meanwhile, and settings SuperCI does not take.)
            json!([{ "op": "set", "path": ["routing", "order", "aws", "max_jobs"], "value": 9, "from": 3 }]),
            json!([{ "op": "set", "path": ["routing", "order"], "value": "not a list" }]),
        ] },
        // (A CI that never set its order: what it was given at first.)
        Scenario { name: "no settings", settings: Value::Null, labels: vec!["superci", "superci/cpu=4"], computers: false, writes: vec![] },
        // (Own computers, each runner's: a Linux one and a Mac that takes macOS and x64 jobs, joined, asking for work.)
        Scenario { name: "computers", settings: json!({ "version": 1, "routing": { "order": [{ "cloud": "linux" }, { "cloud": "mac" }, { "cloud": "cloudflare", "off": true }] }, "launchers": launchers,
            "records": { "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "linux", "account": "computers" }, { "name": "mac", "account": "computers" }] } }),
            labels: [sizes.clone(), vec!["superci/os=macos", "superci/os=macos/cpu=4", "superci/arch=x64", "superci/arch=arm64/nested-virt=true"]].concat(), computers: true, writes: vec![] },
    ]
}

fn webhook(action: &str, job: u64, label: &str, runner: Option<&str>, private: bool) -> Asked {
    let body = json!({ "action": action, "workflow_job": { "id": job, "run_id": 3, "labels": [label], "runner_name": runner, "workflow_name": "CI", "name": "test" },
        "repository": { "full_name": "acme/app", "private": private }, "installation": { "id": 42 } }).to_string();
    let sig = format!("sha256={}", superci_core::crypto::hex(&superci_core::crypto::hmac_sha256(b"whsec", body.as_bytes())));
    Asked { method: "POST", path: "/webhook".into(), headers: vec![("x-github-event".into(), "workflow_job".into()), ("x-hub-signature-256".into(), sig)], body }
}

fn post(path: &str, key: Option<&str>, body: Value) -> Asked {
    Asked { method: "POST", path: path.into(), headers: key.map(|k| vec![("authorization".into(), format!("Bearer {k}"))]).unwrap_or_default(), body: body.to_string() }
}

/// Computer `n` (of `os` and `arch`) joining the CI's runner of its own (`linux`, `mac`), as superci-host and a person
/// approving it do.
fn join(n: usize, os: &str, arch: &str) -> Vec<Asked> {
    vec![post("/hosts/join", None, json!({ "name": format!("box-{n}"), "os": os, "arch": arch, "cpus": 16, "memory_mb": 65536, "version": "0.25.3" })),
        post("/hosts/approve", Some(KEY), json!({ "code": "{code}", "runner": if os == "macos" { "mac" } else { "linux" } })),
        post("/hosts/join/poll", None, json!({ "code": "{code}", "device": "{device}" }))]
}

/// Computer `n` asking for work, as superci-host does: its room, and what it runs.
fn hello(n: usize, running: &[&str]) -> Asked {
    let room = if n == 1 { json!({ "jobs": 4, "cpus": 16, "memory_mb": 65536, "job_cpus": 8, "job_memory_mb": 32768, "job_disk_gb": 100, "nested_virt": true, "images": ["ubuntu26", "ubuntu24"], "free_disk_gb": 400 }) }
        else { json!({ "jobs": 4, "cpus": 16, "memory_mb": 65536, "job_cpus": 8, "job_memory_mb": 32768, "job_disk_gb": 100, "macos_jobs": 2, "x64": true, "grows": true, "images": ["ubuntu26"] }) };
    post("/hosts/hello", Some(&format!("{{key{n}}}")), json!({ "version": "0.25.3", "room": room, "running": running, "stored": {}, "making": {}, "peaks": {} }))
}

fn get(path: &str) -> Asked { Asked { method: "GET", path: path.into(), headers: vec![("authorization".into(), format!("Bearer {KEY}"))], body: String::new() } }

/// What the clouds answer, the same for both: GitHub, AWS, the launchers. Anything else: 404, recorded all the same.
fn answer(method: &str, url: &str, body: &str, launches: usize) -> (u16, &'static str, String) {
    let j = |v: Value| (201, "application/json", v.to_string());
    let x = |s: &str| (200, "text/xml", s.to_string());
    // (A route job's runner, as GitHub has one: its registration, the latest runner, the job handed over, then the
    // rest of its exchange as Test's route had it.)
    let path = url.split('?').next().unwrap_or(url);
    if path.ends_with("/generate-jitconfig") && body.contains("/route") { return j(json!({ "encoded_jit_config": route_jit(), "runner": { "id": 77 } })) }
    if path == "https://api.github.com/repos/actions/runner/releases/latest" { return (200, "application/json", json!({ "tag_name": "v2.339.0" }).to_string()) }
    if path.ends_with("/acquirejob") {
        // (The job handed over with nothing of its run: the route goes by GitHub's event.)
        let mut m: Value = route_recorded("POST", "https://run-actions-3-azure-eastus.actions.githubusercontent.com/156/acquirejob").map(|r| serde_json::from_str(&r.2).unwrap()).unwrap_or_default();
        m["contextData"] = json!({ "inputs": route_inputs() });
        return (200, "application/json", m.to_string())
    }
    if let Some(r) = route_recorded(method, path) { return r }
    // (An organization on GitHub's Free plan, with Blacksmith's App, nothing billed this month.)
    if path == "https://api.github.com/orgs/acme" { return (200, "application/json", json!({ "login": "acme", "plan": { "name": "free" } }).to_string()) }
    if path == "https://api.github.com/orgs/acme/installations" { return (200, "application/json", json!({ "total_count": 1, "installations": [{ "id": 1, "app_slug": "blacksmith-sh" }] }).to_string()) }
    if path.contains("/settings/billing/usage") { return (200, "application/json", json!({ "usageItems": [] }).to_string()) }
    if path == "https://api.github.com/orgs/acme/repos" { return (200, "application/json", "[]".into()) }
    if method == "DELETE" && path.contains("/actions/runners/") { return (204, "application/json", String::new()) }
    if url.ends_with("/app/installations") { return (200, "application/json", json!([{ "id": 42, "account": { "login": "acme" }, "repository_selection": "all" }]).to_string()) }
    if url.ends_with("/app/installations/42/access_tokens") { return j(json!({ "token": "ghs_test" })) }
    if url.ends_with("/actions/runners/generate-jitconfig") { return j(json!({ "encoded_jit_config": "JITCONFIG", "runner": { "id": 100 + launches } })) }
    if url.contains("/actions/runs/3") && method == "GET" { return (200, "application/json", json!({ "event": "push", "repository": { "id": 1 }, "head_repository": { "id": 1 }, "status": "queued" }).to_string()) }
    if url.contains("/actions/jobs/") && method == "GET" { return (200, "application/json", json!({ "status": "queued", "labels": ["superci"] }).to_string()) }
    if url.ends_with("/launch") {
        let function = serde_json::from_str::<Value>(body).ok().is_some_and(|b| b["function"] == true);
        return j(if url.contains("modal") { json!({ "id": if function { "fc-1" } else { "sb-1" }, "kind": if function { "function" } else { "sandbox" } }) } else { json!({ "id": "container-1", "kind": "standard-2" }) })
    }
    if url.ends_with("/stop") { return j(json!({ "stopped": true })) }
    if url.starts_with("https://api.pricing.") { return (400, "application/x-amz-json-1.1", json!({ "__type": "AccessDeniedException", "message": "not authorized" }).to_string()) }
    if url.starts_with("https://ec2.") {
        if body.contains("Action=DescribeImages") { return x("<imagesSet><item><imageId>ami-new</imageId><creationDate>2026-12-01T00:00:00.000Z</creationDate></item></imagesSet>") }
        if body.contains("Action=RunInstances") { return x("<RunInstancesResponse><instancesSet><item><instanceId>i-0abc</instanceId><placement><availabilityZone>us-east-1b</availabilityZone></placement></item></instancesSet></RunInstancesResponse>") }
        if body.contains("Action=TerminateInstances") { return x("<TerminateInstancesResponse/>") }
        if body.contains("Action=DescribeSpotPriceHistory") { return x("<spotPriceHistorySet><item><spotPrice>0.0650</spotPrice><timestamp>2026-12-01T00:00:00.000Z</timestamp></item></spotPriceHistorySet>") }
        if body.contains("Action=DescribeVpcs") { return x("<DescribeVpcsResponse><vpcSet/></DescribeVpcsResponse>") }
    }
    (404, "text/plain", format!("unexpected {method} {url}"))
}

/// The jobs a route job lists (its `jobs` input): one for each label it routes.
const ROUTED: &[&str] = &["superci", "superci/cpu=2", "superci/cpu=4", "superci/cpu=8", "superci/cpu=16", "superci/arch=arm64", "superci/cpu=4/arch=arm64", "superci/os=windows",
    "superci/os=macos", "superci/gpu=t4", "superci/disk=100", "superci/spot=false", "superci/nested-virt=true", "superci/cpu=6"];

/// The route's inputs as GitHub hands them over: its `jobs` list, and its `label` (as defaulted).
fn route_inputs() -> Value {
    let jobs: Vec<String> = ROUTED.iter().enumerate().map(|(i, l)| format!("job{i}: {l}")).collect();
    json!({ "t": 2, "d": [{ "k": "jobs", "v": jobs.join("\n") }, { "k": "label", "v": "superci" }] })
}

/// A route's exchange with GitHub as Test's route had it (2026-12-13), as the core's own tests replay it.
const ROUTE_RECORDED: &str = include_str!("../../core/tests/fixtures/runner/route.json");

fn route_recorded(method: &str, url: &str) -> Option<(u16, &'static str, String)> {
    let all: Value = serde_json::from_str(ROUTE_RECORDED).unwrap();
    let x = all.as_array().unwrap().iter().find(|x| x["method"] == method && x["url"] == url)?;
    Some((x["status"].as_u64().unwrap() as u16, "application/json", match &x["answer"] { Value::String(t) if t.is_empty() => String::new(), v => v.to_string() }))
}

/// A route's runner configuration as GitHub gives one: the runner service's, with GitHub's broker and token address.
fn route_jit() -> String {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let jit = superci_core::runner_service::jit_config("https://pipelinesghubeus25.actions.githubusercontent.com/abc", "route");
    let part = |v: &Value| -> Value { serde_json::from_slice(&STANDARD.decode(v.as_str().unwrap()).unwrap()).unwrap() };
    let mut all = part(&json!(jit));
    let (mut runner, mut creds) = (part(&all[".runner"]), part(&all[".credentials"]));
    runner["ServerUrlV2"] = json!("https://broker.actions.githubusercontent.com/");
    creds["Data"]["AuthorizationUrl"] = json!("https://pipelinesghubeus25.actions.githubusercontent.com/abc/_apis/oauth2/token");
    (all[".runner"], all[".credentials"]) = (json!(STANDARD.encode(runner.to_string())), json!(STANDARD.encode(creds.to_string())));
    STANDARD.encode(all.to_string())
}

/// One RSA key for both (making one is slow).
fn pem() -> String {
    use rsa::pkcs1::EncodeRsaPrivateKey;
    static PEM: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PEM.get_or_init(|| rsa::RsaPrivateKey::new(&mut rsa::rand_core::OsRng, 1024).unwrap().to_pkcs1_pem(rsa::pkcs1::LineEnding::LF).unwrap().to_string()).clone()
}

/// What one version did in one scenario: its calls out, its answers, what it kept.
#[derive(Default, Debug)]
struct Seen { calls: Vec<Value>, answers: Vec<(String, Value)>, store: BTreeMap<String, String> }

/// The fakes and a scenario's run, for one version's core (`$core`), in a module of their own (`$m`).
macro_rules! world {
    ($m:ident, $core:ident) => {
        mod $m {
            use super::*;
            use std::cell::RefCell;
            use $core::io::{self, Clock, Http, Request, Response, Store, Timer};
            use $core::plane::{Cache, Config, ControlPlane};

            #[derive(Default)]
            pub struct Mem(pub RefCell<BTreeMap<String, String>>);
            #[async_trait::async_trait(?Send)]
            impl Store for Mem {
                async fn get(&self, k: &str) -> io::Result<Option<String>> { Ok(self.0.borrow().get(k).cloned()) }
                async fn put(&self, k: &str, v: String) -> io::Result<()> { self.0.borrow_mut().insert(k.into(), v); Ok(()) }
                async fn put_if_absent(&self, k: &str, v: String) -> io::Result<bool> { let mut m = self.0.borrow_mut(); if m.contains_key(k) { return Ok(false) } m.insert(k.into(), v); Ok(true) }
                async fn delete(&self, k: &str) -> io::Result<()> { self.0.borrow_mut().remove(k); Ok(()) }
                async fn list(&self, p: &str) -> io::Result<Vec<(String, String)>> { Ok(self.0.borrow().range(p.to_string()..).take_while(|(k, _)| k.starts_with(p)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
            }

            #[derive(Default)]
            pub struct Clouds(pub RefCell<Vec<(String, String, String)>>);
            #[async_trait::async_trait(?Send)]
            impl Http for Clouds {
                async fn send(&self, r: Request) -> io::Result<Response> {
                    let body = String::from_utf8_lossy(&r.body).to_string();
                    let launches = self.0.borrow().iter().filter(|c| c.1.ends_with("generate-jitconfig")).count();
                    self.0.borrow_mut().push((r.method.clone(), r.url.clone(), body.clone()));
                    let (status, kind, said) = answer(&r.method, &r.url, &body, launches);
                    Ok(Response::new(status, kind, said))
                }
            }

            pub struct At;
            impl Clock for At { fn now_ms(&self) -> u64 { NOW_MS } }
            pub struct Never;
            #[async_trait::async_trait(?Send)]
            impl Timer for Never { async fn wake_in(&self, _: u64) -> io::Result<()> { Ok(()) } async fn pause(&self, _: u64) {} }

            /// Its configuration, with `settings`' routing and launchers as its cloud keeps them (parsed by this version).
            fn config(settings: &Value) -> Config {
                let mut c = Config::new(PLANE_ID.into());
                if !settings.is_null() {
                    c.routing = serde_json::from_value(settings["routing"].clone()).expect("routing");
                    c.launchers = serde_json::from_value(settings["launchers"].clone()).expect("launchers");
                    if !settings["records"].is_null() { c.records = serde_json::from_value(settings["records"].clone()).expect("records") }
                }
                c.app = Some($core::github::App { id: 99, slug: "superci-acme".into(), pem: pem(), webhook_secret: "whsec".into(), owner: "acme".into(), owner_is_org: true, host: None });
                c.aws_own = Some(("123456789012".into(), "us-east-1".into()));
                c.aws_own_creds = Some($core::aws::Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: Some("tok".into()), expires_at_ms: u64::MAX });
                c.device_keys = vec![(u64::MAX, KEY.into())];
                c
            }

            /// `steps` sent to this version's plane over `store`, in order: what it did.
            pub fn run(settings: &Value, store: BTreeMap<String, String>, steps: &[Asked]) -> Seen {
                let (store, clouds, cache, config) = (Mem(RefCell::new(store)), Clouds::default(), Cache::default(), config(settings));
                let plane = ControlPlane { store: &store, http: &clouds, clock: &At, timer: &Never, config: &config, cache: &cache, containers: None };
                let mut seen = Seen::default();
                // (What earlier answers said, for later steps: `{code}`, `{device}`, and each computer's `{key1}`, `{key2}`.)
                let mut vars: Vec<(String, String)> = vec![];
                for s in steps {
                    let fill = |t: &str| vars.iter().fold(t.to_string(), |t, (k, v)| t.replace(&format!("{{{k}}}"), v));
                    let mut r = Request::new(s.method, &format!("{PLANE_URL}{}", s.path));
                    for (k, v) in &s.headers { r = r.with_header(k, &fill(v)) }
                    let r = r.with_body(fill(&s.body));
                    let before = clouds.0.borrow().len();
                    let a = futures::executor::block_on(plane.handle(r));
                    let said = serde_json::from_slice::<Value>(&a.body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&a.body).into_owned()));
                    for k in ["code", "device"] { if let Some(v) = said[k].as_str() { vars.retain(|(n, _)| n != k); vars.push((k.into(), v.into())) } }
                    if let Some(v) = said["key"].as_str() { let n = vars.iter().filter(|(n, _)| n.starts_with("key")).count() + 1; vars.push((format!("key{n}"), v.into())) }
                    seen.answers.push((format!("{} {}", s.method, s.path), json!({ "status": a.status, "body": said })));
                    for (method, url, body) in clouds.0.borrow()[before..].iter() { seen.calls.push(call(method, url, body)) }
                }
                seen.store = store.0.into_inner();
                seen
            }
        }
    };
}

world!(was, released);
world!(now, superci_core);

/// A call out, as comparable: a form's fields by name (AWS), its boot script decoded; a JSON body as JSON.
fn call(method: &str, url: &str, body: &str) -> Value {
    use base64::Engine;
    let url = url.split('?').next().unwrap_or(url);
    if body.contains("Action=") {
        let mut fields: BTreeMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
        if let Some(d) = fields.get("UserData").and_then(|u| base64::engine::general_purpose::STANDARD.decode(u).ok()) { fields.insert("UserData".into(), String::from_utf8_lossy(&d).into_owned()); }
        return json!({ "to": format!("{method} {url}"), "aws": fields })
    }
    json!({ "to": format!("{method} {url}"), "body": serde_json::from_str::<Value>(body).unwrap_or(Value::String(body.into())) })
}

/// The steps of a scenario: each label's job queued, then taken by its runner and ended; then each page read.
fn steps(s: &Scenario) -> Vec<Asked> {
    let mut out: Vec<Asked> = s.writes.iter().map(|w| post("/settings", Some(KEY), json!({ "changes": w }))).collect();
    if s.computers {
        for (n, (os, arch)) in [("linux", "x64"), ("macos", "arm64")].iter().enumerate() { out.extend(join(n + 1, os, arch)) }
        // (Each says its room before the first job: a computer not heard from yet takes none.)
        out.extend([hello(1, &[]), hello(2, &[])]);
    }
    for (i, label) in s.labels.iter().enumerate() {
        let job = 10 + i as u64;
        let runner = format!("superci-{PLANE_ID}-{job}");
        // (GitHub's own runners take a public repository's jobs: free.)
        let private = !matches!(s.name, "github passed over" | "route public");
        out.push(webhook("queued", job, label, None, private));
        if s.computers { out.extend([hello(1, &[]), hello(2, &[])]) }
        out.extend([webhook("in_progress", job, label, Some(&runner), private), webhook("completed", job, label, Some(&runner), private)]);
    }
    out.extend(reads(s.labels.len()));
    out
}

/// The rows a scenario's order names (each must take a job, or the scenario proves nothing of it).
fn rows_of(s: &Scenario) -> Vec<String> {
    s.settings["routing"]["order"].as_array().into_iter().flatten().filter(|p| p["off"] != true).filter_map(|p| p["cloud"].as_str().map(str::to_string)).collect()
}

/// Every page that reads what is kept.
fn reads(jobs: usize) -> Vec<Asked> {
    let mut r: Vec<Asked> = ["/health", "/status", "/jobs", "/runs", "/hosts", "/keys", "/secrets", "/caches"].iter().map(|p| get(p)).collect();
    r.extend((0..jobs).map(|i| get(&format!("/job?id={}", 10 + i))));
    r
}

fn first_store(_: &Scenario) -> BTreeMap<String, String> { BTreeMap::new() }

/// A value as `intended.json` lists it: whole, or a long text by its fingerprint.
fn listed(v: &Value) -> Value {
    let text = v.to_string();
    if text.len() <= 400 { return v.clone() }
    use sha2::Digest;
    Value::String(format!("sha256:{}", &superci_core::crypto::hex(&sha2::Sha256::digest(text.as_bytes()))[..12]))
}

/// The lines of two long values that differ (each value pretty, so a script's lines are its own).
fn lines_differing(w: &Value, n: &Value) -> String {
    let text = |v: &Value| match v { Value::String(s) => s.clone(), v => serde_json::to_string_pretty(v).unwrap() };
    let (w, n) = (text(w), text(n));
    let (wl, nl): (Vec<&str>, Vec<&str>) = (w.lines().collect(), n.lines().collect());
    let gone: Vec<String> = wl.iter().filter(|l| !nl.contains(l)).map(|l| format!("  - {l}")).collect();
    let came: Vec<String> = nl.iter().filter(|l| !wl.contains(l)).map(|l| format!("  + {l}")).collect();
    [gone, came].concat().into_iter().take(40).collect::<Vec<_>>().join("\n")
}

/// Values that differ only for being made anew each time (random tokens and ids): the same in both.
/// (Money is left out: prices and estimates may be fixed freely.)
fn steady(v: &Value) -> Value {
    let money = |k: &str| ["usd", "cost", "price", "estimate", "saved", "spent", "spend"].iter().any(|m| k.to_ascii_lowercase().contains(m));
    match v {
        Value::Object(m) => Value::Object(m.iter().filter(|(k, _)| !money(k)).map(|(k, v)| (k.clone(), steady(v))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(steady).collect()),
        Value::String(s) => Value::String(crate::steady_text(s)),
        v => v.clone(),
    }
}

/// A text with either version's own number said as `<version>` (each says its own), and its random runs (32 or more
/// letters and digits in a row that mix both) as `<random>`.
fn steady_text(s: &str) -> String {
    let s = &s.replace(released::plane::VERSION, "<version>").replace(superci_core::plane::VERSION, "<version>");
    let s = &RANDOM.with(|r| r.borrow().iter().fold(s.to_string(), |s, v| s.replace(v.as_str(), "<random>")));
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        // (Made at random: long, with digits among its letters, or both cases; or a hex id.)
        let (digits, lower, upper) = (run.chars().any(|c| c.is_ascii_digit()), run.chars().any(|c| c.is_ascii_lowercase()), run.chars().any(|c| c.is_ascii_uppercase()));
        let hex = run.len() >= 16 && digits && run.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
        // (A join's code, `BCDF-GHJK`.)
        let code = run.len() == 9 && run.as_bytes()[4] == b'-' && run.chars().enumerate().all(|(i, c)| i == 4 || c.is_ascii_uppercase());
        let mixed = hex || code || (run.len() >= 32 && digits && (lower || upper)) || (run.len() >= 16 && [digits, lower, upper].iter().filter(|b| **b).count() == 3) || (run.len() >= 20 && lower && upper);
        out.push_str(if mixed { "<random>" } else { run.as_str() });
        run.clear();
    };
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || "_-+/=".contains(c) { run.push(c) } else { flush(&mut run, &mut out); out.push(c) }
    }
    flush(&mut run, &mut out);
    out
}

thread_local! {
    /// The values a run made at random (see `made_at_random`): said as `<random>` wherever they are.
    static RANDOM: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Fields whose values a control plane makes at random: ids, codes, keys and tokens.
const RANDOM_FIELDS: &[&str] = &["id", "host", "code", "device", "key", "kid", "private_b64", "hello", "notice", "nonce", "token", "secret"];

/// What a run made at random, by the fields it is in, in what it answered and kept (the longest first, so that one
/// within another is said whole).
fn made_at_random(seen: &Seen) -> Vec<String> {
    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(m) => for (k, v) in m {
                if let Some(t) = v.as_str().filter(|t| t.len() >= 8 && RANDOM_FIELDS.contains(&k.as_str())) { out.push(t.to_string()) }
                walk(v, out)
            },
            Value::Array(a) => for v in a { walk(v, out) },
            Value::String(t) => if let Ok(inner) = serde_json::from_str::<Value>(t) { if inner.is_object() { walk(&inner, out) } },
            _ => {}
        }
    }
    let mut out = vec![];
    for (_, a) in &seen.answers { walk(a, &mut out) }
    for v in seen.store.values() { walk(&Value::String(v.clone()), &mut out) }
    out.sort_by_key(|t| std::cmp::Reverse(t.len()));
    out.dedup();
    out
}

/// Each thing done, by a name both share, down to each value in it (`plane · <scenario> · <step> · <where in it>`):
/// what was sent out, each answer, what was kept.
fn named(scenario: &str, steps: &[Asked], seen: &Seen) -> BTreeMap<String, Value> {
    RANDOM.with(|r| *r.borrow_mut() = made_at_random(seen));
    let mut out = BTreeMap::new();
    let mut put = |key: String, v: Value| leaves(&format!("plane · {scenario} · {key}"), &v, &mut out);
    for (i, (step, answer)) in seen.answers.iter().enumerate() {
        let what = steps.get(i).map(|s| if s.path.starts_with("/hosts/") || s.path == "/settings" { format!("{} {} #{i}", s.method, s.path) } else if s.path == "/webhook" { let b: Value = serde_json::from_str(&s.body).unwrap(); format!("{} {}", b["workflow_job"]["labels"][0].as_str().unwrap_or_default(), b["action"].as_str().unwrap_or_default()) } else { step.clone() }).unwrap_or_default();
        put(format!("{what} · answer"), steady(answer));
    }
    // (Calls by where they went, in order there: a step's calls may come in another order and mean the same.)
    let mut by: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for c in &seen.calls { by.entry(steady_text(c["to"].as_str().unwrap_or_default())).or_default().push(steady(c)) }
    for (to, calls) in by {
        put(format!("calls to {to}"), json!(calls.len()));
        for (i, mut c) in calls.into_iter().enumerate() {
            // (A machine's boot script whole: its lines said apart when it differs.)
            if let Some(script) = c["aws"].as_object_mut().and_then(|f| f.remove("UserData")) { put(format!("calls to {to} · {i} · boot script"), json!({ "": script })); }
            c.as_object_mut().map(|o| o.remove("to"));
            put(format!("calls to {to} · {i}"), c);
        }
    }
    for (k, v) in kept(&seen.store) { put(format!("kept {k}"), v) }
    out
}

/// What was kept, steady: a record whose key is made at random (`change:<ms>-<random>`, `cachem:<random>`, one with a
/// computer's id) keyed by its kind and its place among its kind's, in the order of what it says.
fn kept(store: &BTreeMap<String, String>) -> Vec<(String, Value)> {
    let mut plain = vec![];
    let mut by_kind: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for (k, v) in store {
        let (key, v) = (steady_text(k), steady(&serde_json::from_str::<Value>(v).unwrap_or(Value::String(v.clone()))));
        // (A change's record, a cache's and a move's are named at random always.)
        let random = key.contains("<random>") || ["change:", "cachem:", "moved:"].iter().any(|k| key.starts_with(k));
        if random { by_kind.entry(key.split(':').next().unwrap_or_default().to_string()).or_default().push(v) } else { plain.push((key, v)) }
    }
    for (kind, mut vs) in by_kind {
        vs.sort_by_key(|v| v.to_string());
        plain.extend(vs.into_iter().enumerate().map(|(i, v)| (format!("{kind}:#{i}"), v)));
    }
    plain
}

/// A value's leaves, each by its path in it (`prefix · a.b[2].c`): an empty object or list is a leaf.
fn leaves(prefix: &str, v: &Value, out: &mut BTreeMap<String, Value>) {
    fn walk(prefix: &str, path: String, v: &Value, out: &mut BTreeMap<String, Value>) {
        match v {
            Value::Object(m) if !m.is_empty() => for (k, v) in m { walk(prefix, if path.is_empty() || k.is_empty() { format!("{path}{k}") } else { format!("{path}.{k}") }, v, out) },
            Value::Array(a) if !a.is_empty() => for (i, v) in a.iter().enumerate() { walk(prefix, format!("{path}[{i}]"), v, out) },
            v => { out.insert(if path.is_empty() { prefix.to_string() } else { format!("{prefix} · {path}") }, v.clone()); }
        }
    }
    walk(prefix, String::new(), v, out)
}

/// Whether `key` is matched by `pattern`, where `*` stands for any run of characters.
fn glob(pattern: &str, key: &str) -> bool {
    let (p, k): (Vec<char>, Vec<char>) = (pattern.chars().collect(), key.chars().collect());
    let (mut pi, mut ki, mut star, mut back) = (0, 0, None, 0);
    while ki < k.len() {
        if pi < p.len() && p[pi] == '*' { star = Some(pi); pi += 1; back = ki }
        else if pi < p.len() && p[pi] == k[ki] { pi += 1; ki += 1 }
        else if let Some(s) = star { pi = s + 1; back += 1; ki = back }
        else { return false }
    }
    p[pi..].iter().all(|c| *c == '*')
}

fn intended() -> BTreeMap<String, Value> { serde_json::from_str(include_str!("../intended.json")).expect("intended.json") }

/// The entry of `intended.json` that says a difference at `key` (`was` to `now`) is meant: by its key, or a pattern of
/// keys; its `was` and `now` as they are, `"*"` for any, and `now` as `"×2"` for twice what it was.
fn meant<'a>(intended: &'a BTreeMap<String, Value>, key: &str, was: &Value, now: &Value) -> Option<(&'a String, bool)> {
    let (lw, ln) = (listed(was), listed(now));
    let fits = |want: &Value, is: &Value| want == "*" || want == is;
    let times = |want: &Value| want.as_str().and_then(|w| w.strip_prefix('×')).and_then(|f| f.parse::<f64>().ok()).is_some_and(|f| lw.as_f64().zip(ln.as_f64()).is_some_and(|(w, n)| (w * f - n).abs() < 1e-9));
    intended.iter().filter(|(k, _)| glob(k, key)).map(|(k, i)| (k, fits(&i["was"], &lw) && (fits(&i["now"], &ln) || times(&i["now"])))).max_by_key(|(_, fits)| *fits)
}

/// What differs between two sets of things done that `intended.json` does not list, each said; the entries used noted
/// in `used`. In what is sent out, any value added, gone or changed differs (the program it goes to may be older); in
/// an answer or a record, one gone or changed (what reads it reads what it knows, and nothing more).
fn unlisted(was: &BTreeMap<String, Value>, now: &BTreeMap<String, Value>, intended: &BTreeMap<String, Value>, used: &mut std::collections::BTreeSet<String>) -> Vec<String> {
    let mut problems = vec![];
    let keys: std::collections::BTreeSet<&String> = was.keys().chain(now.keys()).collect();
    for key in keys {
        let (w, n) = (was.get(key), now.get(key));
        let sent = key.contains(" · calls to ");
        let differs = match (w, n) { (Some(w), Some(n)) => w != n, (Some(_), None) => true, (None, Some(_)) => sent, (None, None) => false };
        if !differs { continue }
        let (w, n) = (w.cloned().unwrap_or(Value::Null), n.cloned().unwrap_or(Value::Null));
        match meant(intended, key, &w, &n) {
            Some((k, true)) => { used.insert(k.clone()); }
            listed_as => {
                let long = listed(&w) != w || listed(&n) != n;
                let how = if long { format!("\n{}", lines_differing(&w, &n)) } else { String::new() };
                let otherwise = listed_as.map(|(k, _)| format!(" (differs otherwise than \"{k}\" says)")).unwrap_or_default();
                problems.push(format!("{key}{otherwise}: {}{how}", json!({ "was": listed(&w), "now": listed(&n) })));
            }
        }
    }
    problems
}

#[test]
fn each_row_is_asked_answered_and_kept_as_the_last_release_did_and_each_reads_what_the_other_kept() {
    let intended = intended();
    let (mut problems, mut used) = (vec![], std::collections::BTreeSet::new());
    for s in scenarios() {
        let (all, read) = (steps(&s), reads(s.labels.len()));
        let (w, n) = (was::run(&s.settings, first_store(&s), &all), now::run(&s.settings, first_store(&s), &all));
        // (A row given no job tries nothing: the same in both, and so no proof.)
        for (seen, which) in [(&w, "the last release"), (&n, "this one")].into_iter().filter(|_| s.name.starts_with("route")) {
            let r: Value = seen.store.get("route:10").and_then(|r| serde_json::from_str(r).ok()).unwrap_or_default();
            assert!(r["state"] == "routed" && r["routes"].as_array().is_some_and(|a| a.len() == ROUTED.len()), "{}: {which}'s route did not route each job: {r}", s.name);
        }
        for row in rows_of(&s).into_iter().filter(|_| !s.name.starts_with("route") && s.name != "github passed over") {
            let took = |seen: &Seen| seen.store.iter().filter(|(k, _)| k.starts_with("job:")).filter(|(_, v)| serde_json::from_str::<Value>(v).is_ok_and(|j| j["cloud"] == row || row == "aws-on-demand" && j["cloud"] == "aws" && j["on_demand"] == true)).count();
            assert!(took(&w) > 0 && took(&n) > 0, "{}: the row {row} took no job ({} in the last release, {} in this one)", s.name, took(&w), took(&n));
        }
        problems.extend(unlisted(&named(s.name, &all, &w), &named(s.name, &all, &n), &intended, &mut used));
        // (An update: this one reads the last release's store as the last release read it.)
        let (old_by_old, old_by_new) = (was::run(&s.settings, w.store.clone(), &read), now::run(&s.settings, w.store.clone(), &read));
        let only_answers = |seen: Seen| Seen { calls: vec![], store: BTreeMap::new(), ..seen };
        let update = format!("{} · update", s.name);
        problems.extend(unlisted(&named(&update, &read, &only_answers(old_by_old)), &named(&update, &read, &only_answers(old_by_new)), &intended, &mut used));
        // (A rollback, or a newer CLI beside a control plane not updated: the last release reads this one's store as
        // it reads its own, and fails on none of it.)
        let (own, new_by_old) = (was::run(&s.settings, w.store.clone(), &read), was::run(&s.settings, n.store.clone(), &read));
        for (step, a) in &new_by_old.answers {
            if a["status"].as_u64().unwrap_or(500) >= 500 { problems.push(format!("plane · {} · rollback · {step}: the last release fails on what this one kept: {a}", s.name)) }
        }
        let rollback = format!("{} · rollback", s.name);
        problems.extend(unlisted(&named(&rollback, &read, &only_answers(own)), &named(&rollback, &read, &only_answers(new_by_old)), &intended, &mut used));
    }
    for k in intended.keys().filter(|k| k.starts_with("plane · ") && !used.contains(*k)) { problems.push(format!("{k}: listed in intended.json, but nothing differs so")) }
    assert!(problems.is_empty(), "{} differences from the last release's control plane that intended.json does not say are meant (each: was, now; list it with why and users, or fix it):\n{}", problems.len(), problems.join("\n"));
}

/// What the Modal programs (the runners' launcher, and a control plane on Modal) ask Modal for, given `bodies`: the
/// program's source at `source`, run by fixtures/modal-sizes.py. None where there is no Python (outside CI).
fn modal_asked(kind: &str, source: &str, bodies: &[Value]) -> Option<Vec<Value>> {
    let runner = source.replace(if kind == "launcher" { "modal_launcher.py" } else { "modal_plane.py" }, "modal_runner.py");
    use std::io::Write;
    let here = env!("CARGO_MANIFEST_DIR");
    let fixture = format!("{here}/fixtures/modal-sizes.py");
    let child = std::process::Command::new("python3").args(["-I", &fixture, kind, &format!("{here}/{source}"), &format!("{here}/{runner}")])
        .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => { assert!(std::env::var_os("CI").is_none() && std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none(), "python3 is needed to run Modal's programs: {e}"); eprintln!("no python3 here: Modal's programs not run"); return None }
    };
    child.stdin.take().unwrap().write_all(Value::Array(bodies.to_vec()).to_string().as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{kind} {source}: {}", String::from_utf8_lossy(&out.stderr));
    Some(serde_json::from_slice(&out.stdout).unwrap())
}

/// The bodies a version's control plane sent Modal's launcher in a scenario, each with its job's label.
fn modal_bodies(s: &Scenario, seen: &Seen) -> Vec<(String, Value)> {
    seen.calls.iter().filter(|c| c["to"].as_str().is_some_and(|t| t.ends_with("modal.run/launch"))).map(|c| {
        let job = c["body"]["job"].as_u64().unwrap_or_default() as usize;
        (s.labels.get(job.wrapping_sub(10)).unwrap_or(&"?").to_string(), c["body"].clone())
    }).collect()
}

/// What Modal is asked to make for each job, by the last release's Modal programs and this one's, each on what its own
/// control plane sends, and, while one is updated before the other, each on what the other sends: as before, unless
/// `intended.json` says otherwise (`modal · <program> · <when> · <scenario> · <label> · <what>`). The cores a job gets
/// are what it costs: a change in them is a change in every bill.
#[test]
fn modal_is_asked_for_what_it_was_asked_for() {
    let intended = intended();
    let (mut problems, mut used) = (vec![], std::collections::BTreeSet::new());
    for s in scenarios().into_iter().filter(|s| s.name.starts_with("modal")) {
        let steps = steps(&s);
        let (old, new) = (modal_bodies(&s, &was::run(&s.settings, first_store(&s), &steps)), modal_bodies(&s, &now::run(&s.settings, first_store(&s), &steps)));
        assert!(!old.is_empty() && old.len() == new.len(), "{}: Modal's launcher asked {} times by the last release, {} by this one", s.name, old.len(), new.len());
        let labels: Vec<&String> = old.iter().map(|(l, _)| l).collect();
        let (old, new): (Vec<Value>, Vec<Value>) = (old.iter().map(|(_, b)| b.clone()).collect(), new.iter().map(|(_, b)| b.clone()).collect());
        for (kind, file) in [("launcher", "modal_launcher.py"), ("plane", "modal_plane.py")] {
            let (released, this) = (format!("released/{file}"), format!("../cli/src/{file}"));
            let Some(before) = modal_asked(kind, &released, &old) else { return };
            // (A control plane on Modal is its program and its Python together, updated at once.)
            let mut whens = vec![("updated", modal_asked(kind, &this, &new).unwrap())];
            if kind == "launcher" {
                whens.push(("control plane updated first", modal_asked(kind, &released, &new).unwrap()));
                whens.push(("launcher updated first", modal_asked(kind, &this, &old).unwrap()));
            }
            for (when, after) in whens {
                let (mut w, mut n) = (BTreeMap::new(), BTreeMap::new());
                for (i, label) in labels.iter().enumerate() {
                    let key = format!("modal · {kind} · {when} · {} · {label}", s.name);
                    leaves(&key, &before[i], &mut w);
                    leaves(&key, &after[i], &mut n);
                }
                problems.extend(unlisted(&w, &n, &intended, &mut used));
            }
        }
    }
    for k in intended.keys().filter(|k| k.starts_with("modal · ") && !used.contains(*k)) { problems.push(format!("{k}: listed in intended.json, but nothing differs so")) }
    assert!(problems.is_empty(), "{} differences in what Modal is asked for that intended.json does not say are meant (each: was, now; list it with why and users, or fix it):\n{}", problems.len(), problems.join("\n"));
}

/// What a job starts in on each provider, from this core and the last release's: Cloudflare's container start (and
/// the Docker it gives jobs), as the job sees them. (AWS's boot script is compared with each launch, Modal's runner
/// command with what Modal is asked.) As before, unless `intended.json` says otherwise (`program · …`): a job's
/// environment changed is a change every user's jobs see.
#[test]
fn the_programs_jobs_start_in_are_as_they_were() {
    let intended = intended();
    let (mut w, mut n) = (BTreeMap::new(), BTreeMap::new());
    for (name, was, now) in [("cloudflare container start", released::docker::start(), superci_core::docker::start()), ("docker wrapper", released::docker::WRAPPER.to_string(), superci_core::docker::WRAPPER.to_string())] {
        w.insert(format!("program · {name}"), Value::String(steady_text(&was)));
        n.insert(format!("program · {name}"), Value::String(steady_text(&now)));
    }
    let mut used = std::collections::BTreeSet::new();
    let mut problems = unlisted(&w, &n, &intended, &mut used);
    // Programs between SuperCI and the clouds, not run here: as the last release made them, or listed (`program ·
    // <path>`) with why and how users are moved. (The Modal programs and Cloudflare's start are run above.)
    let tag = format!("v{}", released::plane::VERSION);
    for path in ["crates/runners-cloudflare/src", "crates/plane-cloudflare/src", "crates/plane-aws/src", "crates/plane-modal/src", "crates/vm-init/src", "crates/cli/src/modal_jobs.py", "crates/core/src/setup.sh"] {
        let Ok(out) = std::process::Command::new("git").args(["--no-optional-locks", "diff", "--quiet", &tag, "--", path]).current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).output() else { continue };
        let key = format!("program · {path}");
        match (out.status.code(), intended.get(&key)) {
            (Some(0), None) => {}
            (Some(0), Some(_)) => problems.push(format!("{key}: listed in intended.json, but as {tag} made it")),
            (Some(1), None) => problems.push(format!("{key}: changed since {tag}, and not compared here: list it in intended.json (was: \"{tag}\", now: \"changed\") with why and users")),
            (Some(1), Some(_)) => { used.insert(key); }
            (code, _) => { eprintln!("git diff {tag} -- {path}: {code:?} {}", String::from_utf8_lossy(&out.stderr)); tag_missing(&tag) }
        }
    }
    for k in intended.keys().filter(|k| k.starts_with("program · ") && !used.contains(*k)) { problems.push(format!("{k}: listed in intended.json, but nothing differs so")) }
    assert!(problems.is_empty(), "{} differences in what jobs start in that intended.json does not say are meant:\n{}", problems.len(), problems.join("\n"));
}

/// The last release's tag is not here (a shallow checkout): what needs it is not checked, unless it must be (CI:
/// `scripts/released-cli.sh --tag` fetches it).
fn tag_missing(tag: &str) {
    assert!(std::env::var_os("SUPERCI_COMPAT_REQUIRED").is_none(), "{tag} is not here: scripts/released-cli.sh --tag fetches it");
    eprintln!("{tag} not here: the programs' sources are not compared with it");
}

/// The Modal programs kept here as 0.25.3 made them are what it made (where its tag is at hand).
#[test]
fn the_released_modal_programs_are_the_released_ones() {
    for file in ["modal_launcher.py", "modal_plane.py", "modal_runner.py"] {
        let tag = format!("v{}", released::plane::VERSION);
        let Ok(out) = std::process::Command::new("git").args(["--no-optional-locks", "show", &format!("{tag}:crates/cli/src/{file}")]).current_dir(env!("CARGO_MANIFEST_DIR")).output() else { return };
        if !out.status.success() { tag_missing(&tag); continue }
        let kept = std::fs::read(format!("{}/released/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        assert!(kept == out.stdout, "crates/compat/released/{file} is not {tag}'s: scripts/released-cli.sh --programs puts it back");
    }
}

/// Where this build put a scenario's jobs and routes, and what computers and settings were answered, for a person to
/// read: `SCENARIO=computers cargo test -p superci-compat --test planes show -- --ignored --nocapture`.
#[test]
#[ignore]
fn show() {
    let s = scenarios().into_iter().find(|s| s.name == std::env::var("SCENARIO").unwrap()).unwrap();
    let steps = steps(&s);
    let n = now::run(&s.settings, first_store(&s), &steps);
    for c in &n.calls { if !c["to"].as_str().unwrap_or_default().contains("amazonaws") { println!("CALL {}", c.to_string().chars().take(300).collect::<String>()) } }
    for (k, v) in &n.store { if k.starts_with("job:") { let j: Value = serde_json::from_str(v).unwrap(); println!("JOB {k} {} cloud={} machine={} computer={} on_demand={} error={}", j["label"], j["cloud"], j["machine_type"], j["computer"], j["on_demand"], j["error"]) } }
    if let Some(r) = n.store.get("route:10") { let r: Value = serde_json::from_str(r).unwrap(); for x in r["routes"].as_array().unwrap() { println!("ROUTE {} -> {} {}", x["asked"], x["place"], x["routed"]) } }
    for (step, a) in &n.answers { if step.contains("hosts") || step.contains("settings") { println!("ANSWER {step} {}", a.to_string().chars().take(200).collect::<String>()) } }
}
