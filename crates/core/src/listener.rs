//! A job that runs in an image of its own, taken in place of its site's own runner (GitLab's: see `gitlab_job`). GitHub's runner is two programs: its
//! *listener* takes the job, says every minute that it lives and passes a cancel on; its *worker* does the job. For
//! such a job SuperCI is the listener, as the image is only known once the job is (its commit, its own sign-in), and
//! GitHub's worker is started when the machine has it. How a job is taken is in `route` (a route job is taken the same
//! way); here is the rest: its sign of life, what it is, and what its image is made of, read with the job's own
//! sign-in. Nothing here runs anything.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::dockerfile::{self, Base, File};
use crate::git::{self, Entry, Repo, Trouble};
use crate::gitlab_job;
use crate::io::{Http, Result};
use crate::job_image::{Named, Ready, Shared};
use crate::route::{self, Heard, JobRequest, Me};

/// A job taken: all that is needed to go on with it, here or on another machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Taken { GitHub(Box<Held>), GitLab(Box<gitlab_job::Held>) }

/// A job as whatever does its steps is given it: GitHub's worker, or GitLab's runner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Task {
    /// Its message, and its runner's configuration.
    #[serde(rename = "github")] GitHub { job: Value, jit: String },
    /// Where GitLab is, the job, and how much is in its log already.
    #[serde(rename = "gitlab")] GitLab { url: String, job: Value, said: u64 },
}

impl Task {
    /// Its name as its site shows it, on one line.
    pub fn name(&self) -> String { match self { Task::GitHub { job, .. } => &job["jobDisplayName"], Task::GitLab { job, .. } => &job["job_info"]["name"] }.as_str().unwrap_or_default().replace(['\n', '\r'], " ") }
}

impl Taken {
    pub fn facts(&self) -> Facts { match self { Taken::GitHub(t) => t.facts(), Taken::GitLab(t) => t.facts() } }
    /// Where it is from, by its name.
    pub fn site(&self) -> &'static str { match self { Taken::GitHub(_) => "GitHub", Taken::GitLab(_) => "GitLab" } }
    /// `said`: how much is in its log already; `now_secs`: a job has only so long, its image's making counted.
    pub fn task(&self, said: u64, now_secs: u64) -> Task {
        match self { Taken::GitHub(t) => Task::GitHub { job: t.job.clone(), jit: t.jit.clone() }, Taken::GitLab(t) => Task::GitLab { url: t.url.clone(), job: t.left(now_secs), said } }
    }
    /// (GitLab's control plane judges a job by GitLab's own record of it, as soon as it runs.)
    pub async fn refused(&self, http: &dyn Http, link: &str) -> Option<String> { match self { Taken::GitHub(t) => t.refused(http, link).await, Taken::GitLab(_) => None } }
    /// Ends the job as cancelled, before its steps.
    pub async fn cancel(&self, http: &dyn Http) -> Result<()> { match self { Taken::GitHub(t) => t.cancel(http).await, Taken::GitLab(t) => t.cancel(http).await } }
    /// Ends the job before its steps: failed, for this reason.
    pub async fn stop(&self, http: &dyn Http, stop: &Stop) -> Result<()> { match self { Taken::GitHub(t) => t.stop(http, stop).await, Taken::GitLab(t) => t.stop(http, stop).await } }
}

/// A job of GitHub's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Held {
    /// The runner's just-in-time configuration (its key: for another token when this one runs out).
    pub jit: String,
    pub broker: String,
    pub token: String,
    pub session: String,
    pub request: JobRequest,
    /// The job's message, whole: what GitHub's worker is given.
    pub job: Value,
}

/// Whether the job is still this runner's.
#[derive(Clone, Debug, PartialEq)]
pub enum Alive {
    /// It is, until this time unless told again (`2026-12-23T01:12:57.2Z`).
    Until(String),
    /// GitHub has no such job any more: it was ended there.
    Gone,
    /// GitHub did not say; asked again soon.
    Unknown(String),
}

/// The runner, at the broker: what takes a job.
pub struct Session { jit: route::Jit, encoded: String, me: Me, broker: String, token: String, id: String }

