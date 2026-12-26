//! GitLab's own runner, given a job that was taken already. The runner asks a server of ours on this machine for its
//! job, is given this one, once, and does it as any other; all else it asks there (the job's log, its status, its
//! artifacts) goes on to GitLab. The log it writes comes after what was said of the image.
use serde_json::Value;
use sha2::Digest;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use superci_core::gitlab_job;

use crate::faults::Step;
use crate::machine::User;
use crate::net::again;
use crate::report::said;
use crate::worker::Boss;

/// The control plane's cache on this machine, by its own link: the program that serves it (`superci-cache`), in
/// `folder`, and in the settings beside GitHub's runner (`github`) where it is, as a machine's start writes it there.
/// Without it a job does all the same.
pub fn serve_cache(link: &str, folder: &Path, github: &Path) -> Result<(), String> {
    const AT: &str = "127.0.0.1:8257";
    let agent = crate::net::agent(Duration::from_secs(60));
    let what = again(3, || {
        let mut r = agent.get(&format!("{link}/program")).call().step().map_err(said)?;
        if r.status() != 200 { return Err(format!("the cache's program could not be fetched: {}", r.status().as_u16())) }
        r.body_mut().with_config().limit(1 << 28).read_to_vec().map_err(said)
    })?;
    let program = placed(&what, folder, "superci-cache").step()?;
    std::process::Command::new(&program).arg("serve").arg(folder).env("SUPERCI_CACHE_PLANE", link).env("SUPERCI_CACHE_LISTEN", "127.0.0.1")
        .stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().step().map_err(|e| format!("{}: {e}", program.display()))?;
    if !crate::time::until(Duration::from_secs(5), Duration::from_millis(100), || TcpStream::connect(AT).is_ok()) { return Err("the cache's program did not start".into()) }
    let settings = github.join(".env");
    let text = std::fs::read_to_string(&settings).unwrap_or_default();
    let more = format!("TURBO_API=http://{AT}\nTURBO_TOKEN=superci\nTURBO_TEAM=superci\nNX_SELF_HOSTED_REMOTE_CACHE_SERVER=http://{AT}\nNX_SELF_HOSTED_REMOTE_CACHE_ACCESS_TOKEN=superci\n");
    std::fs::write(&settings, format!("{}\n{more}", text.trim_end())).step().map_err(|e| format!("{}: {e}", settings.display()))
}

/// GitLab's runner for a system, whole and as it should be.
pub fn fetched(os: &str, arch: &str) -> Result<Vec<u8>, String> {
    let (url, sum) = gitlab_job::program(os, arch).ok_or_else(|| format!("GitLab has no runner for {os} on {arch}"))?;
    // (In tests a stand-in's, as every other address: see `superci_core::io::stand_in`.)
    let url = superci_core::io::stand_in(&url);
    #[cfg(debug_assertions)]
    let sum = std::env::var("SUPERCI_STAND_IN_SUM").unwrap_or(sum.into());
    let agent = crate::net::agent(Duration::from_secs(300));
    again(4, || {
        let mut r = agent.get(&url).call().step().map_err(said)?;
        if r.status() != 200 { return Err(format!("GitLab's runner could not be fetched: {}", r.status().as_u16())) }
        let what = r.body_mut().with_config().limit(1 << 30).read_to_vec().step().map_err(said)?;
        if superci_core::crypto::hex(&sha2::Sha256::digest(&what)) != sum { return Err("GitLab's runner came other than it should be".into()) }
        Ok(what)
    })
}

/// The same for this machine, fetched beside whatever else is done.
pub fn fetching() -> JoinHandle<Result<Vec<u8>, String>> { std::thread::spawn(|| fetched(std::env::consts::OS, crate::cloud::arch())) }

/// Puts that program where a job's user can start it.
pub fn put(what: &[u8], folder: &Path) -> Result<PathBuf, String> { placed(what, folder, PROGRAM) }
const PROGRAM: &str = if cfg!(windows) { "gitlab-runner.exe" } else { "gitlab-runner" };

