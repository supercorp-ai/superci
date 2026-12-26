//! A job taken, kept: GitHub is told every minute that it is being done, and heard when it is cancelled, each by a
//! thread of its own, from when the job is taken until it has ended, whatever is done with it meanwhile. GitLab is told
//! by what is written in the job's log, and says in its answer when it is cancelled, until GitLab's own runner has it.
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use superci_core::gitlab_job;
use superci_core::listener::{Alive, Held, Session, Taken};
use superci_core::route::Me;

use crate::net::{done, Net};

/// How long GitHub keeps a job it hears nothing of (ten minutes), and the five its own runner goes on after that.
const LOST: Duration = Duration::from_millis(if cfg!(test) { 400 } else { 15 * 60_000 });
/// What a job GitHub no longer has is given to end in.
const GONE: Duration = Duration::from_secs(60);
/// How often GitHub is told that a job goes on; and, not told so or not heard, how soon again.
const GOES_ON: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 60_000 });
const SOON: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 15_000 });
const SOONER: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 5_000 });

/// How often a GitLab job's log is written, and a job with nothing to write said to go on.
const EACH: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 2_000 });
const ALIVE: Duration = Duration::from_millis(if cfg!(test) { 40 } else { 20_000 });
/// The most that is written there of an image being made.
const MOST: usize = 4 << 20;
/// The part of the log that is of the image, which GitLab shows folded.
const PART: &str = "superci_image";

#[derive(Default)]
struct Word { cancelled: Option<Instant>, over: bool, log: Option<Log>,
    /// The end of what was written of a run from a computer, told with the job's own end (see `Held::stop`).
    end: Option<String> }

/// A GitLab job's log, as long as this writes it.
#[derive(Default)]
struct Log { new: String, all: usize, said: u64, going: bool, hurry: bool, handed: bool, done: bool,
    /// Whether each line has its time, and whether the last one goes on.
    timed: bool, within: bool }

impl Log {
    fn add(&mut self, text: &str) {
        text.split_inclusive('\n').for_each(|l| {
            if self.timed && !self.within { self.new.push_str(&crate::time::stamp()) }
            self.new.push_str(l);
            self.within = !l.ends_with('\n');
        });
    }
}

/// What is known of the job, for all who wait on it.
#[derive(Clone, Default)]
pub struct Keep(Arc<(Mutex<Word>, Condvar)>);

impl Keep {
    pub fn start(taken: &Taken, me: &Me) -> Keep {
        let keep = Keep::default();
        match taken {
            Taken::GitHub(taken) => {
                keep.word().end = taken.tree().map(|_| String::new());
                let (k, t) = (keep.clone(), taken.clone());
                std::thread::spawn(move || k.renew(&t));
                let (k, t, me) = (keep.clone(), taken.clone(), me.clone());
                std::thread::spawn(move || k.hear(&t, me));
            }
            Taken::GitLab(taken) => {
                keep.word().log = Some(Log { timed: taken.timed(), ..Log::default() });
                let (k, t) = (keep.clone(), taken.clone());
                std::thread::spawn(move || k.write(&t));
            }
        }
        keep
    }