impl Session {
    /// Signed in as the runner of a just-in-time configuration.
    pub async fn open(http: &dyn Http, encoded: &str, me: Me, now_secs: u64) -> Result<Session> {
        let jit = route::decode(encoded)?;
        let token = route::token(http, &jit, &me, now_secs).await?;
        let id = route::session(http, &jit, &token, &me).await?;
        Ok(Session { broker: jit.broker.clone(), jit, encoded: encoded.into(), me, token, id })
    }

    /// The session of a job taken, on another machine or after a restart.
    pub fn of(taken: &Held, me: Me) -> Result<Session> {
        Ok(Session { jit: route::decode(&taken.jit)?, encoded: taken.jit.clone(), me, broker: taken.broker.clone(), token: taken.token.clone(), id: taken.session.clone() })
    }

    /// The job GitHub has for this runner, once it has one (none yet: it waited, ask again).
    pub async fn take(&mut self, http: &dyn Http) -> Result<Option<Held>> {
        let Some(request) = route::message(http, &mut self.broker, &self.token, &self.id, &self.me).await? else { return Ok(None) };
        // (Not every broker wants to be told; the job is taken either way.)
        let _ = route::acknowledge(http, &self.broker, &self.token, &self.id, &self.me, &request).await;
        let job = route::acquire(http, &self.token, &self.me, &request).await?;
        Ok(Some(Held { jit: self.encoded.clone(), broker: self.broker.clone(), token: self.token.clone(), session: self.id.clone(), request, job }))
    }

    /// Waits for what GitHub says while the job is here: the seconds the job has to end, when it is cancelled.
    pub async fn cancelled(&mut self, http: &dyn Http, now_secs: u64) -> Result<Option<u64>> {
        match route::hear(http, &mut self.broker, &self.token, &self.id, &self.me, true).await? {
            Heard::Cancelled(seconds) => Ok(Some(seconds)),
            Heard::SignedOut => { self.token = route::token(http, &self.jit, &self.me, now_secs).await?; Ok(None) }
            // (That there is a newer runner, or another job: this one has its one job.)
            Heard::Nothing | Heard::Job(_) | Heard::Other(_) => Ok(None),
        }
    }

    pub async fn close(&self, http: &dyn Http) { route::end_session(http, &self.broker, &self.token, &self.id).await }
}

/// What a job is of, as GitHub says it in its message.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Facts {
    /// Its name as GitHub shows it.
    pub name: String,
    pub repo: String,
    pub sha: String,
    pub run: String,
    pub ref_type: String,
    /// Its name in the workflow's file.
    pub job: String,
    pub private: bool,
    /// The pull request it is of, when that comes from a fork: what is made for it is kept for it alone.
    pub fork: Option<u64>,
    /// GitHub's address (`https://github.com`).
    pub site: String,
    /// The job's own sign-in for its repository.
    pub token: String,
}

impl Held {
    pub fn facts(&self) -> Facts {
        let github = route::plain(&self.job["contextData"]["github"]);
        let variable = |k: &str| self.job["variables"][k]["value"].as_str().unwrap_or_default().to_string();
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let pull = &github["event"]["pull_request"];
        let whole = |v: &Value| v.as_f64().map(|n| n as u64);
        // (A fork that was deleted has no repository: a fork's still, as one of this repository's has.)
        let fork = pull.is_object() && !pull["head"]["repo"]["full_name"].as_str().is_some_and(|r| r.eq_ignore_ascii_case(&text(&github["repository"])));
        let site = Some(text(&github["server_url"])).filter(|s| s.starts_with("http")).unwrap_or_else(|| "https://github.com".into());
        Facts {
            name: text(&self.job["jobDisplayName"]), repo: text(&github["repository"]), sha: text(&github["sha"]), run: text(&github["run_id"]), ref_type: text(&github["ref_type"]),
            job: variable("system.github.job"), private: github["event"]["repository"]["private"] == true, fork: if fork { whole(&pull["number"]) } else { None }, site,
            token: Some(variable("system.github.token")).filter(|t| !t.is_empty()).unwrap_or_else(|| text(&github["token"])),
        }
    }