fn placed(what: &[u8], folder: &Path, name: &str) -> Result<PathBuf, String> {
    let at = folder.join(name);
    let said = |e: std::io::Error| format!("{}: {e}", at.display());
    std::fs::create_dir_all(folder).step().map_err(said)?;
    let _ = std::fs::remove_file(&at);
    std::fs::write(&at, what).step().map_err(said)?;
    #[cfg(unix)]
    std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).step().map_err(said)?;
    Ok(at)
}

/// What the runner said of the job's end, once GitLab has it.
type End = Arc<Mutex<Option<String>>>;

/// Apple's git keeps each sign-in in the keychain, which a job has none open of: it says so in the log at each fetch
/// GitLab's runner makes. So it keeps none, unless the image says how; a job that sets a helper of its own still can.
#[cfg(any(target_os = "macos", test))]
fn no_keychain(user: &User) {
    let git = |args: &[&str]| {
        let mut c = std::process::Command::new("git");
        c.args(["config", "--global"]).args(args).env("HOME", &user.home).current_dir(&user.home).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        user.runs(&mut c);
        c.status().is_ok_and(|s| s.success())
    };
    if !git(&["--get-all", "credential.helper"]) { git(&["credential.helper", ""]); }
}

/// What it runs a job's lines with.
const SHELL: &str = if cfg!(windows) { "pwsh" } else { "bash" };

pub struct Worker { child: std::process::Child, end: End }

impl Worker {
    /// `job` and `before`: as `listener::Task` has them; `more`: what the image sets; `github`: the folder of GitHub's
    /// runner, whose settings say where the machine's cache is.
    pub fn start(user: &User, github: &Path, program: &Path, url: &str, job: Value, before: u64, more: &[(String, String)]) -> Result<Worker, String> {
        let (l, at) = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr().map(|at| (l, at))).step().map_err(said)?;
        let end = End::default();
        let desk = Arc::new(Desk { url: url.trim_end_matches('/').into(), id: job["id"].to_string(), job: Mutex::new(Some(job.to_string())), said: before, end: end.clone(), agent: agent() });
        std::thread::spawn(move || l.incoming().flatten().for_each(|c| {
            let desk = desk.clone();
            std::thread::spawn(move || { let _ = desk.answer(c); });
        }));
        #[cfg(windows)]
        let home = PathBuf::from(r"C:\");
        #[cfg(not(windows))]
        let home = user.home.clone();
        let mut c = std::process::Command::new(program);
        c.args(["run-single", "-u", &format!("http://{at}"), "-t", "superci", "--name", "superci", "--executor", "shell", "--shell", SHELL, "--max-builds", "1"])
            .arg("--builds-dir").arg(home.join("builds")).arg("--cache-dir").arg(home.join("cache"))
            .current_dir(&home).env_clear().envs(cache(&std::fs::read_to_string(github.join(".env")).unwrap_or_default())).envs(crate::worker::environment(user, more))
            // (Its shells are not the first: Ubuntu's `.bash_logout` clears the screen at the end of the first, which
            // fails where there is none, and a job with it.)
            .env("SHLVL", "1").stdin(std::process::Stdio::null());
        if user.ids.is_some() { user.runs(&mut c); }
        #[cfg(target_os = "macos")]
        no_keychain(user);
        let child = c.spawn().step().map_err(|e| format!("{}: {e}", program.display()))?;
        Ok(Worker { child, end })
    }

    /// Waits for the job's end, in the words GitHub's worker ends with (`worker::DID`): it hears a cancel from GitLab
    /// itself.
    pub fn finish(mut self, boss: &dyn Boss) -> i32 {
        let mut told = false;
        let code = loop {
            match self.child.try_wait() { Ok(None) => {} ended => break ended.ok().flatten().and_then(|e| e.code()).unwrap_or(-1) }
            if !told && boss.leaving() {
                told = true;
                #[cfg(unix)]
                unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM); }
                #[cfg(windows)]
                let _ = self.child.kill();
            }
            std::thread::sleep(Duration::from_millis(200));
        };
        match self.end.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_deref() { Some("success") => 100, Some(_) => 102, None if (0..100).contains(&code) => -1 - code, None => -1 }
    }
}