    /// Writes a GitLab job's log until its runner does, and hears in the answers that the job is cancelled.
    fn write(&self, taken: &gitlab_job::Held) {
        let (net, mut last, mut at) = (Net::default(), Instant::now(), 0);
        loop {
            let new = self.word().log.as_mut().map(|l| { l.going = true; std::mem::take(&mut l.new) }).unwrap_or_default();
            let heard = if !new.is_empty() { Some(done(taken.log(&net, &mut at, &new))) } else if last.elapsed() > ALIVE { Some(done(taken.alive(&net))) } else { None };
            let failed = matches!(heard, Some(Err(_)));
            match heard {
                Some(Ok(h)) => {
                    last = Instant::now();
                    // (Over first: whoever waits for the one finds the other said.)
                    if h.gone { self.word().over = true }
                    if h.cancelled || h.gone { self.cancel(GONE) }
                }
                Some(Err(e)) => {
                    eprintln!("superci-job: the job's log at GitLab: {e}");
                    self.word().log.get_or_insert_default().new.insert_str(0, &new);
                    if last.elapsed() > LOST { self.word().over = true; self.cancel(GONE) }
                }
                None => {}
            }
            let mut w = self.word();
            let over = w.over;
            let l = w.log.get_or_insert_default();
            (l.said, l.going) = (at, false);
            if l.new.is_empty() { l.hurry = false }
            l.done = over || (l.handed && l.new.is_empty());
            self.0 .1.notify_all();
            if l.done { return }
            drop(w);
            if failed { std::thread::sleep(EACH / 2) }
            self.wait(EACH, |w| w.over || w.log.as_ref().is_some_and(|l| l.handed || l.hurry));
        }
    }

    /// Writes in the job's log, where that is shown before its steps begin (GitLab's; GitHub shows none).
    pub fn say(&self, text: &str) {
        if let Some(end) = &mut self.word().end { crate::report::goes_on(end, text) }
        self.write_down(text);
    }

    /// The end of what was written until now, of a run from a computer.
    pub fn end(&self) -> String { self.word().end.clone().unwrap_or_default() }

    fn write_down(&self, text: &str) {
        let mut w = self.word();
        let Some(l) = w.log.as_mut().filter(|l| !l.handed && l.all < MOST) else { return };
        l.all += text.len();
        l.add(text);
        if l.all >= MOST { l.add("\n[…] There is more, which is not shown here.\n") }
    }

    /// Says that what follows there is of this image.
    pub fn opens(&self, image: &str) { self.write_down(&format!("section_start:{}:{PART}[collapsed=true]\r\x1b[0K\x1b[36;1mThe image {image}\x1b[0;m\n", now())) }

    /// Waits until all that was said is in the job's log.
    pub fn flush(&self) {
        if let Some(l) = &mut self.word().log { l.hurry = true }
        self.0 .1.notify_all();
        self.wait(Duration::from_secs(20), |w| w.over || w.log.as_ref().is_none_or(|l| l.done || (l.new.is_empty() && !l.going)));
    }

    /// Nothing more is written here: how much there is in the job's log, once all of it is there. (It always is some, so
    /// that GitLab says how much, whoever wrote before this.)
    pub fn hand(&self) -> u64 {
        {
            let mut w = self.word();
            let Some(l) = &mut w.log else { return 0 };
            if !l.handed {
                if l.within { l.add("\n") }
                l.add(&format!("section_end:{}:{PART}\r\x1b[0K\n", now()));
            }
            l.handed = true;
        }
        self.0 .1.notify_all();
        self.wait(Duration::from_secs(30), |w| w.log.as_ref().is_none_or(|l| l.done));
        self.word().log.as_ref().map_or(0, |l| l.said)
    }

    fn renew(&self, taken: &Held) {
        let (net, mut last) = (Net::default(), Instant::now());
        loop {
            let wait = match done(taken.renew(&net)) {
                Alive::Until(_) => { last = Instant::now(); GOES_ON }
                Alive::Gone => { eprintln!("superci-job: GitHub has no such job any more"); self.cancel(GONE); return }
                Alive::Unknown(e) => { eprintln!("superci-job: GitHub was not told that the job goes on: {e}"); if last.elapsed() > LOST { self.cancel(GONE); return } SOON }
            };
            if self.wait(wait, |w| w.over) { return }
        }
    }

    fn hear(&self, taken: &Held, me: Me) {
        let net = Net::default();
        let Ok(mut session) = Session::of(taken, me) else { return };
        loop {
            let wait = match done(session.cancelled(&net, now())) {
                Ok(Some(seconds)) => { self.cancel(Duration::from_secs(seconds)); return }
                Ok(None) => Duration::ZERO,
                Err(e) => { eprintln!("superci-job: {e}"); SOONER }
            };
            if self.wait(wait, |w| w.over) { return }
        }
    }

