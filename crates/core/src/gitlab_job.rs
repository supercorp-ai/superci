//! A GitLab job whose steps run on the machine itself, taken in place of GitLab's runner. That runner is one program,
//! which asks GitLab for a job over plain HTTP and then does it. For such a job SuperCI asks first, as it would: the
//! job's image is only known once its commit is, and making it is said in the job's own log meanwhile. Then GitLab's
//! runner does the steps, given this one job by a small server beside it (`superci-job`'s `gitlab`): checkout, cache,
//! artifacts and masking are GitLab's own work. Nothing here runs anything.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::git::{Repo, Trouble};
use crate::io::{Http, Request, Response, Result};
use crate::job_image::Shared;
use crate::listener::{part, Facts, Folder, Part, Source, Stop};

/// GitLab's runner that does the steps: its version, and the SHA-256 of its program for each system.
pub const RUNNER: &str = "19.7.0";
const PROGRAMS: [(&str, &str, &str); 5] = [
    ("linux", "x64", "b6136a264e6576c6ac9df727d1922d39988e85e6163f39009d8bc529d64e8aa1"),
    ("linux", "arm64", "496934e52fe0e86cd8b53e4bbcf69635f711f7a9f7f4e55b4257e5612ff13153"),
    ("macos", "arm64", "805456f26b95b4ea936ded84688e56abafe882ab25acdaedf7ca7d8b3042c521"),
    ("macos", "x64", "0a627a0b30722d8480dd99e1827e97a2d12a72d6ada1428f40240bc56936d393"),
    ("windows", "x64", "77822bdcb1f6c53c4537548138a187cd0694a6d029f2d342b74db30588e5cfeb"),
];

/// Where that program is fetched for a system (`linux`, `x64`), and its SHA-256.
pub fn program(os: &str, arch: &str) -> Option<(String, &'static str)> {
    let (_, _, sum) = PROGRAMS.iter().find(|p| (p.0, p.1) == (os, arch))?;
    Some((format!("https://gitlab-runner-downloads.s3.amazonaws.com/v{RUNNER}/binaries/gitlab-runner-{}-{}{}", if os == "macos" { "darwin" } else { os }, if arch == "x64" { "amd64" } else { arch }, if os == "windows" { ".exe" } else { "" }), sum))
}

/// A GitLab runner's registration in one word, as a GitHub runner's just-in-time configuration is one: a machine is told
/// either the same way.
pub fn ticket(url: &str, token: &str) -> String { STANDARD.encode(json!({ "gitlab": { "url": url.trim_end_matches('/'), "token": token } }).to_string()) }

/// The same word for a machine that finds no cache beside it: with its link to the control plane's. (Any other word as
/// it is.)
pub fn with_cache(ticket: &str, link: &str) -> String {
    let Some(mut v) = read(ticket) else { return ticket.into() };
    v["gitlab"]["cache"] = link.into();
    STANDARD.encode(v.to_string())
}

/// That link, if the word has one.
pub fn cache_of(word: &str) -> Option<String> { read(word)?["gitlab"]["cache"].as_str().map(String::from) }

fn read(word: &str) -> Option<Value> { serde_json::from_slice::<Value>(&STANDARD.decode(word.trim()).ok()?).ok().filter(|v| v["gitlab"].is_object()) }

/// GitLab's address and the runner's token, if this is such a word.
pub fn of_ticket(word: &str) -> Option<(String, String)> {
    let v = read(word)?;
    Some((v["gitlab"]["url"].as_str()?.into(), v["gitlab"]["token"].as_str()?.into()))
}

/// A job taken.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    /// GitLab's address, as the control plane knows it.
    pub url: String,
    /// When it was taken (seconds since 1970).
    pub at: u64,
    /// The job as GitLab gave it.
    pub job: Value,
    /// This machine's link to the control plane's cache, where none was started beside it (see `with_cache`).
    #[serde(default)] pub cache: Option<String>,
}

