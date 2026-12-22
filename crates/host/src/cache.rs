//! A job's cache node: GitHub's cache (and Turbo's, Nx's, Bazel's) kept on this computer. The job's `superci-cache`
//! reaches it at the metadata address (`superci_core::hosts::CACHE_NODE`), as an AWS machine's reaches its control
//! plane: its questions (lookup, save, the tools') go on to the control plane as they are, with the job's own token,
//! which decides what the job may read and write, scoped as on every machine. The control plane answers with objects'
//! names (`superci-host:<name>`) in place of links to a bucket: those, and only those, this node then serves to the
//! job and takes from it, kept in the computer's folder (`cache/`). Old objects go by age and by the folder's size.
use crate::faults::Step;
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

/// The metadata address's port it is reached at.
pub const PORT: u16 = 82;
/// What the control plane names an object by, and where the job finds it here.
const OBJECT: &str = "superci-host:";
const HERE: &str = "http://169.254.169.254:82/o/";
/// Objects unused this long go (as a bucket's own rule removes them: `superci_core::cache::BUCKET_DAYS`).
const MAX_AGE: Duration = Duration::from_secs(9 * 86_400);

/// What this program carries for a job's VM: `superci-cache` for its architecture, Linux's and (on a Mac) macOS's (a
/// build without one has none to give).
#[cfg(carries_cache)]
const LINUX: &[u8] = include_bytes!(env!("VM_CACHE"));
#[cfg(not(carries_cache))]
const LINUX: &[u8] = b"";
#[cfg(carries_macos_cache)]
const MACOS: &[u8] = include_bytes!(env!("VM_CACHE_MACOS"));
#[cfg(not(carries_macos_cache))]
const MACOS: &[u8] = b"";

fn program(c: &mut TcpStream, macos: bool) -> std::io::Result<()> {
    match [LINUX, MACOS][macos as usize] { [] => reply(c, 404, "", b""), p => reply(c, 200, "content-type: application/octet-stream\r\n", p) }
}

struct Node { plane: String, dir: PathBuf, agent: ureq::Agent, allowed: Mutex<HashSet<(bool, String)>>, macos: bool, steps: Mutex<PathBuf> }

/// Serves the node on 127.0.0.1 (forwarded to the job's metadata address by its network stack), after the folder's
/// objects past their age, or beyond `most_gb` (the least recently used first), are removed. (`macos`: a macOS job's,
/// given macOS's `superci-cache`; `steps`: where the job's steps' lines are kept, see `steps`.)
pub fn serve(plane: &str, dir: &Path, most_gb: u64, macos: bool, steps: &Path) -> std::io::Result<SocketAddr> {
    std::fs::create_dir_all(dir).step()?;
    tidy(dir, most_gb << 30);
    let l = TcpListener::bind("127.0.0.1:0").step()?;
    let at = l.local_addr().step()?;
    let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(30))).build().into();
    let node = Arc::new(Node { plane: plane.trim_end_matches('/').to_string(), dir: dir.to_path_buf(), agent, allowed: Default::default(), macos, steps: Mutex::new(steps.to_path_buf()) });
    std::thread::spawn(move || l.incoming().flatten().for_each(|c| {
        let node = node.clone();
        std::thread::spawn(move || { let _ = node.answer(c); });
    }));
    Ok(at)
}

/// An object's name as the control plane gives it: its folders and file, nothing else.
fn name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() < 512 && name.split('/').all(|p| !p.is_empty() && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
}

fn reply(c: &mut TcpStream, status: u16, headers: &str, body: &[u8]) -> std::io::Result<()> {
    write!(c, "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n{headers}\r\n", body.len()).step()?;
    c.write_all(body)
}

