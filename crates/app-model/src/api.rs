//! The app's calls, in JSON: what SuperCI for Windows asks of its native library (one request, one answer), so that its
//! window only draws. Each request is `{"op": "...", ...}`; each answer an object, `{"error": "..."}` when it fails.
//!
//! | op              | asks                                   | answers                                             |
//! |-----------------|----------------------------------------|-----------------------------------------------------|
//! | `view`          |                                        | the pages' whole say (`view::View`)                 |
//! | `opened`        |                                        | `said`: why the host did not start, if it did not   |
//! | `start`         |                                        | `ok`, `said`                                        |
//! | `pause`         |                                        | `paused`: as it is now                              |
//! | `quit`          |                                        | `quit: true`, or `ask`: `title`, `detail`, `buttons`|
//! | `wait_to_quit`  |                                        | `{}`: quits once its jobs finish (see `tick`)       |
//! | `stop_and_quit` |                                        | `quit: true`: its jobs stopped                      |
//! | `keep_running`  |                                        | `{}`                                                |
//! | `tick`          |                                        | `quit`: whether the app quits now                   |
//! | `settings`      |                                        | `settings`, `machine`, and in words what they are: `job_disks`, `github_sizes`, `image` |
//! | `fits`          | `settings`                             | `private`, `public`: how many of each repository's jobs fit at once; `held`: what keeps more out, if anything; `make`: whose get no room by the cores and memory given (`public`), and the words of the button that makes it (`label`) |
//! | `make_room`     | `settings`, `public`                   | `settings`: with room for a job of a private repository, or of a public one |
//! | `save`          | `settings`                             | `ok`, `said`                                        |
//! | `pair`          | `plane`, `name`                        | `ok`, `said`                                        |
//! | `pairing`       |                                        | `state` (`waiting`, `paired`, `failed`, `none`), `code`, `left_s`, `said`; once paired, `asking` until its CI says what is left, then `title` (its name), `left` (the first thing to do, as an issue) and `making` (its jobs' image is) |
//! | `cancel_pair`   |                                        | `{}`                                                |
//! | `leave`         |                                        | `ok`, `said`                                        |
//! | `about`         |                                        | `versions`, `update`, `log`                         |
//! | `update_now`    |                                        | `{}`: its host updates the app once it can          |
//! | `link`          | `uri`: a superci:// link               | `plane`: the control plane it names, if any; `page`: the page of the app's |
use crate::host::Host;
use crate::lifecycle::{self, Quit};
use crate::recent::{Logs, RecentJob};
use crate::view::{view, IssueView, Seen};
use crate::{versions, AppVersion, Lack, Resources, Settings, Status};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// How long a pairing code waits for its approval (as the control plane keeps it).
const PAIRING_MS: u64 = 600_000;
/// How long a CI just joined is waited for to say what is left until its jobs come here (one from before says nothing).
pub const SAYS_MS: u64 = 8_000;

/// Whether a control plane can be asked for at what was typed, as `superci-host join` takes it: an https address, its
/// `https://` left out as a browser shows it too, or one on this computer.
pub fn is_address(typed: &str) -> bool {
    let t = typed.trim();
    let (scheme, rest) = t.split_once("://").unwrap_or(("", t));
    let here = ["127.0.0.1", "localhost"].contains(&rest.split([':', '/', '?', '#']).next().unwrap_or_default());
    !t.contains(char::is_whitespace) && match scheme { "https" => !rest.is_empty(), "http" => here, "" => here || rest.contains('.'), _ => false }
}

/// What this computer is called in the CI `superci-host join` ended in, of what that said ("This computer is h1 in office.").
pub fn joined_as(said: &str) -> &str { said.trim().lines().last().and_then(|l| l.strip_prefix("This computer is ")).and_then(|l| l.split(' ').next()).unwrap_or_default() }

/// What is known of a CI just joined, where this computer is `host` (or else at `plane`, as typed: its own address may be
/// another, see `superci-host join`): what it is called and the first thing left to do there, once it said so.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JustIn { pub title: Option<String>, pub left: Option<Lack>, pub said: bool, pub making: bool }

impl JustIn {
    pub fn of(status: Option<&Status>, plane: &str, host: &str) -> JustIn {
        let at = plane.trim_end_matches('/');
        let ci = status.and_then(|s| s.joins.as_ref()).into_iter().flatten().find(|c| c.host == host || c.plane.trim_end_matches('/') == at);
        JustIn {
            title: ci.and_then(|c| c.name.clone()).filter(|n| !n.is_empty()), said: ci.is_some_and(|c| c.lacks.is_some()),
            left: ci.and_then(|c| c.lacks.iter().flatten().find(|l| l.bad()).cloned()), making: status.is_some_and(Status::getting_ready),
        }
    }
}