/// What GitLab says of a job when it is told something of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    /// Somebody cancelled it: it is to end.
    pub cancelled: bool,
    /// It is over at GitLab, however that came: nothing more is taken for it.
    pub gone: bool,
    /// How often GitLab wants its log, in seconds: seldom while nobody looks at it.
    pub every: Option<u64>,
}

/// What GitLab's runner says of itself when it asks for a job (its version 19.7, its shell executor), by which GitLab
/// gives it only what it can do. Not that it confirms a job in a second step: the job counts as begun once it is taken.
fn words(os: &str, arch: &str) -> Value {
    let no = ["image", "services", "proxy", "service_variables", "service_multiple_aliases", "image_executor_opts", "service_executor_opts", "two_phase_job_commit"];
    let yes = ["variables", "artifacts", "cache", "fallback_cache_keys", "shared", "upload_multiple_artifacts", "upload_raw_artifacts", "session", "terminal", "refspecs", "masking", "raw_variables", "artifacts_exclude",
        "multi_build_steps", "trace_reset", "trace_checksum", "trace_size", "vault_secrets", "cancelable", "return_exit_code", "cancel_gracefully", "native_steps_integration", "job_inputs", "job_scoped_runner_token"];
    let features: serde_json::Map<String, Value> = no.iter().map(|f| (f.to_string(), false.into())).chain(yes.iter().map(|f| (f.to_string(), true.into()))).collect();
    json!({ "name": "gitlab-runner", "version": RUNNER, "platform": if os == "macos" { "darwin" } else { os }, "architecture": if arch == "x64" { "amd64" } else { arch }, "executor": "shell",
        "shell": if os == "windows" { "pwsh" } else { "bash" }, "features": features, "config": { "gpus": "" } })
}

/// The job GitLab has for this runner, if it has one now.
pub async fn take(http: &dyn Http, url: &str, token: &str, os: &str, arch: &str, now_secs: u64) -> Result<Option<Held>> {
    let body = json!({ "info": words(os, arch), "token": token, "system_id": "s_superci" });
    let r = http.send(Request::new("POST", &format!("{url}/api/v4/jobs/request")).with_header("content-type", "application/json").with_header("accept", "application/json").with_header("runner-token", token)
        .with_header("user-agent", &format!("gitlab-runner {RUNNER} (superci)")).with_body(body.to_string())).await?;
    match r.status {
        201 => Ok(Some(Held { url: url.into(), at: now_secs, job: serde_json::from_slice(&r.body).map_err(|e| format!("GitLab's job is not understood: {e}"))?, cache: None })),
        // (409: another runner took it at that moment.)
        204 | 409 => Ok(None),
        s => Err(format!("GitLab gives this runner no job: {s} {}", r.body_text().chars().take(200).collect::<String>())),
    }
}

/// Why a job ends before its steps, in GitLab's words: its own doing (`retry:` leaves it), or its machine's.
fn reason(stop: &Stop) -> &'static str { if stop.machine { "runner_system_failure" } else { "script_failure" } }

impl Held {
    fn variable(&self, key: &str) -> &str { self.job["variables"].as_array().into_iter().flatten().find(|v| v["key"] == key).and_then(|v| v["value"].as_str()).unwrap_or_default() }

    pub fn facts(&self) -> Facts {
        let of = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let own = |k: &str| self.variable(k).to_string();
        let name = of(&self.job["job_info"]["name"]);
        // (A merge request from another project whose pipeline runs in this one.)
        let from = self.variable("CI_MERGE_REQUEST_SOURCE_PROJECT_ID");
        let fork = !from.is_empty() && from != self.variable("CI_PROJECT_ID");
        Facts {
            name: name.clone(), job: name, repo: own("CI_PROJECT_PATH"), sha: of(&self.job["git_info"]["sha"]), run: own("CI_PIPELINE_ID"), ref_type: of(&self.job["git_info"]["ref_type"]),
            private: self.variable("CI_PROJECT_VISIBILITY") != "public", fork: if fork { self.variable("CI_MERGE_REQUEST_IID").parse().ok().or(Some(0)) } else { None },
            site: Some(own("CI_SERVER_URL")).filter(|s| s.starts_with("http")).unwrap_or_else(|| self.url.clone()),
            token: Some(own("CI_JOB_TOKEN")).filter(|t| !t.is_empty()).unwrap_or_else(|| of(&self.job["token"])),
        }
    }