    fn word(&self) -> std::sync::MutexGuard<'_, Word> { self.0 .0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// Waits until `is` so, this long at most; whether it is.
    fn wait(&self, most: Duration, is: impl Fn(&Word) -> bool) -> bool {
        let (word, _) = self.0 .1.wait_timeout_while(self.word(), most, |w| !is(w)).unwrap_or_else(std::sync::PoisonError::into_inner);
        is(&word)
    }

    /// By when the job must have ended, once it is cancelled.
    pub fn cancelled(&self) -> Option<Instant> { self.word().cancelled }

    /// Says the job is cancelled, with this long to end.
    pub fn cancel(&self, left: Duration) { self.word().cancelled.get_or_insert(Instant::now() + left); self.0 .1.notify_all() }

    /// The time a cancelled job has left, waited for this long.
    pub fn cancelled_within(&self, most: Duration) -> Option<Duration> { self.wait(most, |w| w.cancelled.is_some()); self.cancelled().map(|by| by.saturating_duration_since(Instant::now())) }

    /// The job has ended: nothing more is told or heard.
    pub fn over(&self) { self.word().over = true; self.0 .1.notify_all() }
}

/// Seconds since 1970.
pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

#[test]
fn now_is_this_day_and_not_1970() { assert!(now() > 1_798_000_000) }

#[test]
fn each_line_of_the_log_has_its_time_as_gitlabs_runner_writes_them() {
    let keep = |timed: bool| { let k = Keep::default(); k.word().log = Some(Log { timed, ..Log::default() }); k };
    let new = |k: &Keep| std::mem::take(&mut k.word().log.as_mut().unwrap().new);
    let k = keep(true);
    k.say("one\ntw"); k.say("o\n\n");
    let said = new(&k);
    let lines: Vec<(&str, &str)> = said.lines().map(|l| l.split_at(32)).collect();
    assert_eq!(lines.iter().map(|l| l.1).collect::<Vec<_>>(), ["one", "two", ""]);
    for (time, _) in lines { assert!(time.len() == 32 && time.ends_with("Z 00O ") && &time[10..11] == "T" && &time[19..20] == ".", "{time}") }
    // (What is said last begins a line of its own, and ends it: GitLab's runner writes on from there.)
    k.say("no end");
    k.word().log.as_mut().unwrap().done = true;
    k.hand();
    let said = new(&k);
    assert!(said.lines().nth(1).is_some_and(|l| l[32..].starts_with("section_end:")) && said.ends_with("\x1b[0K\n"), "{said:?}");
    let k = keep(false);
    k.say("one\ntwo\n");
    assert_eq!(new(&k), "one\ntwo\n");
}

#[cfg(test)]
fn github(at: &str) -> Held {
    let request = superci_core::route::JobRequest { runner_request_id: "r".into(), run_service_url: format!("{at}/run/"), billing_owner_id: None };
    Held { jit: superci_core::runner_service::jit_config(at, "job-1"), broker: format!("{at}/broker/"), token: "t".into(), session: "s".into(), request, job: serde_json::json!({ "jobId": "j", "plan": { "planId": "p" },
        "resources": { "endpoints": [{ "name": "SystemVssConnection", "url": format!("{at}/run/"), "authorization": { "parameters": { "AccessToken": "t" } } }] } }) }
}
#[cfg(test)]
fn me() -> Me { crate::cloud::me() }

