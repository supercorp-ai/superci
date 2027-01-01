//! Gitea's jobs at a Gitea that is one: the version `SUPERCI_REAL_GITEA` names, in Docker on this computer, with a
//! control plane served here. What a job's machine is given is run as it is, on this computer: Gitea's own runner, and
//! in a queue with rules the gate before Docker. Run by .github/workflows/gitea.yml, on a machine of its own (it asks for
//! root, and writes where a job's machine does).
#![cfg(target_os = "linux")]
use base64::Engine;
use serde_json::{json, Value};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use superci_core::plane::{standard_queue, Pool};
use superci_testkit::{serve, Served};

const AT: &str = "http://127.0.0.1:3000";
const NAME: &str = "superci-real-gitea";

fn said(c: &mut Command) -> String {
    let o = c.stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{c:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// Asks an address on this computer as `who`: what it answered.
fn ask(method: &str, url: &str, who: &str, body: Value) -> (u16, String) {
    let mut c = Command::new("curl");
    c.args(["-q", "-s", "-m", "60", "-X", method, "-w", "\n%{http_code}", "-H", "content-type: application/json", url]);
    if !who.is_empty() { c.args(["-H", &format!("authorization: {who}")]); }
    if !body.is_null() { c.args(["-d", &body.to_string()]); }
    let all = said(&mut c);
    let (text, status) = all.rsplit_once('\n').unwrap_or(("", &all));
    (status.parse().unwrap(), text.to_string())
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(t) = f() { return t }
        assert!(Instant::now() < end, "waited a minute for {what}\n{}", String::from_utf8_lossy(&Command::new("docker").args(["logs", "--tail", "60", NAME]).output().unwrap().stdout));
        std::thread::sleep(Duration::from_millis(500));
    }
}

struct Lab { version: String, /** Its administrator's token, whose person the test is. */ admin: String, /** The one SuperCI is given: what it says it needs, and no more. */ token: String }
impl Drop for Lab { fn drop(&mut self) { let _ = Command::new("docker").args(["rm", "-f", "-v", NAME]).output(); } }

impl Lab {
    fn start() -> Lab {
        let version = std::env::var("SUPERCI_REAL_GITEA").unwrap_or_else(|_| "29.0.0".into());
        let _ = Command::new("docker").args(["rm", "-f", "-v", NAME]).output();
        let mut c = Command::new("docker");
        c.args(["run", "-d", "--name", NAME, "--network", "host", "-e", "SSH_LISTEN_PORT=2222"]);
        for set in ["security__INSTALL_LOCK=true", "database__DB_TYPE=sqlite3", "server__HTTP_ADDR=127.0.0.1", "server__HTTP_PORT=3000", "server__ROOT_URL=http://127.0.0.1:3000/", "server__SSH_LISTEN_PORT=2222", "webhook__ALLOWED_HOST_LIST=loopback", "actions__ENABLED=true"] { c.args(["-e", &format!("GITEA__{set}")]); }
        said(c.arg(format!("docker.io/gitea/gitea:{version}")));
        until("Gitea", || (ask_quiet(&format!("{AT}/api/v1/version"))?["version"] == version.as_str()).then_some(()));
        let gitea = |args: &[&str]| said(Command::new("docker").args(["exec", "-u", "git", NAME, "gitea", "admin", "user"]).args(args));
        gitea(&["create", "--username", "someone", "--random-password", "--email", "someone@acme.test", "--admin", "--must-change-password=false"]);
        let token = |name: &str, scopes: &str| gitea(&["generate-access-token", "--username", "someone", "--token-name", name, "--scopes", scopes, "--raw"]);
        let lab = Lab { admin: format!("token {}", token("all", "all")), token: token("superci", "write:repository,read:user"), version };
        assert_eq!(lab.ask("POST", "/orgs", json!({ "username": "acme" })).0, 201);
        lab
    }
    fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let (status, text) = ask(method, &format!("{AT}/api/v1{path}"), &self.admin, body);
        (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
    }
    fn commit(&self, repo: &str, file: &str, text: &str, more: Value) {
        let mut body = json!({ "message": file, "content": base64::engine::general_purpose::STANDARD.encode(text) });
        more.as_object().into_iter().flatten().for_each(|(k, v)| body[k] = v.clone());
        let (status, v) = self.ask("POST", &format!("/repos/acme/{repo}/contents/{file}"), body);
        assert_eq!(status, 201, "{v}");
    }
    fn job(&self, repo: &str, id: u64) -> Value { self.ask("GET", &format!("/repos/acme/{repo}/actions/jobs/{id}"), Value::Null).1 }
    fn runners(&self, repo: &str) -> usize { self.ask("GET", &format!("/repos/acme/{repo}/actions/runners"), Value::Null).1["runners"].as_array().map_or(0, |r| r.len()) }
}

fn ask_quiet(url: &str) -> Option<Value> { serde_json::from_slice(&Command::new("curl").args(["-q", "-s", "-m", "5", url]).output().ok()?.stdout).ok() }

/// A control plane with one computer in its order, and Gitea's repository `acme/<repo>` switched on there: with the
/// computer's key.
fn plane(lab: &Lab, repo: &str, rules: bool) -> (Served, String) {
    assert_eq!(lab.ask("POST", "/orgs/acme/repos", json!({ "name": repo, "auto_init": true, "default_branch": "main" })).0, 201);
    let served = serve(move |c| {
        c.records = serde_json::from_value(json!({ "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "computers", "account": "computers" }] })).unwrap();
        c.routing.order = vec![Pool::of("computers"), Pool { off: true, ..Pool::of("cloudflare") }];
        if rules {
            let mut q = standard_queue(&c.routing, &Default::default());
            (q.allow.branches, q.allow.forks) = (vec!["main".into()], false);
            c.records.queues = vec![q];
        }
    });
    served.aws.put(&format!("/superci/{}/GITEA", served.plane), &json!({ "url": AT, "token": lab.token, "hook_secret": "a-hook-secret-for-tests-0123456789" }).to_string());
    let path = format!("acme/{repo}");
    let listed = || { let v: Value = asked(&served, "GET", "/gitea/repos?g=", Value::Null); v["repos"].as_array().into_iter().flatten().find(|r| r["path"] == path.as_str()).cloned().unwrap_or(v) };
    assert_eq!(listed()["enabled"], false, "{}", listed());
    // (Twice: the webhook there is replaced, not doubled.)
    for _ in 0..2 { asked(&served, "POST", "/gitea/repos", json!({ "gitea": "", "repo": path, "enabled": true })); }
    assert_eq!(listed()["enabled"], true);
    assert_eq!(lab.ask("GET", &format!("/repos/{path}/hooks"), Value::Null).1.as_array().map(|h| h.len()), Some(1));
    let (_, j) = ask("POST", &format!("{}/hosts/join", served.url), "", json!({ "name": "build-box", "os": "linux", "arch": if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }, "cpus": 16, "memory_mb": 65536, "version": "0.36.0" }));
    let j: Value = serde_json::from_str(&j).unwrap();
    asked(&served, "POST", "/hosts/approve", json!({ "code": j["code"], "runner": "computers" }));
    let key = asked(&served, "POST", "/hosts/join/poll", json!({ "code": j["code"], "device": j["device"] }))["key"].as_str().unwrap().to_string();
    hello(&served.url, &key, &[]);
    (served, key)
}

fn asked(served: &Served, method: &str, path: &str, body: Value) -> Value {
    let (status, text) = ask(method, &format!("{}{path}", served.url), &format!("Bearer {}", served.key), body);
    assert_eq!(status, 200, "{path}: {text}");
    serde_json::from_str(&text).unwrap_or(Value::String(text))
}

/// The computer asks, saying what it runs: the jobs it is given.
fn hello(url: &str, key: &str, running: &[&str]) -> Vec<Value> {
    let (status, text) = ask("POST", &format!("{url}/hosts/hello"), &format!("Bearer {key}"), json!({ "room": { "jobs": 4, "cpus": 16, "memory_mb": 65536, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": running }));
    assert_eq!(status, 200, "{text}");
    serde_json::from_str::<Value>(&text).unwrap()["work"].as_array().cloned().unwrap_or_default()
}

/// The next machine's own part of its script, run here as root as its machine would, until its runner ends: whether
/// there was a gate before Docker, and what it said. `given`: the jobs the computer was given meanwhile, run next.
fn machine(served: &Served, key: &str, given: &mut Vec<Value>) -> (bool, String) {
    let work = until("a job for the computer", || { if given.is_empty() { given.extend(hello(&served.url, key, &[])) } (!given.is_empty()).then(|| given.remove(0)) });
    let (name, whole) = (work["name"].as_str().unwrap(), work["work"]["script"].as_str().unwrap());
    let (start, end) = (whole.find(superci_core::gitea::START).expect("Gitea's runner in it"), "is not the one it should be\";fi\n");
    let script = &whole[start..whole.find(end).expect("the end of Gitea's part") + end.len()];
    let log = std::env::temp_dir().join(format!("{name}.log"));
    let out = std::fs::File::create(&log).unwrap();
    let mut child = Command::new("sudo").args(["bash", "-c", script]).stdin(Stdio::null()).stdout(out.try_clone().unwrap()).stderr(out).spawn().unwrap();
    let end = Instant::now() + Duration::from_secs(15 * 60);
    while child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "its runner has not ended: {}", std::fs::read_to_string(&log).unwrap_or_default());
        let names: Vec<String> = given.iter().chain([&work]).map(|w| w["name"].as_str().unwrap().to_string()).collect();
        given.extend(hello(&served.url, key, &names.iter().map(String::as_str).collect::<Vec<_>>()));
        std::thread::sleep(Duration::from_secs(1));
    }
    // (A machine is gone after its job; here, what it left is taken away.)
    let _ = Command::new("sudo").args(["pkill", "-f", "gate.py"]).output();
    let gate = Command::new("sudo").args(["cat", "/var/log/superci-gate.log"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    said(Command::new("sudo").args(["rm", "-rf", "/var/lib/superci-gitea", "/run/superci-docker.sock", "/var/log/superci-gate.log"]));
    let names: Vec<&str> = given.iter().map(|w| w["name"].as_str().unwrap()).collect();
    let more = hello(&served.url, key, &names);
    given.extend(more);
    (script.contains("gate.py"), format!("{}\n{gate}", std::fs::read_to_string(&log).unwrap_or_default()))
}

/// Each job here, by its key, newest first.
fn jobs(served: &Served) -> Vec<Value> {
    let mut all: Vec<Value> = served.store.under("job:gt").into_iter().map(|(_, j)| j).filter(|j| j["job_id"].is_u64()).collect();
    all.sort_by_key(|j| std::cmp::Reverse((j["at_ms"].as_u64(), j["job_id"].as_u64(), j["gitea_again"].as_u64())));
    all
}

fn workflow(greeting: &str) -> String { format!("on: push\njobs:\n  tests:\n    runs-on: superci\n    steps:\n      - run: echo \"{greeting} from $(uname -s)\"\n      - run: docker version --format '{{{{.Server.Os}}}}'\n") }

#[test]
#[ignore = "starts a Gitea in Docker and runs its runner as root: .github/workflows/gitea.yml"]
fn a_gitea_that_is_one_has_its_jobs_run() {
    let lab = Lab::start();
    println!("Gitea {}", lab.version);

    // A queue that takes every run: no gate; the job's runner is registered, runs it and is gone.
    let ((served, key), mut given) = (plane(&lab, "app", false), vec![]);
    lab.commit("app", ".gitea/workflows/ci.yml", &workflow("hello"), json!({ "branch": "main" }));
    let first = until("its job", || jobs(&served).into_iter().find(|j| j["state"] == "launched"));
    assert!(first["repo"] == "acme/app" && first["branch"] == "main" && first["workflow"] == ".gitea/workflows/ci.yml", "{first}");
    assert_eq!(lab.runners("app"), 1);
    let (gated, log) = machine(&served, &key, &mut given);
    assert!(!gated);
    let done = until("its end", || jobs(&served).into_iter().find(|j| j["state"] == "done"));
    assert_eq!(done["conclusion"], "success", "{done}\n{log}");
    assert_eq!(lab.runners("app"), 0);
    until("its runner let go", || served.store.under("gtrunner:").is_empty().then_some(()));
    let text = asked(&served, "GET", &format!("/job/log?id={}&bytes=100000&gt=", done["job_id"]), Value::Null).to_string();
    assert!(text.contains("hello from Linux"), "{text}");
    let page = ask("GET", done["web"].as_str().unwrap(), &lab.admin, Value::Null);
    assert_eq!(page.0, 200, "{done}");

    // Run again at Gitea: a job with a record and a machine of its own.
    let id = done["job_id"].as_u64().unwrap();
    let (status, v) = lab.ask("POST", &format!("/repos/acme/app/actions/runs/{}/jobs/{id}/rerun", done["run_id"]), Value::Null);
    assert!(status < 300, "{status} {v}");
    let again = until("the job run again", || jobs(&served).into_iter().find(|j| j["state"] == "launched"));
    println!("run again: job {id} is now {} (again: {})", again["job_id"], again["gitea_again"]);
    let (_, log) = machine(&served, &key, &mut given);
    until("its end", || (jobs(&served).iter().filter(|j| j["state"] == "done" && j["conclusion"] == "success").count() == 2).then_some(())) ;
    assert_eq!(jobs(&served).len(), 2, "{log}");
    drop(served);

    // A queue for `main` alone. Another branch's job is refused: no machine is asked for, and its run is cancelled where
    // Gitea cancels runs; where it does not, that job waits on, and a runner made for a job of `main` takes it. The gate
    // is there then, and the job does nothing.
    let (served, key) = plane(&lab, "lib", true);
    lab.commit("lib", ".gitea/workflows/ci.yml", &workflow("not for this queue"), json!({ "branch": "main", "new_branch": "other" }));
    let refused = until("the refused job", || jobs(&served).into_iter().find(|j| j["refused"].is_string()));
    assert!(refused["branch"] == "other" && lab.runners("lib") == 0 && hello(&served.url, &key, &[]).is_empty(), "{refused}");
    let refused_id = refused["job_id"].as_u64().unwrap();
    let cancels = !lab.version.starts_with("1.");
    assert_eq!(lab.job("lib", refused_id)["status"], if cancels { "completed" } else { "queued" }, "{refused}");
    lab.commit("lib", ".gitea/workflows/ci.yml", &workflow("hello"), json!({ "branch": "main" }));
    let (mut ran, mut logs) = (0, String::new());
    let main = loop {
        let (gated, log) = machine(&served, &key, &mut given);
        assert!(gated);
        (ran, logs) = (ran + 1, logs + &log);
        // (Its events come a moment later: it has ended, or the computer has its next machine.)
        let ended = until("how main's job stands", || {
            given.extend(if given.is_empty() { hello(&served.url, &key, &[]) } else { vec![] });
            let ended = jobs(&served).into_iter().find(|j| j["branch"] == "main" && j["conclusion"].is_string());
            (ended.is_some() || !given.is_empty()).then_some(ended)
        });
        if let Some(main) = ended { break main }
        assert!(ran < 3, "{logs}");
    };
    assert_eq!(main["conclusion"], "success", "{main}\n{logs}");
    let other = lab.job("lib", refused_id);
    assert!(other["conclusion"] == if cancels { "cancelled" } else { "failure" } && ran == if cancels { 1 } else { 2 }, "{other}\n{logs}");
    if !cancels {
        let text = ask("GET", &format!("{AT}/api/v1/repos/acme/lib/actions/jobs/{refused_id}/logs"), &lab.admin, Value::Null).1;
        assert!(text.contains("SuperCI did not run this job") && !text.contains("not for this queue from Linux"), "{text}");
    }
    assert_eq!(lab.runners("lib"), 0);
}