    /// The Docker image its file names (`image:`), which nothing uses here.
    pub fn image(&self) -> Option<&str> { self.job["image"]["name"].as_str().filter(|n| !n.is_empty()) }

    /// Whether GitLab's runner writes the time before each line of its log, which it does unless told not to: then every
    /// line before has it too, as GitLab goes by the first.
    pub fn timed(&self) -> bool { !["false", "0"].contains(&self.variable("FF_TIMESTAMPS").to_lowercase().as_str()) }

    /// Whether its file has containers started beside it (`services:`), which only Docker can.
    pub fn services(&self) -> bool { self.job["services"].as_array().is_some_and(|s| !s.is_empty()) }

    /// The Xcode a job of GitLab's own Macs asks for (`DEVELOPER_DIR: /Applications/Xcode-26.3.0.app/…`): its version.
    pub fn xcode(&self) -> Option<String> {
        let version = self.variable("DEVELOPER_DIR").split_once("/Applications/Xcode")?.1.trim_start_matches(['-', '_']).split(".app").next()?;
        let words: Vec<&str> = version.split('.').collect();
        if !(1..=3).contains(&words.len()) || !words.iter().all(|w| (1..=3).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit())) { return None }
        // (`26.3.0` is Apple's 26.3.)
        Some(if words.len() == 3 && words[2] == "0" { words[..2].join(".") } else { version.into() })
    }

    async fn ask(&self, http: &dyn Http, method: &str, what: &str, range: Option<String>, body: Vec<u8>) -> Result<Response> {
        let token = self.job["token"].as_str().unwrap_or_default();
        let mut r = Request::new(method, &format!("{}/api/v4/jobs/{}{what}", self.url, self.job["id"])).with_header("job-token", token).with_header("user-agent", &format!("gitlab-runner {RUNNER} (superci)")).with_body(body);
        r = r.with_header("content-type", if range.is_some() { "text/plain" } else { "application/json" });
        if let Some(range) = range { r = r.with_header("content-range", &range) }
        http.send(r).await
    }

    /// Adds to the job's log, whose length is `at` as far as is known (GitLab says it, where that is not so).
    pub async fn log(&self, http: &dyn Http, at: &mut u64, text: &str) -> Result<Heard> {
        for _ in 0..3 {
            let r = self.ask(http, "PATCH", "/trace", Some(format!("{at}-{}", *at + text.len() as u64 - 1)), text.as_bytes().to_vec()).await?;
            match r.status {
                202 => { *at += text.len() as u64; return Ok(heard(&r)) }
                416 => *at = length(&r).ok_or("GitLab did not say how long the job's log is")?,
                _ => return over(r),
            }
        }
        Err("somebody else writes the job's log".into())
    }

    /// Says the job goes on, with nothing to write.
    pub async fn alive(&self, http: &dyn Http) -> Result<Heard> {
        let body = json!({ "token": self.job["token"], "state": "running" }).to_string();
        let r = self.ask(http, "PUT", "", None, body.into()).await?;
        if r.status == 200 { Ok(heard(&r)) } else { over(r) }
    }

    async fn end(&self, http: &dyn Http, reason: &str) -> Result<()> {
        let r = self.ask(http, "PUT", "", None, json!({ "token": self.job["token"], "state": "failed", "failure_reason": reason, "exit_code": 1 }).to_string().into()).await?;
        // (One GitLab ended meanwhile takes no such word: no matter.)
        if r.status < 300 { Ok(()) } else { over(r).map(|_| ()) }
    }

    /// Ends the job before its steps: failed, for this reason, which its log says.
    pub async fn stop(&self, http: &dyn Http, stop: &Stop) -> Result<()> {
        let place = stop.file.as_ref().map(|(f, l)| format!(" ({f} line {l})")).unwrap_or_default();
        let _ = self.log(http, &mut 0, &format!("\x1b[31;1mERROR: {}{place}: {}\x1b[0;m\n", stop.title, stop.why)).await;
        self.end(http, reason(stop)).await
    }

    /// Ends a job that somebody cancelled. (GitLab knows; it waits for the runner to be done.)
    pub async fn cancel(&self, http: &dyn Http) -> Result<()> { self.end(http, "job_canceled").await }

    /// The job for GitLab's runner: with the time it has left.
    pub fn left(&self, now_secs: u64) -> Value {
        let mut job = self.job.clone();
        if let Some(t) = job["runner_info"]["timeout"].as_u64() { job["runner_info"]["timeout"] = t.saturating_sub(now_secs.saturating_sub(self.at)).max(60).into() }
        job
    }
}