/// How a join ended: this computer is in the CI at an address, as whom there (since when, in ms), or why not.
#[derive(Clone)]
enum Ended { In(String, String, u64), Not(String) }

/// What the app is: where superci-host is, this computer and the app's version.
pub struct App {
    pub host: Host,
    pub computer: String,
    pub machine: Resources,
    pub version: String,
    /// What the computer is called in its questions: "PC" on Windows.
    pub word: &'static str,
    quitting: AtomicBool,
    /// The join running, and its control plane.
    pairing: Mutex<Option<(Child, String)>>,
    /// How the last join ended (none: still running, or none yet).
    paired: Mutex<Option<Ended>>,
    /// The jobs' logs as last read.
    logs: Mutex<Logs>,
}

/// The time now, in ms since 1970.
pub fn now_ms() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64) }

impl App {
    pub fn new(host: Host, computer: &str, machine: Resources, version: &str) -> App {
        App { host, computer: computer.into(), machine, version: version.into(), word: "computer", quitting: AtomicBool::new(false), pairing: Mutex::new(None), paired: Mutex::new(None), logs: Mutex::default() }
    }

    /// The app as SuperCI for Windows finds it: SuperCI's folder from `SUPERCI_HOME`, else `.superci` in the person's
    /// folder; its settings in `%APPDATA%\SuperCI\app.json`; superci-host beside the app, or `SUPERCI_HOST_PROGRAM`.
    pub fn windows(env: impl Fn(&str) -> Option<String>, app_dir: &Path, computer: &str, machine: Resources, version: &str) -> App {
        let profile = PathBuf::from(env("USERPROFILE").unwrap_or_default());
        // (Where superci-host itself looks, or neither finds what the other wrote: a HOME of theirs goes first.)
        let home = env("HOME").filter(|h| !h.is_empty()).map_or_else(|| profile.clone(), PathBuf::from);
        let superci = crate::superci_home(env("SUPERCI_HOME").as_deref(), &home);
        let appdata = env("APPDATA").filter(|a| !a.is_empty()).map_or_else(|| profile.join("AppData/Roaming"), PathBuf::from);
        let bundled = Some(app_dir.join("superci-host.exe")).filter(|p| p.is_file());
        let given = env("SUPERCI_HOST_PROGRAM").filter(|p| !p.is_empty()).map(PathBuf::from);
        App { word: "PC", ..App::new(Host { superci, kept_file: appdata.join("SuperCI/app.json"), bundled, given, mac: false }, computer, machine, version) }
    }

    pub fn quitting(&self) -> bool { self.quitting.load(Ordering::SeqCst) }
    fn settings(&self) -> Settings { Settings::load(&self.host.kept(), self.machine) }

    /// The jobs running now (none when its status is stale).
    fn running(&self) -> usize {
        let (status, fresh) = self.host.folder().status(now_ms());
        if fresh { status.and_then(|s| s.running).map_or(0, |r| r.len()) } else { 0 }
    }

    /// One request's answer (its JSON as text, either way).
    pub fn call(&self, request: &str) -> String {
        let answer = match serde_json::from_str::<Value>(request) {
            Ok(r) => self.answer(&r).unwrap_or_else(|e| json!({ "error": e })),
            Err(e) => json!({ "error": format!("not JSON: {e}") }),
        };
        answer.to_string()
    }