impl Node {
    fn answer(&self, mut c: TcpStream) -> std::io::Result<()> {
        c.set_read_timeout(Some(Duration::from_secs(60))).step()?;
        let mut r = BufReader::new(c.try_clone().step()?);
        let mut line = String::new();
        r.read_line(&mut line).step()?;
        let (method, path) = { let mut w = line.split_whitespace(); (w.next().unwrap_or_default().to_string(), w.next().unwrap_or_default().to_string()) };
        let (mut length, mut range) = (0u64, None);
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).step()? == 0 || h.trim().is_empty() { break }
            let (k, v) = h.split_once(':').unwrap_or_default();
            match k.trim().to_ascii_lowercase().as_str() { "content-length" => length = v.trim().parse().unwrap_or(0), "range" => range = Some(v.trim().to_string()), _ => {} }
        }
        let mut body = r.take(length);
        let done = match (method.as_str(), path.split_once('?').map_or(path.as_str(), |(p, _)| p)) {
            ("GET", p) if p.starts_with("/o/") => self.read(&mut c, &p[3..], range.as_deref()),
            ("PUT", p) if p.starts_with("/o/") => self.write(&mut c, &p[3..], &mut body, length),
            // (What the job's runner wrote since: at most what a log's page is, 8 MB, and some.)
            ("POST", p) if p.starts_with("/steps/") && length <= 128 << 20 => {
                let mut sent = vec![];
                body.read_to_end(&mut sent).step()?;
                let at = path.split_once("?at=").and_then(|(_, n)| n.parse().ok()).unwrap_or(0);
                // (One at a time: the last of them may come while one is under way.)
                let dir = self.steps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                match crate::steps::take(&dir, &p[7..], at, &sent) { Ok(true) => reply(&mut c, 200, "", b""), Ok(false) => reply(&mut c, 404, "", b""), Err(e) => reply(&mut c, 500, "", e.to_string().as_bytes()) }
            }
            ("GET", p) if p.starts_with("/cache/") && p.ends_with("/program") => program(&mut c, self.macos),
            (m, p) if p.starts_with("/cache/") && p[7..].split('/').count() == 2 && (m == "GET" || m == "POST") => {
                let mut sent = vec![];
                if length > 1 << 20 { return reply(&mut c, 413, "", b"") }
                body.read_to_end(&mut sent).step()?;
                self.ask(&mut c, m, p, sent)
            }
            _ => reply(&mut c, 404, "", b""),
        };
        // What it was sent and did not take, read before the connection is closed (64 MB at most): closed with it
        // unread, the asker is cut off (a reset) before it reads the answer.
        let _ = std::io::copy(&mut (&mut body).take(64 << 20), &mut std::io::sink());
        done
    }

    /// A question for the control plane, its answer given back with the objects it names made links to here (a
    /// hit whose objects this computer no longer has: none).
    fn ask(&self, c: &mut TcpStream, method: &str, path: &str, body: Vec<u8>) -> std::io::Result<()> {
        let url = format!("{}{path}", self.plane);
        let got = if method == "GET" { self.agent.get(&url).call() } else { self.agent.post(&url).header("content-type", "application/json").send(&body[..]) };
        let mut got = match got { Ok(g) => g, Err(e) => return reply(c, 502, "", e.to_string().as_bytes()) };
        let status = got.status().as_u16();
        let kind = got.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("application/json").to_string();
        let text = got.body_mut().with_config().limit(1 << 20).read_to_vec().unwrap_or_default();
        let Ok(mut said) = serde_json::from_slice::<serde_json::Value>(&text) else { return reply(c, status, &format!("content-type: {kind}\r\n"), &text) };
        // (What a lookup finds is read; what a save is given, written.)
        let what = path.rsplit('/').next().unwrap_or_default();
        let reads = matches!(what, "lookup" | "tool-get" | "copy-get");
        let mut named = vec![];
        rewrite(&mut said, &mut named);
        if named.iter().any(|n| !name_ok(n)) { return reply(c, 502, "", b"the control plane named an object this computer does not take") }
        if reads && named.iter().any(|n| !self.dir.join(n).is_file()) { said = serde_json::json!({ "hit": false }) }
        else { self.allowed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).extend(named.into_iter().map(|n| (reads, n))) }
        reply(c, status, "content-type: application/json\r\n", said.to_string().as_bytes())
    }

    /// An object the job was given to read, whole or the range it asks for; used now (it goes last).
    fn read(&self, c: &mut TcpStream, name: &str, range: Option<&str>) -> std::io::Result<()> {
        if !self.allowed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&(true, name.to_string())) { return reply(c, 403, "", b"") }
        let Ok(mut f) = std::fs::File::open(self.dir.join(name)) else { return reply(c, 404, "", b"") };
        let size = f.metadata().step()?.len();
        let _ = f.set_modified(SystemTime::now());
        let (status, first, last) = match range.and_then(|r| r.strip_prefix("bytes=")).and_then(|r| r.split_once('-')) {
            Some((a, b)) => {
                let a: u64 = a.parse().unwrap_or(u64::MAX);
                let b: u64 = if b.is_empty() { size.saturating_sub(1) } else { b.parse::<u64>().unwrap_or(0).min(size.saturating_sub(1)) };
                if a >= size || b < a { return reply(c, 416, &format!("content-range: bytes */{size}\r\n"), b"") }
                (206, a, b)
            }
            None => (200, 0, size.saturating_sub(1)),
        };
        let len = if size == 0 { 0 } else { last - first + 1 };
        let extra = if status == 206 { format!("content-range: bytes {first}-{last}/{size}\r\n") } else { String::new() };
        write!(c, "HTTP/1.1 {status} X\r\ncontent-length: {len}\r\nconnection: close\r\n{extra}\r\n").step()?;
        std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(first)).step()?;
        std::io::copy(&mut f.take(len), c).map(|_| ())
    }

    /// An object the job was given to write, once: kept whole or not at all.
    fn write(&self, c: &mut TcpStream, name: &str, body: &mut impl Read, length: u64) -> std::io::Result<()> {
        // (Taken now, so that two at once do not both write it; given back if it does not all come.)
        let allowed = (false, name.to_string());
        if !self.allowed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&allowed) { return reply(c, 403, "", b"") }
        let at = self.dir.join(name);
        let part = at.with_extension(format!("part-{}", std::process::id()));
        std::fs::create_dir_all(at.parent().unwrap_or(&self.dir)).step()?;
        let copied = std::fs::File::create(&part).and_then(|mut f| std::io::copy(body, &mut f));
        match copied {
            // (Written once: what is kept is not written over by the job afterwards.)
            Ok(n) if n == length => { std::fs::rename(&part, &at).step()?; reply(c, 200, "etag: \"superci\"\r\n", b"") }
            _ => {
                let _ = std::fs::remove_file(&part);
                self.allowed.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(allowed);
                reply(c, 400, "", b"not all of it came")
            }
        }
    }
}