/// How long the job's log is, as an answer says it (`Range: 0-120`).
pub fn length(r: &Response) -> Option<u64> { r.header("range")?.split_once('-')?.1.trim().parse().ok() }

fn heard(r: &Response) -> Heard {
    let status = r.header("job-status").unwrap_or_default();
    Heard { cancelled: ["canceled", "canceling"].contains(&status), gone: ["failed", "success", "skipped"].contains(&status), every: r.header("x-gitlab-trace-update-interval").and_then(|n| n.parse().ok()) }
}

/// An answer that is no yes: the job is over there (GitLab takes no word of one that is not running), or GitLab is not
/// well, which is asked again.
fn over(r: Response) -> Result<Heard> {
    match r.status { 401 | 403 | 404 => { let h = heard(&r); Ok(Heard { gone: !h.cancelled, ..h }) } s => Err(format!("GitLab answered {s} {}", r.body_text().chars().take(200).collect::<String>())) }
}

/// A job's image, as its tag names it, read with the job's own token.
pub struct Gitlab<'a> { pub http: &'a dyn Http, pub facts: Facts }

impl Gitlab<'_> {
    fn repo(&self, path: &str) -> Repo { Repo { url: format!("{}/{path}", self.facts.site), auth: Some((USER.into(), self.facts.token.clone())) } }
}
/// Who a job's token signs in as.
pub const USER: &str = "gitlab-ci-token";