    fn answer(&self, r: &Value) -> Result<Value, String> {
        let text = |k: &str| r[k].as_str().unwrap_or("").trim().to_string();
        let done = |(ok, said): (bool, String)| json!({ "ok": ok, "said": said });
        Ok(match r["op"].as_str().unwrap_or("") {
            "view" => json!(self.view()),
            "opened" => json!({ "said": self.host.opened(self.machine) }),
            "start" => done(self.host.serve(&self.settings())),
            "pause" => json!({ "paused": self.host.toggle_pause().map_err(|e| e.to_string())? }),
            "quit" => match self.host.quit(self.running()) {
                Quit::Now { .. } => json!({ "quit": true }),
                Quit::Ask { running } => {
                    let (title, detail, buttons) = lifecycle::question(running, self.word);
                    json!({ "ask": { "title": title, "detail": detail, "buttons": buttons } })
                }
            },
            "wait_to_quit" => { self.host.wait_to_quit(); self.quitting.store(true, Ordering::SeqCst); json!({}) }
            "stop_and_quit" => { let _ = self.host.stop(true); json!({ "quit": true }) }
            "keep_running" => { self.quitting.store(false, Ordering::SeqCst); self.host.unpause_from_quit(); json!({}) }
            "tick" => {
                let now = self.quitting() && self.running() == 0;
                if now { self.quitting.store(false, Ordering::SeqCst); self.host.finish_quitting(); }
                json!({ "quit": now })
            }
            "settings" => json!({ "settings": self.settings(), "machine": self.machine, "job_disks": crate::JOB_DISKS, "github_sizes": crate::GITHUB_SIZES, "image": crate::image_words(std::env::consts::ARCH) }),
            "fits" => {
                let s: Settings = serde_json::from_value(r["settings"].clone()).map_err(|e| format!("settings: {e}"))?;
                let (status, fresh) = self.host.folder().status(now_ms());
                let f = fits(&s, self.machine, self.word, status.as_ref().filter(|_| fresh));
                json!({ "private": f.private, "public": f.public, "held": f.held, "make": f.make.map(|(public, label)| json!({ "public": public, "label": label })) })
            }
            "make_room" => {
                let mut s: Settings = serde_json::from_value(r["settings"].clone()).map_err(|e| format!("settings: {e}"))?;
                s.allow_job(self.machine, r["public"] == true);
                json!({ "settings": s })
            }
            "save" => {
                let s: Settings = serde_json::from_value(r["settings"].clone()).map_err(|e| format!("settings: {e}"))?;
                if !s.valid() { return Ok(json!({ "ok": false, "said": "Each job's cores and memory must fit in what all jobs get, and job disks need 14 to 16000 GB." })) }
                let mut k = self.host.kept();
                s.save(&mut k);
                k.write(&self.host.kept_file).map_err(|e| e.to_string())?;
                if self.host.folder().joined() { done(self.host.serve(&s)) } else { json!({ "ok": true, "said": "" }) }
            }
            "pair" => self.pair(&text("plane"), &text("name")),
            "pairing" => self.pairing(),
            "cancel_pair" => { self.cancel_pair(); json!({}) }
            "leave" => done(self.host.leave()),
            // (A job's log for its page: `log` its console, or `steps` a running one's folder; then one of its steps' lines.)
            "log" | "log_lines" => {
                let source = match r["log"].as_str() { Some(l) => crate::log::Source::ended(l.as_ref()), None => crate::log::Source::running(text("steps").as_ref()) };
                let (steps, cut) = crate::log::steps(&source);
                if r["op"] == "log" { json!({ "cut": cut, "steps": steps.iter().map(|s| json!({ "name": s.name, "state": s.state, "time": crate::log::time(s), "size": s.to - s.from.min(s.to) })).collect::<Vec<_>>() }) }
                else {
                    let step = r["step"].as_u64().and_then(|i| steps.get(i as usize)).ok_or("no such step")?;
                    let (lines, left) = crate::log::lines(&source, step, &text("find"), r["most"].as_u64().unwrap_or(2000) as usize);
                    json!({ "lines": lines, "left": left })
                }
            }
            "link" => json!({ "plane": crate::join_link(&text("uri")), "page": crate::page_link(&text("uri")).map(crate::view::page_name) }),
            "update_now" => {
                // (Its host updates the app once it can, updates turned off or not: as SuperCI for Mac's Update Now.)
                std::fs::create_dir_all(&self.host.superci).map_err(|e| e.to_string())?;
                std::fs::write(self.host.superci.join("app-update-once"), b"").map_err(|e| e.to_string())?;
                json!({})
            }
            "about" => {
                let (status, fresh) = self.host.folder().status(now_ms());
                let host_v = status.filter(|_| fresh).and_then(|s| s.version);
                let update = match AppVersion::of(host_v.as_deref(), Some(&self.version), Some(&self.version)) { AppVersion::Available(n) => Some(n), _ => None };
                json!({ "versions": versions(Some(&self.version), host_v.as_deref()), "update": update, "log": self.host.folder().0.join("host.log") })
            }
            other => return Err(format!("no such call: {other:?}")),
        })
    }

    /// The pages' whole say now.
    pub fn view(&self) -> crate::view::View {
        let f = self.host.folder();
        let now = now_ms();
        let (status, fresh) = f.status(now);
        let joining = f.joining(now);
        let recent: Vec<RecentJob> = lock(&self.logs).read(&f.0.join("logs"));
        view(&Seen { computer: &self.computer, machine: self.machine, joined: f.joined(), joining: joining.as_ref(), status: status.as_ref(), fresh, paused: f.paused(), quitting: self.quitting(), recent: &recent, now_ms: now })
    }

