//! In a VM on a person's own computer: what it was started for is asked of the computer (`serve`), done, and told.
use serde::Deserialize;
use serde_json::Value;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::image::{self, Image};
use crate::lines::{Folder, Place};
use crate::machine::User;
use crate::serve::Said;
use crate::worker::{Boss, Worker};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Work { Make(Vec<Folder>), Do { job: Value, jit: String } }

struct Home { at: String, agent: ureq::Agent, folder: Mutex<usize>, stopped: Arc<AtomicBool> }

impl Home {
    fn new(at: &str) -> Home { Home { at: at.trim_end_matches('/').into(), agent: crate::net::agent(Duration::from_secs(3600)), folder: Mutex::new(0), stopped: Default::default() } }

    fn get(&self, what: &str) -> Result<ureq::http::Response<ureq::Body>, String> {
        let mut r = self.agent.get(format!("{}/{what}", self.at)).call().map_err(|e| e.to_string())?;
        if r.status() == 200 { return Ok(r) }
        Err(Some(r.body_mut().read_to_string().unwrap_or_default()).filter(|t| !t.is_empty()).unwrap_or_else(|| format!("the computer answered {}", r.status().as_u16())))
    }

    fn say(&self, said: Said) -> Result<(), String> {
        let body = serde_json::to_vec(&said).expect("plain JSON");
        let mut r = self.agent.post(format!("{}/said", self.at)).header("content-type", "application/json").send(&body[..]).map_err(|e| e.to_string())?;
        if r.status() == 200 { Ok(()) } else { Err(r.body_mut().read_to_string().unwrap_or_default()) }
    }

    fn folder(&self) -> usize { *self.folder.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// Hears, on a thread of its own, that the job was cancelled; `then` with the time it has left.
    fn listen(&self, then: impl Fn(Duration) + Send + 'static) {
        let home = Home::new(&self.at);
        std::thread::spawn(move || loop {
            match home.get("word").and_then(|mut r| r.body_mut().read_to_string().map_err(|e| e.to_string())).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
                Some(v) => if let Some(s) = v["cancelled"].as_u64() { then(Duration::from_secs(s)); return },
                None => std::thread::sleep(Duration::from_secs(2)),
            }
        });
    }
}

impl Place for Home {
    fn file(&self, id: &str) -> Result<Box<dyn Read>, String> { Ok(Box::new(self.get(&format!("file/{id}"))?.into_body().into_with_config().limit(u64::MAX).reader())) }
    fn xcode(&self, version: &str) -> Result<Box<dyn Read>, String> { Ok(Box::new(self.get(&format!("xcode/{version}"))?.into_body().into_with_config().limit(u64::MAX).reader())) }
    fn begins(&self, line: usize, of: usize, said: &str) { println!("{line}/{of} {said}"); let _ = self.say(Said::Line { folder: self.folder(), line, of, said: said.into() }); }
    fn output(&self, text: &str) { print!("{text}"); let _ = self.say(Said::Output(text.into())); }
    fn done(&self, line: usize) -> Result<(), String> { flushed(); self.say(Said::Done { folder: self.folder(), line }) }
    fn stopped(&self) -> bool { self.stopped.load(Ordering::Relaxed) }
}

/// All that was written is on the disk itself, not only in memory.
pub fn flushed() {
    #[cfg(unix)]
    unsafe { libc::sync() }
}

struct Told(Arc<Mutex<Option<Instant>>>, fn() -> bool);
impl Boss for Told {
    fn cancelled(&self) -> Option<Instant> { *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }
    fn leaving(&self) -> bool { (self.1)() }
}

/// Does what this VM was started for, asked at `at`. `runner`: the runner's folder; `leaving`: whether the machine
/// is told to go off.
pub fn run(at: &str, user: &str, runner: &Path, leaving: fn() -> bool) -> Result<(), String> {
    let home = Home::new(at);
    let text = home.get("work")?.body_mut().with_config().limit(256 << 20).read_to_string().map_err(|e| e.to_string())?;
    home.say(Said::Began)?;
    match serde_json::from_str::<Work>(&text).map_err(|e| format!("what this VM is for is not understood: {e}"))? {
        Work::Make(folders) => {
            let user = User::find(user)?;
            crate::lines::reaper();
            let stopped = home.stopped.clone();
            home.listen(move |_| stopped.store(true, Ordering::Relaxed));
            for (n, f) in folders.iter().enumerate() {
                *home.folder.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = n;
                if let Err(broken) = crate::lines::make(f, &home, &user, Path::new(image::FILE)) { return home.say(Said::Broken { folder: n, broken }) }
            }
            flushed();
            home.say(Said::Made)
        }
        Work::Do { job, jit } => {
            let image = Image::read(Path::new(image::FILE));
            let by = Arc::new(Mutex::new(None));
            let (told, b) = (Told(by.clone(), leaving), by);
            home.listen(move |left| { b.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert(Instant::now() + left); });
            let ended = Worker::start(runner, &job, &jit, &image.env, &image.setup_info()).map(|w| w.finish(&told));
            let code = ended.unwrap_or_else(|e| { eprintln!("superci-job: {e}"); -1 });
            home.say(Said::Ended(code))
        }
    }
}