/// What a machine's start wrote for GitHub's runner of the cache there (`superci-cache`): the tools' (Turbo, Nx), and
/// GitLab's runner's own, which the same program is to it as "S3" (keys that are no secret; the control plane says
/// what the job may do).
fn cache(settings: &str) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = crate::machine::etc_environment(settings).into_iter().filter(|(k, _)| k.starts_with("TURBO_") || k.starts_with("NX_")).collect();
    let Some(at) = all.iter().find_map(|(k, v)| (k == "TURBO_API").then(|| v.trim_start_matches("http://").to_string())).filter(|a| a.ends_with(":8257")) else { return all };
    all.extend([("CACHE_TYPE", "s3"), ("CACHE_SHARED", "true"), ("CACHE_PATH", "gl"), ("CACHE_S3_SERVER_ADDRESS", &at), ("CACHE_S3_ACCESS_KEY", "superci"), ("CACHE_S3_SECRET_KEY", "superci"), ("CACHE_S3_BUCKET_NAME", "superci"),
        ("CACHE_S3_BUCKET_LOCATION", "us-east-1"), ("CACHE_S3_INSECURE", "true"), ("CACHE_S3_AUTHENTICATION_TYPE", "access-key")].map(|(k, v)| (k.to_string(), v.to_string())));
    all
}

fn agent() -> ureq::Agent {
    // (Artifacts of any size pass here; where GitLab sends one elsewhere for them, the runner goes there itself.)
    ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_connect(Some(Duration::from_secs(20))).timeout_recv_response(Some(Duration::from_secs(600))).build().into()
}

struct Desk { url: String, id: String, job: Mutex<Option<String>>, said: u64, end: End, agent: ureq::Agent }

/// A body as it comes, in pieces of the length each says (`transfer-encoding: chunked`).
struct Pieces<R> { from: R, left: u64, over: bool }
impl<R: BufRead> Read for Pieces<R> {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        if self.over { return Ok(0) }
        if self.left == 0 {
            let mut l = String::new();
            self.from.read_line(&mut l)?;
            self.left = u64::from_str_radix(l.trim().split(';').next().unwrap_or_default(), 16).map_err(|_| std::io::Error::other("a piece without its length"))?;
            if self.left == 0 { self.over = true; return Ok(0) }
        }
        let most = to.len().min(self.left as usize);
        let n = self.from.read(&mut to[..most])?;
        if n == 0 { return Err(std::io::ErrorKind::UnexpectedEof.into()) }
        self.left -= n as u64;
        if self.left == 0 { let mut l = String::new(); self.from.read_line(&mut l)?; }
        Ok(n)
    }
}

/// What is said of one connection alone, and what each side says for itself.
const OWN: [&str; 8] = ["host", "connection", "transfer-encoding", "content-length", "accept-encoding", "expect", "keep-alive", "te"];

