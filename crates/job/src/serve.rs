//! What a VM on a person's own computer is asked to do for a job with an image, and what it says of it: served by the
//! job's own process on that computer, reached from the VM at the metadata address (`vm` is the other side). Only who
//! was given the address's own word is answered: a VM's script has it, and nothing else on the computer does.
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use superci_core::listener::Task;

use crate::faults::Step;
use crate::keep::Keep;
use crate::lines::{Broken, Folder};

/// What a VM is started for.
pub enum Work {
    /// An image's lines, from folders whose files are kept under their hashes.
    /// `done`: how many of the folders the disk has whole, and how many lines of the next.
    Make { folders: Vec<Folder>, done: (usize, usize), files: PathBuf },
    /// A taken job, as its worker is given it: asked for once.
    Do(Box<dyn FnOnce() -> Task + Send>),
    /// A person's look inside: a shell on their terminal (what it is, its columns and rows).
    Shell { term: String, size: (u16, u16) },
}

/// What a VM says as it goes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    /// It has what it was started for.
    Began,
    Line { folder: usize, line: usize, of: usize, said: String },
    Output(String),
    /// A line ended well, and all it wrote is on the disk: answered once a copy of the disk is kept.
    Done { folder: usize, line: usize },
    /// What the image has, said before `Made`.
    Has(superci_core::kept_images::Has),
    Made,
    Broken { folder: usize, broken: Broken },
    /// The job's worker ended so.
    Ended(i32),
}

/// What GitLab's runner is asked for by.
pub const RUNNER: &str = "gitlab-runner";

/// Gives an Xcode by its version, as an app in a tar.
pub type Xcode = dyn Fn(&str) -> Result<Box<dyn Read + Send>, String> + Send + Sync;
/// What the VM said, and where the answer to it goes.
pub type Saying = (Said, Sender<Result<(), String>>);

struct Room { word: String, program: &'static [u8], work: Mutex<Option<Work>>, files: Option<PathBuf>, keep: Keep, xcode: Box<Xcode>, says: Mutex<Sender<Saying>>, shells: Mutex<Sender<TcpStream>> }

pub struct Served {
    pub at: SocketAddr,
    /// What comes after the address (`http://169.254.169.254:84/WORD`).
    pub word: String,
    /// What the VM says, each with where its answer goes.
    pub hears: Receiver<Saying>,
    /// The connection of the shell it was started for: what the shell says comes on it as it is, and what it is told
    /// goes on it in pieces (`typed`, `sized`).
    pub shell: Receiver<TcpStream>,
}

/// What was typed, for a VM's shell: a 0, its length, itself.
pub fn typed(what: &[u8]) -> Vec<u8> { what.chunks(u16::MAX as usize).flat_map(|c| [&[0][..], &(c.len() as u16).to_be_bytes(), c].concat()).collect() }

/// A terminal's columns and rows, for a VM's shell: a 1, and the two.
pub fn sized((columns, rows): (u16, u16)) -> Vec<u8> { [&[1][..], &columns.to_be_bytes(), &rows.to_be_bytes()].concat() }

/// Serves a VM. `keep`: what is known of the job (a cancel is passed on); `xcode`: this Mac's Xcodes, each as a tar of
/// what is in the app; `gitlab-runner` in place of a version: GitLab's runner for the VM's system.
/// `program`: this program for the VM's system, which it fetches first (`/program`, no word asked for it).
pub fn serve(work: Work, keep: Keep, xcode: Box<Xcode>, program: &'static [u8]) -> std::io::Result<Served> {
    let (l, at) = TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr().map(|at| (l, at))).step()?;
    let word = superci_core::crypto::random_token(24);
    let files = match &work { Work::Make { files, .. } => Some(files.clone()), Work::Do(_) | Work::Shell { .. } => None };
    let ((says, hears), (shells, shell)) = (channel(), channel());
    let room = Arc::new(Room { word: word.clone(), program, work: Mutex::new(Some(work)), files, keep, xcode, says: Mutex::new(says), shells: Mutex::new(shells) });
    std::thread::spawn(move || l.incoming().flatten().for_each(|c| {
        let room = room.clone();
        std::thread::spawn(move || { let _ = room.answer(c); });
    }));
    Ok(Served { at, word, hears, shell })
}