    /// Asks the control plane, before anything of the job's runs, whether it may run where it was sent (`link`: a queue
    /// with rules, see `aws::check_hook`): why not, if so.
    pub async fn refused(&self, http: &dyn Http, link: &str) -> Option<String> {
        let f = self.facts();
        let r = http.send(crate::io::Request::new("POST", link).with_header("content-type", "application/x-www-form-urlencoded").with_body(route::form(&[("repo", &f.repo), ("run", &f.run), ("ref_type", &f.ref_type), ("job", &f.job)]))).await;
        match r {
            Ok(r) if r.status == 200 => Some(r.body_text()).filter(|t| t != "ok"),
            _ => Some("SuperCI could not ask its control plane whether this job may use its queue, so it does not run it".into()),
        }
    }

    /// Ends the job as cancelled, before its steps.
    pub async fn cancel(&self, http: &dyn Http) -> Result<()> { route::cancel(http, &self.request, &self.job).await }

    /// Tells GitHub the job is still being done; asked for each minute (GitHub gives it ten).
    pub async fn renew(&self, http: &dyn Http) -> Alive {
        let Some((url, token)) = route::job_connection(&self.job) else { return Alive::Unknown("the job says no address".into()) };
        let body = json!({ "planId": self.job["plan"]["planId"], "jobId": self.job["jobId"] });
        match route::send_json(http, "POST", &route::join(&url, "renewjob"), &token, Some(&body)).await {
            Ok(r) if r.status == 200 => Alive::Until(serde_json::from_slice::<Value>(&r.body).ok().and_then(|v| v["lockedUntil"].as_str().map(str::to_string)).unwrap_or_default()),
            Ok(r) if r.status == 404 => Alive::Gone,
            Ok(r) => Alive::Unknown(format!("{} {}", r.status, route::said(&r))),
            Err(e) => Alive::Unknown(e),
        }
    }

    /// Ends the job before its steps: failed, for this reason.
    pub async fn stop(&self, http: &dyn Http, stop: &Stop) -> Result<()> {
        route::fail(http, &self.request, &self.job, &stop.title, &stop.why, stop.file.as_ref().map(|(f, l)| (f.as_str(), *l))).await
    }

    /// Where another repository's image is, and a sign-in for it, as GitHub gives them for a shared action: so what
    /// may use a shared action there may use an image, and the company's rules for actions hold for images too.
    async fn shared(&self, http: &dyn Http, facts: &Facts, image: &Shared) -> std::result::Result<Folder, Stop> {
        let (owner, name, path) = image.github();
        let (repo, whole) = (format!("{owner}/{name}"), format!("{}@{}", image.path, image.at));
        let no = |why: String| Stop::new(why);
        let at = self.job["variables"]["system.github.launch_endpoint"]["value"].as_str().unwrap_or_default();
        let Some((_, token)) = route::job_connection(&self.job).filter(|_| at.starts_with("http")) else { return Err(no(format!("GitHub did not say where shared images are asked for, so {whole} cannot be read"))) };
        let id = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let url = route::join(at, &format!("actions/build/{}/jobs/{}/runnerresolve/actions", id(&self.job["plan"]["planId"]), id(&self.job["jobId"])));
        let body = json!({ "actions": [{ "action": repo, "version": image.at, "path": path }] });
        let r = route::send_json(http, "POST", &url, &token, Some(&body)).await.map_err(|e| no(format!("GitHub could not be asked for {whole}: {e}")))?;
        let v: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        let first = |k: &str| v[k].as_object().and_then(|m| m.values().next()).cloned().unwrap_or(Value::Null);
        let given = first("actions");
        let Some(commit) = given["resolved_sha"].as_str().filter(|c| git::is_id(c)) else {
            let said = first("errors")["message"].as_str().map(str::to_string);
            return Err(no(match said {
                // (GitHub does not say which: that it is not there, or not for this repository.)
                Some(s) if s.contains("not found") && !s.contains("version") => unreadable(&repo, facts),
                Some(s) => format!("GitHub did not give {whole}: {}", s.trim_end_matches('.')),
                None => format!("GitHub did not give {whole}: {} {}", r.status, route::said(&r)),
            }));
        };
        let token = given["authentication"]["token"].as_str().filter(|t| !t.is_empty());
        Ok(Folder { whole, repo: Repo { url: format!("{}/{repo}", facts.site), auth: token.map(|t| ("x-access-token".into(), t.into())) }, commit: commit.into(), path: path.into(), name: repo, own: false })
    }
}