    /// Starts joining the control plane at `plane` (as typed: see `is_address`), as `name`.
    fn pair(&self, plane: &str, name: &str) -> Value {
        if !is_address(plane) { return json!({ "ok": false, "said": "The control plane's address starts with https://." }) }
        self.cancel_pair();
        *lock(&self.paired) = None;
        match self.host.join(plane, name) {
            Ok(child) => { *lock(&self.pairing) = Some((child, plane.into())); json!({ "ok": true, "said": "" }) }
            Err(e) => json!({ "ok": false, "said": e.to_string() }),
        }
    }

    /// Where the join stands: its code and the time it has left while it waits; once it ends, served (or why not), and
    /// what is left to do.
    fn pairing(&self) -> Value {
        let mut slot = lock(&self.pairing);
        let Some((child, plane)) = slot.as_mut() else { drop(slot); let ended = lock(&self.paired).clone(); return ended.map_or(json!({ "state": "none" }), |e| self.ended(&e)) };
        let plane = plane.clone();
        match child.try_wait() {
            Ok(None) => {
                let j = self.host.folder().joining(now_ms()).filter(|j| j.plane.as_deref() == Some(plane.as_str()));
                let left = j.as_ref().map_or(PAIRING_MS / 1000, |j| (j.at_ms.unwrap_or(0) + PAIRING_MS).saturating_sub(now_ms()) / 1000);
                json!({ "state": "waiting", "code": j.and_then(|j| j.code).unwrap_or("…".into()), "left_s": left })
            }
            ended => {
                let (child, _) = slot.take().expect("a join");
                let ok = matches!(ended, Ok(Some(s)) if s.success());
                let out = child.wait_with_output().map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))).unwrap_or_default();
                let host = joined_as(&out).to_string();
                let mut ended = if ok { Ended::In(plane.clone(), host.clone(), now_ms()) } else { Ended::Not(out.trim().lines().last().unwrap_or("Not paired.").into()) };
                // (Said before the next is asked, each second, while it is served: that takes longer on some computers.)
                *lock(&self.paired) = Some(ended.clone());
                drop(slot);
                if ok {
                    // (Served already: that serve takes this workspace on.)
                    let serving = self.host.folder().status(now_ms()).1;
                    let (ok, why) = if serving { (true, String::new()) } else { self.host.serve(&self.settings()) };
                    ended = if ok { Ended::In(plane, host, now_ms()) } else { Ended::Not(why) };
                    *lock(&self.paired) = Some(ended.clone());
                }
                self.ended(&ended)
            }
        }
    }

    /// How a join ended, as its dialog says it: in, with what is left until its jobs come, once its CI said that.
    fn ended(&self, e: &Ended) -> Value {
        let (plane, host, since) = match e { Ended::Not(why) => return json!({ "state": "failed", "said": why }), Ended::In(plane, host, since) => (plane, host, *since) };
        let (status, fresh) = self.host.folder().status(now_ms());
        let is = JustIn::of(status.as_ref().filter(|_| fresh), plane, host);
        if !is.said && now_ms().saturating_sub(since) < SAYS_MS { return json!({ "state": "paired", "asking": true }) }
        json!({ "state": "paired", "title": is.title, "left": is.left.as_ref().map(IssueView::of), "making": is.making })
    }

    /// The join running, ended.
    fn cancel_pair(&self) {
        if let Some((mut c, _)) = lock(&self.pairing).take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

/// How many jobs of a private repository, and of a public one, fit at once with some settings, in words; what keeps more
/// out, if anything; and whose get no room by the cores and memory given (a public one's?), with the words of the button
/// that allows them.
#[derive(Clone, Debug, PartialEq)]
pub struct Fits { pub private: String, pub public: String, pub held: Option<String>, pub make: Option<(bool, String)> }

/// With these settings, on this computer (`word`: what it is called).
pub fn fits(s: &Settings, machine: Resources, word: &str, status: Option<&Status>) -> Fits {
    let free = status.and_then(|s| s.room.as_ref()).and_then(|r| r.free_disk_gb).map(|f| u32::try_from(f).unwrap_or(u32::MAX));
    let c = s.capacity(free);
    let said = |n: u32| match n { 0 => "None".into(), 1 => "1 job".into(), n => format!("{n} jobs") };
    // (Settings that cannot be: what is wrong with them is said, and not this.)
    let make = s.room_to_make(machine).filter(|_| s.valid());
    let why: Vec<String> = if s.valid() { make.iter().map(|m| m.why.clone()).chain(s.held(free)).chain(Settings::beyond(machine, word)).collect() } else { vec![] };
    Fits { private: said(c.github_jobs(false)), public: said(c.github_jobs(true)), held: Some(why.join(" ")).filter(|w| !w.is_empty()), make: make.map(|m| (m.public, m.label)) }
}

/// Its lock, held: one a thread panicked holding still taken (what it guards is whole between calls).
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }
