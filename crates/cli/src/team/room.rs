//! How many the server answers at once: in all, and of one network, so that a stranger who keeps connections open leaves
//! room for everybody else.
use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::dashboard::lock;

/// The most in all, and of one network. (Whoever is signed in and comes through a proxy is not counted by network.)
pub const AT_ONCE: usize = 256;
pub const OF_ONE: usize = 32;

/// How many there are now: in all (under no name), and by network.
#[derive(Default)]
pub struct Room(Mutex<BTreeMap<String, usize>>);

/// A place taken, until this is dropped.
pub struct Place<'a> { room: &'a Room, of: String }

impl Room {
    pub const fn new() -> Room { Room(Mutex::new(BTreeMap::new())) }
    /// A place for one more, of that network (empty: in all). None: there is none.
    pub fn takes(&self, of: &str) -> Option<Place<'_>> {
        let mut now = lock(&self.0);
        let n = now.get(of).copied().unwrap_or_default();
        if n >= if of.is_empty() { AT_ONCE } else { OF_ONE } { return None }
        now.insert(of.into(), n + 1);
        Some(Place { room: self, of: of.into() })
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut now = lock(&self.room.0);
        let left = now.remove(&self.of).unwrap_or_default().saturating_sub(1);
        if left > 0 { now.insert(self.of.clone(), left); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_network_leaves_room_for_the_others_and_gives_back_what_it_took() {
        let room = Room::new();
        let mut held: Vec<_> = (0..OF_ONE).map(|_| room.takes("203.0.113.9").unwrap()).collect();
        assert!(room.takes("203.0.113.9").is_none() && room.takes("192.0.2.1").is_some() && room.takes("").is_some());
        held.pop();
        held.push(room.takes("203.0.113.9").unwrap());
        assert!(room.takes("203.0.113.9").is_none());
        let all: Vec<_> = (0..AT_ONCE).map(|_| room.takes("").unwrap()).collect();
        assert!(room.takes("").is_none());
        drop((held, all));
        assert!(lock(&room.0).is_empty(), "nothing is kept of whoever is gone");
    }
}