/// Why another repository's image cannot be read, as far as GitHub lets it be known, and what to do.
fn unreadable(repo: &str, facts: &Facts) -> String {
    let open = format!("open it to the others in its settings ({}/{repo}/settings/actions, Access)", facts.site);
    if facts.private { format!("{repo} is not there, or is private to itself: {open}") }
    else { format!("{repo} is not there, or is private, and this repository is public. Make {repo} public, or put the folder in this repository") }
}

/// Why a job stops before its steps: said as its error, on a line of the image's own file when it is about one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stop {
    pub title: String,
    pub why: String,
    /// The file in the job's own repository, and its line.
    pub file: Option<(String, usize)>,
    /// It is its machine's doing, not the job's: another try may go well.
    #[serde(default)] pub machine: bool,
    /// The Xcode that is all it lacks here.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub xcode: Option<String>,
}

impl Stop {
    pub fn new(why: impl Into<String>) -> Stop { Stop { title: "The job's image".into(), why: why.into(), file: None, machine: false, xcode: None } }
    /// The machine's own trouble, by who says it.
    pub fn machine(title: &str, why: impl Into<String>) -> Stop { Stop { title: title.into(), why: why.into(), file: None, machine: true, xcode: None } }
}

/// A folder of a repository at a commit: where an image's file is.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    /// As it is named (`ios`, `acme/images/ios@v2`).
    pub whole: String,
    pub repo: Repo, pub commit: String, pub path: String,
    /// The repository's name.
    pub name: String,
    /// Whether it is the job's own repository: what GitHub shows a line of.
    pub own: bool,
}

/// One folder of what an image is made of.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub name: String,
    pub repo: Repo,
    pub commit: String,
    pub path: String,
    pub own: bool,
    /// Git's hash of the folder: what is in it, whatever commit it is at.
    pub tree: String,
    pub entries: Vec<Entry>,
    pub file: File,
    /// Where its files are without asking a repository for them.
    pub given: Option<Given>,
}

/// A folder's files that are at hand.
#[derive(Clone, Debug, PartialEq)]
pub enum Given {
    /// Its file alone, as this program carries it: SuperCI's own (see `ours`).
    Text(String),
    /// A folder on this computer's disk, for an image tried before it is in git.
    Disk(std::path::PathBuf),
}

impl Part {
    /// Its file, from the repository's top.
    pub fn file_path(&self) -> String { format!("{}/Dockerfile", self.path).trim_start_matches('/').to_string() }
    /// An error of one of its lines.
    pub fn stop(&self, at: usize, why: &str) -> Stop { broken(&self.name, &self.place(), self.own, at, why) }
    /// Where its file is, as an error says it. (SuperCI's own has no place of its own to point to: `superci images retrieve`
    /// says it.)
    pub fn place(&self) -> String { if matches!(self.given, Some(Given::Text(_))) { "Its file,".to_string() } else { self.file_path() } }
}

/// An error of a line of an image's file: on that line, where GitHub shows it (`own`: a file of the job's repository).
pub fn broken(name: &str, file: &str, own: bool, at: usize, why: &str) -> Stop {
    let title = format!("The image {name}");
    if own { return Stop { title, file: Some((file.into(), at)), ..Stop::new(why) } }
    Stop { title, ..Stop::new(format!("{file} line {at}: {why}")) }
}

/// What an image is made of: one of SuperCI's own, then folders on it, the lowest first.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipe { pub base: Ready, pub day: Option<String>, pub parts: Vec<Part> }

/// How many folders an image may be made of, one on the other.
const DEEPEST: usize = 5;

