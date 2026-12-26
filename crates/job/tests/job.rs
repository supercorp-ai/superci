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
/// Where a cloud's machine has its images' files, and its new root.
const DISK: &str = "/var/lib/superci-image";
const ANEW: &str = "/run/nextroot";

/// Runs `test` as root with folders of its own.
fn alone(name: &str, test: impl FnOnce()) {
    let own_network = name == GITLABS;
    if std::env::var_os("SUPERCI_ALONE").is_some() {
        if own_network { assert!(Command::new("ip").args(["link", "set", "lo", "up"]).status().unwrap().success()) }
        return test()
    }
    let Some(o) = apart(name, if own_network { &[("SUPERCI_STAND_IN_NETWORK", "own")] } else { &[] }) else { return };
    assert!(o.status.success(), "{}\n{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
}

/// The test with a network of its own: GitLab's cache is at one address on every machine, where the one of a run before
/// this may still answer.
const GITLABS: &str = "a_gitlab_jobs_steps_are_done_by_gitlabs_own_runner";

/// The test `name` of this very program so, with these in its environment; none where this machine does not let that be.
fn apart(name: &str, envs: &[(&str, &str)]) -> Option<std::process::Output> {
    let root = unsafe { libc::geteuid() } == 0;
    // (A flow has a network of its own besides.)
    let start = |c: &mut Command| { if !root { c.args(["-n", "unshare"]); } c.arg("--mount"); if !envs.is_empty() { c.arg("--net"); } };
    let program = if root { "unshare" } else { "sudo" };
    let mut can = Command::new(program);
    start(&mut can);
    if !can.args(["mount", "-t", "tmpfs", "tmpfs", "/tmp"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) { eprintln!("{name}: not run, as this machine gives no root with folders of its own"); return None }
    // (`/run` whole: whether systemd is there is each test's own to say.)
    let own = format!("mount -t tmpfs -o mode=755 tmpfs /run || exit 9; for d in /tmp /srv /opt/superci /var/lib/superci {DISK}; do mkdir -p $d && mount -t tmpfs -o mode=1777 tmpfs $d || exit 9; done; mkdir -m 1777 /run/superci {HOME}; exec env \"$@\"");
    let mut c = Command::new(program);
    start(&mut c);
    let coverage = std::env::vars().filter(|(k, _)| k.starts_with("SUPERCOV_") || k.starts_with("LLVM_")).map(|(k, v)| format!("{k}={v}"));
    let envs = envs.iter().map(|(k, v)| format!("{k}={v}"));
    Some(c.args(["--propagation", "private", "sh", "-c", &own, "sh"]).args(coverage).args(envs).arg("SUPERCI_ALONE=1").arg(std::env::current_exe().unwrap()).args([name, "--exact", "--nocapture"]).output().unwrap())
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
    /// The working tree a run from a computer was started with, packed.
    tree: Vec<u8>,
    /// The words of the control plane: whether the job may run, and what it keeps (the last fingerprint of each disk).
    may: String, kept: Vec<String>, keeps: bool, snaps: usize,
    /// A job left for another container: the key it is sealed to, its pieces, and whether it was taken.
    door: String, pieces: Vec<Value>, taken: bool,
    given: bool,
    /// The job as GitLab gives it, and its log there.
    gitlab: Value, log: String,
    /// What a cloud's machine sent to be kept: each image's layer by its fingerprint (its pieces: size and hash), and the
    /// bucket's objects. `down`: what is not answered now (a part of its address).
    layers: Vec<(String, Vec<Value>)>, bucket: std::collections::BTreeMap<String, Vec<u8>>, down: String,
    /// What is not there any more (a part of its address), and how often a runner at work asked whether its job goes on.
    gone: String, busy: usize,
    /// Where the repository's large files are.
    large: Value,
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

    /// Another repository beside it, `acme/NAME`, its commit named v2.
    fn another(&self, name: &str, files: &[(&str, &str)]) {
        let at = self.1.join(name);
        for (path, text) in files { std::fs::create_dir_all(at.join(path).parent().unwrap()).unwrap(); std::fs::write(at.join(path), text).unwrap() }
        git(&at, &["init", "-q"]);
        git(&at, &["add", "-A"]);
        git(&at, &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "images"]);
        git(&at, &["tag", "v2"]);
    }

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

    /// No machine any more, and nothing of one: what is started next is started in a container.
    fn no_machine(&self) {
        for at in [ANEW, DISK] { let _ = Command::new("umount").args(["-R", "-l", at]).stderr(Stdio::null()).status(); }
        let _ = std::fs::remove_dir_all("/run/systemd");
        assert!(Command::new("mount").args(["-t", "tmpfs", "tmpfs", DISK]).status().unwrap().success());
    }

    /// This machine as a cloud's that was just started: nothing of another job on it, and systemd, stood in for.
    fn machine(&self) {
        for at in [ANEW, DISK] { let _ = Command::new("umount").args(["-R", "-l", at]).stderr(Stdio::null()).status(); }
        // (Empty once nothing is mounted there. With what it has never: this machine's own folders are in it.)
        let _ = std::fs::remove_dir(ANEW);
        assert!(!Path::new(ANEW).exists());
        for at in ["/run/superci", "/run/systemd"] { let _ = std::fs::remove_dir_all(at); }
        for at in ["/run/superci", "/run/systemd/system", HOME] { std::fs::create_dir_all(at).unwrap() }
        assert!(Command::new("mount").args(["-t", "tmpfs", "tmpfs", DISK]).status().unwrap().success());
        let all = |at: &Path, mode: u32| std::fs::set_permissions(at, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
        let put = |at: PathBuf, text: &str, mode: u32| { std::fs::create_dir_all(at.parent().unwrap()).unwrap(); std::fs::write(&at, text).unwrap(); all(&at, mode) };
        std::fs::copy(env!("CARGO_BIN_EXE_superci-job"), "/run/superci/superci-job").unwrap();
        put("/run/superci/start.sh".into(), &format!("#!/bin/bash\n/run/superci/superci-job make || {{ systemctl poweroff; exit; }}\nrunuser -u runner -- env PATH=\"$PATH\" /run/superci/superci-job work Runner.Listener --runner={HOME}/runner\n/run/superci/superci-job sent\n"), 0o755);
        put(self.1.join("tools/systemctl"), SYSTEMCTL, 0o755);
        put(self.1.join("tools/mount"), MOUNT, 0o755);
        let _ = std::fs::remove_dir_all(self.1.join("systemd"));
        for (f, text) in [("asked", ""), ("coming", "activating\n"), ("failed", ""), ("running", "cron.service loaded active running Cron\n"), ("wanted", "default.target\n  cron.service\n  docker.service\n")] { put(self.1.join("systemd").join(f), text, 0o666) }
        all(&self.1.join("systemd"), 0o777);
    }
    /// What systemd was asked on it.
    fn systemd(&self) -> String { std::fs::read_to_string(self.1.join("systemd/asked")).unwrap() }
    /// One of its files, for a test's own turn of things.
    fn turn(&self, name: &str, text: &str) { std::fs::write(self.1.join("systemd").join(name), text).unwrap() }

    /// Such a machine's start script runs, with this for it to do, and again in its new root once it started anew there.
    fn starts(&self, order: &Value) -> String {
        std::fs::write("/run/superci/order.json", order.to_string()).unwrap();
        let path = format!("{}:{}", self.1.join("tools").display(), std::env::var("PATH").unwrap());
        let of = |c: &mut Command| ended(c.env("PATH", &path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
        let said = of(Command::new("/run/superci/superci-job").arg("begin"));
        if std::fs::remove_file(self.1.join("systemd/anew")).is_err() { return said }
        // (What systemd puts there itself, and where a coverage run writes.)
        let its = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap().to_path_buf();
        let measured = std::env::vars().filter(|(k, v)| (k.starts_with("SUPERCOV_") || k.starts_with("LLVM_")) && v.starts_with('/')).filter_map(|(_, v)| Path::new(&v).ancestors().find(|p| p.is_dir()).map(Path::to_path_buf));
        for at in ["/proc", "/dev", "/sys", "/run", "/tmp", "/var/tmp"].map(PathBuf::from).into_iter().chain([its]).chain(measured).filter(|p| p != Path::new("/")) {
            let to = Path::new(ANEW).join(at.strip_prefix("/").unwrap());
            std::fs::create_dir_all(&to).unwrap();
            assert!(Command::new("mount").arg("--bind").arg(&at).arg(&to).status().unwrap().success(), "{}", at.display());
        }
        said + &of(Command::new("chroot").args([ANEW, "/bin/bash", "/run/superci/start.sh"]))
    }

    /// A container of a cloud's starts for this order; what it said.
    fn container(&self, order: &Value) -> String { ended(self.program(&["--container"]).env("SUPERCI_ORDER", order.to_string()).env("SUPERCI_ANOTHER", "a").env("SUDO_USER", "a").spawn().unwrap()) }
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

/// systemd on a cloud's machine, stood in for: what it was asked is written down. A soft reboot ends who asked for it, as
/// there. What runs, what starts with the machine and what is on its way up or failed are files, which a line may change.
const SYSTEMCTL: &str = r#"#!/bin/bash
cd /run/superci-test/systemd
echo "$*" >> asked
if [ -e "broken-$1" ]; then echo "$1 is broken" >&2; exit 1; fi
case "$1" in
  soft-reboot) [ -e idle-soft-reboot ] || { touch anew; kill -9 $PPID; };;
  list-units) cat running;;
  list-dependencies) cat wanted;;
  is-failed) grep -qx -- "$2" failed;;
  is-active) cat coming; : > coming;;
esac
"#;