/// A job is given up once its site was not reached for longer than it keeps one it hears nothing of; until then it is
/// told again.
#[test]
fn a_job_whose_site_is_not_reached_for_long_is_given_up() {
    let took = |keep: &Keep, began: Instant| { let left = keep.cancelled_within(Duration::from_secs(20)); assert!(left.is_some_and(|l| l > GONE / 2) && began.elapsed() >= LOST, "{:?}", began.elapsed()) };
    // GitHub: told that it goes on, as long as it answers.
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let n = asked.clone();
    let at = crate::net::stands(move |what, _| if !what.contains("renewjob") { (500, String::new()) } else if n.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 3 { (200, r#"{"lockedUntil":"2026-12-24T01:00:00Z"}"#.into()) } else { (500, "down".into()) });
    let began = Instant::now();
    took(&Keep::start(&Taken::GitHub(Box::new(github(&at))), &me()), began);
    assert!(asked.load(std::sync::atomic::Ordering::Relaxed) > 4);
    // GitLab: its log, and that it goes on when there is nothing to write.
    let of = |at: &str| Taken::GitLab(Box::new(gitlab_job::Held { url: at.into(), at: 1, job: serde_json::json!({ "id": 5, "token": "t" }), cache: None }));
    let (tell, heard) = std::sync::mpsc::channel();
    let at = crate::net::stands(move |what, _| { let _ = tell.send(what.to_string()); (if what.starts_with("PUT") { 200 } else { 500 }, "") });
    let keep = Keep::start(&of(&at), &me());
    assert!(heard.recv_timeout(Duration::from_secs(9)).unwrap().starts_with("PUT /api/v4/jobs/5"));
    let began = Instant::now();
    keep.say("a line\n");
    took(&keep, began);
    assert!(keep.word().over && heard.try_iter().filter(|w| w.starts_with("PATCH ")).count() > 1);
}

#[test]
fn nothing_more_is_told_or_heard_of_a_job_that_is_over() {
    // (Its broker's answers: nothing, or none at all; and a job whose runner nobody can speak for.)
    for (status, jit) in [(202, None), (500, None), (500, Some("?"))] {
        let at = crate::net::stands(move |_, _| (status, ""));
        let mut held = github(&at);
        if let Some(j) = jit { held.jit = j.into() }
        let keep = Keep::default();
        let (k, h) = (keep.clone(), held);
        let hears = std::thread::spawn(move || k.hear(&h, me()));
        std::thread::sleep(4 * SOONER);
        assert_eq!(hears.is_finished(), jit.is_some());
        keep.over();
        hears.join().unwrap();
        assert_eq!(keep.cancelled(), None);
    }
}

#[test]
fn a_log_is_waited_for_only_while_it_goes_and_is_no_longer_than_it_may_be() {
    let of = |log: Log| { let k = Keep::default(); k.word().log = Some(log); k };
    let quick = |k: &Keep| { let began = Instant::now(); k.flush(); assert!(began.elapsed() < Duration::from_secs(9)) };
    let more = || String::from("more");
    let over = of(Log { new: more(), ..Log::default() });
    over.over();
    quick(&over);
    quick(&of(Log { new: more(), done: true, ..Log::default() }));
    quick(&Keep::default());
    let going = of(Log { going: true, ..Log::default() });
    let k = going.clone();
    std::thread::spawn(move || { std::thread::sleep(SOON); k.word().log.as_mut().unwrap().going = false; k.0 .1.notify_all() });
    quick(&going);
    // (What is not on its way yet is waited for too.)
    let (early, began) = (of(Log { new: more(), ..Log::default() }), Instant::now());
    let k = early.clone();
    std::thread::spawn(move || { std::thread::sleep(SOON); k.word().log.as_mut().unwrap().new.clear(); k.0 .1.notify_all() });
    quick(&early);
    assert!(began.elapsed() >= SOON);
    let long = of(Log::default());
    long.say(&"x".repeat(MOST));
    long.say("nothing of this");
    let log = std::mem::take(&mut long.word().log.as_mut().unwrap().new);
    assert!(log.len() < MOST + 100 && log.ends_with("There is more, which is not shown here.\n"));
}