impl Recipe {
    /// An error of what it is made on, at the line that says so.
    pub fn stop(&self, why: &str) -> Stop { self.parts.first().map_or_else(|| Stop::new(why), |p| p.stop(p.file.from_at, why)) }
    /// It is made on another machine than the job's (`on`), which only the label (`word`, its image) can ask for.
    pub fn elsewhere(&self, on: &str, word: &str) -> Stop {
        let label = if self.base.os == "linux" { self.base.name.as_str() } else { self.base.os };
        self.stop(&format!("This is made on {}, and the job's machine is {on}. Write os={label}/image={word} in the job's label", self.base.name))
    }
    /// What each of its folders makes, from the lowest: the last is the image itself. `base`: SuperCI's image as this
    /// place has it, with its version. (An Xcode's is in the text of the file that copies it.)
    pub fn fingerprints(&self, base: &str, arch: &str) -> Vec<String> {
        self.parts.iter().scan(base.to_string(), |on, p| { *on = dockerfile::fingerprint(on, &p.tree, arch); Some(on.clone()) }).collect()
    }
}

/// Where what an image is made of is read: a job's own repository and others beside it, or a folder on a disk. Each
/// gives a folder, read, or why it cannot be.
#[async_trait::async_trait(?Send)]
pub trait Source {
    /// One of the repository's own images.
    async fn own(&self, name: &str) -> std::result::Result<Part, Stop>;
    /// The folder beside that one.
    async fn beside(&self, last: &Part, name: &str) -> std::result::Result<Part, Stop>;
    /// Another repository's.
    async fn shared(&self, image: &Shared) -> std::result::Result<Part, Stop>;
}

/// A job's image, as its label names it, read with the job's own sign-in.
struct Github<'a> { http: &'a dyn Http, taken: &'a Held, facts: Facts }

#[async_trait::async_trait(?Send)]
impl Source for Github<'_> {
    async fn own(&self, name: &str) -> std::result::Result<Part, Stop> {
        let f = &self.facts;
        part(self.http, &Folder { whole: name.into(), repo: Repo { url: format!("{}/{}", f.site, f.repo), auth: Some(("x-access-token".into(), f.token.clone())) }, commit: f.sha.clone(), path: format!(".github/images/{name}"), name: f.repo.clone(), own: true }).await
    }
    async fn beside(&self, last: &Part, name: &str) -> std::result::Result<Part, Stop> { part(self.http, &Folder::beside(last, name)?).await }
    async fn shared(&self, image: &Shared) -> std::result::Result<Part, Stop> { part(self.http, &self.taken.shared(self.http, &self.facts, image).await?).await }
}

/// Reads what a job's image is made of. The label's own word (`image=ios`) is a folder of the job's repository;
/// what it is made on is a folder beside it, another repository's, or one of SuperCI's.
pub async fn recipe(http: &dyn Http, taken: &Taken, image: &Named) -> std::result::Result<Recipe, Stop> {
    match taken { Taken::GitHub(t) => read(&Github { http, taken: t, facts: t.facts() }, image).await, Taken::GitLab(t) => read(&gitlab_job::Gitlab { http, facts: t.facts() }, image).await }
}

/// Reads what an image is made of, from the folder that is named down to one of SuperCI's.
pub async fn read(from_: &dyn Source, image: &Named) -> std::result::Result<Recipe, Stop> {
    let mut next = match image {
        Named::Ready(r) => return Ok(Recipe { base: r.clone(), day: None, parts: vec![] }),
        Named::Own(name) => from_.own(name).await?,
        Named::Shared(s) => from_.shared(s).await?,
    };
    let mut parts: Vec<Part> = vec![];
    loop {
        if parts.iter().any(|p| (&p.repo.url, &p.commit, &p.path) == (&next.repo.url, &next.commit, &next.path)) { return Err(from(&parts, Stop::new(format!("{} is made on itself", next.name)))) }
        let base = next.file.from.clone();
        parts.push(next);
        let last = parts.last().expect("just put there");
        if parts.len() > DEEPEST { return Err(last.stop(last.file.from_at, &format!("an image is made on at most {DEEPEST} others: put some of them together"))) }
        next = match base {
            Base::Ready(base, day) => { parts.reverse(); return Ok(Recipe { base, day, parts }) }
            Base::Folder(name) => from_.beside(last, &name).await,
            Base::Shared(s) => from_.shared(&s).await,
        }.map_err(|s| from(&parts, s))?;
    }
}

