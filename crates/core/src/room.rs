//! How many a server of SuperCI's answers at once: in all, and of one network, so that a stranger who keeps connections
//! open leaves room for everybody else.
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

type Counts = BTreeMap<String, usize>;
fn lock(m: &Mutex<Counts>) -> MutexGuard<'_, Counts> { m.lock().unwrap_or_else(PoisonError::into_inner) }

/// How many there are now: in all (under no name), and by network.
pub struct Room { now: Mutex<Counts>, most: (usize, usize) }

/// A place taken, until this is dropped.
pub struct Place<'a> { room: &'a Room, of: String }

impl Room {
    /// One with room for so many in all, and so many of one network.
    pub const fn of(in_all: usize, of_one: usize) -> Room { Room { now: Mutex::new(BTreeMap::new()), most: (in_all, of_one) } }
    /// A place for one more, of that network (empty: in all). None: there is none.
    pub fn takes(&self, of: &str) -> Option<Place<'_>> {
        let mut now = lock(&self.now);
        let n = now.get(of).copied().unwrap_or_default();
        if n >= if of.is_empty() { self.most.0 } else { self.most.1 } { return None }
        now.insert(of.into(), n + 1);
        Some(Place { room: self, of: of.into() })
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut now = lock(&self.room.now);
        let left = now.remove(&self.of).unwrap_or_default().saturating_sub(1);
        if left > 0 { now.insert(self.of.clone(), left); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_network_leaves_room_for_the_others_and_gives_back_what_it_took() {
        let room = Room::of(256, 32);
        let mut held: Vec<_> = (0..32).map(|_| room.takes("203.0.113.9").unwrap()).collect();
        assert!(room.takes("203.0.113.9").is_none() && room.takes("192.0.2.1").is_some() && room.takes("").is_some());
        held.pop();
        held.push(room.takes("203.0.113.9").unwrap());
        assert!(room.takes("203.0.113.9").is_none());
        let all: Vec<_> = (0..256).map(|_| room.takes("").unwrap()).collect();
        assert!(room.takes("").is_none());
        drop((held, all));
        assert!(lock(&room.now).is_empty(), "nothing is kept of whoever is gone");
    }
}
