//! A job taken, kept: GitHub is told every minute that it is being done, and heard when it is cancelled, each by a
//! thread of its own, from when the job is taken until it has ended, whatever is done with it meanwhile.
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use superci_core::listener::{Alive, Session, Taken};
use superci_core::route::Me;

use crate::net::{done, Net};
use crate::worker::Boss;

/// How long GitHub keeps a job it hears nothing of (ten minutes), and the five its own runner goes on after that.
const LOST: Duration = Duration::from_secs(15 * 60);
/// What a job GitHub no longer has is given to end in.
const GONE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Word { cancelled: Option<Instant>, over: bool }

/// What is known of the job, for all who wait on it.
#[derive(Clone, Default)]
pub struct Keep(Arc<(Mutex<Word>, Condvar)>);

impl Keep {
    pub fn start(taken: &Taken, me: &Me) -> Keep {
        let keep = Keep::default();
        let (k, t) = (keep.clone(), taken.clone());
        std::thread::spawn(move || k.renew(&t));
        let (k, t, me) = (keep.clone(), taken.clone(), me.clone());
        std::thread::spawn(move || k.hear(&t, me));
        keep
    }

    fn renew(&self, taken: &Taken) {
        let (net, mut last) = (Net::default(), Instant::now());
        loop {
            let wait = match done(taken.renew(&net)) {
                Alive::Until(_) => { last = Instant::now(); 60 }
                Alive::Gone => { eprintln!("superci-job: GitHub has no such job any more"); self.cancel(GONE); return }
                Alive::Unknown(e) => { eprintln!("superci-job: GitHub was not told that the job goes on: {e}"); if last.elapsed() > LOST { self.cancel(GONE); return } 15 }
            };
            if self.wait(Duration::from_secs(wait), |w| w.over) { return }
        }
    }

    fn hear(&self, taken: &Taken, me: Me) {
        let net = Net::default();
        let Ok(mut session) = Session::of(taken, me) else { return };
        while !self.wait(Duration::ZERO, |w| w.over) {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            match done(session.cancelled(&net, now)) {
                Ok(Some(seconds)) => { self.cancel(Duration::from_secs(seconds)); return }
                Ok(None) => {}
                Err(e) => { eprintln!("superci-job: {e}"); if self.wait(Duration::from_secs(5), |w| w.over) { return } }
            }
        }
    }

    fn word(&self) -> std::sync::MutexGuard<'_, Word> { self.0 .0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    /// Waits until `is` so, this long at most; whether it is.
    fn wait(&self, most: Duration, is: impl Fn(&Word) -> bool) -> bool {
        let (word, _) = self.0 .1.wait_timeout_while(self.word(), most, |w| !is(w)).unwrap_or_else(std::sync::PoisonError::into_inner);
        is(&word)
    }

    /// Says the job is cancelled, with this long to end.
    pub fn cancel(&self, left: Duration) { self.word().cancelled.get_or_insert(Instant::now() + left); self.0 .1.notify_all() }

    /// The time a cancelled job has left, waited for this long.
    pub fn cancelled_within(&self, most: Duration) -> Option<Duration> { self.wait(most, |w| w.cancelled.is_some()); self.cancelled().map(|by| by.saturating_duration_since(Instant::now())) }

    /// The job has ended: nothing more is told or heard.
    pub fn over(&self) { self.word().over = true; self.0 .1.notify_all() }
}

impl Boss for Keep {
    fn cancelled(&self) -> Option<Instant> { self.word().cancelled }
}