fn reply(c: &mut TcpStream, status: u16, body: &[u8]) -> std::io::Result<()> {
    c.write_all(&[format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).as_bytes(), body].concat())
}

/// As it comes, its length not known before: in pieces, so one cut short is known for that.
fn stream(c: &mut TcpStream, mut from: Box<dyn Read + Send>) -> std::io::Result<()> {
    c.write_all(b"HTTP/1.1 200 X\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n").step()?;
    let mut b = vec![0; 256 << 10];
    loop {
        let n = from.read(&mut b).step()?;
        c.write_all(&[format!("{n:x}\r\n").as_bytes(), &b[..n], b"\r\n"].concat()).step()?;
        if n == 0 { return Ok(()) }
    }
}

impl Room {
    fn answer(&self, mut c: TcpStream) -> std::io::Result<()> {
        // (No more is taken in than is read: a shell's first words may come right behind what it asks.)
        let mut r = BufReader::with_capacity(1, c.set_read_timeout(Some(Duration::from_secs(60))).and_then(|()| c.try_clone()).step()?);
        let mut line = String::new();
        r.read_line(&mut line).step()?;
        let (method, path) = { let mut w = line.split_whitespace(); (w.next().unwrap_or_default().to_string(), w.next().unwrap_or_default().to_string()) };
        let mut length = 0u64;
        loop {
            let mut h = String::new();
            r.read_line(&mut h).step()?;
            if h.trim().is_empty() { break }
            length = h.to_ascii_lowercase().strip_prefix("content-length:").map_or(length, |v| v.trim().parse().unwrap_or(0));
        }
        let mut body = vec![];
        r.take(length.min(4 << 20)).read_to_end(&mut body).step()?;
        if (method.as_str(), path.as_str()) == ("GET", "/program") { return if self.program.is_empty() { reply(&mut c, 404, b"") } else { reply(&mut c, 200, self.program) } }
        // (Compared in the same time whatever it is.)
        let (word, what) = path.trim_start_matches('/').split_once('/').unwrap_or_default();
        if word.len() != self.word.len() || word.bytes().zip(self.word.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) != 0 { return reply(&mut c, 404, b"") }
        match (method.as_str(), what) {
            ("GET", "work") => {
                let work = self.work.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take();
                match work {
                    Some(Work::Make { folders, done, .. }) => reply(&mut c, 200, json!({ "make": { "folders": folders, "done": done } }).to_string().as_bytes()),
                    Some(Work::Do(task)) => reply(&mut c, 200, json!({ "do": task() }).to_string().as_bytes()),
                    Some(Work::Shell { term, size }) => reply(&mut c, 200, json!({ "shell": { "term": term, "size": size } }).to_string().as_bytes()),
                    None => reply(&mut c, 410, b"it was given already"),
                }
            }
            ("GET", w) if w.starts_with("file/") => match self.files.as_ref().filter(|_| superci_core::git::is_id(&w[5..])).map(|d| std::fs::File::open(d.join(&w[5..]))) {
                Some(Ok(mut f)) => {
                    write!(c, "HTTP/1.1 200 X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", f.metadata().step()?.len()).step()?;
                    std::io::copy(&mut f, &mut c).map(|_| ())
                }
                _ => reply(&mut c, 404, b"no such file"),
            },
            ("GET", RUNNER) => match (self.xcode)(RUNNER) { Ok(from) => stream(&mut c, from), Err(e) => reply(&mut c, 404, e.as_bytes()) },
            ("GET", w) if w.starts_with("xcode/") => match (self.xcode)(&w[6..]) { Ok(from) => stream(&mut c, from), Err(e) => reply(&mut c, 404, e.as_bytes()) },
            // (Asked again and again while the job is there: answered when it is cancelled, or after a while.)
            ("GET", "word") => reply(&mut c, 200, json!({ "cancelled": self.keep.cancelled_within(Duration::from_secs(25)).map(|d| d.as_secs()) }).to_string().as_bytes()),
            ("POST", "said") => {
                let Ok(said) = serde_json::from_slice::<Said>(&body) else { return reply(&mut c, 400, b"not understood") };
                let (answer, answered) = channel();
                let sent = self.says.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send((said, answer));
                match sent.ok().and_then(|()| answered.recv().ok()) { Some(Ok(())) => reply(&mut c, 200, b""), Some(Err(e)) => reply(&mut c, 409, e.as_bytes()), None => reply(&mut c, 410, b"nobody listens any more") }
            }
            ("POST", "shell") => {
                c.set_read_timeout(None).step()?;
                let _ = self.shells.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send(c);
                Ok(())
            }
            // (The end of its log, where this program did not come so far as to say anything there.)
            ("POST", "why") => {
                let (answer, answered) = channel();
                let _ = self.says.lock().unwrap_or_else(std::sync::PoisonError::into_inner).send((Said::Output(String::from_utf8_lossy(&body).into_owned()), answer));
                let _ = answered.recv();
                reply(&mut c, 200, b"")
            }
            _ => reply(&mut c, 404, b""),
        }
    }
}