/// This machine's own `mount`; where its kernel has no EROFS, a layer's files are laid out in place of it.
const MOUNT: &str = r#"#!/bin/bash
if [ -e /run/superci-test/systemd/broken-mount ]; then echo "mount: no room" >&2; exit 32; fi
if /usr/bin/mount "$@" 2>/tmp/mount-said; then exit; fi
if [ "$2" = erofs ]; then d=$(mktemp -d -p /var/lib/superci-image) && fsck.erofs --extract=$d/all "$5" >/dev/null && exec /usr/bin/mount --bind $d/all "$6"; fi
cat /tmp/mount-said >&2; exit 32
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
        { let mut t = there.lock().unwrap(); t.busy += 1; if t.down == "status=Busy" { return (500, b"down".to_vec()) } }
        if !Path::new(HOME).join("runner/cancel").exists() { return (202, vec![]) }
        return ok(json!({ "messageId": 2, "messageType": "JobCancellation", "body": json!({ "jobId": "job-1", "timeout": "00:00:30" }).to_string() }))
    }
    let mut t = there.lock().unwrap();
    if let Some(object) = at.strip_prefix("/bucket/") {
        if t.down == "/bucket/" { return (500, vec![]) }
        if method == "PUT" { t.bucket.insert(object.into(), body.to_vec()); return (200, vec![]) }
        return t.bucket.get(object).map_or((404, vec![]), |b| (200, b.clone()))
    }
    t.asked.push((format!("{method} {at}"), if v.is_null() { json!(String::from_utf8_lossy(body)) } else { v.clone() }));
    let url = t.at.clone();
    let piece = |n: &Value| n.as_u64().unwrap_or(0) as usize;
    if !t.down.is_empty() && at.contains(&t.down) { return (500, b"down".to_vec()) }
    if !t.gone.is_empty() && at.contains(&t.gone) { return (404, b"gone".to_vec()) }
    match at.split('?').next().unwrap_or_default() {
        "/token" => ok(json!({ "access_token": "runner-token", "expires_in": 3600 })),
        // (AWS, asked by a spot machine about itself: it is taken back at the second look.)
        "/metadata/api/token" => (200, b"a-token".to_vec()),
        "/metadata/meta-data/spot/instance-action" if t.asked.iter().filter(|(a, _)| a.contains("instance-action")).count() < 2 => (404, vec![]),
        "/broker/session" => ok(json!({ "sessionId": "s-1" })),
        "/broker/message" if t.given => (202, vec![]),
        "/broker/message" => { t.given = true; ok(json!({ "messageId": 1, "messageType": "RunnerJobRequest", "body": json!({ "runner_request_id": "r-1", "run_service_url": format!("{url}/run/") }).to_string() })) }
        "/run/acquirejob" => {
            let github = json!({ "repository": "acme/app", "sha": t.sha, "run_id": "7", "ref_type": "branch", "server_url": url, "event": { "repository": { "private": true } } });
            let mut job = json!({ "jobId": "job-1", "jobDisplayName": "test", "plan": { "planId": "plan-1" }, "contextData": { "github": superci_core::runner_service::context(&github) },
                "variables": { "system.github.token": { "value": "job-token", "isSecret": true }, "system.github.job": { "value": "test" }, "system.github.launch_endpoint": { "value": format!("{url}/launch/") } },
                "resources": { "endpoints": [{ "name": "SystemVssConnection", "url": format!("{url}/run/"), "authorization": { "parameters": { "AccessToken": "job-key" } } }] } });
            if !t.tree.is_empty() { job["variables"][superci_core::runner_service::TREE] = json!({ "value": r#"{"parts":1,"layered":false}"# }) }
            ok(job)
        }
        "/run/superci/tree" => (200, t.tree.clone()),
        "/api/v4/jobs/request" if t.given => (204, vec![]),
        "/api/v4/jobs/request" => { t.given = true; (201, t.gitlab.to_string().into_bytes()) }
        "/api/v4/jobs/5/trace" => { t.log.push_str(&String::from_utf8_lossy(body)); (202, vec![]) }
        "/run/renewjob" => ok(json!({ "lockedUntil": "2026-12-24T01:00:00Z" })),
        "/launch/actions/build/plan-1/jobs/job-1/runnerresolve/actions" => ok(t.shared.clone()),
        "/acme/app.git/info/lfs/objects/batch" => ok(t.large.clone()),
        "/may" => (200, t.may.clone().into_bytes()),
        // (A cloud's machine, which says nothing of a disk: what is kept is given with its pieces' addresses.)
        "/plane/image" if v.get("has").is_none() => {
            let prints: Vec<&str> = v["fingerprints"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let layers: Vec<Value> = prints.iter().map_while(|p| t.layers.iter().find(|l| l.0 == *p)).map(|(p, pieces)| json!({ "pieces": pieces.iter().enumerate().map(|(n, s)| json!({ "url": format!("{url}/bucket/{p}-{n}"), "size": s[0], "sha256": s[1] })).collect::<Vec<_>>() })).collect();
            // (A cancel is heard while this is asked.)
            if Path::new(HOME).join("runner/cancel").exists() { drop(t); std::thread::sleep(Duration::from_secs(1)) }
            ok(json!({ "ok": true, "have": layers.len(), "layers": layers, "key": prints.last() }))
        }
        "/plane/image-keep" if !t.keeps => ok(json!({ "ok": false, "why": "the cache is full" })),
        "/plane/image-keep" => {
            let (key, pieces) = (v["key"].as_str().unwrap().to_string(), v["pieces"].as_array().unwrap().clone());
            let urls: Vec<String> = (0..pieces.len()).map(|n| format!("{url}/bucket/{key}-{n}")).collect();
            t.layers.retain(|l| l.0 != key);
            t.layers.push((key, pieces));
            ok(json!({ "ok": true, "urls": urls }))
        }
        "/plane/image" => {
            let prints: Vec<&str> = v["fingerprints"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let kept = prints.iter().rposition(|p| t.kept.iter().any(|k| k == p)).map_or(0, |n| n + 1);
            if v["has"].as_u64().is_none_or(|h| (h as usize) < kept) { ok(json!({ "ok": true, "go": "next" })) } else { ok(json!({ "ok": true, "key": prints.last() })) }
        }
        // (A cloud says at first that it is at it.)
        "/plane/image-snap" => {
            t.snaps += 1;
            // (The job is cancelled while its cloud is at it.)
            if std::fs::remove_file(Path::new(HOME).join("runner/cancels")).is_ok() { std::fs::write(Path::new(HOME).join("runner/cancel"), "").unwrap(); drop(t); std::thread::sleep(Duration::from_secs(1)); return ok(json!({ "ok": true })) }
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
        // (What a line mounted in the folder for temporary files is not cleared with it: it is another folder's.)
        for d in ["/srv/another", "/tmp/mounted/in"] { std::fs::create_dir_all(d).unwrap() }
        std::fs::write("/srv/another/file", "whole").unwrap();
        assert!(Command::new("mount").args(["--bind", "/srv/another", "/tmp/mounted/in"]).status().unwrap().success());
        let said = w.container(&w.order("api"));
        let at = |f: &str| std::fs::read_to_string(Path::new("/srv").join(f)).unwrap_or_else(|e| panic!("{f}: {e}\n{said}"));
        assert_eq!((at("api/said.txt"), at("api/who.txt"), at("api/where.txt")), ("made by /usr/local/tool\n".into(), "runner\n".into(), "/usr/local/tool\n/srv/api\n".into()));
        assert_eq!((at("tools/tool.sh"), at("tools/a.txt")), ("echo tool".into(), "a note".into()));
        assert!(!Path::new("/tmp/leftover").exists());
        assert_eq!(at("another/file"), "whole");
        // Its worker was given the job, what the image sets, and what "Set up job" says of it.
        assert_eq!((w.read("kind.txt").trim(), w.read("who.txt").trim()), ("1", "runner"), "{said}");
        assert_eq!(serde_json::from_str::<Value>(&w.read("job.json")).unwrap()["jobId"], "job-1");
        let env = w.read("env.txt");
        assert!(env.contains("TOOL=/usr/local/tool\n") && env.contains("PATH=/usr/local/tool:") && !env.contains("SUPERCI_ORDER") && !env.contains("SUPERCI_ANOTHER") && !env.contains("SUDO_USER"), "{env}");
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
            (".github/images/mac/Dockerfile", "FROM superci/macos-26\n"), (".github/images/dated/Dockerfile", "FROM superci/ubuntu-26.04:20260101\nRUN true\n"), (".github/images/no/Dockerfile", "FROM superci/ubuntu-26.04\nEXPOSE 80\n"),
            (".github/images/many/Dockerfile", "FROM superci/ubuntu-26.04\nCOPY *.txt /all\n"), (".github/images/many/a.txt", "a"), (".github/images/many/b.txt", "b"),
            (".github/images/unset/Dockerfile", "FROM superci/ubuntu-26.04\nENV GREETING=${NAME:?has no value}\n"), (".github/images/bare/notes.txt", "no Dockerfile here"),
            (".github/images/shut/Dockerfile", "FROM superci/ubuntu-26.04\nCOPY <<EOF /proc/nothing/here\nx\nEOF\n")]);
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
        assert!(why.contains("20260101") && why.contains("Leave the day out for the newest"), "{why}");
        let mut order = w.order("dated");
        order["day"] = json!("20260215");
        let (_, why, _) = end(&order);
        assert!(why.contains("the job's machine has the one of 20260215. Write :20260215, or leave it out for the newest"), "{why}");
        let (_, why, line) = end(&w.order("many"));
        assert_eq!((why.as_str(), line), ("*.txt is several files: a folder to put them in ends with a slash", at("many", 2)));
        let (_, why, line) = end(&w.order("unset"));
        assert!(why.contains("has no value") && line == at("unset", 2), "{why}");
        let (_, why, _) = end(&w.order("bare"));
        assert!(why.contains("Dockerfile"), "{why}");
        let (_, why, line) = end(&w.order("shut"));
        assert!(why.starts_with("/proc/nothing") && line == at("shut", 2), "{why}");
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
fn a_run_from_a_computers_image_is_made_of_the_working_tree_it_was_started_with() {
    alone("a_run_from_a_computers_image_is_made_of_the_working_tree_it_was_started_with", || {
        let w = World::new(&api());
        // (On the computer the folder says another thing than the commit does.)
        std::fs::write(w.1.join("app/.github/images/api/tool.sh"), "echo mine").unwrap();
        std::fs::create_dir_all(w.1.join("app/.github/images/broken")).unwrap();
        std::fs::write(w.1.join("app/.github/images/broken/Dockerfile"), "FROM superci/ubuntu-26.04\nRUN echo almost && no-such-program\n").unwrap();
        let tree = Command::new("tar").current_dir(w.1.join("app")).args(["-czf", "-", ".github"]).output().unwrap().stdout;
        w.set(|t| (t.tree, t.shared) = (tree, json!({ "errors": { "acme/images@v2": { "message": "Repository not found" } } })));
        let said = w.container(&w.order("api"));
        assert!(w.read("job.json").contains("job-1") && w.said("completejob").is_empty() && w.said("upload-pack").is_empty(), "{said}");
        assert_eq!(std::fs::read_to_string("/srv/tools/tool.sh").unwrap(), "echo mine");
        assert!(w.read(".setup_info").contains("SuperCI image api (not committed)"), "{}", w.read(".setup_info"));
        // A line that breaks: what it wrote is told with the job's end, after which nothing more is taken of it.
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        let _ = std::fs::remove_file("/var/lib/superci/image.json");
        w.container(&w.order("broken"));
        let over = &w.said("completejob")[0]["annotations"][0];
        assert!(over["message"].as_str().unwrap().contains("no-such-program") && over["log"].as_str().unwrap().contains("Z almost\n"), "{over}");
        // Another repository's that anyone may not read: what to do is said.
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        let _ = std::fs::remove_file("/var/lib/superci/image.json");
        w.container(&w.order("acme/images/ios@v2"));
        let why = w.said("completejob")[0]["annotations"][0]["message"].as_str().unwrap().to_string();
        assert!(why.starts_with("acme/images/ios@v2 cannot be read: ") && why.ends_with("superci runs create --secret=GITHUB_TOKEN=…"), "{why}");
        // One that anyone may read, made on the folder beside it there; and one that has none beside it.
        w.another("more", &[("linux/Dockerfile", "FROM superci/ubuntu-26.04\nENV SHARED=yes\n"), ("twice/Dockerfile", "FROM linux\nENV TWICE=yes\n")]);
        w.another("one", &[("Dockerfile", "FROM linux\n")]);
        let next = |image: &str| { w.set(|t| (t.given, t.asked) = (false, vec![])); let _ = std::fs::remove_file("/var/lib/superci/image.json"); w.container(&w.order(image)) };
        let said = next("acme/more/twice@v2");
        assert!(said.contains("Succeeded") && w.read("env.txt").contains("SHARED=yes\n") && w.read("env.txt").contains("TWICE=yes\n"), "{said}");
        next("acme/one@v2");
        assert!(w.said("completejob")[0]["annotations"][0]["message"].as_str().unwrap().contains("there is no folder beside this one to make it on (linux)"));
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
        let [api, tool, note] = api();
        let w = World::new(&[api, tool, note, (".github/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\nRUN exit 4\n")]);
        let order = |o: Value| std::fs::write("/run/superci/order.json", o.to_string()).unwrap();
        // (What the machine's start had for the runner: its worker has it too.)
        std::fs::write(w.1.join("runner/.env"), "MINE=1\nno setting\n=none\n").unwrap();
        let mut o = w.order("api");
        o["link"] = Value::Null;
        order(o);
        let said = ended(w.program(&[]).spawn().unwrap());
        assert!(said.contains("api 7/7") && said.contains("Listening for Jobs") && said.contains("Succeeded") && w.read("env.txt").lines().any(|l| l == "MINE=1"), "{said}");
        // (What it was told is gone once it is read: the runner's keys are in it.)
        assert!(!Path::new("/run/superci/order.json").exists() && w.said("/plane").is_empty());
        assert!(ended(w.program(&[]).spawn().unwrap()).contains("/run/superci/order.json"));
        // One whose line fails, and one for another system: the job ends before its steps.
        std::fs::remove_file(w.1.join("runner/job.json")).unwrap();
        for (image, base, why) in [("bad", "ubuntu-26.04", "it ended with code 4"), ("api", "ubuntu-24.04", "This is made on ubuntu-26.04, and the job's machine is ubuntu-24.04")] {
            w.set(|t| (t.given, t.asked) = (false, vec![]));
            let mut o = w.order(image);
            o["base"] = json!(base);
            order(o);
            let said = ended(w.program(&[]).spawn().unwrap());
            assert!(w.said("completejob")[0]["annotations"][0]["message"].as_str().unwrap().contains(why) && w.read("job.json").is_empty() && !said.contains("Listening for Jobs"), "{said}");
        }
        // One that GitHub does not let take its job: its control plane is told why.
        w.set(|t| (t.given, t.asked, t.down) = (false, vec![], "/broker/session".into()));
        order(w.order("api"));
        let said = ended(w.program(&[]).spawn().unwrap());
        assert!(w.said("/plane").iter().any(|s| s.to_string().contains("500")) && w.said("acquirejob").is_empty() && !said.contains("Listening for Jobs"), "{said}\n{:?}", w.said("/plane"));
        w.set(|t| t.down.clear());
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

/// What a job's machine asks may be lost on the way, or its job be gone: asked again, or ended.
#[test]
fn a_question_lost_on_the_way_is_asked_again_and_a_job_that_is_gone_is_ended() {
    alone("a_question_lost_on_the_way_is_asked_again_and_a_job_that_is_gone_is_ended", || {
        let w = World::new(&[(".github/images/slow/Dockerfile", "FROM superci/ubuntu-26.04\nRUN sleep 50\n"), (".github/images/quick/Dockerfile", "FROM superci/ubuntu-26.04\nCOPY . /srv/quick/\nRUN printf '\\033[31mred\\033[0m\\n'\n"),
            (".github/images/red/Dockerfile", "FROM superci/ubuntu-26.04\nRUN printf '\\033[1;31merror: no such package\\033[0m\\n'; exit 4\n"), (".github/images/quick/a.txt", "a")]);
        let app = w.1.join("app");
        std::os::unix::fs::symlink("a.txt", app.join(".github/images/quick/b.txt")).unwrap();
        git(&app, &["add", "-A"]);
        git(&app, &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "a link"]);
        let sha = git(&app, &["rev-parse", "HEAD"]);
        w.set(|t| t.sha = sha);
        let disk = |is: Option<&str>| { let f = Path::new("/var/lib/superci/image.json"); match is { Some(text) => std::fs::write(f, text).unwrap(), None => { let _ = std::fs::remove_file(f); } } };
        let begins = |image: &str, down: &str| { w.set(|t| (t.given, t.asked, t.busy, t.down, t.gone) = (false, vec![], 0, down.into(), String::new())); w.program(&["--container"]).env("SUPERCI_ORDER", w.order(image).to_string()).spawn().unwrap() };
        let up = || w.set(|t| t.down.clear());

        // The wait for its job, once; that it goes on, and whether it is cancelled.
        let c = begins("quick", "/broker/message");
        waits(|| !w.said("/broker/message").is_empty());
        w.set(|t| t.down = "/run/renewjob".into());
        let said = ended(c);
        assert!(said.contains("asked again") && said.contains("GitHub was not told that the job goes on") && said.contains("Succeeded"), "{said}");
        // (A link of the image's folder is one there.)
        assert_eq!((std::fs::read_link("/srv/quick/b.txt").unwrap(), std::fs::read_to_string("/srv/quick/b.txt").unwrap()), ("a.txt".into(), "a".to_string()));
        std::fs::write(w.1.join("runner/waits"), "elsewhere").unwrap();
        let c = begins("quick", "status=Busy");
        waits(|| w.1.join("runner/started").exists() && w.0.lock().unwrap().busy > 0);
        up();
        w.put("cancel");
        let said = ended(c);
        assert!(said.contains("completed with result: Canceled") && w.read("told.txt").trim() == "2", "{said}");
        for f in ["cancel", "started", "waits", "job.json"] { std::fs::remove_file(w.1.join("runner").join(f)).unwrap() }
        // GitHub that takes no runner in: no job is taken, and that is said.
        let said = ended(begins("quick", "/broker/session"));
        assert_eq!((w.said("/broker/session").len(), w.said("acquirejob").len(), said.contains("Listening for Jobs")), (4, 0, false), "{said}");

        // A job GitHub has no more: its image is not made to the end.
        disk(None);
        let c = begins("slow", "");
        w.set(|t| t.gone = "/run/renewjob".into());
        let began = Instant::now();
        let said = ended(c);
        assert!(began.elapsed() < Duration::from_secs(20) && said.contains("GitHub has no such job any more") && said.contains("cancelled while slow was being made"), "{said}");

        // Its control plane, which says nothing of this disk, nor of another container; or the job is cancelled meanwhile.
        let other = json!({ "parts": [{ "name": "quick", "commit": "b", "fingerprint": "other", "from": "x", "lines": [] }] }).to_string();
        let why = |c| { let said = ended(c); w.said("completejob").first().and_then(|c| c["annotations"][0]["message"].as_str().map(str::to_string)).unwrap_or(said) };
        for down in ["/plane/image", "/plane/image-next"] {
            disk(Some(&other));
            let why = why(begins("quick", down));
            assert!(why.starts_with("The image quick has no machine to be made on: "), "{down}: {why}");
        }
        disk(Some(&other));
        let c = begins("quick", "");
        waits(|| !w.said("/plane/image-next").is_empty());
        w.put("cancel");
        let said = ended(c);
        assert!(said.contains("cancelled while quick was being made") && w.said("completejob")[0]["conclusion"] == "canceled", "{said}");
        std::fs::remove_file(w.1.join("runner/cancel")).unwrap();
        // The disk that is not kept, for want of an answer: the job is done all the same.
        disk(None);
        w.set(|t| t.kept.clear());
        let said = ended(begins("quick", "/plane/image-snap"));
        assert!(said.contains("quick is not kept for the next jobs: ") && said.contains("Succeeded"), "{said}");
        // What a line said in colour is told without.
        disk(None);
        assert_eq!(why(begins("red", "")), "error: no such package (it ended with code 4)");
    });
}

/// GitLab shows a job's log from its first moment: the making of its image is there, folded, and why the job ends before
/// its steps, which GitLab is told in its own words.
#[test]
fn a_gitlab_job_has_the_making_of_its_image_in_its_log_and_why_it_ends_before_its_steps() {
    alone("a_gitlab_job_has_the_making_of_its_image_in_its_log_and_why_it_ends_before_its_steps", || {
        let w = World::new(&[(".gitlab/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\nRUN echo begins\nRUN echo 'no such package: left-pad' >&2; exit 4\n"), (".gitlab/images/slow/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN touch {HOME}/runner/cancel; sleep 50\n")), (".gitlab/images/long/Dockerfile", "FROM superci/ubuntu-26.04\nRUN sleep 50\n")]);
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
        std::fs::remove_file(w.1.join("runner/cancel")).unwrap();
        // Its log, which GitLab did not take at first, is there whole; and a job GitLab has no more is ended.
        let order = w.of_gitlab("bad", json!({}));
        let _ = std::fs::remove_file("/var/lib/superci/image.json");
        w.set(|t| t.down = "/api/v4/jobs/request".into());
        let c = w.program(&["--container"]).env("SUPERCI_ORDER", order.to_string()).spawn().unwrap();
        waits(|| !w.said("/api/v4/jobs/request").is_empty());
        w.set(|t| t.down = "/trace".into());
        waits(|| w.said("/trace").len() > 1);
        w.set(|t| t.down.clear());
        let said = ended(c);
        let log = w.0.lock().unwrap().log.clone();
        let mut from = 0;
        for part in ["The image bad", "RUN echo begins", "no such package: left-pad", "section_end:", "ERROR: "] { from += log[from..].find(part).unwrap_or_else(|| panic!("{part}: {log}\n{said}")) + part.len(); }
        assert!(said.contains("asked again") && said.contains("the job's log at GitLab: "), "{said}");
        let order = w.of_gitlab("long", json!({}));
        w.set(|t| t.gone = "/api/v4/jobs/5".into());
        let began = Instant::now();
        let said = w.container(&order);
        assert!(began.elapsed() < Duration::from_secs(40) && said.contains("cancelled while long was being made"), "{said}");
        w.set(|t| t.gone.clear());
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

/// A cloud's machine with systemd: the job is taken, the machine starts anew in its image, what is not kept of that is
/// made and sent to be kept beside the job. The next machine has it at once; one on which it does not come whole makes it.
#[test]
fn a_clouds_machine_starts_anew_in_its_jobs_image_and_the_next_one_has_it_at_once() {
    alone("a_clouds_machine_starts_anew_in_its_jobs_image_and_the_next_one_has_it_at_once", || {
        let file = format!("FROM superci/ubuntu-26.04\nENV TOOL=/opt/app\nWORKDIR /opt/app\nCOPY tool.sh .\nRUN sh tool.sh > made.txt; head -c 40000000 /dev/urandom > large.bin; echo left > /tmp/left\nRUN echo 'redis-server.service loaded active running Redis' >> {HOME}/systemd/running; echo '  redis-server.service' >> {HOME}/systemd/wanted; for s in user@1001 systemd-timesyncd; do echo \"$s.service loaded active running It\" >> {HOME}/systemd/running; done\n");
        let w = World::new(&[(".github/images/api/Dockerfile", &file), (".github/images/api/tool.sh", "echo made by the tool")]);
        // (Built without `mkfs.erofs`, as a plain `cargo test` is: nothing is kept, and that is said.)
        let keeps = !Command::new(env!("CARGO_BIN_EXE_superci-job")).arg("licenses").output().unwrap().stdout.is_empty();
        let new = |f: &str| std::fs::read_to_string(Path::new(ANEW).join("opt/app").join(f)).unwrap_or_default();
        let again = |w: &World| { w.machine(); w.set(|t| (t.given, t.asked) = (false, vec![])) };

        w.machine();
        let said = w.starts(&w.order("api"));
        for part in ["The machine starts anew in it.", "api 5/5", "api is there.", "Listening for Jobs", "Job test completed with result: Succeeded"] { assert!(said.contains(part), "{part}: {said}") }
        assert!(!said.contains("is kept: fetched"), "nothing was: {said}");
        assert_eq!((new("made.txt").as_str(), Path::new("/opt/app").exists(), Path::new("/tmp/left").exists()), ("made by the tool\n", false, false), "{said}");
        let env = w.read("env.txt");
        assert!(env.contains("TOOL=/opt/app\n") && w.read("who.txt").trim() == "runner", "{env}");
        // Its cloud's own setup does not start again, nor Docker while the image is made; what a line started is stopped to
        // be kept whole, and started again.
        let asked = w.systemd();
        for part in ["kill -s KILL amazon-ssm-agent.service", "reset-failed cloud-init-local.service", "stop redis-server.service", "daemon-reload", "start --no-block docker.service", "start redis-server.service", "is-active docker.service"] { assert!(asked.contains(part), "{part}: {asked}") }
        // (Waited for till it is up: asked again while it is on its way.)
        assert!(asked.lines().filter(|l| l.starts_with("is-active")).count() > 1, "{asked}");
        // The machine goes off once what is on its way to the bucket is there.
        std::fs::write("/run/superci/sending.json", "{}").unwrap();
        let mut waits = Command::new(env!("CARGO_BIN_EXE_superci-job")).arg("sent").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
        std::thread::sleep(Duration::from_millis(700));
        assert!(waits.try_wait().unwrap().is_none());
        std::fs::remove_file("/run/superci/sending.json").unwrap();
        assert!(waits.wait().unwrap().success());
        // (The system's own that came up meanwhile are left alone.)
        assert!(!asked.contains("user@1001") && !asked.contains("timesyncd"), "{asked}");
        let unit = |n: &str| std::fs::read_link(Path::new("/run/systemd/system").join(n)).ok();
        assert_eq!((unit("cloud-init.service"), unit("docker.service"), unit("multi-user.target.wants/superci-job.service")), (Some("/dev/null".into()), None, Some("/run/systemd/system/superci-job.service".into())));
        // (A step that uses all of the memory fails alone.)
        assert!(std::fs::read_to_string("/run/systemd/system/superci-job.service").unwrap().lines().any(|l| l == "OOMPolicy=continue"));
        // What this machine was told, its keys and the image's own word of keeping it, is not there for the job's steps.
        assert!(!Path::new("/run/superci/order.json").exists() && !Path::new("/run/superci/key.json").exists() && std::fs::read_to_string("/run/superci/job.json").unwrap() == "{}");
        assert_eq!(w.said("completejob"), [] as [Value; 0]);
        if !keeps { assert!(said.contains("api is not kept: this build of superci-job carries no mkfs.erofs"), "{said}"); return }

        assert!(said.contains(" MB, packed in ") && said.contains("The image is kept, sent in "), "{said}");
        let kept = w.said("/plane/image-kept");
        assert_eq!((kept.len(), kept[0]["has"]["files"].as_str().map(str::len)), (1, Some(16)));
        assert!(w.0.lock().unwrap().bucket.len() >= 2, "in pieces of 32 MB");

        // The next one: nothing is made, and what it starts by itself is up.
        again(&w);
        w.turn("failed", "redis-server.service\n");
        let said = w.starts(&w.order("api"));
        assert!(said.contains("api is kept: fetched in ") && !said.contains("api 1/5") && said.contains("redis-server.service did not start on this machine") && said.contains("Succeeded"), "{said}");
        assert_eq!((new("made.txt").as_str(), w.said("/plane/image-keep").len()), ("made by the tool\n", 0));
        assert_eq!(std::fs::metadata(Path::new(ANEW).join("opt/app/large.bin")).unwrap().len(), 40_000_000);
        assert!(!w.systemd().contains("daemon-reload") && w.read("env.txt").contains("TOOL=/opt/app\n"));
        // (Docker is not held back, as nothing is made; and the key that would have sent it is gone.)
        assert_eq!((unit("docker.service"), Path::new("/run/superci/key.json").exists()), (None, false));

        // One on it: that one's lines alone are run, and its own changes alone are kept.
        let more = w.1.join("app/.github/images/more");
        std::fs::create_dir_all(&more).unwrap();
        std::fs::write(more.join("Dockerfile"), "FROM api\nRUN cat made.txt made.txt > twice.txt\n").unwrap();
        git(&w.1.join("app"), &["add", "-A"]);
        git(&w.1.join("app"), &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "more"]);
        let sha = git(&w.1.join("app"), &["rev-parse", "HEAD"]);
        again(&w);
        w.set(|t| t.sha = sha);
        let said = w.starts(&w.order("more"));
        assert!(said.contains("more 1/1") && !said.contains("api 1/5") && said.contains("more: 0 MB, packed in "), "{said}");
        assert_eq!(new("twice.txt").lines().count(), 2);
        again(&w);
        assert!(w.starts(&w.order("more")).contains("more is kept: fetched in "));
        assert_eq!((new("twice.txt").lines().count(), new("made.txt").lines().count()), (2, 1));

        // Another's file in the bucket: it is made here, its control plane told; and there, there is no room for it.
        again(&w);
        w.set(|t| { t.keeps = false; for (_, b) in t.bucket.iter_mut() { b[0] ^= 1 } });
        let said = w.starts(&w.order("api"));
        assert!(said.contains("What is kept of api did not come whole (a part of it is not what was kept): it is made here.") && said.contains("api 5/5") && said.contains(" MB; the cache is full"), "{said}");
        assert_eq!((w.said("/plane/image-lost").len(), new("made.txt").as_str()), (1, "made by the tool\n"));
        // Not known whether it is kept, and no answer from the bucket: the job is done all the same.
        again(&w);
        w.set(|t| (t.keeps, t.down) = (true, "/bucket/".into()));
        let said = w.starts(&w.order("api"));
        assert!(said.contains("What is kept of api did not come whole (the bucket answered 500)") && said.contains("The image is not kept: the bucket answered 500") && said.contains("Succeeded"), "{said}");
        // Kept as nothing at all.
        again(&w);
        w.set(|t| { t.down.clear(); t.layers.iter_mut().for_each(|l| l.1.clear()) });
        let said = w.starts(&w.order("api"));
        assert!(said.contains("What is kept of api did not come whole (it is of nothing)") && said.contains("api 5/5") && said.contains("Succeeded"), "{said}");
    });
}

/// What can be in the way there: the job ends before its steps with why, and its machine goes off.
#[test]
fn a_clouds_machine_that_cannot_have_its_image_says_why_and_goes_off() {
    alone("a_clouds_machine_that_cannot_have_its_image_says_why_and_goes_off", || {
        let w = World::new(&[(".github/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\nRUN echo no such package >&2; exit 4\n"), (".github/images/good/Dockerfile", "FROM superci/ubuntu-26.04\nRUN true\n"),
            (".github/images/slow/Dockerfile", "FROM superci/ubuntu-26.04\nRUN touch /tmp/superci-interrupted; sleep 50\n"), (".github/images/slower/Dockerfile", "FROM superci/ubuntu-26.04\nRUN sleep 50\n")]);
        // Each: the order, a turn of things, and what GitHub is told.
        let end = |order: &Value, turn: &dyn Fn()| {
            w.machine();
            w.set(|t| (t.given, t.asked) = (false, vec![]));
            turn();
            let said = w.starts(order);
            let c = w.said("completejob");
            assert!(w.read("job.json").is_empty() && c.len() == 1, "{c:?} {said}");
            assert!(w.systemd().lines().last().unwrap().starts_with("poweroff"), "{}", w.systemd());
            (c[0]["conclusion"].as_str().unwrap().to_string(), c[0]["annotations"][0]["message"].as_str().unwrap_or_default().to_string(), said)
        };
        let failed = |order: &Value, turn: &dyn Fn(), why: &str| { let (how, said, log) = end(order, turn); assert!(how == "failed" && said.contains(why), "{why}: {how} {said}\n{log}"); log };
        assert!(failed(&w.order("bad"), &|| {}, "no such package (it ended with code 4)").contains("superci-job: no job any more"));
        failed(&w.order("good"), &|| w.turn("broken-daemon-reload", ""), "daemon-reload is broken");
        failed(&w.order("good"), &|| w.turn("broken-mount", ""), "The machine could not be started in it: mount: mount: no room");
        w.set(|t| t.may = "only main may use this queue".into());
        failed(&w.order("good"), &|| {}, "only main may use this queue");
        w.set(|t| t.may = "ok".into());
        // AWS takes a spot machine back while its image is made; its control plane hears it.
        let mut order = w.order("slow");
        order["notice"] = json!(format!("{}/notice", w.0.lock().unwrap().at));
        failed(&order, &|| {}, "AWS took this spot machine back while slow was being made");
        waits(|| !w.said("POST /notice").is_empty());
        std::fs::remove_file("/tmp/superci-interrupted").unwrap();
        // (Where only AWS itself says so, at the machine's own address of it.)
        // SAFETY: this process runs this test alone, and nothing of it reads its environment beside.
        unsafe { std::env::set_var("SUPERCI_STAND_IN_METADATA", format!("{}/metadata", w.0.lock().unwrap().at)); }
        order["image"] = json!("slower");
        failed(&order, &|| {}, "AWS took this spot machine back while slower was being made");
        // (Its first answer was that it is not.)
        assert_eq!(w.0.lock().unwrap().asked.iter().filter(|(a, _)| a.contains("instance-action")).count(), 2);
        // Made for another system than this machine's.
        let mut other = w.order("good");
        other["base"] = json!("ubuntu-24.04");
        failed(&other, &|| {}, "This is made on ubuntu-26.04, and the job's machine is ubuntu-24.04");
        // Cancelled before the machine started anew.
        let (how, _, said) = end(&w.order("good"), &|| w.put("cancel"));
        assert!(how == "canceled" && said.contains("cancelled while good was being made"), "{said}");
        std::fs::remove_file(w.1.join("runner/cancel")).unwrap();

        // Its control plane says nothing of what is kept: it is made here, and not kept, as nobody said by what word.
        w.machine();
        w.set(|t| (t.given, t.asked, t.down) = (false, vec![], "/plane/image".into()));
        let said = w.starts(&w.order("good"));
        assert!(said.contains("Whether good is kept is not known (") && said.contains("good 1/1") && said.contains("good is not kept: ") && said.contains("Succeeded"), "{said}");
        w.set(|t| t.down.clear());
        // One that no control plane keeps anything for, and that starts no Docker: nothing is said of keeping it.
        w.machine();
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        w.turn("wanted", "default.target\n  cron.service\n");
        let mut alone = w.order("good");
        alone["link"] = Value::Null;
        let said = w.starts(&alone);
        assert!(said.contains("good 1/1") && said.contains("Succeeded") && !said.contains("kept") && !w.systemd().contains("--no-block"), "{said}\n{}", w.systemd());
        // GitHub takes no runner in: said, for its log.
        w.machine();
        w.set(|t| (t.given, t.asked, t.down) = (false, vec![], "/broker/session".into()));
        let said = w.starts(&w.order("good"));
        assert!(said.contains("superci-job: ") && !said.contains("is taken") && w.said("completejob").is_empty(), "{said}");
        w.set(|t| t.down.clear());
        // The machine that does not start anew, and one whose script is not there to go on with: said, for its log.
        w.machine();
        w.set(|t| t.given = false);
        w.turn("broken-soft-reboot", "");
        assert!(w.starts(&w.order("good")).contains("superci-job: systemctl: soft-reboot is broken"));
        w.machine();
        w.set(|t| t.given = false);
        w.turn("idle-soft-reboot", "");
        assert!(w.starts(&w.order("good")).contains("superci-job: the machine did not start anew"));
        // Without an image, nothing starts anew: the script goes on at once. What this machine is for, not understood; a
        // word this program does not know; nothing to go on with.
        w.machine();
        w.set(|t| (t.given, t.asked) = (false, vec![]));
        let said = w.starts(&w.order(""));
        assert!(!said.contains("starts anew") && said.contains("Job test of acme/app is taken.") && said.contains("Succeeded") && !Path::new(ANEW).exists(), "{said}");
        w.machine();
        assert!(w.starts(&json!({ "jit": 1 })).contains("what this machine is for is not understood"));
        let says = |word: &str| ended(w.program(&[]).arg(word).stderr(Stdio::piped()).spawn().unwrap());
        assert!(says("else").contains("superci-job here"));
        for word in ["make", "work", "send"] { let o = Command::new("/run/superci/superci-job").arg(word).output().unwrap(); assert!(!o.status.success() && !o.stderr.is_empty(), "{word}") }
        assert!(Command::new("/run/superci/superci-job").arg("sent").status().unwrap().success());
    });
}

/// GitLab's own runner, stood in for: it asks for its job, says what it does, and how that ended, as `state` has it.
const GITLAB_RUNNER: &str = r#"#!/bin/bash
cd /run/superci-test/runner
echo "$*" > said.txt; env > env.txt; pwd > where.txt; id -un > who.txt
while [ $# -gt 0 ]; do [ "$1" = -u ] && at=$2; shift; done
curl -qsf -X POST -d '{}' $at/api/v4/jobs/request > job.json || exit 9
curl -qsf -X PATCH -H 'job-token: job-key' -H 'content-range: 0-4' -d 'steps' "$at/api/v4/jobs/5/trace?debug_trace=false" > /dev/null || exit 8
if [ -e waits ]; then trap 'exit 3' TERM; touch started; while :; do sleep 0.1; done; fi
curl -qsf -X PUT -H 'content-type: application/json' -H 'transfer-encoding: chunked' -d @state $at/api/v4/jobs/5 > /dev/null
curl -qsf -X PUT -H 'content-type: application/json' -d @state $at/api/v4/jobs/5 > /dev/null || exit 7
"#;

/// A job of GitLab's is done by GitLab's own runner, fetched beside the making of its image: on a machine of a cloud's, in
/// a container with the control plane's cache, and on one that runs the lines for each job.
#[test]
fn a_gitlab_jobs_steps_are_done_by_gitlabs_own_runner() {
    alone(GITLABS, || {
        let w = World::new(&[(".gitlab/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nENV TOOL=yes\nRUN true\n")]);
        let sum = superci_core::crypto::sha256_hex(GITLAB_RUNNER.as_bytes());
        let url = superci_core::gitlab_job::program("linux", if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }).unwrap().0;
        let at = w.0.lock().unwrap().at.clone();
        // SAFETY: this process runs this test alone, and nothing of it reads its environment beside.
        unsafe { std::env::set_var("SUPERCI_STAND_IN", format!("{at}/bucket")); std::env::set_var("SUPERCI_STAND_IN_SUM", &sum); }
        w.set(|t| { t.bucket.insert(url.trim_start_matches("https://").into(), GITLAB_RUNNER.as_bytes().to_vec()); });
        let state = |s: &str| std::fs::write(w.1.join("runner/state"), json!({ "state": s, "checksum": "x", "output": { "bytesize": 5 } }).to_string()).unwrap();
        state("success");

        // A cloud's machine, with no image: the job goes on at once.
        w.machine();
        let said = w.starts(&w.of_gitlab("", json!({})));
        assert!(said.contains("Job test completed with result: Succeeded"), "{said}");
        let (args, env) = (w.read("said.txt"), w.read("env.txt"));
        assert!(args.starts_with("run-single -u http://127.0.0.1:") && args.contains(" --executor shell --shell bash --max-builds 1 --builds-dir ") && env.contains("SHLVL="), "{args}\n{env}");
        assert_eq!((w.read("who.txt").trim(), serde_json::from_str::<Value>(&w.read("job.json")).unwrap()["id"].as_u64()), ("runner", Some(5)));
        // GitLab has its log and its end, without what the runner counted of a log that is longer than it knows.
        let put = w.said("PUT /api/v4/jobs/5");
        assert!(put.last().unwrap()["state"] == "success" && put.last().unwrap().get("checksum").is_none(), "{put:?}");
        assert!(w.0.lock().unwrap().log.ends_with("steps"));
        // With one, anew in it; its steps fail.
        state("failed");
        w.machine();
        let said = w.starts(&w.of_gitlab("api", json!({})));
        assert!(said.contains("api 2/2") && said.contains("Job test completed with result: Failed") && w.read("env.txt").contains("TOOL=yes\n"), "{said}");

        // In a container, with the control plane's cache: its program is started, and GitLab's runner told of it.
        w.no_machine();
        state("success");
        let with_cache = || { let mut order = w.of_gitlab("api", json!({})); order["jit"] = json!(superci_core::gitlab_job::with_cache(order["jit"].as_str().unwrap(), &format!("{at}/bucket/cache"))); order };
        // (One that does not come up: the job is done all the same.)
        w.set(|t| { t.bucket.insert("cache/program".into(), b"#!/bin/sh\n".to_vec()); });
        let _ = std::fs::remove_file("/var/lib/superci/image.json");
        let said = w.container(&with_cache());
        assert!(said.contains("without a cache: the cache's program did not start") && said.contains("Succeeded"), "{said}");
        let order = with_cache();
        // (Its runner's settings may end with no new line.)
        std::fs::write(w.1.join("runner/.env"), "LANG=C.UTF-8").unwrap();
        let cache = "#!/usr/bin/env python3\nimport http.server, threading\ns = http.server.HTTPServer(('127.0.0.1', 8257), http.server.SimpleHTTPRequestHandler)\nthreading.Timer(20, s.shutdown).start()\ns.serve_forever()\n";
        w.set(|t| { t.bucket.insert("cache/program".into(), cache.into()); });
        let said = w.container(&order);
        let env = w.read("env.txt");
        assert!(said.contains("Succeeded") && !said.contains("without a cache") && env.contains("CACHE_S3_SERVER_ADDRESS=127.0.0.1:8257\n") && env.contains("TURBO_API=http://127.0.0.1:8257\n") && w.read(".env").starts_with("LANG=C.UTF-8\nTURBO_API="), "{said}\n{env}");
        // No such program there: the job is done without a cache.
        w.set(|t| { t.bucket.remove("cache/program"); });
        std::fs::remove_file(w.1.join("runner/.env")).unwrap();
        let said = w.container(&with_cache());
        assert!(said.contains("without a cache: the cache's program could not be fetched: 404") && said.contains("Succeeded") && !w.read("env.txt").contains("CACHE_S3"), "{said}");

        // On one that keeps nothing: a machine that goes off tells the runner, which stops by itself.
        let order = |o: Value| std::fs::write("/run/superci/order.json", o.to_string()).unwrap();
        order(w.of_gitlab("api", json!({})));
        w.put("waits");
        let c = w.program(&[]).spawn().unwrap();
        waits(|| w.1.join("runner/started").exists());
        unsafe { libc::kill(c.id() as i32, libc::SIGTERM); }
        let said = ended(c);
        assert!(said.contains("GitLab's runner stopped by itself in the job's machine (code -4)"), "{said}");
        assert_eq!(w.said("PUT /api/v4/jobs/5").last().unwrap()["failure_reason"], "runner_system_failure");
        std::fs::remove_file(w.1.join("runner/waits")).unwrap();
        // Another program than GitLab's, or none.
        for (what, why) in [(Some(b"another".to_vec()), "GitLab's runner came other than it should be"), (None, "GitLab's runner could not be fetched: 404")] {
            w.set(|t| { t.bucket.remove(url.trim_start_matches("https://")); if let Some(b) = what { t.bucket.insert(url.trim_start_matches("https://").into(), b); } });
            order(w.of_gitlab("", json!({})));
            let said = ended(w.program(&[]).spawn().unwrap());
            assert!(said.contains(why), "{said}");
        }
        w.machine();
        w.starts(&w.of_gitlab("", json!({})));
        assert!(w.0.lock().unwrap().log.contains("GitLab's runner could not be fetched: 404") && w.said("PUT /api/v4/jobs/5").last().unwrap()["state"] == "failed", "{}", w.0.lock().unwrap().log);
        assert!(superci_job::gitlab::fetched("plan9", "x64").unwrap_err().contains("GitLab has no runner for plan9"));
    });
}

/// What a Mac has for a VM of its own: GitLab's runner, one Xcode (a tar of what is in the app), and one that is none.
fn of_a_mac(tar: Vec<u8>) -> Box<dyn Fn(&str) -> Result<Box<dyn Read + Send>, String> + Send + Sync> {
    Box::new(move |v| match v { "gitlab-runner" => Ok(Box::new(GITLAB_RUNNER.as_bytes())), "27.3" => Ok(Box::new(std::io::Cursor::new(tar.clone()))), "27.4" => Ok(Box::new(&b"no tar at all"[..])), v => Err(format!("this Mac has no Xcode {v}")) })
}

/// The program as a VM starts it (`before`: what starts it there), its computer here: what that was told, answered as
/// `answers` has it, and the program's own log.
fn in_vm(w: &World, served: superci_job::serve::Served, before: &[&str], answers: impl Fn(&superci_job::serve::Said) -> Result<(), String> + Send + 'static, during: &dyn Fn(&str)) -> (Vec<superci_job::serve::Said>, String) {
    use superci_job::serve::Said;
    let at = format!("http://{}/{}", served.at, served.word);
    let runner = format!("--runner={}", w.1.join("runner").display());
    let all: Vec<&str> = before.iter().copied().chain([env!("CARGO_BIN_EXE_superci-job"), "vm", &at, &runner]).collect();
    let child = Command::new(all[0]).args(&all[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (tell, over) = std::sync::mpsc::channel::<()>();
    let hears = std::thread::spawn(move || {
        let mut all = vec![];
        loop {
            match served.hears.recv_timeout(Duration::from_millis(50)) {
                Ok((said, answer)) => {
                    let last = matches!(said, Said::Made | Said::Broken { .. } | Said::Ended(_));
                    let _ = answer.send(answers(&said));
                    all.push(said);
                    if last { return all }
                }
                Err(_) => if over.try_recv().is_ok() { return all },
            }
        }
    });
    during(&at);
    let log = ended(child);
    let _ = tell.send(());
    (hears.join().unwrap(), log)
}

/// A VM on a person's own computer asks the computer what it is for: an image's lines, then a job in what they made.
#[test]
fn a_vm_makes_an_image_and_does_a_job_as_its_computer_says() {
    alone("a_vm_makes_an_image_and_does_a_job_as_its_computer_says", || {
        use superci_core::{job_image::Named, listener::Task};
        use superci_job::{keep::Keep, serve::{serve, Said, Work}};
        let w = World::new(&[(".github/images/api/Dockerfile", "FROM tools\nCOPY tool.sh /srv/\nRUN cat /srv/tool.sh; echo x > /tmp/x\n"), (".github/images/api/tool.sh", "echo tool\n"), (".github/images/tools/Dockerfile", "FROM superci/ubuntu-26.04\nENV TOOL=yes\n"),
            (".github/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\nRUN exit 6\n"), (".github/images/slow/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN touch {HOME}/runner/started; sleep 50\n")),
            (".github/images/mac/Dockerfile", "FROM superci/macos-27-base\nCOPY --from=mac Xcode_27.3.app /srv/Xcode_27.3.app\nCOPY --from=mac Xcode_27.3.app /srv/Xcode_27.3.app\n"), (".github/images/older/Dockerfile", "FROM superci/macos-27-base\nCOPY --from=mac Xcode_26.3.app /srv/Xcode_26.3.app\n"), (".github/images/cut/Dockerfile", "FROM superci/macos-27-base\nCOPY --from=mac Xcode_27.4.app /srv/Xcode_27.4.app\n")]);
        let files = w.1.join("files");
        let make = |name: &str, done| {
            let (disk, name) = superci_job::local::Disk::find(&w.1.join("app"), name).unwrap();
            let recipe = superci_job::net::done(superci_core::listener::read(&disk, &Named::Own(name))).unwrap();
            Work::Make { folders: superci_job::take::folders(&recipe, "base 1", "arm64", &files, 0).unwrap(), done, files: files.clone() }
        };
        // An Xcode as this "Mac" has it: a tar of what is in the app.
        std::fs::create_dir_all(w.1.join("Xcode/Contents")).unwrap();
        std::fs::write(w.1.join("Xcode/Contents/version.plist"), "27.3").unwrap();
        let tar = Command::new("tar").args(["-c", "-C"]).arg(w.1.join("Xcode")).arg(".").output().unwrap().stdout;
        let vm = |work: Work, keep: &Keep, during: &dyn Fn(&str)| in_vm(&w, serve(work, keep.clone(), of_a_mac(tar.clone()), b"a program").unwrap(), &[], |_| Ok(()), during);
        let none = |_: &str| {};
        let (said, log) = vm(make("api", (0, 0)), &Keep::default(), &none);
        let lines = |said: &[Said]| said.iter().filter_map(|s| match s { Said::Done { folder, line } => Some((*folder, *line)), _ => None }).collect::<Vec<_>>();
        assert_eq!((said.first(), said.last(), lines(&said)), (Some(&Said::Began), Some(&Said::Made), vec![(0, 1), (1, 1), (1, 2)]), "{said:?}\n{log}");
        assert!(said.iter().any(|s| matches!(s, Said::Output(t) if t.contains("echo tool"))) && said.iter().any(|s| matches!(s, Said::Has(_))) && log.contains("2/2 RUN cat /srv/tool.sh"), "{said:?}\n{log}");
        assert_eq!((std::fs::read_to_string("/srv/tool.sh").unwrap().as_str(), Path::new("/tmp/x").exists()), ("echo tool\n", false));

        // Jobs in what was made: each ends as its worker did. The word is given once, and to nobody without it.
        let job = |name: &str| { let name = name.to_string(); let order = w.order(""); Work::Do(Box::new(move || Task::GitHub { job: json!({ "jobDisplayName": name }), jit: order["jit"].as_str().unwrap().into() })) };
        w.put("waits");
        std::fs::write(w.1.join("runner/waits"), "going").unwrap();
        let keep = Keep::default();
        let (said, log) = vm(job("two\nlines"), &keep, &|at| {
            waits(|| w.1.join("runner/started").exists());
            let asks = |more: &[&str]| { let o = Command::new("curl").args(["-qs", "-w", " %{http_code}"]).args(more).output().unwrap(); String::from_utf8_lossy(&o.stdout).into_owned() };
            let host = at.rsplit_once('/').unwrap().0;
            assert_eq!([asks(&[&format!("{at}/work")]), asks(&[&format!("{host}/another/work")]), asks(&[&format!("{host}/program")])], ["it was given already 410", " 404", "a program 200"]);
            assert_eq!([asks(&[&format!("{at}/file/{}", "a".repeat(40))]), asks(&["-d", "{}", &format!("{at}/said")]), asks(&[&format!("{at}/else")])], ["no such file 404", "not understood 400", " 404"]);
            assert_eq!(asks(&["-d", "the end of its log", &format!("{at}/why")]), " 200");
            keep.cancel(Duration::from_secs(20));
        });
        assert_eq!((said.first(), said.last(), w.read("told.txt").trim()), (Some(&Said::Began), Some(&Said::Ended(103)), "2"), "{log}");
        assert!(said.contains(&Said::Output("the end of its log".into())) && log.contains("Running job: two lines") && log.contains("Job two lines completed with result: Canceled") && w.read("env.txt").contains("TOOL=yes\n"), "{log}");
        for f in ["waits", "started", "going"] { std::fs::remove_file(w.1.join("runner").join(f)).unwrap() }
        w.put("breaks");
        assert_eq!(vm(job("test"), &Keep::default(), &none).0.last(), Some(&Said::Ended(1)));
        std::fs::remove_file(w.1.join("runner/bin/Runner.Worker")).unwrap();
        let (said, log) = vm(job("test"), &Keep::default(), &none);
        assert!(said.last() == Some(&Said::Ended(-1)) && log.contains("Runner.Worker: No such file"), "{log}");
        // One of GitLab's, by GitLab's runner, which the computer has for it.
        w.of_gitlab("", json!({}));
        std::fs::write(w.1.join("runner/state"), r#"{"state":"success"}"#).unwrap();
        let (at, its) = { let t = w.0.lock().unwrap(); (t.at.clone(), t.gitlab.clone()) };
        let (said, log) = vm(Work::Do(Box::new(move || Task::GitLab { url: at, job: its, said: 7 })), &Keep::default(), &none);
        assert!(said.last() == Some(&Said::Ended(100)) && w.said("PUT /api/v4/jobs/5").len() == 2, "{log}");

        // Gone on with from a line of the second folder; a line that fails; one that is cancelled.
        let (said, log) = vm(make("api", (1, 1)), &Keep::default(), &none);
        assert_eq!((lines(&said), said.last()), (vec![(1, 2)], Some(&Said::Made)), "{log}");
        let broken = |said: &[Said]| match said.last() { Some(Said::Broken { folder: 0, broken }) => (broken.at, broken.why.clone()), s => panic!("{s:?}") };
        let (said, _) = vm(make("bad", (0, 0)), &Keep::default(), &none);
        assert_eq!(broken(&said), (2, "it ended with code 6, and said nothing".into()));
        let (keep, began) = (Keep::default(), Instant::now());
        let (said, _) = vm(make("slow", (0, 0)), &keep, &|_| { waits(|| w.1.join("runner/started").exists()); keep.cancel(Duration::from_secs(20)) });
        assert!(broken(&said).0 == 2 && began.elapsed() < Duration::from_secs(20));
        // An Xcode of the Mac; one it has not; one that comes other than it should.
        let (mac, log) = vm(make("mac", (0, 0)), &Keep::default(), &none);
        assert_eq!(mac.last(), Some(&Said::Made), "{log}");
        // (Named once more, it stays as it is: macOS lets nobody write over an app that was opened.)
        assert!(mac.contains(&Said::Output("Xcode 27.3 is there already\n".into())), "{log}");
        assert_eq!(std::fs::read_to_string("/srv/Xcode_27.3.app/Contents/version.plist").unwrap(), "27.3");
        assert_eq!(broken(&vm(make("older", (0, 0)), &Keep::default(), &none).0), (2, "this Mac has no Xcode 26.3".into()));
        let (at, why) = broken(&vm(make("cut", (0, 0)), &Keep::default(), &none).0);
        assert!(at == 2 && why.contains("tar"), "{why}");
    });
}

/// The step that makes a runner of GitHub's what an image is: its own folder's or another repository's, large files and
/// all; and the same folders read from a person's disk, for one tried before it is pushed.
#[test]
fn a_step_makes_the_image_on_the_runner_its_job_has() {
    alone("a_step_makes_the_image_on_the_runner_its_job_has", || {
        use superci_core::job_image::Named;
        use superci_job::step::{run, Job, Machine};
        let large = "large things".repeat(1000);
        let sum = superci_core::crypto::sha256_hex(large.as_bytes());
        let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{sum}\nsize {}\n", large.len());
        let w = World::new(&[(".github/images/api/Dockerfile", "FROM tools\nCOPY model.bin /srv/\nRUN cd /srv; id -un > who.txt; echo $HOME-$TOOL-$CI-$OWN > env.txt\n"), (".github/images/api/model.bin", &pointer), (".github/images/tools/Dockerfile", "FROM superci/ubuntu-26.04\nENV TOOL=yes\n"),
            (".github/images/starts/Dockerfile", "FROM superci/ubuntu-26.04\nRUN mkdir -p /etc/systemd/system/multi-user.target.wants; ln -s /x /etc/systemd/system/multi-user.target.wants/none.service\n"),
            (".github/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\nRUN printf 'error: 100%% wrong'; exit 6\n"), (".github/images/older/Dockerfile", "FROM superci/ubuntu-24.04\nRUN true\n"),
            (".github/images/leaves/Dockerfile", "FROM superci/ubuntu-26.04\nRUN setsid -f sh -c 'echo $$ > /srv/left; exec sleep 300'; until [ -s /srv/left ]; do sleep 0.01; done\n"), (".github/images/shared/Dockerfile", "FROM acme/images/linux@v2\nRUN true\n")]);
        let images = w.1.join("images");
        std::fs::create_dir_all(images.join("linux")).unwrap();
        std::fs::write(images.join("linux/Dockerfile"), "FROM superci/ubuntu-26.04\nENV SHARED=yes\n").unwrap();
        git(&images, &["init", "-q"]);
        git(&images, &["add", "-A"]);
        git(&images, &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "images"]);
        git(&images, &["tag", "v2"]);
        let (at, sha) = { let mut t = w.0.lock().unwrap(); t.bucket.insert("model".into(), large.clone().into()); (t.at.clone(), t.sha.clone()) };
        w.set(|t| t.large = json!({ "objects": [{ "oid": sum, "size": large.len(), "actions": { "download": { "href": format!("{at}/bucket/model"), "header": { "x-its": "own" } } } }] }));
        let temp = w.1.join("temp");
        std::fs::create_dir_all(&temp).unwrap();
        let said = Mutex::new(String::new());
        let step = |name: &str| {
            said.lock().unwrap().clear();
            let vars = [("GITHUB_ACTIONS", "true"), ("GITHUB_SERVER_URL", &at), ("GITHUB_REPOSITORY", "acme/app"), ("GITHUB_SHA", &sha), ("RUNNER_TEMP", &temp.to_string_lossy()), ("GITHUB_ENV", &w.1.join("env").to_string_lossy()), ("SUPERCI_TOKEN", "t"), ("CI", "true"), ("OWN", "mine"), ("PATH", "/usr/bin:/bin")].map(|(k, v)| (k.to_string(), v.to_string()));
            let ended = run(name, Job::of(vars.into_iter()).unwrap(), &Machine { os: "linux", version: "26.04".into(), apps: "/nowhere".into() }, &|t| said.lock().unwrap().push_str(t));
            (ended, said.lock().unwrap().clone())
        };
        let (ended, log) = step("api");
        assert!(ended.is_ok() && log.contains("::group::tools 1/1: ENV TOOL=yes\n\n::endgroup::\n::group::api 1/2: COPY model.bin /srv/\n"), "{log}");
        let at_srv = |f: &str| std::fs::read_to_string(Path::new("/srv").join(f)).unwrap();
        assert_eq!((at_srv("model.bin") == large, at_srv("who.txt").as_str(), at_srv("env.txt").as_str()), (true, "runner\n", "/home/runner-yes--mine\n"));
        let env = std::fs::read_to_string(w.1.join("env")).unwrap();
        assert!(env.starts_with("TOOL<<superci_") && env.contains("\nyes\n") && !temp.join("superci-image").exists(), "{env}");
        assert_eq!(step("api"), (Ok(()), "The image api is here already.\n".into()));

        // What a line leaves running, in a session of its own, ends with the line.
        std::fs::remove_file(temp.join("superci-image.json")).unwrap();
        let (ended, log) = step("leaves");
        let stat = std::fs::read_to_string(format!("/proc/{}/stat", at_srv("left").trim())).unwrap_or_default();
        assert!(ended.is_ok() && (stat.is_empty() || stat.contains(") Z ")), "{stat} {log}");

        // What cannot be, at the line it is for.
        let why = |name: &str| { let (ended, log) = step(name); assert_eq!(ended, Err("the image could not be made here".into())); log.lines().last().unwrap().to_string() };
        let bad = why("bad");
        assert!(bad.starts_with("::error file=.github/images/bad/Dockerfile,line=2,title=The image bad::") && bad.contains("error: 100%25 wrong"), "{bad}");
        assert!(why("older").contains("it is Ubuntu 26.04."));
        assert!(why("ubuntu-26.04").contains("is one of SuperCI's own"));
        assert!(why("none").contains("none"));
        assert!(why("acme/private/linux@v2").contains("A private repository of images needs a token that may read it"));
        // Large files that are not there, or are others.
        for (turn, says) in [(json!({ "objects": [{ "oid": sum, "error": { "message": "gone" } }] }), "a large file is not there: gone"), (json!({ "objects": [{ "oid": sum, "actions": { "download": { "href": format!("{at}/bucket/none") } } }] }), "its large files' site answered 404"), (json!({ "objects": [{ "oid": sum, "actions": { "download": { "href": format!("{at}/bucket/other") } } }] }), "a large file came other than it should be")] {
            w.set(|t| { t.bucket.insert("other".into(), b"other".to_vec()); t.large = turn; });
            let _ = std::fs::remove_file(temp.join("superci-image.json"));
            let _ = std::fs::remove_dir_all(temp.join("superci-image"));
            let log = why("api");
            assert!(log.contains(says), "{says}: {log}");
        }
        // Another repository's, by its tag; and one of ours on it.
        let _ = std::fs::remove_file(temp.join("superci-image.json"));
        let (ended, log) = step("acme/images/linux@v2");
        assert!(ended.is_ok() && log.contains("1/1: ENV SHARED=yes"), "{log}");
        let _ = std::fs::remove_file(temp.join("superci-image.json"));
        assert!(step("shared").0.is_ok());
        // One made on the folder beside it there, and one that has none beside it.
        w.another("more", &[("linux/Dockerfile", "FROM superci/ubuntu-26.04\nENV SHARED=yes\n"), ("twice/Dockerfile", "FROM linux\nENV TWICE=yes\n")]);
        w.another("one", &[("Dockerfile", "FROM linux\n")]);
        let _ = std::fs::remove_file(temp.join("superci-image.json"));
        let (ended, log) = step("acme/more/twice@v2");
        assert!(ended.is_ok() && log.contains("1/1: ENV TWICE=yes"), "{log}");
        assert!(why("acme/one@v2").contains("there is no folder beside this one to make it on (linux)"));
        // What a line has the machine start, and does not come up there: said on the job's page.
        for at in ["/etc/init.d", "/etc/systemd/system"] { assert!(Command::new("mount").args(["-t", "tmpfs", "-o", "mode=1777", "tmpfs", at]).status().unwrap().success()) }
        let _ = std::fs::remove_file(temp.join("superci-image.json"));
        let (ended, log) = step("starts");
        assert!(ended.is_ok() && log.contains("::warning::") && log.contains("none did not start") | log.contains("none can be started"), "{log}");

        // From a person's disk: the folder as it is there, another repository's with what git signs in with there.
        // SAFETY: this process runs this test alone, and nothing of it reads its environment beside.
        unsafe { std::env::set_var("GIT_CONFIG_GLOBAL", w.1.join("gitconfig")); }
        let mut disk = superci_job::local::Disk::find(&w.1.join("app"), "shared").unwrap().0;
        disk.site = at.clone();
        let read = |name: &str| superci_job::net::done(superci_core::listener::read(&disk, &if name.contains('@') { superci_core::job_image::named(name).unwrap() } else { Named::Own(name.into()) }));
        assert_eq!(read("acme/more/twice@v2").unwrap().parts.len(), 2);
        assert!(read("acme/one@v2").err().unwrap().why.contains("there is no folder beside this one to make it on (linux)"));
        let both = read("shared").unwrap();
        assert_eq!(both.parts.iter().map(|p| (p.own, p.commit.clone())).collect::<Vec<_>>(), [(false, git(&images, &["rev-parse", "HEAD"])), (true, sha.clone())]);
        for signs in ["", "[credential]\n\thelper = \"!f() { echo username=a; echo password=b; }; f\"\n"] {
            std::fs::write(w.1.join("gitconfig"), signs).unwrap();
            let why = read("acme/private/linux@v2").err().unwrap().why;
            assert!(why.starts_with("acme/private/linux@v2 cannot be read: "), "{why}");
        }
        // (Git is asked for a sign-in of that site and repository, once it cannot be read as anyone.)
        let asked = w.1.join("asked");
        std::fs::write(w.1.join("gitconfig"), format!("[credential]\n\tuseHttpPath = true\n\thelper = \"!f() {{ cat >> {}; }}; f\"\n", asked.display())).unwrap();
        assert!(read("acme/private/linux@v2").is_err());
        let asked = std::fs::read_to_string(asked).unwrap();
        assert!(asked.contains(&format!("host={}\n", at.trim_start_matches("http://"))) && asked.contains("path=acme/private.git\n"), "{asked}");
        // A large file that is not on the disk, only its place holder.
        let recipe = read("api").unwrap();
        let why = superci_job::take::folders(&recipe, "b", "x64", &w.1.join("files"), 0).unwrap_err().why;
        assert!(why.contains("model.bin is not on this disk, only its place holder is. Fetch it first: git lfs pull"), "{why}");
    });
}

/// What a container of a cloud's is started with may be wrong, and what it finds there another thing than was expected:
/// said, and the job done where it can be.
#[test]
fn a_container_says_what_is_wrong_with_what_it_was_started_with_and_does_the_job_where_it_can() {
    alone("a_container_says_what_is_wrong_with_what_it_was_started_with_and_does_the_job_where_it_can", || {
        // (Folders of this machine's that a line of a job's image writes to: the test's own.)
        for at in ["/etc/init.d", "/etc/systemd/system"] { assert!(Command::new("mount").args(["-t", "tmpfs", "-o", "mode=1777", "tmpfs", at]).status().unwrap().success()) }
        let wants = Path::new("/etc/systemd/system/multi-user.target.wants");
        std::fs::create_dir(wants).unwrap();
        std::fs::set_permissions(wants, std::os::unix::fs::PermissionsExt::from_mode(0o777)).unwrap();
        let starts = "FROM superci/ubuntu-26.04\nRUN for s in good bad none; do ln -s /x /etc/systemd/system/multi-user.target.wants/$s.service; done; printf '#!/bin/sh\\ntouch /srv/good\\n' > /etc/init.d/good; printf '#!/bin/sh\\nexit 3\\n' > /etc/init.d/bad; chmod +x /etc/init.d/*\n";
        let w = World::new(&[(".github/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nRUN true\n"), (".github/images/starts/Dockerfile", starts)]);
        let new = || { let _ = std::fs::remove_file("/var/lib/superci/image.json"); w.set(|t| (t.given, t.asked, t.down) = (false, vec![], String::new())) };
        let with = |envs: &[(&str, String)]| { new(); ended(w.program(&["--container"]).envs(envs.iter().map(|(k, v)| (*k, v.as_str()))).spawn().unwrap()) };

        assert!(with(&[("SUPERCI_ORDER", "{".into())]).contains("superci-job: what this container is for is not understood: "));
        let mut order = w.order("api");
        order["link"] = Value::Null;
        assert!(with(&[("SUPERCI_ORDER", order.to_string())]).contains("superci-job: this container has no link to its control plane"));
        // The build of what it was started from, and why it could not have its own: said beside its order.
        let mut order = w.order("api");
        order["build"] = json!("");
        let said = with(&[("SUPERCI_ORDER", order.to_string()), ("SUPERCI_BUILD", "20261213.1".into())]);
        assert!(said.contains("api 1/1") && said.contains("Succeeded"), "{said}");
        with(&[("SUPERCI_ORDER", w.order("api").to_string()), ("SUPERCI_WHY", "Modal has no such disk".into())]);
        assert_eq!(w.said("completejob")[0]["annotations"][0]["message"], "Modal has no such disk");
        // No image: the job as it comes.
        let said = with(&[("SUPERCI_ORDER", w.order("").to_string())]);
        assert!(said.contains("Listening for Jobs") && said.contains("Succeeded") && w.said("/plane/image\n").is_empty(), "{said}");

        // One that is to be handed a job, and cannot say that it is there.
        let mut order = w.order("api");
        (order["next"], order["jit"]) = (json!(true), json!(""));
        new();
        w.set(|t| t.down = "/plane/image-door".into());
        assert!(w.container(&order).contains("superci-job: the control plane answered 500"));
        // An empty disk, though the image is kept since the first: another container is to do the job. (Cancelled while
        // that one is waited for.)
        new();
        w.put("cancel");
        let said = w.container(&w.order("api"));
        assert!(said.contains("This container has not all that is kept of api: the job goes on in one that has the right disk.") && said.contains("cancelled while api was being made"), "{said}");
        std::fs::remove_file(w.1.join("runner/cancel")).unwrap();
        // Not known whether it is kept: made here, and not kept, as nobody said by what word.
        new();
        w.set(|t| (t.kept, t.down, t.snaps) = (vec![], "/plane/image".into(), 0));
        let said = w.container(&w.order("api"));
        assert!(said.contains("Whether api is kept is not known (") && said.contains("api 1/1") && said.contains("Succeeded") && w.said("image-snap").is_empty(), "{said}");
        // Cancelled while its disk is kept.
        new();
        w.set(|t| t.snaps = 0);
        w.put("cancels");
        let said = w.container(&w.order("api"));
        assert!(said.contains("api is not kept for the next jobs: the job was cancelled.") && said.contains("cancelled while api was being made") && w.said("image-lost").len() == 1, "{said}");
        std::fs::remove_file(w.1.join("runner/cancel")).unwrap();
        // What its lines have a machine start: up by its own script, or said.
        new();
        let said = w.container(&w.order("starts"));
        assert!(said.contains("bad did not start in this container; none can be started by a machine alone, not in a container: ") && said.contains("Succeeded") && Path::new("/srv/good").exists(), "{said}");
        // One that lets no program become another user, as Modal's: its lines and its job are done as who it starts as.
        new();
        let mut c = Command::new("setpriv");
        c.arg("--no-new-privs").arg(env!("CARGO_BIN_EXE_superci-job")).args(["here", "--container"]).arg(format!("--runner={}", w.1.join("runner").display()));
        let said = ended(c.env("SUPERCI_ORDER", w.order("api").to_string()).env("USER", "root").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
        assert!(said.contains("api 1/1") && said.contains("Succeeded") && w.read("who.txt").trim() == "root", "{said}");
        assert_eq!(superci_job::machine::User::find("no-such-user"), Err("this machine has no user no-such-user".into()));
    });
}

/// A VM's computer may refuse what it says, or have it hold its disk still; what is wrong in it is told, and its shell is
/// the person's.
#[test]
fn a_vm_holds_its_disk_still_and_goes_off_once_its_image_is_made() {
    alone("a_vm_holds_its_disk_still_and_goes_off_once_its_image_is_made", || {
        use superci_core::{job_image::Named, listener::Task};
        use superci_job::{keep::Keep, serve::{serve, sized, typed, Said, Work}};
        let w = World::new(&[(".github/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nRUN touch /tmp/x\n")]);
        let files = w.1.join("files");
        let make = || {
            let (disk, name) = superci_job::local::Disk::find(&w.1.join("app"), "api").unwrap();
            let recipe = superci_job::net::done(superci_core::listener::read(&disk, &Named::Own(name))).unwrap();
            Work::Make { folders: superci_job::take::folders(&recipe, "base 1", "arm64", &files, 0).unwrap(), done: (0, 0), files: files.clone() }
        };
        let served = |work| serve(work, Keep::default(), of_a_mac(vec![]), b"a program").unwrap();
        // No room on its computer for what a line made.
        let (said, log) = in_vm(&w, served(make()), &[], |s| if matches!(s, Said::Done { .. }) { Err("the disk is full".into()) } else { Ok(()) }, &|_| {});
        assert!(matches!(said.last(), Some(Said::Broken { broken, .. }) if broken.at == 2 && broken.why == "the disk is full"), "{said:?} {log}");
        // What its image starts, which this one cannot; and a person's look inside.
        let starts = || std::fs::write("/var/lib/superci/image.json", json!({ "parts": [], "starts": ["superci-none.service"] }).to_string()).unwrap();
        starts();
        let jit = w.order("")["jit"].as_str().unwrap().to_string();
        let (said, log) = in_vm(&w, served(Work::Do(Box::new(move || Task::GitHub { job: json!({ "jobDisplayName": "test" }), jit }))), &[], |_| Ok(()), &|_| {});
        assert!(said.last() == Some(&Said::Ended(100)) && log.contains("superci-none can be started by a machine alone"), "{said:?} {log}");
        starts();
        let look = served(Work::Shell { term: "xterm".into(), size: (90, 30) });
        let (tell, shell) = std::sync::mpsc::channel();
        let look = superci_job::serve::Served { shell: { let (to, from) = std::sync::mpsc::channel(); let its = look.shell; std::thread::spawn(move || { let c = its.recv().unwrap(); tell.send(c.try_clone().unwrap()).unwrap(); let _ = to.send(c); }); from }, ..look };
        let heard = Mutex::new(String::new());
        let (_, log) = in_vm(&w, look, &[], |_| Ok(()), &|_| {
            let mut mine = shell.recv_timeout(Duration::from_secs(20)).unwrap();
            mine.write_all(&[typed(b"echo $TERM-$((40+2)); id -un\n"), sized((120, 44)), typed(b"sleep 0.5; stty size\n")].concat()).unwrap();
            mine.shutdown(std::net::Shutdown::Write).unwrap();
            let _ = mine.read_to_string(&mut heard.lock().unwrap());
        });
        let heard = heard.into_inner().unwrap();
        assert!(heard.contains("xterm-42") && heard.contains("runner") && heard.contains("44 120") && log.contains("superci-none can be started by a machine alone"), "{heard} {log}");

        // A disk that can be held still: the machine goes off with it so. (In a room of its own: what goes off is that.)
        let run = |args: &[&str]| Command::new(args[0]).args(&args[1..]).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        let (disk, on) = (w.1.join("disk"), "/run/superci/disk");
        std::fs::File::create(&disk).unwrap().set_len(32 << 20).unwrap();
        std::fs::create_dir_all(on).unwrap();
        assert!(run(&["mkfs.ext4", "-q", &disk.to_string_lossy()]) && run(&["mount", "-o", "loop", &disk.to_string_lossy(), on]));
        let _ = std::fs::remove_file("/var/lib/superci/image.json");
        let (said, log) = in_vm(&w, served(make()), &["unshare", "--pid", "--fork", "--mount-proc", "sh", "-c", "\"$@\"; echo came back", "sh"], |_| Ok(()), &|_| {});
        // (Let go again, which one that is not held still cannot be.)
        let held = run(&["fsfreeze", "--unfreeze", on]);
        assert!(run(&["umount", on]));
        assert!(said.last() == Some(&Said::Made) && held && !log.contains("came back"), "{said:?} {held} {log}");
    });
}

/// One flow of the program's work, each with as much in it as fits: what it said. It goes on whatever fails.
type Flow = fn(&World) -> String;
const FLOWS: [(&str, Flow); 7] = [("container", in_containers), ("machine", on_machines), ("gitlab", of_gitlab), ("vm", in_vms), ("step", as_a_step), ("tree", of_a_tree), ("disk", from_a_disk)];

/// Ends a program that does not end by itself for long; what it said.
fn soon(mut c: std::process::Child) -> String {
    let until = Instant::now() + Duration::from_secs(12);
    while c.try_wait().unwrap().is_none() && Instant::now() < until { std::thread::sleep(Duration::from_millis(20)) }
    unsafe { libc::kill(c.id() as i32, libc::SIGTERM); }
    ended(c)
}

fn in_containers(w: &World) -> String {
    let contained = |order: &Value| soon(w.program(&["--container"]).env("SUPERCI_ORDER", order.to_string()).spawn().unwrap());
    let said = contained(&w.order("api"));
    // Another disk: the job is handed to the next.
    let file = Path::new("/var/lib/superci/image.json");
    std::fs::write(file, json!({ "parts": [{ "name": "api", "commit": "b", "fingerprint": "other", "from": "x", "lines": [] }] }).to_string()).unwrap();
    w.set(|t| (t.given, t.asked) = (false, vec![]));
    let mut first = w.program(&["--container"]).env("SUPERCI_ORDER", w.order("api").to_string()).spawn().unwrap();
    while w.said("/plane/image-next").is_empty() && first.try_wait().unwrap().is_none() { std::thread::sleep(Duration::from_millis(20)) }
    let _ = std::fs::remove_file(file);
    let mut order = w.order("api");
    (order["next"], order["jit"]) = (json!(true), json!(""));
    let next = contained(&order);
    said + &next + &soon(first)
}

fn on_machines(w: &World) -> String {
    ["own", "own", ""].into_iter().map(|image| { w.machine(); w.set(|t| (t.given, t.asked) = (false, vec![])); w.starts(&w.order(image)) }).collect()
}

fn of_gitlab(w: &World) -> String {
    let at = w.0.lock().unwrap().at.clone();
    let url = superci_core::gitlab_job::program("linux", if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" }).unwrap().0;
    // SAFETY: this process does this alone, and nothing of it reads its environment beside.
    unsafe { std::env::set_var("SUPERCI_STAND_IN", format!("{at}/bucket")); std::env::set_var("SUPERCI_STAND_IN_SUM", superci_core::crypto::sha256_hex(GITLAB_RUNNER.as_bytes())); }
    let cache = "#!/usr/bin/env python3\nimport http.server, threading\ns = http.server.HTTPServer(('127.0.0.1', 8257), http.server.SimpleHTTPRequestHandler)\nthreading.Timer(8, s.shutdown).start()\ns.serve_forever()\n";
    w.set(|t| { t.bucket.insert(url.trim_start_matches("https://").into(), GITLAB_RUNNER.into()); t.bucket.insert("cache/program".into(), cache.into()); });
    std::fs::write(w.1.join("runner/state"), r#"{"state":"success"}"#).unwrap();
    let mut order = w.of_gitlab("api", json!({}));
    order["jit"] = json!(superci_core::gitlab_job::with_cache(order["jit"].as_str().unwrap(), &format!("{at}/bucket/cache")));
    let said = soon(w.program(&["--container"]).env("SUPERCI_ORDER", order.to_string()).spawn().unwrap());
    std::fs::write("/run/superci/order.json", w.of_gitlab("own", json!({})).to_string()).unwrap();
    said + &soon(w.program(&[]).spawn().unwrap())
}

fn in_vms(w: &World) -> String {
    use superci_core::{job_image::Named, listener::Task};
    use superci_job::{keep::Keep, serve::{serve, typed, Work}};
    let files = w.1.join("files");
    let make = || -> Result<Work, String> {
        let (disk, name) = superci_job::local::Disk::find(&w.1.join("app"), "mac")?;
        let recipe = superci_job::net::done(superci_core::listener::read(&disk, &Named::Own(name))).map_err(|e| e.why)?;
        Ok(Work::Make { folders: superci_job::take::folders(&recipe, "base 1", "arm64", &files, 0).map_err(|e| e.why)?, done: (0, 0), files: files.clone() })
    };
    std::fs::create_dir_all(w.1.join("Xcode/Contents")).unwrap();
    std::fs::write(w.1.join("Xcode/Contents/version.plist"), "27.3").unwrap();
    let tar = Command::new("tar").args(["-c", "-C"]).arg(w.1.join("Xcode")).arg(".").output().unwrap().stdout;
    w.of_gitlab("", json!({}));
    std::fs::write(w.1.join("runner/state"), r#"{"state":"success"}"#).unwrap();
    let (jit, at, its) = { let jit = w.order("")["jit"].as_str().unwrap().to_string(); let t = w.0.lock().unwrap(); (jit, t.at.clone(), t.gitlab.clone()) };
    let works: [Result<Work, String>; 4] = [make(), Ok(Work::Do(Box::new(move || Task::GitHub { job: json!({ "jobDisplayName": "test" }), jit }))), Ok(Work::Do(Box::new(move || Task::GitLab { url: at, job: its, said: 7 }))), Ok(Work::Shell { term: "xterm".into(), size: (90, 30) })];
    works.into_iter().map(|work| {
        let shell = matches!(work, Ok(Work::Shell { .. }));
        let served = match work.and_then(|work| serve(work, Keep::default(), of_a_mac(tar.clone()), b"a program").map_err(|e| e.to_string())) { Ok(s) => s, Err(e) => return e };
        if !shell { return in_vm(w, served, &[], |_| Ok(()), &|_| {}).1 }
        // (Its person types a word, and is gone.)
        let at = format!("http://{}/{}", served.at, served.word);
        let c = Command::new(env!("CARGO_BIN_EXE_superci-job")).args(["vm", &at]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        std::thread::spawn(move || for (_, answer) in served.hears.iter() { let _ = answer.send(Ok(())); });
        if let Ok(mut mine) = served.shell.recv_timeout(Duration::from_secs(5)) { let _ = mine.write_all(&typed(b"true\n")).and_then(|()| mine.shutdown(std::net::Shutdown::Write)).map(|()| mine.read_to_end(&mut vec![])); }
        soon(c)
    }).collect()
}

fn as_a_step(w: &World) -> String {
    use superci_job::step::{run, Job, Machine};
    let large = "large things".repeat(1000);
    let (at, sha) = { let mut t = w.0.lock().unwrap(); t.bucket.insert("model".into(), large.clone().into()); (t.at.clone(), t.sha.clone()) };
    w.set(|t| t.large = json!({ "objects": [{ "oid": superci_core::crypto::sha256_hex(large.as_bytes()), "size": large.len(), "actions": { "download": { "href": format!("{at}/bucket/model"), "header": { "x-its": "own" } } } }] }));
    let temp = w.1.join("temp");
    std::fs::create_dir_all(&temp).unwrap();
    let vars = [("GITHUB_ACTIONS", "true"), ("GITHUB_SERVER_URL", &at), ("GITHUB_REPOSITORY", "acme/app"), ("GITHUB_SHA", &sha), ("RUNNER_TEMP", &temp.to_string_lossy()), ("GITHUB_ENV", &w.1.join("env").to_string_lossy()), ("SUPERCI_TOKEN", "t"), ("PATH", "/usr/bin:/bin")].map(|(k, v)| (k.to_string(), v.to_string()));
    let ended = run("large", Job::of(vars.into_iter()).unwrap(), &Machine { os: "linux", version: "26.04".into(), apps: "/nowhere".into() }, &superci_job::step::shown);
    format!("{ended:?}")
}

fn of_a_tree(w: &World) -> String {
    let tree = Command::new("tar").current_dir(w.1.join("app")).args(["-czf", "-", ".github"]).output().unwrap().stdout;
    w.set(|t| t.tree = tree);
    soon(w.program(&["--container"]).env("SUPERCI_ORDER", w.order("api").to_string()).spawn().unwrap())
}

/// (Read from a folder of git's, and from one that is none; and another repository's, with a sign-in of git's.)
fn from_a_disk(w: &World) -> String {
    use superci_core::{job_image::{named, Named}, listener::read};
    let app = w.1.join("app");
    let _ = std::os::unix::fs::symlink("tool.sh", app.join(".github/images/api/link"));
    let plain = w.1.join("plain");
    assert!(Command::new("cp").arg("-r").arg(app.join(".github/images")).arg(&plain).status().unwrap().success());
    // SAFETY: this process does this alone, and nothing of it reads its environment beside.
    unsafe { std::env::set_var("GIT_CONFIG_GLOBAL", w.1.join("gitconfig")); }
    std::fs::write(w.1.join("gitconfig"), "[credential]\n\thelper = \"!f() { echo username=a; echo password=b; }; f\"\n").unwrap();
    [(app, "api"), (plain, "./api")].into_iter().map(|(from, name)| {
        let (mut disk, name) = match superci_job::local::Disk::find(&from, name) { Ok(d) => d, Err(e) => return e };
        disk.site = w.0.lock().unwrap().at.clone();
        let mut said = match superci_job::net::done(read(&disk, &Named::Own(name))) { Ok(r) => superci_job::take::folders(&r, "b", "x64", &w.1.join("files"), 0).err().map(|s| s.why).unwrap_or_default(), Err(s) => s.why };
        if let Err(s) = superci_job::net::done(read(&disk, &named("acme/private/linux@v2").unwrap())) { said.push_str(&s.why) }
        said
    }).collect()
}

/// Every step of the program that can fail (`faults`) fails once, each in a run of its flow of its own, some at once: the
/// program says so and goes on or ends, never breaks down. (Without `SUPERCI_SWEEP_FAULTS=1` each flow is run once, with
/// nothing failing.)
#[test]
fn whatever_fails_on_the_way_the_program_goes_on_or_says_why() {
    const NAME: &str = "whatever_fails_on_the_way_the_program_goes_on_or_says_why";
    if let Ok(flow) = std::env::var("SUPERCI_STAND_IN_FLOW") {
        // (A network of its own: GitLab's cache is at one address on every machine.)
        assert!(Command::new("ip").args(["link", "set", "lo", "up"]).status().unwrap().success());
        let own = format!("FROM superci/ubuntu-26.04\nENV TOOL=yes\nCOPY tool.sh /srv/\nRUN echo '  a.service' >> {HOME}/systemd/wanted; echo 'a.service loaded active running A' >> {HOME}/systemd/running; true\n");
        let large = "large things".repeat(1000);
        let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize {}\n", superci_core::crypto::sha256_hex(large.as_bytes()), large.len());
        let [api, tool, note] = api();
        let w = World::new(&[api, tool, note, (".github/images/own/Dockerfile", &own), (".github/images/own/tool.sh", "true"), (".gitlab/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nENV TOOL=yes\nRUN true\n"), (".gitlab/images/own/Dockerfile", "FROM superci/ubuntu-26.04\nRUN true\n"),
            (".github/images/mac/Dockerfile", "FROM superci/macos-27-base\nCOPY --from=mac Xcode_27.3.app /srv/Xcode_27.3.app\n"), (".github/images/large/Dockerfile", "FROM superci/ubuntu-26.04\nCOPY model.bin /srv/\nRUN true\n"), (".github/images/large/model.bin", &pointer)]);
        println!("{}", FLOWS.iter().find(|f| f.0 == flow).unwrap().1(&w));
        return
    }
    let dir = std::path::PathBuf::from(format!("/var/tmp/superci-steps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // One run of a flow, in which the step so named fails: the steps it passed.
    let runs = |flow: &str, fails: &str| -> Option<Result<Vec<String>, String>> {
        let file = dir.join(superci_core::crypto::random_id(12));
        std::fs::write(&file, "").unwrap();
        std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o666)).unwrap();
        let o = apart(NAME, &[("SUPERCI_STAND_IN_FLOW", flow), ("SUPERCI_STAND_IN_STEPS", &file.to_string_lossy()), ("SUPERCI_STAND_IN_FAILS", fails)])?;
        let said = String::from_utf8_lossy(&[o.stdout, o.stderr].concat()).into_owned();
        if !o.status.success() || said.contains("panicked") { return Some(Err(format!("{flow}, {fails}: {said}"))) }
        let mut steps: Vec<String> = std::fs::read_to_string(&file).unwrap().lines().map(str::to_string).collect();
        if !fails.is_empty() && !steps.contains(&format!("failed {fails}")) { return Some(Err(format!("{flow}: {fails} did not fail: {said}"))) }
        steps.sort();
        steps.dedup();
        Some(if steps.is_empty() { Err(format!("{flow}: no steps: {said}")) } else { Ok(steps) })
    };
    // (A step of several flows fails in the first that has it. Some flows alone: `SUPERCI_SWEEP_FLOWS=vm,step`.)
    let only = std::env::var("SUPERCI_SWEEP_FLOWS").unwrap_or_default();
    let mut all: Vec<(&str, String)> = vec![];
    for (flow, _) in FLOWS.iter().filter(|(f, _)| only.is_empty() || only.split(',').any(|o| o == *f)) {
        let Some(steps) = runs(flow, "") else { return };
        for s in steps.unwrap() { if !all.iter().any(|(_, a)| *a == s) { all.push((flow, s)) } }
    }
    println!("{} steps", all.len());
    let broke = Mutex::new(vec![]);
    if std::env::var("SUPERCI_SWEEP_FAULTS").as_deref() == Ok("1") {
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| for _ in 0..8 { s.spawn(|| while let Some((flow, step)) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let began = Instant::now();
            let ended = runs(flow, step);
            // (Said as it goes: a sweep that is too slow, or cut short, shows by what.)
            if began.elapsed() > Duration::from_secs(20) { eprintln!("{flow}, {step}: {:?}", began.elapsed()) }
            if let Some(Err(e)) = ended { eprintln!("{e}"); broke.lock().unwrap().push(e) }
        }); });
    }
    std::fs::remove_dir_all(&dir).unwrap();
    let broke = broke.into_inner().unwrap();
    assert!(broke.is_empty(), "{} of {}:\n{}", broke.len(), all.len(), broke.join("\n\n"));
}