#[async_trait::async_trait(?Send)]
impl Source for Gitlab<'_> {
    async fn own(&self, name: &str) -> std::result::Result<Part, Stop> {
        let f = &self.facts;
        part(self.http, &Folder { whole: name.into(), repo: self.repo(&f.repo), commit: f.sha.clone(), path: format!(".gitlab/images/{name}"), name: f.repo.clone(), own: true }).await
    }
    async fn beside(&self, last: &Part, name: &str) -> std::result::Result<Part, Stop> { part(self.http, &Folder::beside(last, name)?).await }
    async fn shared(&self, image: &Shared) -> std::result::Result<Part, Stop> {
        let whole = format!("{}@{}", image.path, image.at);
        // (Where the project ends in a name is known to GitLab alone: each length is asked for.)
        for (project, path) in image.places(false) {
            let repo = self.repo(&project);
            match repo.commit(self.http, &image.at).await {
                Ok(commit) => return part(self.http, &Folder { whole, repo, commit, path, name: project, own: false }).await,
                Err(Trouble::NotReadable(_)) => {}
                Err(Trouble::NoCommit) => return Err(Stop::new(format!("{project} has no tag, branch or commit {}", image.at))),
                Err(t) => return Err(Stop::new(format!("{whole} cannot be read: {t}"))),
            }
        }
        // (GitLab says no more than that this job's token may not read it.)
        Err(Stop::new(format!("{} is not there, or this job may not read it. Add {} to that project's job token allowlist (its Settings, CI/CD, Job token permissions), and give the person who started this pipeline read access to it", image.path, self.facts.repo)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    struct Site<'a> { asked: RefCell<Vec<Request>>, says: &'a dyn Fn(&Request) -> Response }
    #[async_trait::async_trait(?Send)]
    impl Http for Site<'_> {
        async fn send(&self, r: Request) -> Result<Response> { let a = (self.says)(&r); self.asked.borrow_mut().push(r); Ok(a) }
    }
    fn site(says: &dyn Fn(&Request) -> Response) -> Site<'_> { Site { asked: Default::default(), says } }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }
    fn answer(status: u16, body: &str) -> Response { Response::new(status, "application/json", body.to_string()) }
    fn with(mut r: Response, k: &str, v: &str) -> Response { r.headers.push((k.into(), v.into())); r }

    fn held() -> Held {
        let vars = [("CI_PROJECT_PATH", "acme/app"), ("CI_PROJECT_ID", "7"), ("CI_PIPELINE_ID", "70"), ("CI_PROJECT_VISIBILITY", "private"), ("CI_SERVER_URL", "https://gitlab.acme.com"), ("CI_JOB_TOKEN", "glcbt-1")];
        Held { url: "https://gitlab.acme.com".into(), at: 1_000, job: json!({ "id": 5, "token": "glcbt-1", "job_info": { "name": "test" }, "git_info": { "sha": "a".repeat(40), "ref_type": "branch" }, "runner_info": { "timeout": 3600 },
            "variables": vars.iter().map(|(k, v)| json!({ "key": k, "value": v })).collect::<Vec<_>>() }), cache: None }
    }
    fn with_variable(k: &str, v: &str) -> Held { let mut h = held(); h.job["variables"].as_array_mut().unwrap().push(json!({ "key": k, "value": v })); h }

    #[test]
    fn a_runner_s_registration_is_one_word() {
        let t = ticket("https://gitlab.acme.com/", "glrt-x");
        assert!(t.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b)), "a word a machine's script takes");
        assert_eq!(of_ticket(&t), Some(("https://gitlab.acme.com".into(), "glrt-x".into())));
        // GitHub's own is none.
        let with = with_cache(&t, "https://plane.example/cache/abc");
        assert_eq!((of_ticket(&with), cache_of(&with).as_deref(), cache_of(&t)), (of_ticket(&t), Some("https://plane.example/cache/abc"), None));
        assert_eq!((with_cache("e30=", "x"), with_cache("no base64!", "x")), ("e30=".into(), "no base64!".into()));
        assert_eq!((of_ticket(&STANDARD.encode(r#"{".runner":"e30="}"#)), of_ticket("no base64!")), (None, None));
    }

    #[test]
    fn a_job_is_asked_for_as_gitlab_s_runner_would() {
        let s = site(&|r| if r.header("runner-token") == Some("glrt-x") { answer(201, r#"{"id":5,"token":"t"}"#) } else { answer(204, "") });
        let h = run(take(&s, "https://gitlab.acme.com", "glrt-x", "macos", "arm64", 9)).unwrap().unwrap();
        assert_eq!((h.at, h.job["id"].as_u64()), (9, Some(5)));
        let body: Value = serde_json::from_slice(&s.asked.borrow()[0].body).unwrap();
        assert_eq!((body["info"]["platform"].as_str(), body["info"]["shell"].as_str(), &body["info"]["features"]["cancelable"], &body["info"]["features"]["two_phase_job_commit"]), (Some("darwin"), Some("bash"), &json!(true), &json!(false)));
        assert_eq!(run(take(&s, "https://gitlab.acme.com", "other", "linux", "x64", 9)), Ok(None));
        assert!(run(take(&site(&|_| answer(403, "no")), "https://x", "t", "linux", "x64", 9)).unwrap_err().contains("403 no"));
    }

    #[test]
    fn what_a_job_is_of_is_read_from_what_gitlab_gave() {
        let f = held().facts();
        assert_eq!((f.repo.as_str(), f.name.as_str(), f.run.as_str(), f.private, f.fork, f.site.as_str(), f.token.as_str()), ("acme/app", "test", "70", true, None, "https://gitlab.acme.com", "glcbt-1"));
        let mut h = with_variable("CI_MERGE_REQUEST_SOURCE_PROJECT_ID", "7");
        assert_eq!(h.facts().fork, None, "a merge request of its own");
        h.job["variables"].as_array_mut().unwrap().last_mut().unwrap()["value"] = "8".into();
        h.job["variables"].as_array_mut().unwrap().push(json!({ "key": "CI_MERGE_REQUEST_IID", "value": "12" }));
        assert_eq!(h.facts().fork, Some(12));
        let of = |v: &str| with_variable("DEVELOPER_DIR", v).xcode();
        assert_eq!((of("/Applications/Xcode-26.3.0.app/Contents/Developer"), of("/Applications/Xcode_26.0.1.app/Contents/Developer")), (Some("26.3".into()), Some("26.0.1".into())));
        assert_eq!((of("/Applications/Xcode.app/Contents/Developer"), held().xcode()), (None, None));
        assert_eq!(held().left(1_600)["runner_info"]["timeout"], 3_000);
        assert_eq!(held().left(9_000)["runner_info"]["timeout"], 60);
    }

    #[test]
    fn its_log_goes_on_where_it_ends_and_says_when_it_is_cancelled() {
        let s = site(&|r| match r.header("content-range") {
            Some("0-2") => with(answer(416, ""), "range", "0-40"),
            Some("40-42") => with(with(answer(202, ""), "job-status", "canceling"), "x-gitlab-trace-update-interval", "60"),
            _ => answer(403, "Job is not processing on runner"),
        });
        let mut at = 0;
        assert_eq!(run(held().log(&s, &mut at, "one")), Ok(Heard { cancelled: true, gone: false, every: Some(60) }));
        assert_eq!((at, s.asked.borrow().len()), (43, 2));
        assert_eq!(run(held().log(&s, &mut at, "two")), Ok(Heard { gone: true, ..Heard::default() }), "over there");
        assert!(run(held().alive(&site(&|_| answer(502, "")))).is_err());
    }

    #[test]
    fn a_job_that_cannot_begin_fails_with_its_reason_in_its_log() {
        let s = site(&|r| if r.method == "PATCH" { answer(202, "") } else { answer(200, "") });
        let stop = Stop { file: Some((".gitlab/images/ios/Dockerfile".into(), 4)), ..Stop::new("it ended with 1") };
        run(held().stop(&s, &stop)).unwrap();
        let asked = s.asked.take();
        assert!(String::from_utf8_lossy(&asked[0].body).contains("ERROR: The job's image (.gitlab/images/ios/Dockerfile line 4): it ended with 1"));
        assert_eq!(serde_json::from_slice::<Value>(&asked[1].body).unwrap()["failure_reason"], "script_failure");
        run(held().stop(&s, &Stop { machine: true, ..stop })).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&s.asked.borrow().last().unwrap().body).unwrap()["failure_reason"], "runner_system_failure");
    }

    #[test]
    fn a_shared_image_is_looked_for_at_each_length_a_project_s_name_can_have() {
        let s = site(&|_| answer(403, ""));
        let Err(stop) = run(Gitlab { http: &s, facts: held().facts() }.shared(&Shared { path: "acme/mobile/images/ios".into(), at: "v2".into() })) else { panic!() };
        assert!(stop.why.contains("Add acme/app to that project's job token allowlist"), "{}", stop.why);
        assert_eq!(s.asked.borrow().iter().map(|r| r.url.clone()).collect::<Vec<_>>(), ["acme/mobile", "acme/mobile/images", "acme/mobile/images/ios"].map(|p| format!("https://gitlab.acme.com/{p}.git/git-upload-pack")));
        assert!(s.asked.borrow()[0].header("authorization").is_some());
    }
}