impl Desk {
    fn answer(&self, mut c: TcpStream) -> std::io::Result<()> {
        let mut r = BufReader::new(c.try_clone().step()?);
        let mut line = String::new();
        r.read_line(&mut line).step()?;
        let (method, path) = { let mut w = line.split_whitespace(); (w.next().unwrap_or_default().to_string(), w.next().unwrap_or_default().to_string()) };
        let (mut heads, mut length, mut pieces, mut waits) = (vec![], None, false, false);
        loop {
            let mut h = String::new();
            r.read_line(&mut h).step()?;
            if h.trim().is_empty() { break }
            let Some((k, v)) = h.split_once(':') else { continue };
            let (k, v) = (k.trim().to_lowercase(), v.trim().to_string());
            match k.as_str() { "content-length" => length = v.parse::<u64>().ok(), "transfer-encoding" => pieces = v.to_lowercase().contains("chunked"), "expect" => waits = true, _ => {} }
            if !OWN.contains(&k.as_str()) { heads.push((k, v)) }
        }
        // (One that is gone meanwhile sends nothing more: seen below.)
        if waits { let _ = c.write_all(b"HTTP/1.1 100 Continue\r\n\r\n"); }
        let place = path.split('?').next().unwrap_or_default();
        if place == "/api/v4/jobs/request" {
            std::io::copy(&mut r.take(length.unwrap_or(0)), &mut std::io::sink()).step()?;
            // (As GitLab gave it, once.)
            let job = self.job.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
            return match job { Some(j) => write!(c, "HTTP/1.1 201 Created\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{j}", j.len()), None => c.write_all(b"HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n") }
        }
        let own = place == format!("/api/v4/jobs/{}", self.id);
        let trace = place == format!("/api/v4/jobs/{}/trace", self.id);
        heads.iter_mut().filter(|(k, _)| trace && k == "content-range").for_each(|(_, v)| *v = later(v, self.said));
        let b = heads.iter().fold(ureq::http::Request::builder().method(method.as_str()).uri(format!("{}{path}", self.url)), |b, (k, v)| b.header(k, v));
        let mut state = None;
        let asked = if own && method == "PUT" {
            let mut body = vec![];
            if pieces { Pieces { from: r, left: 0, over: false }.read_to_end(&mut body) } else { r.take(length.unwrap_or(0)).read_to_end(&mut body) }.step()?;
            (body, state) = ends(body);
            b.header("content-length", body.len()).body(ureq::SendBody::from_owned_reader(std::io::Cursor::new(body))).map(|q| self.agent.run(q))
        } else if pieces {
            b.body(ureq::SendBody::from_owned_reader(Pieces { from: r, left: 0, over: false })).map(|q| self.agent.run(q))
        } else {
            let n = length.unwrap_or(0);
            // (Its length is said on, as GitLab wants a log's.)
            if n > 0 { b.header("content-length", n).body(ureq::SendBody::from_owned_reader(r.take(n))) } else { b.body(ureq::SendBody::none()) }.map(|q| self.agent.run(q))
        };
        let answer = match asked { Ok(Ok(a)) => a, Ok(Err(e)) => return refused(&mut c, &e.to_string()), Err(e) => return refused(&mut c, &e.to_string()) };
        let status = answer.status().as_u16();
        if let Some(s) = state.filter(|_| status == 200) { *self.end.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(s) }
        let heads: String = answer.headers().iter().map(|(k, v)| (k.as_str(), String::from_utf8_lossy(v.as_bytes()).into_owned())).filter(|(k, _)| !["connection", "transfer-encoding", "keep-alive"].contains(k))
            .map(|(k, v)| format!("{k}: {}\r\n", if trace && k == "range" { sooner(&v, self.said) } else { v })).collect();
        write!(c, "HTTP/1.1 {status} X\r\nconnection: close\r\n{heads}\r\n").step()?;
        // (Its length is said, or it ends with the connection.)
        std::io::copy(&mut answer.into_body().into_with_config().limit(u64::MAX).reader(), &mut c).map(|_| ())
    }
}

fn refused(c: &mut TcpStream, why: &str) -> std::io::Result<()> { write!(c, "HTTP/1.1 502 X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{why}", why.len()) }

/// A part of the job's log (`0-99`), after what was in it before; and GitLab's word on how far it is, without that.
fn later(range: &str, said: u64) -> String { moved(range, |n| n + said) }
fn sooner(range: &str, said: u64) -> String { moved(range, |n| n.saturating_sub(said)) }
fn moved(range: &str, by: impl Fn(u64) -> u64) -> String {
    let Some((a, b)) = range.split_once('-').and_then(|(a, b)| Some((a.trim().parse::<u64>().ok()?, b.trim().parse::<u64>().ok()?))) else { return range.into() };
    // (GitLab's own starts at nothing always: `0-120`.)
    format!("{}-{}", by(a), by(b))
}

