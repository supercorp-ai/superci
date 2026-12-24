//! What the machine's control plane is told while a job's image is made in a cloud: GitHub shows nothing of a job until
//! its worker runs, so the job's page in SuperCI says which line is run, and the end of what it wrote. Nothing waits for
//! it, and a control plane that does not hear costs nothing.
use serde_json::{json, Value};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::keep::Keep;

/// The most of what was written that is told: its end.
const MOST: usize = 6_000;
/// How often, at most.
const EACH: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Told { image: String, line: usize, of: usize, said: String, log: String, over: bool, new: bool, going: bool }

/// What is printed here goes to the machine's own log, and to the control plane at `link`.
pub struct Report { told: Arc<(Mutex<Told>, Condvar)>, log: Mutex<Option<Keep>> }

/// Adds to the end of what was written, each line with its time, as GitHub writes a log; at most so much is kept.
pub fn goes_on(log: &mut String, text: &str) {
    for l in text.split_inclusive('\n') {
        if log.is_empty() || log.ends_with('\n') { log.push_str(&format!("{} ", crate::time::now().replace(' ', "T").replace('Z', ".0000000Z"))) }
        log.push_str(l);
    }
    if log.len() > MOST { let from = (log.len() - MOST..).find(|n| log.is_char_boundary(*n)).unwrap_or(0); log.drain(..from); }
}

fn lock(m: &Mutex<Told>) -> std::sync::MutexGuard<'_, Told> { m.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

impl Report {
    pub fn new(link: Option<&str>, image: &str) -> Report {
        let told = Arc::new((Mutex::new(Told { image: image.into(), ..Told::default() }), Condvar::new()));
        let Some(link) = link.map(str::to_string) else { return Report { told, log: Mutex::default() } };
        let own = told.clone();
        std::thread::spawn(move || loop {
            let body = {
                let mut t = lock(&own.0);
                while !t.new { t = own.1.wait(t).unwrap_or_else(std::sync::PoisonError::into_inner) }
                (t.new, t.going) = (false, true);
                json!({ "image": t.image, "line": t.line, "of": t.of, "said": t.said, "log": t.log, "over": t.over })
            };
            let _ = post(&link, "image-said", &body, Duration::from_secs(5));
            lock(&own.0).going = false;
            own.1.notify_all();
            std::thread::sleep(EACH);
        });
        Report { told, log: Mutex::default() }
    }

    /// Also in the job's own log, from now on, where its site shows that before the steps begin.
    pub fn also(&self, keep: &Keep) { *self.log.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(keep.clone()); }

    fn change(&self, what: impl FnOnce(&mut Told)) { what(&mut lock(&self.told.0)); self.told.1.notify_all(); }

    /// A line of our own.
    pub fn say(&self, text: &str) { self.output(&format!("{text}\n")); }

    /// What a line of the image's wrote.
    pub fn output(&self, text: &str) {
        print!("{text}");
        let _ = std::io::Write::flush(&mut std::io::stdout());
        if let Some(k) = &*self.log.lock().unwrap_or_else(std::sync::PoisonError::into_inner) { k.say(text) }
        self.change(|t| {
            goes_on(&mut t.log, text);
            t.new = true;
        });
    }

    /// A line of the image's begins.
    pub fn begins(&self, image: &str, line: usize, of: usize, said: &str) {
        self.change(|t| (t.image, t.line, t.of, t.said) = (image.into(), line, of, said.into()));
        self.say(&format!("{image} {line}/{of}  {said}"));
    }

    /// What another machine said of this job goes before what this one says.
    pub fn goes_on(&self, said: &str) { self.change(|t| { t.log.insert_str(0, said); t.new = true }) }

    /// What was said so far, as it is told.
    pub fn so_far(&self) -> String { lock(&self.told.0).log.clone() }

    /// The image is there or cannot be: said at once, and waited for a moment.
    pub fn over(&self) { self.change(|t| t.over = true); self.now() }

    /// What was said so far, sent before this goes on.
    pub fn now(&self) {
        self.change(|t| t.new = true);
        let until = std::time::Instant::now() + Duration::from_secs(5);
        let mut t = lock(&self.told.0);
        // (Without a link nobody takes it: then nothing is going either, and there is nothing to wait for.)
        while (t.new || t.going) && Arc::strong_count(&self.told) > 1 && std::time::Instant::now() < until {
            t = self.told.1.wait_timeout(t, Duration::from_millis(200)).unwrap_or_else(std::sync::PoisonError::into_inner).0;
        }
    }
}

/// A question to the control plane at the machine's own link, answered in JSON.
pub fn post(link: &str, what: &str, body: &Value, most: Duration) -> Result<Value, String> {
    let mut r = crate::net::agent(most).post(format!("{link}/{what}")).header("content-type", "application/json").send(&serde_json::to_vec(body).expect("plain JSON")[..]).map_err(|e| e.to_string())?;
    let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if r.status() != 200 { return Err(format!("the control plane answered {}: {}", r.status().as_u16(), text.chars().take(200).collect::<String>())) }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// The control plane is told the line and the end of what was written, the last word before the machine goes on.
    #[test]
    fn what_is_said_of_an_image_reaches_the_control_plane_with_its_end() {
        let there = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/cache/x", there.local_addr().unwrap());
        let (tell, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || for c in there.incoming() {
            let (mut c, mut got) = (c.unwrap(), vec![]);
            let mut b = [0; 16 << 10];
            loop {
                let n = c.read(&mut b).unwrap();
                got.extend_from_slice(&b[..n]);
                let text = String::from_utf8_lossy(&got);
                let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                let of: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length: ").map(|n| n.parse().unwrap())).unwrap();
                if body.len() >= of { tell.send((head.lines().next().unwrap().to_string(), serde_json::from_str::<Value>(body).unwrap())).unwrap(); break }
            }
            c.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 11\r\nconnection: close\r\n\r\n{\"ok\":true}").unwrap();
        });
        let r = Report::new(Some(&at), "api");
        r.begins("base", 2, 3, "RUN x");
        r.output(&"é".repeat(MOST));
        r.say("the end");
        r.over();
        let all: Vec<_> = heard.try_iter().collect();
        let (asked, last) = all.last().unwrap();
        assert!(asked.starts_with("POST /cache/x/image-said "), "{asked}");
        assert_eq!((last["image"].as_str(), last["line"].as_u64(), last["of"].as_u64(), last["said"].as_str(), last["over"].as_bool()), (Some("base"), Some(2), Some(3), Some("RUN x"), Some(true)));
        assert!(last["log"].as_str().unwrap().ends_with("ééthe end\n") && last["log"].as_str().unwrap().len() <= MOST);
        // Nobody to tell: nothing is waited for.
        let began = std::time::Instant::now();
        let quiet = Report::new(None, "api");
        quiet.say("x");
        quiet.over();
        assert!(began.elapsed() < Duration::from_secs(1));
    }
}