/// Each `superci-host:` string in an answer made a link here, its name noted.
fn rewrite(v: &mut serde_json::Value, named: &mut Vec<String>) {
    match v {
        serde_json::Value::String(s) => if let Some(n) = s.strip_prefix(OBJECT) { named.push(n.to_string()); *s = format!("{HERE}{n}") },
        serde_json::Value::Array(a) => a.iter_mut().for_each(|v| rewrite(v, named)),
        serde_json::Value::Object(o) => o.values_mut().for_each(|v| rewrite(v, named)),
        _ => {}
    }
}

/// Removes objects unused past their age, then the least recently used beyond `most` bytes (and pieces never
/// finished).
pub fn tidy(dir: &Path, most: u64) {
    let mut files = vec![];
    gather(dir, &mut files);
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut kept = 0;
    files.into_iter().for_each(|(_, len, path)| {
        kept += len;
        if kept > most { let _ = std::fs::remove_file(path); }
    });
}

/// What `dir` keeps, in whole GB (what has aged out not counted: it goes at the next tidying).
pub fn kept_gb(dir: &Path) -> u64 {
    let mut files = vec![];
    gather(dir, &mut files);
    files.iter().map(|f| f.1).sum::<u64>() >> 30
}

/// The files under `dir` still kept (each when it was last used, its size and path): those past their age, and pieces
/// unfinished a day on, removed.
fn gather(dir: &Path, files: &mut Vec<(SystemTime, u64, PathBuf)>) {
    std::fs::read_dir(dir).into_iter().flatten().flatten().for_each(|e| {
        let _ = e.metadata().map(|m| {
            if m.is_dir() { return gather(&e.path(), files) }
            let used = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let age = SystemTime::now().duration_since(used).unwrap_or_default();
            let unfinished = e.path().extension().is_some_and(|x| x.to_string_lossy().starts_with("part-")) && age > Duration::from_secs(86_400);
            if age > MAX_AGE || unfinished { let _ = std::fs::remove_file(e.path()); } else { files.push((used, m.len(), e.path())) }
        });
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_a_cache_keeps_is_counted_in_whole_gb() {
        let dir = std::env::temp_dir().join(format!("superci-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(super::kept_gb(&dir), 0);
        std::fs::create_dir_all(dir.join("a")).unwrap();
        let f = std::fs::File::create(dir.join("a/big")).unwrap();
        f.set_len(3 << 30 | 5).unwrap();
        assert_eq!(super::kept_gb(&dir), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