/// What the runner says of its job's status, for GitLab: without its log's length and checksum, in which what was said
/// of the image is not. And how the job ended, if it says that.
fn ends(body: Vec<u8>) -> (Vec<u8>, Option<String>) {
    let Ok(mut v) = serde_json::from_slice::<Value>(&body) else { return (body, None) };
    let state = v["state"].as_str().filter(|s| ["success", "failed"].contains(s)).map(str::to_string);
    if let Some(o) = v.as_object_mut() { o.retain(|k, _| !["checksum", "output"].contains(&k.as_str())) }
    (v.to_string().into_bytes(), state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_job_s_log_goes_on_after_what_was_said_before() {
        assert_eq!((later("0-99", 40), sooner("0-139", 40), later("bytes", 40)), ("40-139".into(), "0-99".into(), "bytes".into()));
        assert_eq!((later("0-x", 40), later("x-1", 40)), ("0-x".into(), "x-1".into()));
        let (body, state) = ends(br#"{"state":"failed","checksum":"crc32:1","output":{"bytesize":9},"exit_code":1}"#.to_vec());
        assert_eq!((serde_json::from_slice::<Value>(&body).unwrap(), state.as_deref()), (json!({ "state": "failed", "exit_code": 1 }), Some("failed")));
        assert_eq!(ends(br#"{"state":"running"}"#.to_vec()).1, None);
        for odd in ["not JSON", "[]"] { assert_eq!(ends(odd.into()), (odd.into(), None)) }
    }

    /// It is told once that its machine goes away, however long it takes; ended with a code that is none of its own, it
    /// broke down.
    #[cfg(unix)]
    #[test]
    fn a_runner_that_ends_late_and_oddly_broke_down() {
        struct Leaves(std::time::Instant);
        impl Boss for Leaves { fn cancelled(&self) -> Option<std::time::Instant> { None } fn leaving(&self) -> bool { self.0.elapsed() > Duration::from_millis(600) } }
        let ends = |script: &str| Worker { child: std::process::Command::new("/bin/bash").args(["-c", script]).spawn().unwrap(), end: Default::default() }.finish(&Leaves(std::time::Instant::now()));
        assert_eq!([ends("trap '' TERM; sleep 1.5; exit 150"), ends("trap '' TERM; sleep 1.5; exit 3")], [-1, -4]);
    }

    #[test]
    fn a_machine_s_cache_is_gitlab_s_too() {
        let of = |t: &str, k: &str| cache(t).into_iter().find(|(n, _)| n == k).map(|(_, v)| v);
        let text = "LANG=C.UTF-8\nTURBO_API=http://10.0.0.4:8257\nTURBO_TOKEN=superci\n";
        assert_eq!((of(text, "CACHE_S3_SERVER_ADDRESS").as_deref(), of(text, "TURBO_TOKEN").as_deref(), of(text, "LANG")), (Some("10.0.0.4:8257"), Some("superci"), None));
        assert!(cache("LANG=C.UTF-8\n").is_empty() && of("TURBO_API=https://cache.acme.dev\n", "CACHE_TYPE").is_none());
    }

    #[test]
    fn a_body_in_pieces_is_read_whole_and_one_cut_short_is_no_body() {
        let read = |b: &[u8]| { let mut out = vec![]; Pieces { from: BufReader::new(b), left: 0, over: false }.read_to_end(&mut out).map(|_| out) };
        assert_eq!(read(b"3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n").unwrap(), b"abcde");
        assert!(read(b"5\r\nabc").is_err() && read(b"no").is_err());
        // (Its end is read once more; and a connection that breaks off anywhere.)
        let mut all = Pieces { from: BufReader::new(&b"0\r\n\r\n"[..]), left: 0, over: false };
        assert_eq!([all.read(&mut [0; 9]).unwrap(), all.read(&mut [0; 9]).unwrap()], [0, 0]);
        struct Dead;
        impl Read for Dead { fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> { Err(std::io::Error::other("the line is dead")) } }
        for b in ["", "5\r\n", "2\r\nab"] { assert_eq!(Pieces { from: b.as_bytes().chain(BufReader::new(Dead)), left: 0, over: false }.read_to_end(&mut vec![]).unwrap_err().to_string(), "the line is dead", "{b:?}") }
    }

    /// The runner is given its job once; its log is moved behind what was said, and its end is known.
    #[test]
    fn what_the_runner_asks_goes_on_to_gitlab() {
        let gitlab = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", gitlab.local_addr().unwrap());
        let (tell, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || for c in gitlab.incoming() {
            let mut c = c.unwrap();
            let mut r = BufReader::new(c.try_clone().unwrap());
            let (mut head, mut n) = (String::new(), 0usize);
            loop { let mut l = String::new(); r.read_line(&mut l).unwrap(); if l.trim().is_empty() { break } if let Some(v) = l.to_lowercase().strip_prefix("content-length: ") { n = v.trim().parse().unwrap() } head.push_str(&l.to_lowercase()); }
            let mut body = vec![0; n];
            if head.contains("chunked") { body.clear(); Pieces { from: r, left: 0, over: false }.read_to_end(&mut body).unwrap(); } else { r.read_exact(&mut body).unwrap(); }
            tell.send((head, String::from_utf8(body).unwrap())).unwrap();
            c.write_all(b"HTTP/1.1 200 OK\r\nrange: 0-49\r\njob-status: running\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok").unwrap();
        });
        let desk = Desk { url, id: "5".into(), job: Mutex::new(Some("{\"id\":5}".into())), said: 40, end: End::default(), agent: agent() };
        let ask = |head: &str, body: &str| {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
            write!(c, "{head}\r\nno head\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
            desk.answer(l.accept().unwrap().0).unwrap();
            let mut all = String::new();
            c.read_to_string(&mut all).unwrap();
            all
        };
        assert!(ask("POST /api/v4/jobs/request HTTP/1.1", "{}").ends_with("{\"id\":5}"));
        assert!(ask("POST /api/v4/jobs/request HTTP/1.1", "{}").starts_with("HTTP/1.1 204 "));
        let said = ask("PATCH /api/v4/jobs/5/trace?debug=0 HTTP/1.1\r\ncontent-range: 0-9\r\njob-token: t", "0123456789");
        let (head, body) = heard.recv().unwrap();
        assert!(head.starts_with("patch /api/v4/jobs/5/trace?debug=0 ") && head.contains("content-range: 40-49") && head.contains("job-token: t") && head.contains("content-length: 10"), "{head}");
        assert!(body == "0123456789" && said.contains("range: 0-9\r\n") && said.contains("job-status: running"), "{said}");
        assert_eq!(*desk.end.lock().unwrap(), None);
        // (Only its log is behind anything.)
        ask("POST /api/v4/jobs/5/artifacts HTTP/1.1\r\ncontent-range: 0-9", "0123456789");
        assert!(heard.recv().unwrap().0.contains("content-range: 0-9"));
        ask("PUT /api/v4/jobs/5 HTTP/1.1\r\ncontent-type: application/json", r#"{"state":"success","checksum":"x"}"#);
        assert_eq!((heard.recv().unwrap().1.as_str(), desk.end.lock().unwrap().as_deref()), (r#"{"state":"success"}"#, Some("success")));
        // What a job leaves (its artifacts) comes in pieces, and goes on as they come.
        let answered = |desk: &Desk, all: &[u8]| {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let mut c = TcpStream::connect(l.local_addr().unwrap()).unwrap();
            c.write_all(all).unwrap();
            desk.answer(l.accept().unwrap().0).unwrap();
            let mut said = String::new();
            c.read_to_string(&mut said).unwrap();
            said
        };
        const LEFT: &[u8] = b"POST /api/v4/jobs/5/artifacts HTTP/1.1\r\nexpect: 100-continue\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        let said = answered(&desk, LEFT);
        assert!(said.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 X") && heard.recv().unwrap().1 == "abcde", "{said}");
        // GitLab away, or an address that is none: said to the runner, which asks again.
        let gone = Desk { url: "http://127.0.0.1:1".into(), id: "5".into(), job: Mutex::new(None), said: 0, end: End::default(), agent: agent() };
        assert!(answered(&gone, b"GET /api/v4/jobs/5 HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 502 X"));
        assert!(answered(&gone, b"GET /a\x01b HTTP/1.1\r\n\r\n").starts_with("HTTP/1.1 502 X"));
    }

    /// Apple's git keeps no sign-in for a job, but by a helper of the image's own.
    #[test]
    fn a_job_s_git_has_no_keychain_unless_its_image_says_one() {
        let home = std::env::temp_dir().join(format!("superci-keychain-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        let user = User { name: String::new(), home: home.clone(), ids: None, env: None };
        no_keychain(&user);
        let has = || std::fs::read_to_string(home.join(".gitconfig")).unwrap();
        assert!(has().contains("[credential]") && has().contains("helper ="), "{}", has());
        std::fs::write(home.join(".gitconfig"), "[credential]\n\thelper = store\n").unwrap();
        no_keychain(&user);
        assert_eq!(has(), "[credential]\n\thelper = store\n");
        std::fs::remove_dir_all(&home).unwrap();
    }
}