impl Folder {
    /// The folder beside one that was read.
    pub fn beside(last: &Part, name: &str) -> std::result::Result<Folder, Stop> {
        let path = match last.path.rsplit_once('/') {
            Some((up, _)) => format!("{up}/{name}"),
            None if !last.path.is_empty() => name.to_string(),
            None => return Err(last.stop(last.file.from_at, &format!("there is no folder beside this one to make it on ({name}): its file is at the top of its repository"))),
        };
        Ok(Folder { whole: name.into(), path, repo: last.repo.clone(), commit: last.commit.clone(), name: String::new(), own: last.own })
    }
}

/// An error of what an image is made on, at the `FROM` that names it (the image named in the label has none).
fn from(parts: &[Part], stop: Stop) -> Stop {
    match parts.last() { Some(p) if stop.file.is_none() => p.stop(p.file.from_at, &stop.why), _ => stop }
}

/// A folder and its file.
pub async fn part(http: &dyn Http, f: &Folder) -> std::result::Result<Part, Stop> {
    // (Its repository by its address, without the site's own.)
    let place = if f.own { f.path.clone() } else if f.path.is_empty() { f.name.clone() } else { format!("{} in {}", f.path, f.repo.url.splitn(4, '/').nth(3).unwrap_or(&f.repo.url)) };
    let trouble = |t: Trouble| Stop::new(match t {
        // (The commit is there, as the job is of it: what may be missing is the right to read it.)
        Trouble::NotReadable(_) if f.own && f.repo.auth.as_ref().is_some_and(|a| a.0 == gitlab_job::USER) => format!("{place} cannot be read: whoever started this pipeline may not read the project's code"),
        Trouble::NotReadable(_) if f.own => format!("{place} cannot be read: this job's sign-in may not read its own repository. Give the job `permissions: contents: read`"),
        t => format!("{place} cannot be read: {t}"),
    });
    let commit = &f.commit[..f.commit.len().min(7)];
    let (tree, top) = f.repo.folder(http, &f.commit, &f.path).await.map_err(trouble)?.ok_or_else(|| Stop::new(format!("There is no {place} in this commit ({commit}). An image is a folder with a Dockerfile in it")))?;
    let entries = f.repo.all_in(http, top).await.map_err(trouble)?;
    let Some(file) = entries.iter().find(|e| e.path == "Dockerfile" && e.kind != git::Kind::Link) else { return Err(Stop::new(format!("There is no Dockerfile in {place} ({commit})"))) };
    let text = f.repo.files(http, std::slice::from_ref(&file.id)).await.map_err(trouble)?.remove(&file.id).unwrap_or_default();
    let mut part = Part { name: f.whole.clone(), repo: f.repo.clone(), commit: f.commit.clone(), path: f.path.clone(), own: f.own, tree, entries, given: None, file: File { from: Base::Folder(String::new()), from_at: 0, lines: vec![], escape: '\\' } };
    part.file = String::from_utf8(text).map_err(|_| part.stop(1, "it is not a text in UTF-8")).and_then(|t| dockerfile::read(&t).map_err(|w| part.stop(w.at, &w.why)))?;
    Ok(part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::{Request, Response};
    use crate::job_image::named;
    use std::cell::RefCell;

    /// Answers by what an address ends with; keeps what was asked.
    struct Site { answers: Vec<(&'static str, u16, String)>, git: RefCell<Vec<Vec<u8>>>, asked: RefCell<Vec<(String, String)>> }
    #[async_trait::async_trait(?Send)]
    impl Http for Site {
        async fn send(&self, r: Request) -> Result<Response> {
            self.asked.borrow_mut().push((r.url.clone(), String::from_utf8_lossy(&r.body).into_owned()));
            if r.url.ends_with("/git-upload-pack") { let mut g = self.git.borrow_mut(); return if g.is_empty() { Ok(Response::text(404, "")) } else { Ok(Response::new(200, "x", g.remove(0))) } }
            self.answers.iter().find(|(end, ..)| r.url.split('?').next().unwrap_or_default().ends_with(end)).map(|(_, s, b)| Response::new(*s, "application/json", b.clone())).ok_or_else(|| format!("no answer for {}", r.url))
        }
    }
    fn site(answers: &[(&'static str, u16, Value)]) -> Site { Site { answers: answers.iter().map(|(e, s, b)| (*e, *s, b.to_string())).collect(), git: RefCell::new(vec![]), asked: RefCell::new(vec![]) } }
    fn run<T>(f: impl std::future::Future<Output = T>) -> T { futures::executor::block_on(f) }

    /// Plain JSON as GitHub writes it in a job's message.
    fn context(v: &Value) -> Value {
        match v { Value::Object(m) => json!({ "t": 2, "d": m.iter().map(|(k, v)| json!({ "k": k, "v": context(v) })).collect::<Vec<_>>() }), Value::Bool(b) => json!({ "t": 3, "b": b }), Value::Number(n) => json!({ "t": 4, "n": n.as_f64() }), v => v.clone() }
    }
    fn taken(event: Value) -> Held {
        let sha = "a".repeat(40);
        Held { jit: String::new(), broker: "https://broker.example/".into(), token: "t".into(), session: "s".into(),
            request: JobRequest { runner_request_id: "r".into(), run_service_url: "https://run.example/j/".into(), billing_owner_id: None },
            job: json!({ "jobId": "job-1", "jobDisplayName": "test (1)", "plan": { "planId": "plan-1" },
                "variables": { "system.github.token": { "value": "ghs_job", "isSecret": true }, "system.github.job": { "value": "test" }, "system.github.launch_endpoint": { "value": "https://launch.example" } },
                "resources": { "endpoints": [{ "name": "SystemVssConnection", "url": "https://run.example/j/", "authorization": { "parameters": { "AccessToken": "job-token" } } }] },
                "contextData": { "github": context(&json!({ "repository": "acme/app", "sha": sha, "run_id": "7", "ref_type": "branch", "server_url": "https://github.com", "event": event })) } }) }
    }

    #[test]
    fn what_a_job_is_of() {
        let f = taken(json!({ "repository": { "private": true } })).facts();
        assert_eq!((f.name.as_str(), f.repo.as_str(), f.run.as_str(), f.job.as_str(), f.ref_type.as_str(), f.token.as_str(), f.site.as_str()), ("test (1)", "acme/app", "7", "test", "branch", "ghs_job", "https://github.com"));
        assert_eq!((f.private, f.fork), (true, None));
        let pull = |head: Value| taken(json!({ "pull_request": { "number": 12, "head": { "repo": head } } })).facts().fork;
        assert_eq!((pull(json!({ "full_name": "Acme/App" })), pull(json!({ "full_name": "else/app" })), pull(Value::Null)), (None, Some(12), Some(12)));
    }

    #[test]
    fn a_job_s_sign_of_life() {
        let at = |status, body| run(taken(json!({})).renew(&site(&[("/renewjob", status, body)])));
        assert_eq!(at(200, json!({ "lockedUntil": "2026-12-23T01:12:57.2Z" })), Alive::Until("2026-12-23T01:12:57.2Z".into()));
        assert_eq!(at(404, json!({})), Alive::Gone);
        assert_eq!(at(500, json!("down")), Alive::Unknown("500 \"down\"".into()));
        assert_eq!(run(taken(json!({})).renew(&site(&[]))), Alive::Unknown("no answer for https://run.example/j/renewjob".into()));
        assert_eq!(run(Held { job: json!({}), ..taken(json!({})) }.renew(&site(&[]))), Alive::Unknown("the job says no address".into()));
    }

    #[test]
    fn a_job_is_ended_on_its_image_s_line() {
        let http = site(&[("/completejob", 200, json!({}))]);
        run(taken(json!({})).stop(&http, &Stop { machine: false, xcode: None, title: "The image ios".into(), why: "no formula".into(), file: Some((".github/images/ios/Dockerfile".into(), 2)) })).unwrap();
        let said: Value = serde_json::from_str(&http.asked.borrow()[0].1).unwrap();
        assert_eq!((&said["conclusion"], &said["annotations"][0]), (&json!("failed"), &json!({ "level": "failure", "title": "The image ios", "message": "no formula", "path": ".github/images/ios/Dockerfile", "startLine": 2, "endLine": 2 })));
        assert!(run(taken(json!({})).stop(&site(&[("/completejob", 500, json!("down"))]), &Stop::new("x"))).unwrap_err().contains("did not end the job: 500"));
    }

    #[test]
    fn another_repository_s_image_is_asked_for_as_a_shared_action_is() {
        let ask = |private: bool, status, answer: Value| {
            let http = site(&[("/runnerresolve/actions", status, answer)]);
            let t = taken(json!({ "repository": { "private": private } }));
            let Named::Shared(s) = named("acme/images/ios@v2").unwrap() else { unreachable!() };
            let got = run(t.shared(&http, &t.facts(), &s));
            let asked = http.asked.borrow()[0].clone();
            assert_eq!(asked, ("https://launch.example/actions/build/plan-1/jobs/job-1/runnerresolve/actions".into(), json!({ "actions": [{ "action": "acme/images", "version": "v2", "path": "ios" }] }).to_string()));
            got
        };
        let sha = "b".repeat(40);
        let got = ask(true, 200, json!({ "actions": { "acme/images@v2": { "resolved_sha": sha, "authentication": { "token": "one-hour" } } } })).unwrap();
        assert_eq!((got.repo.url.as_str(), got.repo.auth, got.commit, got.path.as_str(), got.own), ("https://github.com/acme/images", Some(("x-access-token".into(), "one-hour".into())), sha.clone(), "ios", false));
        // (A public one is read by anyone.)
        assert_eq!(ask(true, 200, json!({ "actions": { "x": { "resolved_sha": sha } } })).unwrap().repo.auth, None);
        // Not opened to the others, or not there: GitHub says the same of both (its own words, 2026-12-23).
        let none = json!({ "actions": {}, "errors": { "acme/images/ios@v2": { "message": "Unable to resolve action `acme/images`, repository not found" } } });
        assert_eq!(ask(true, 422, none.clone()).unwrap_err().why, "acme/images is not there, or is private to itself: open it to the others in its settings (https://github.com/acme/images/settings/actions, Access)");
        assert_eq!(ask(false, 422, none).unwrap_err().why, "acme/images is not there, or is private, and this repository is public. Make acme/images public, or put the folder in this repository");
        let said = |m: &str| ask(true, 422, json!({ "errors": { "x": { "message": m } } })).unwrap_err().why;
        assert_eq!(said("Unable to resolve action `acme/images@v2`, unable to find version `v2`"), "GitHub did not give acme/images/ios@v2: Unable to resolve action `acme/images@v2`, unable to find version `v2`");
        assert_eq!(ask(true, 500, json!("down")).unwrap_err().why, "GitHub did not give acme/images/ios@v2: 500 \"down\"");
        // Not asked, or not answered.
        let Named::Shared(s) = named("acme/images/ios@v2").unwrap() else { unreachable!() };
        let mut t = taken(json!({}));
        assert!(run(t.shared(&site(&[]), &t.facts(), &s)).unwrap_err().why.starts_with("GitHub could not be asked for acme/images/ios@v2"));
        t.job["variables"] = json!({});
        assert!(run(t.shared(&site(&[]), &t.facts(), &s)).unwrap_err().why.contains("did not say where shared images are asked for"));
    }

    #[test]
    fn one_of_superci_s_own_needs_nothing_read_and_a_folder_that_cannot_be_read_says_why() {
        let t = Taken::GitHub(Box::new(taken(json!({}))));
        let http = site(&[]);
        assert_eq!(run(recipe(&http, &t, &named("xcode-26.3").unwrap())).unwrap().parts, vec![]);
        assert!(http.asked.borrow().is_empty());
        let stop = run(recipe(&http, &t, &named("ios").unwrap())).unwrap_err();
        assert_eq!((stop.why.as_str(), stop.file), (".github/images/ios cannot be read: this job's sign-in may not read its own repository. Give the job `permissions: contents: read`", None));
        assert_eq!(http.asked.borrow()[0].0, "https://github.com/acme/app.git/git-upload-pack");
    }
}
