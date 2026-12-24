//! The program whole, as a cloud's machine starts it, against stand-ins for GitHub, git and the control plane on this
//! machine: a job taken, its image made of a repository's folder, and GitHub's worker given the job.
//!
//! It writes where a job's machine has its image (`/var/lib/superci`) and empties `/tmp`, so each test is started again
//! as root with those folders its own (a mount namespace), where this machine lets that be; elsewhere it is not run.
#![cfg(target_os = "linux")]

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const HOME: &str = "/run/superci-test";

/// Runs `test` as root with folders of its own.
fn alone(name: &str, test: impl FnOnce()) {
    if std::env::var_os("SUPERCI_ALONE").is_some() { return test() }
    let root = unsafe { libc::geteuid() } == 0;
    let start = |c: &mut Command| if root { c.arg("--mount"); } else { c.args(["-n", "unshare", "--mount"]); };
    let program = if root { "unshare" } else { "sudo" };
    let mut can = Command::new(program);
    start(&mut can);
    if !can.args(["mount", "-t", "tmpfs", "tmpfs", "/tmp"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) { eprintln!("{name}: not run, as this machine gives no root with folders of its own"); return }
    let own = format!("for d in /tmp /srv /run/superci /var/lib/superci /var/lib/superci-image {HOME}; do mkdir -p $d && mount -t tmpfs -o mode=1777 tmpfs $d || exit 9; done; exec env \"$@\"");
    let mut c = Command::new(program);
    start(&mut c);
    let coverage = std::env::vars().filter(|(k, _)| k.starts_with("SUPERCOV_") || k.starts_with("LLVM_")).map(|(k, v)| format!("{k}={v}"));
    let o = c.args(["--propagation", "private", "sh", "-c", &own, "sh"]).args(coverage).arg("SUPERCI_ALONE=1").arg(std::env::current_exe().unwrap()).args([name, "--exact", "--nocapture"]).output().unwrap();
    assert!(o.status.success(), "{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

/// What was asked of the stand-ins, and what they have.
#[derive(Default)]
struct There {
    /// Its address (`http://127.0.0.1:PORT`), and the commit the job is of.
    at: String, sha: String,
    /// Each question: its address and what it said.
    asked: Vec<(String, Value)>,
    /// The job's image, one of another repository's folders (what GitHub answers for a shared action).
    shared: Value,
    /// The words of the control plane: whether the job may run, and what it keeps (the last fingerprint of each disk).
    may: String, kept: Vec<String>, keeps: bool, snaps: usize,
    /// A job left for another container: the key it is sealed to, its pieces, and whether it was taken.
    door: String, pieces: Vec<Value>, taken: bool,
    given: bool,
    /// The job as GitLab gives it, and its log there.
    gitlab: Value, log: String,
}

struct World(Arc<Mutex<There>>, PathBuf);

impl World {
    /// The stand-ins up, a repository with `files` in one commit, and a runner whose worker writes down what it was given.
    fn new(files: &[(&str, &str)]) -> World {
        let dir = PathBuf::from(HOME);
        let repo = dir.join("app");
        for (path, text) in files {
            let at = repo.join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }
        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "images"]);
        let sha = git(&repo, &["rev-parse", "HEAD"]);
        let bin = dir.join("runner/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("Runner.Worker"), WORKER).unwrap();
        for p in [dir.join("runner"), bin.clone(), bin.join("Runner.Worker")] { std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap() }
        let there = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let all = Arc::new(Mutex::new(There { at: format!("http://{}", there.local_addr().unwrap()), sha, may: "ok".into(), keeps: true, ..There::default() }));
        let own = all.clone();
        std::thread::spawn(move || for s in there.incoming().flatten() { let own = own.clone(); std::thread::spawn(move || answer(s, &own)); });
        World(all, dir)
    }

    fn set(&self, what: impl FnOnce(&mut There)) { what(&mut self.0.lock().unwrap()) }
    /// What was said at addresses with this in them.
    fn said(&self, at: &str) -> Vec<Value> { self.0.lock().unwrap().asked.iter().filter(|(a, _)| a.contains(at)).map(|(_, v)| v.clone()).collect() }
    fn read(&self, name: &str) -> String { std::fs::read_to_string(self.1.join("runner").join(name)).unwrap_or_default() }
    fn put(&self, name: &str) { std::fs::write(self.1.join("runner").join(name), "").unwrap() }

    /// What a machine is for, as its control plane says it.
    fn order(&self, image: &str) -> Value {
        let at = self.0.lock().unwrap().at.clone();
        let part = |v: &Value| -> Value { serde_json::from_slice(&decoded(v.as_str().unwrap())).unwrap() };
        let mut all = part(&json!(superci_core::runner_service::jit_config(&format!("{at}/abc"), "job-1")));
        let (mut runner, mut signs) = (part(&all[".runner"]), part(&all[".credentials"]));
        runner["ServerUrlV2"] = json!(format!("{at}/broker/"));
        signs["Data"]["AuthorizationUrl"] = json!(format!("{at}/token"));
        (all[".runner"], all[".credentials"]) = (json!(encoded(&runner)), json!(encoded(&signs)));
        json!({ "jit": encoded(&all), "image": image, "base": "ubuntu-26.04", "build": "20261213.1", "check": format!("{at}/may"), "link": format!("{at}/plane") })
    }

    /// The same for a job of GitLab's, with this in its file besides.
    fn of_gitlab(&self, image: &str, more: Value) -> Value {
        let mut order = self.order(image);
        self.set(|t| {
            let own = json!({ "CI_PROJECT_PATH": "acme/app", "CI_PROJECT_VISIBILITY": "private", "CI_SERVER_URL": t.at, "CI_JOB_TOKEN": "job-token", "CI_PIPELINE_ID": "9", "FF_TIMESTAMPS": "0" });
            t.gitlab = json!({ "id": 5, "token": "job-key", "job_info": { "name": "test" }, "git_info": { "sha": t.sha, "ref_type": "branch" }, "variables": own.as_object().unwrap().iter().map(|(k, v)| json!({ "key": k, "value": v })).collect::<Vec<_>>() });
            for (k, v) in more.as_object().unwrap() { t.gitlab[k] = v.clone() }
            (t.given, t.asked, t.log) = (false, vec![], String::new());
            order["jit"] = json!(superci_core::gitlab_job::ticket(&t.at, "glrt-1"));
        });
        order
    }

    fn program(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_superci-job"));
        c.arg("here").args(args).arg(format!("--runner={}", self.1.join("runner").display())).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }

    /// A container of a cloud's starts for this order; what it said.
    fn container(&self, order: &Value) -> String { ended(self.program(&["--container"]).env("SUPERCI_ORDER", order.to_string()).env("SUDO_USER", "a").spawn().unwrap()) }
}

/// GitHub's worker: it reads its job from the pipe it is told of, writes down what it finds, and ends as it was told to.
const WORKER: &str = r#"#!/bin/bash
cd "$(dirname "$0")/.."
in=$2
number() { od -An -tu4 -N4 <&$in | tr -d ' '; }
number > kind.txt
head -c "$(number)" <&$in | iconv -f UTF-16LE -t UTF-8 > job.json
env > env.txt; id -un > who.txt; pwd > where.txt
if [ -e breaks ]; then exit 1; fi
if [ -e waits ]; then touch "$(cat waits)" started; number > told.txt; exit 103; fi
exit 100
"#;

fn git(at: &Path, args: &[&str]) -> String {
    let o = Command::new("git").current_dir(at).args(args).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn encoded(v: &Value) -> String { superci_core::crypto::b64(v.to_string().as_bytes()) }
fn decoded(s: &str) -> Vec<u8> { use base64::Engine; base64::engine::general_purpose::STANDARD.decode(s).unwrap() }

fn ended(mut child: std::process::Child) -> String {
    let until = Instant::now() + Duration::from_secs(60);
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let read = |r: &mut dyn Read| { let mut s = vec![]; r.read_to_end(&mut s).unwrap(); String::from_utf8_lossy(&s).into_owned() };
    std::thread::scope(|s| {
        let (o, e) = (s.spawn(move || read(&mut out)), s.spawn(move || read(&mut err)));
        while child.try_wait().unwrap().is_none() { if Instant::now() > until { child.kill().unwrap(); } std::thread::sleep(Duration::from_millis(20)) }
        let said = o.join().unwrap() + &e.join().unwrap();
        assert!(Instant::now() < until, "it did not end: {said}");
        said
    })
}

fn waits(what: impl Fn() -> bool) { let until = Instant::now() + Duration::from_secs(20); while !what() { assert!(Instant::now() < until, "it did not come"); std::thread::sleep(Duration::from_millis(20)) } }

/// One question to a stand-in, answered.
fn answer(mut s: std::net::TcpStream, there: &Mutex<There>) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let line = |r: &mut BufReader<std::net::TcpStream>| { let mut l = String::new(); r.read_line(&mut l).unwrap_or(0); l.trim_end().to_string() };
    let first = line(&mut r);
    let (mut length, mut l) = (0, line(&mut r));
    while !l.is_empty() {
        if let Some((k, v)) = l.split_once(':') { if k.eq_ignore_ascii_case("content-length") { length = v.trim().parse().unwrap() } }
        l = line(&mut r);
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).unwrap();
    let mut words = first.split(' ');
    let (method, at) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
    let (status, said) = says(method, at, &body, there);
    // (GitLab says in each answer how the job is there.)
    let more = if at.contains("/api/v4/jobs/") && Path::new(HOME).join("runner/cancel").exists() { "job-status: canceling\r\n" } else { "" };
    let _ = s.write_all(format!("HTTP/1.1 {status} OK\r\n{more}content-length: {}\r\nconnection: close\r\n\r\n", said.len()).as_bytes()).and_then(|()| s.write_all(&said));
}

fn says(method: &str, at: &str, body: &[u8], there: &Mutex<There>) -> (u16, Vec<u8>) {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let ok = |v: Value| (200, v.to_string().into_bytes());
    if at.ends_with("/git-upload-pack") {
        let repo = Path::new(HOME).join(at.trim_start_matches("/acme/").trim_end_matches(".git/git-upload-pack"));
        if !repo.exists() { return (404, b"Repository not found.".to_vec()) }
        let mut c = Command::new("git").args(["-c", "uploadpack.allowFilter=true", "-c", "uploadpack.allowAnySHA1InWant=true", "upload-pack", "--stateless-rpc"]).arg(&repo).env("GIT_PROTOCOL", "version=2").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        c.stdin.take().unwrap().write_all(body).unwrap();
        return (200, c.wait_with_output().unwrap().stdout)
    }
    // (Nothing for a runner at work, unless its job is cancelled: asked again after a moment, as GitHub answers.)
    if at.starts_with("/broker/message") && at.contains("status=Busy") {
        std::thread::sleep(Duration::from_millis(100));
        if !Path::new(HOME).join("runner/cancel").exists() { return (202, vec![]) }
        return ok(json!({ "messageId": 2, "messageType": "JobCancellation", "body": json!({ "jobId": "job-1", "timeout": "00:00:30" }).to_string() }))
    }
    let mut t = there.lock().unwrap();
    t.asked.push((format!("{method} {at}"), if v.is_null() { json!(String::from_utf8_lossy(body)) } else { v.clone() }));
    let url = t.at.clone();
    let piece = |n: &Value| n.as_u64().unwrap_or(0) as usize;
    match at.split('?').next().unwrap_or_default() {
        "/token" => ok(json!({ "access_token": "runner-token", "expires_in": 3600 })),
        "/broker/session" => ok(json!({ "sessionId": "s-1" })),
        "/broker/message" if t.given => (202, vec![]),
        "/broker/message" => { t.given = true; ok(json!({ "messageId": 1, "messageType": "RunnerJobRequest", "body": json!({ "runner_request_id": "r-1", "run_service_url": format!("{url}/run/") }).to_string() })) }
        "/run/acquirejob" => {
            let github = json!({ "repository": "acme/app", "sha": t.sha, "run_id": "7", "ref_type": "branch", "server_url": url, "event": { "repository": { "private": true } } });
            ok(json!({ "jobId": "job-1", "jobDisplayName": "test", "plan": { "planId": "plan-1" }, "contextData": { "github": superci_core::runner_service::context(&github) },
                "variables": { "system.github.token": { "value": "job-token", "isSecret": true }, "system.github.job": { "value": "test" }, "system.github.launch_endpoint": { "value": format!("{url}/launch/") } },
                "resources": { "endpoints": [{ "name": "SystemVssConnection", "url": format!("{url}/run/"), "authorization": { "parameters": { "AccessToken": "job-key" } } }] } }))
        }
        "/api/v4/jobs/request" if t.given => (204, vec![]),
        "/api/v4/jobs/request" => { t.given = true; (201, t.gitlab.to_string().into_bytes()) }
        "/api/v4/jobs/5/trace" => { t.log.push_str(&String::from_utf8_lossy(body)); (202, vec![]) }
        "/run/renewjob" => ok(json!({ "lockedUntil": "2026-12-24T01:00:00Z" })),
        "/launch/actions/build/plan-1/jobs/job-1/runnerresolve/actions" => ok(t.shared.clone()),
        "/may" => (200, t.may.clone().into_bytes()),
        "/plane/image" => {
            let prints: Vec<&str> = v["fingerprints"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let kept = prints.iter().rposition(|p| t.kept.iter().any(|k| k == p)).map_or(0, |n| n + 1);
            if v["has"].as_u64().is_none_or(|h| (h as usize) < kept) { ok(json!({ "ok": true, "go": "next" })) } else { ok(json!({ "ok": true, "key": prints.last() })) }
        }
        // (A cloud says at first that it is at it.)
        "/plane/image-snap" => {
            t.snaps += 1;
            if !t.keeps { return ok(json!({ "ok": false, "why": "Modal has no room" })) }
            if t.snaps % 2 == 1 { return ok(json!({ "ok": true })) }
            t.kept.push(v["key"].as_str().unwrap().into());
            ok(json!({ "ok": true, "done": true }))
        }
        "/plane/image-door" => { t.door = v["key"].as_str().unwrap().into(); ok(json!({ "ok": true })) }
        "/plane/image-next" => ok(json!({ "key": t.door, "taken": t.taken })),
        "/plane/image-give" => { t.pieces.push(v); ok(json!({ "ok": true })) }
        "/plane/image-take" => ok(json!({ "piece": t.pieces.get(piece(&v["n"])) })),
        "/plane/image-taken" => { t.taken = true; ok(json!({ "ok": true })) }
        _ => ok(json!({ "ok": true })),
    }
}

const API: &str = "FROM superci/ubuntu-26.04
ENV TOOL=/usr/local/tool PATH=/usr/local/tool:$PATH
WORKDIR /srv
WORKDIR api
COPY tool.sh notes/* /srv/tools/
COPY <<EOF said.txt
made by $TOOL
EOF
RUN id -un > who.txt
RUN echo \"$TOOL\" > where.txt; pwd >> where.txt; echo leftover > /tmp/leftover
";

fn api() -> [(&'static str, &'static str); 3] { [(".github/images/api/Dockerfile", API), (".github/images/api/tool.sh", "echo tool"), (".github/images/api/notes/a.txt", "a note")] }

#[test]
fn an_image_is_made_and_kept_and_the_next_container_that_has_it_does_the_job_at_once() {
    alone("an_image_is_made_and_kept_and_the_next_container_that_has_it_does_the_job_at_once", || {
        let w = World::new(&api());
        let said = w.container(&w.order("api"));
        let at = |f: &str| std::fs::read_to_string(Path::new("/srv").join(f)).unwrap_or_else(|e| panic!("{f}: {e}\n{said}"));
        assert_eq!((at("api/said.txt"), at("api/who.txt"), at("api/where.txt")), ("made by /usr/local/tool\n".into(), "runner\n".into(), "/usr/local/tool\n/srv/api\n".into()));
        assert_eq!((at("tools/tool.sh"), at("tools/a.txt")), ("echo tool".into(), "a note".into()));
        assert!(!Path::new("/tmp/leftover").exists());
        // Its worker was given the job, what the image sets, and what "Set up job" says of it.
        assert_eq!((w.read("kind.txt").trim(), w.read("who.txt").trim()), ("1", "runner"), "{said}");
        assert_eq!(serde_json::from_str::<Value>(&w.read("job.json")).unwrap()["jobId"], "job-1");
        let env = w.read("env.txt");
        assert!(env.contains("TOOL=/usr/local/tool\n") && env.contains("PATH=/usr/local/tool:") && !env.contains("SUPERCI_ORDER") && !env.contains("SUDO_USER"), "{env}");
        let info: Value = serde_json::from_str(&w.read(".setup_info")).unwrap();
        assert!(info[0]["group"].as_str().unwrap().starts_with("SuperCI image api (") && info[0]["detail"].as_str().unwrap().contains("RUN id -un > who.txt"), "{info}");
        // The disk was kept with what it has, before the job; and nobody ended the job but its worker.
        let snap = w.said("/plane/image-snap");
        assert_eq!((snap.len(), snap[0]["has"]["files"].as_str().unwrap().len()), (2, 16));
        assert!(said.contains("api is kept for the next jobs") && said.contains("Job test completed with result: Succeeded"), "{said}");
        assert_eq!(w.said("completejob"), [] as [Value; 0]);
        assert!(!w.said("renewjob").is_empty() && w.said("/may")[0].as_str().unwrap().contains("repo=acme%2Fapp"));
        let told = w.said("/plane/image-said");
        assert!(told.last().unwrap()["over"] == true && told.last().unwrap()["log"].as_str().unwrap().contains("api 7/7  RUN echo"), "{told:?}");
        // The next one started from that disk: nothing is made or kept.
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        let said = w.container(&w.order("api"));
        assert!(said.contains("api is kept: this container started from it.") && said.contains("Succeeded"), "{said}");
        assert_eq!((w.said("/plane/image-snap").len(), w.said("completejob").len()), (0, 0));
        // A folder on it: only that one's lines are run here.
        std::fs::create_dir_all(w.1.join("app/.github/images/more")).unwrap();
        std::fs::write(w.1.join("app/.github/images/more/Dockerfile"), "FROM api\nRUN echo more > /tmp/x; mv /tmp/x more.txt\n").unwrap();
        git(&w.1.join("app"), &["add", "-A"]);
        git(&w.1.join("app"), &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "more"]);
        let sha = git(&w.1.join("app"), &["rev-parse", "HEAD"]);
        w.set(|t| (t.given, t.asked, t.sha, t.keeps) = (false, vec![], sha, false));
        let said = w.container(&w.order("more"));
        assert!(said.contains("more 1/1  RUN echo more") && !said.contains("api 1/7") && said.contains("more is not kept for the next jobs: Modal has no room."), "{said}");
        assert_eq!((at("api/more.txt"), w.said("image-lost").len()), ("more\n".into(), 1));
    });
}

#[test]
fn a_container_with_another_disk_hands_the_job_to_one_with_the_right_one() {
    alone("a_container_with_another_disk_hands_the_job_to_one_with_the_right_one", || {
        let w = World::new(&api());
        // (Its disk is of another image: a line of what it is made of that this one's has not.)
        let file = Path::new("/var/lib/superci/image.json");
        std::fs::write(file, json!({ "parts": [{ "name": "api", "commit": "b", "fingerprint": "other", "from": "x", "lines": [] }] }).to_string()).unwrap();
        let first = w.program(&["--container"]).env("SUPERCI_ORDER", w.order("api").to_string()).spawn().unwrap();
        waits(|| !w.said("/plane/image-next").is_empty());
        std::fs::remove_file(file).unwrap();
        let mut order = w.order("api");
        (order["next"], order["jit"]) = (json!(true), json!(""));
        let said = w.container(&order);
        assert!(ended(first).contains("This container has another version of api: the job goes on in one that has the right disk."));
        assert!(said.contains("api 7/7") && said.contains("Succeeded"), "{said}");
        // (What the first said comes first in what is told.)
        assert!(w.said("/plane/image-said").last().unwrap()["log"].as_str().unwrap().contains("Job test of acme/app is taken; its image is api."));
        assert_eq!((w.said("completejob").len(), w.said("acquirejob").len()), (0, 1));
        // Nothing of the job's could be read on the way.
        assert!(!w.said("/plane/image-give").iter().any(|p| String::from_utf8_lossy(&decoded(p["data"].as_str().unwrap())).contains("job-token")));
    });
}

#[test]
fn a_job_that_cannot_have_its_image_ends_before_its_steps_with_why() {
    alone("a_job_that_cannot_have_its_image_ends_before_its_steps_with_why", || {
        let w = World::new(&[(".github/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\n\nRUN echo begins; echo 'error: no such package: left-pad' >&2; exit 4\n"), (".github/images/odd/Dockerfile", "FROM superci/ubuntu-26.04\nCOPY nothing /x\n"),
            (".github/images/mac/Dockerfile", "FROM superci/macos-26\n"), (".github/images/dated/Dockerfile", "FROM superci/ubuntu-26.04:20260101\nRUN true\n"), (".github/images/no/Dockerfile", "FROM superci/ubuntu-26.04\nEXPOSE 80\n")]);
        // Each: its title, what it says, and the line GitHub shows it on.
        let end = |order: &Value| {
            w.set(|t| (t.given, t.asked) = (false, vec![]));
            // (Each on a disk of its own.)
            let _ = std::fs::remove_file("/var/lib/superci/image.json");
            let said = w.container(order);
            let c = w.said("completejob");
            assert_eq!((c.len(), &c[0]["conclusion"], w.read("job.json")), (1, &json!("failed"), String::new()), "{said}");
            let a = &c[0]["annotations"][0];
            (a["title"].as_str().unwrap().to_string(), a["message"].as_str().unwrap().to_string(), a["path"].as_str().map(|p| (p.to_string(), a["startLine"].as_u64().unwrap())))
        };
        let at = |image: &str, line| Some((format!(".github/images/{image}/Dockerfile"), line));
        assert_eq!(end(&w.order("bad")), ("The image bad".into(), "error: no such package: left-pad (it ended with code 4)".into(), at("bad", 3)));
        let (_, why, line) = end(&w.order("odd"));
        assert_eq!((why.as_str(), line), ("there is no nothing in the image's folder", at("odd", 2)));
        let (_, why, line) = end(&w.order("no"));
        assert!(why.contains("EXPOSE") && line == at("no", 2), "{why}");
        let (_, why, _) = end(&w.order("mac"));
        assert!(why.contains("macos-26"), "{why}");
        let (_, why, _) = end(&w.order("dated"));
        assert!(why.contains("20260101"), "{why}");
        let (_, why, _) = end(&w.order("none"));
        assert!(why.contains("none"), "{why}");
        // Refused by the control plane, before its image is read; and for a reason the machine was started with.
        w.set(|t| t.may = "only main may use this queue".into());
        assert_eq!(end(&w.order("bad")), ("SuperCI did not run this job".into(), "only main may use this queue".into(), None));
        w.set(|t| t.may = "ok".into());
        let mut order = w.order("bad");
        order["why"] = json!("Cloudflare has no such disk");
        assert_eq!(end(&order).1, "Cloudflare has no such disk");
        // Another repository's that this one may not read, as GitHub says it.
        w.set(|t| t.shared = json!({ "errors": { "acme/images@v2": { "message": "Repository not found" } } }));
        let (_, why, _) = end(&w.order("acme/images/ios@v2"));
        assert!(why.contains("acme/images is not there, or is private to itself"), "{why}");
    });
}

#[test]
fn another_repositorys_image_is_read_with_the_sign_in_github_gives_for_it() {
    alone("another_repositorys_image_is_read_with_the_sign_in_github_gives_for_it", || {
        let w = World::new(&[("README.md", "app")]);
        let images = w.1.join("images");
        std::fs::create_dir_all(images.join("linux")).unwrap();
        std::fs::write(images.join("linux/Dockerfile"), "FROM superci/ubuntu-26.04\nENV SHARED=yes\n").unwrap();
        git(&images, &["init", "-q"]);
        git(&images, &["add", "-A"]);
        git(&images, &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "images"]);
        let sha = git(&images, &["rev-parse", "HEAD"]);
        w.set(|t| t.shared = json!({ "actions": { "acme/images@v2": { "resolved_sha": sha, "authentication": { "token": "an-hour" } } } }));
        let said = w.container(&w.order("acme/images/linux@v2"));
        assert!(said.contains("Succeeded") && w.read("env.txt").contains("SHARED=yes\n"), "{said}");
        assert_eq!(w.said("runnerresolve")[0], json!({ "actions": [{ "action": "acme/images", "version": "v2", "path": "linux" }] }));
    });
}

#[test]
fn a_cancelled_job_ends_so_while_its_image_is_made_and_in_its_steps() {
    alone("a_cancelled_job_ends_so_while_its_image_is_made_and_in_its_steps", || {
        let w = World::new(&[(".github/images/slow/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN touch {HOME}/runner/cancel; sleep 50 & sleep 50\n")), (".github/images/quick/Dockerfile", "FROM superci/ubuntu-26.04\nRUN true\n")]);
        let began = Instant::now();
        let said = w.container(&w.order("slow"));
        assert!(began.elapsed() < Duration::from_secs(20) && said.contains("cancelled while slow was being made"), "{said}");
        assert_eq!((w.said("completejob")[0]["conclusion"].as_str(), w.read("job.json")), (Some("canceled"), String::new()));
        // In its steps: the worker hears it, and ends the job itself.
        std::fs::remove_file(w.1.join("runner/cancel")).unwrap();
        std::fs::remove_file("/var/lib/superci/image.json").unwrap();
        std::fs::write(w.1.join("runner/waits"), "cancel").unwrap();
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        let said = w.container(&w.order("quick"));
        assert!(said.contains("completed with result: Canceled"), "{said}");
        assert_eq!((w.read("told.txt").trim(), w.said("completejob").len()), ("2", 0));
        // A machine that is told to go off says so to its worker.
        for f in ["cancel", "started"] { std::fs::remove_file(w.1.join("runner").join(f)).unwrap() }
        std::fs::write(w.1.join("runner/waits"), "elsewhere").unwrap();
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        let c = w.program(&["--container"]).env("SUPERCI_ORDER", w.order("quick").to_string()).spawn().unwrap();
        waits(|| w.1.join("runner/started").exists());
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM); }
        ended(c);
        assert_eq!(w.read("told.txt").trim(), "4");
    });
}

#[test]
fn a_machine_that_keeps_no_image_runs_its_lines_for_each_job_and_a_worker_that_breaks_is_told() {
    alone("a_machine_that_keeps_no_image_runs_its_lines_for_each_job_and_a_worker_that_breaks_is_told", || {
        let w = World::new(&api());
        let order = |o: Value| std::fs::write("/run/superci/order.json", o.to_string()).unwrap();
        let mut o = w.order("api");
        o["link"] = Value::Null;
        order(o);
        let said = ended(w.program(&[]).spawn().unwrap());
        assert!(said.contains("api 7/7") && said.contains("Listening for Jobs") && said.contains("Succeeded"), "{said}");
        // (What it was told is gone once it is read: the runner's keys are in it.)
        assert!(!Path::new("/run/superci/order.json").exists() && w.said("/plane").is_empty());
        assert!(ended(w.program(&[]).spawn().unwrap()).contains("/run/superci/order.json"));
        // With no image, the machine as it is; its worker breaks down, so GitHub is told here.
        w.put("breaks");
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        let mut o = w.order("");
        o["check"] = Value::Null;
        order(o);
        let said = ended(w.program(&[]).spawn().unwrap());
        assert!(said.contains("GitHub's runner stopped by itself in the job's machine (code 1)"), "{said}");
        let c = &w.said("completejob")[0];
        assert_eq!((c["conclusion"].as_str(), c["annotations"][0]["title"].as_str()), (Some("failed"), Some("The job's machine")));
    });
}

/// GitLab shows a job's log from its first moment: the making of its image is there, folded, and why the job ends before
/// its steps, which GitLab is told in its own words.
#[test]
fn a_gitlab_job_has_the_making_of_its_image_in_its_log_and_why_it_ends_before_its_steps() {
    alone("a_gitlab_job_has_the_making_of_its_image_in_its_log_and_why_it_ends_before_its_steps", || {
        let w = World::new(&[(".gitlab/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\nRUN echo begins\nRUN echo 'no such package: left-pad' >&2; exit 4\n"), (".gitlab/images/slow/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN touch {HOME}/runner/cancel; sleep 50\n"))]);
        let end = |order: Value| {
            let _ = std::fs::remove_file("/var/lib/superci/image.json");
            let said = w.container(&order);
            let (put, log) = (w.said("PUT /api/v4/jobs/5"), w.0.lock().unwrap().log.clone());
            let last = put.last().unwrap_or_else(|| panic!("{said}\n{log}"));
            assert_eq!((&last["state"], &last["token"]), (&json!("failed"), &json!("job-key")), "{said}");
            (last["failure_reason"].as_str().unwrap().to_string(), log)
        };
        let (why, log) = end(w.of_gitlab("bad", json!({ "image": { "name": "ruby:3.4" } })));
        assert_eq!(why, "script_failure", "{log}");
        let mut from = 0;
        for part in ["`image: ruby:3.4` is not used: the steps run on the machine itself, in bad, which the job's tag names.", "section_start:", "The image bad", "RUN echo begins", "begins", "no such package: left-pad", "section_end:", "ERROR: The image bad (.gitlab/images/bad/Dockerfile line 3): no such package: left-pad (it ended with code 4)"] {
            from += log[from..].find(part).unwrap_or_else(|| panic!("{part}: {log}")) + part.len();
        }
        // Containers beside it, which no machine starts; one of GitLab's own Macs' images, in the file in place of the tag.
        let (why, log) = end(w.of_gitlab("bad", json!({ "services": [{ "name": "postgres:17" }] })));
        assert!(why == "script_failure" && log.contains("`services:` are Docker containers, and this job's steps run on the machine itself, in bad"), "{log}");
        let (why, log) = end(w.of_gitlab("", json!({ "services": [{ "name": "postgres:17" }] })));
        assert!(why == "script_failure" && log.contains("install what they are in an image (.gitlab/images/NAME/Dockerfile)"), "{log}");
        let (_, log) = end(w.of_gitlab("", json!({ "image": { "name": "macos-27-xcode-27" } })));
        assert!(log.contains("write image=macos-27-xcode-27 there"), "{log}");
        let (_, log) = end(w.of_gitlab("gone", json!({})));
        assert!(log.contains("ERROR: ") && log.contains("gone"), "{log}");
        // Its machine's doing, in GitLab's words, so that `retry:` can go by it.
        let mut order = w.of_gitlab("bad", json!({}));
        order["why"] = json!("Modal has no such disk");
        let (why, log) = end(order);
        assert!(why == "runner_system_failure" && log.contains("Modal has no such disk"), "{why}: {log}");
        // Cancelled there while its image is made.
        let began = Instant::now();
        let (why, _) = end(w.of_gitlab("slow", json!({})));
        assert!(why == "job_canceled" && began.elapsed() < Duration::from_secs(40), "{why}");
        // None for this runner any more, as where another one took it.
        let order = w.of_gitlab("bad", json!({}));
        w.set(|t| t.given = true);
        let mut c = w.program(&["--container"]).env("SUPERCI_ORDER", order.to_string()).spawn().unwrap();
        waits(|| w.said("jobs/request").len() > 1);
        c.kill().unwrap();
        c.wait().unwrap();
        assert!(w.said("PUT ").is_empty());
    });
}