#[test]
fn what_a_vm_says_is_answered_as_its_computer_has_it() {
    let files = std::env::temp_dir().join(format!("superci-serve-{}", std::process::id()));
    std::fs::create_dir_all(&files).unwrap();
    let served = serve(Work::Make { folders: vec![], done: (0, 0), files: files.clone() }, Keep::default(), Box::new(|v| Err(format!("no {v}"))), b"").unwrap();
    let agent = crate::net::agent(Duration::from_secs(9));
    let of = |r: Result<ureq::http::Response<ureq::Body>, ureq::Error>| { let mut r = r.unwrap(); (r.status().as_u16(), r.body_mut().read_to_string().unwrap()) };
    let at = format!("http://{}", served.at);
    let asks = |what: &str| of(agent.get(format!("{at}/{what}")).call());
    // (Another word as long as its own; and no program for its system.)
    assert_eq!([asks(&format!("{}/work", "x".repeat(served.word.len()))), asks("program")], [(404, String::new()), (404, String::new())]);
    // (Its own with two letters in each other's place: what differs is the same at both.)
    let mut near: Vec<char> = served.word.chars().collect();
    let two = (1..near.len()).find(|n| near[*n] != near[0]).unwrap();
    near.swap(0, two);
    assert_eq!(asks(&format!("{}/work", near.iter().collect::<String>())).0, 404);
    let id = "a".repeat(40);
    std::fs::write(files.join(&id), "a file").unwrap();
    assert_eq!(asks(&format!("{}/file/{id}", served.word)), (200, "a file".into()));
    assert_eq!([asks(&format!("{}/xcode/27.3", served.word)), asks(&format!("{}/gitlab-runner", served.word))], [(404, "no 27.3".into()), (404, "no gitlab-runner".into())]);
    let says = || of(agent.post(format!("{at}/{}/said", served.word)).send(&b"\"began\""[..]));
    std::thread::scope(|s| {
        let said = s.spawn(says);
        let (what, answer) = served.hears.recv().unwrap();
        answer.send(Err("the disk is full".into())).unwrap();
        assert_eq!((what, said.join().unwrap()), (Said::Began, (409, "the disk is full".into())));
    });
    let word = served.word.clone();
    drop(served.hears);
    assert_eq!(of(agent.post(format!("{at}/{word}/said")).send(&b"\"began\""[..])), (410, "nobody listens any more".into()));
    std::fs::remove_dir_all(&files).unwrap();
}
