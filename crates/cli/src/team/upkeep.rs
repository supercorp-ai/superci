//! What a team's server does while nobody looks: its key to the control plane, made once and renewed; who has left the
//! organization or the group they came from; and what is over.
use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::{json, Value};
use superci_core::io::Http;
use superci_core::people::{Person, Role};

use super::kept::{GitHub, Group, Own, Renewal};
use super::ways::{Came, Not};
use superci_core::signin::By;
use super::{lock, now_ms, why, Team, Trouble, DOES_MS, MINUTE};
use crate::aws::Blocking;
use crate::cloudflare::plane_send;
use crate::host::net;
use crate::plane::Plane;
use crate::Result;

/// An hour of upkeep. In a debug build with `SUPERCI_HOUR_MS=N`, N milliseconds: the tests', who wait for one.
pub(super) fn hour() -> u64 {
    #[cfg(debug_assertions)]
    if let Some(ms) = std::env::var("SUPERCI_HOUR_MS").ok().and_then(|v| v.parse().ok()) { return ms }
    60 * MINUTE
}
fn day() -> u64 { 24 * hour() }

impl Team {
    pub(super) fn upkeep(&self) {
        self.its_key(false);
        let now = now_ms();
        // (Read often enough that a page seldom waits for it, and seldom while nobody looks.)
        let looked = lock(&self.boards).values().any(|(_, at)| now < at + 2 * MINUTE);
        if self.knows_people(if looked { 10_000 } else { hour() / 12 }) { self.says_where() }
        // (No answer: asked again ten minutes later.)
        let due = { let s = lock(&self.state); now.saturating_sub(s.looked_ms) >= hour() && now.saturating_sub(s.tried_ms) >= hour() / 6 };
        if due { self.who_left() }
        let mut s = lock(&self.state);
        if s.end(|x| now >= x.until_ms) { self.keeps_state(&mut s) }
    }

    /// Tells the control plane, once, where this dashboard is: whoever's computer joins is sent there.
    pub(super) fn says_where(&self) {
        let known = lock(&self.state).people.as_ref().map(|k| k.access.at.clone());
        if known.is_none() || self.told.swap(true, Ordering::SeqCst) || known.flatten().as_deref() == Some(self.at.as_str()) { return }
        if self.asks("POST", "/people/access", &json!({ "at": self.at }), None).0 == 200 { self.reads_people(); } else { self.told.store(false, Ordering::SeqCst) }
    }

    // ---- Its key

    /// This server's own key to the CI's control plane, made with the workspace's (that of a computer signed in to the
    /// CI's cloud), once, and from then on with itself, half way through its time. It goes along when the CI moves. One
    /// that somebody ended is made again only as the server starts.
    pub(super) fn its_key(&self, starting: bool) {
        let _one = lock(&self.keying);
        let own = lock(&self.setup).key.clone();
        let (plane, folder) = match (self.first.with(|d| d.looks_after()), &own) {
            (Some(its), _) => its,
            // (No cloud's sign-in is left here, and what they knew went with them: it is known by its key.)
            (None, Some(o)) if !self.first.with(|d| d.has_deleted(&o.plane_id)) => {
                let plane = Plane::Given { url: o.at.clone(), plane_id: o.plane_id.clone(), label: o.label.clone() };
                self.first.with(|d| d.looks_after_given(plane.clone()));
                (plane, o.value.clone())
            }
            (None, had) => {
                if had.is_some() { self.has_key(None) }
                (*lock(&self.plane), *lock(&self.trouble)) = (None, None);
                return
            }
        };
        *lock(&self.plane) = Some(plane.clone());
        let (at, now) = (plane.url().trim_end_matches('/').to_string(), now_ms());
        let taken = |o: &Own| plane_send("GET", &at, &o.value, "/me", &Value::Null).0;
        match own {
            Some(o) if o.plane_id == plane.plane_id() && o.at == at => {
                if starting && taken(&o) == 401 { self.takes(self.makes(&plane, &folder, None)); return }
                // (Whatever began with the one before, a move at the longest, is over by then.)
                if let Some(id) = o.before.as_ref().filter(|_| now > o.made_ms + day()) {
                    if plane_send("DELETE", &at, &o.value, &format!("/keys/{id}"), &json!({})).0 < 500 { self.has_key(Some(Own { before: None, ..o })) }
                } else if o.before.is_none() && now > o.made_ms + o.until_ms.saturating_sub(o.made_ms) / 2 {
                    // (One that is not renewed now is still good: tried again later.)
                    if let Ok(new) = self.makes(&plane, &o.value, Some(o.id.clone())) { self.takes(Ok(new)); }
                }
            }
            // The CI moved: its people and their keys went along, and this one with them.
            Some(o) if taken(&o) == 200 => { self.takes(Ok(Own { at, plane_id: plane.plane_id().into(), label: plane.place(), ..o })); }
            // The first there is; or another in the place of the one before, with nobody in it: whoever were Admins are that
            // there before anybody is looked up there.
            was => {
                let made = self.makes(&plane, &folder, None);
                if let Some(o) = made.as_ref().ok().filter(|o| was.is_some_and(|was| was.plane_id != o.plane_id)) { self.takes_admins_along(o) }
                if self.takes(made) { self.reads_people(); }
            }
        }
    }

    /// A key for this server, asked for `with` one that may make it.
    fn makes(&self, plane: &Plane, with: &str, before: Option<String>) -> std::result::Result<Own, Trouble> {
        let at = plane.url().trim_end_matches('/');
        let (status, v) = plane_send("POST", at, with, "/keys", &json!({ "kind": "server", "name": self.host }));
        match (status, v["key"].as_str(), v["id"].as_str(), v["until_ms"].as_u64()) {
            (200, Some(value), Some(id), Some(until_ms)) => Ok(Own { value: value.into(), id: id.into(), made_ms: now_ms(), until_ms, at: at.into(), plane_id: plane.plane_id().into(), label: plane.place(), before }),
            (401, ..) if matches!(plane, Plane::Server { .. }) => Err(Trouble::Quiet(format!("it does not take this dashboard's key (it ended, or was taken away). `{}` there prints a code, and `superci join {at} --code=CODE`, run where this dashboard is, lets it in again", crate::server_plane::CODE))),
            (401, ..) => Err(Trouble::Quiet("it does not take this workspace's key yet. Sign in again where it runs, on its page under Providers".into())),
            (429 | 500.., ..) => Err(Trouble::Quiet(why(&v))),
            // (One that keeps no people takes no such key.)
            _ => Err(Trouble::Old),
        }
    }

    /// Whether there is one now: kept, and asked with from here on.
    fn takes(&self, made: std::result::Result<Own, Trouble>) -> bool {
        match made {
            Ok(o) => { *lock(&self.trouble) = None; self.has_key(Some(o)); true }
            Err(t) => { *lock(&self.trouble) = Some(t); false }
        }
    }

    pub(super) fn has_key(&self, own: Option<Own>) {
        {
            let mut s = lock(&self.setup);
            if s.key.as_ref().map(|k| &k.at) != own.as_ref().map(|k| &k.at) { self.told.store(false, Ordering::SeqCst) }
            s.key = own.clone();
            if let Err(e) = self.keeps_setup(&s) { println!("{e}") }
        }
        let its = own.map(|o| (o.value, o.at));
        self.first.with(|d| d.asks_with(its.clone()));
        let boards: Vec<_> = lock(&self.boards).values().map(|(b, _)| b.clone()).collect();
        for b in boards { b.with(|d| d.asks_with(its.clone())) }
    }

    pub(super) fn takes_admins_along(&self, to: &Own) {
        let Some(was) = lock(&self.state).people.clone() else { return };
        let asks = |method: &str, path: &str, body: &Value| plane_send(method, &to.at, &to.value, path, body);
        let (200, v) = asks("GET", "/people", &Value::Null) else { return };
        if v["people"].as_array().is_none_or(|p| !p.is_empty()) { return }
        asks("POST", "/people/access", &json!({ "at": self.at, "from": was.access.from }));
        for p in was.people.iter().filter(|p| p.role == Some(Role::Admin)) { asks("POST", "/people", &json!({ "id": p.id, "name": p.name, "login": p.login, "picture": p.picture, "role": "admin" })); }
    }

    // ---- Who has left

    /// Asks GitHub, GitLab and Gitea, each hour, who of those that came in from there are still there: whoever left is out, with
    /// their keys. No answer is no reason to take anybody for gone.
    pub(super) fn who_left(&self) {
        let now = now_ms();
        lock(&self.state).tried_ms = now;
        let (setup, known) = (lock(&self.setup).clone(), lock(&self.state).people.clone());
        let Some(known) = known else { return };
        let mut not = vec![];
        if let Some(g) = setup.github.as_ref().filter(|g| g.owner_is_org) {
            let theirs: Vec<Person> = known.people.iter().filter(|p| p.role.is_some() && p.from == Some(g.from())).cloned().collect();
            if !theirs.is_empty() { if let Err(e) = self.who_left_github(&Blocking::new(), g, &theirs) { not.push(e) } }
        }
        for g in Group::all(&setup) { if let Err(e) = self.who_left_the_group(&Blocking::new(), &g, from_there(&known.people, &g), now) { not.push(e) } }
        let since = {
            let mut s = lock(&self.state);
            if not.is_empty() { (s.looked_ms, s.not_said_ms) = (now, None) } else if s.not_said_ms.is_none() { s.not_said_ms = Some(now) }
            self.keeps_state(&mut s);
            s.not_said_ms
        };
        for e in &not { println!("{e}") }
        // (Two hours of no answer are the service's to get over; an App that is not there is not.)
        let theirs_to_do = |e: &str| e.contains("not installed") || since.is_some_and(|at| now > at + 2 * hour());
        *lock(&self.not_said) = not.into_iter().find(|e| theirs_to_do(e)).map(|e| format!("{} Whoever leaves meanwhile stays in here.", e.trim_end()));
    }

    /// Somebody is out: known at once, before everyone is read again (with `reading` held, see `Team::is_told_who`).
    pub(super) fn is_out(&self, id: &str) {
        self.changes(|s| { s.end(|x| x.person == id); s.keeps_only(|other| other != id); if let Some(k) = s.people.as_mut() { k.people.retain(|p| p.id != id || p.role.is_none()) } })
    }

    fn changes(&self, what: impl FnOnce(&mut super::State)) { let mut s = lock(&self.state); what(&mut s); self.keeps_state(&mut s) }

    pub(super) fn who_left_github(&self, http: &dyn Http, g: &GitHub, theirs: &[Person]) -> Result<()> {
        let asks = g.asks(http, now_ms())?;
        let (owners, others) = asks.everyone()?;
        let mut left = vec![];
        // (Everybody who came in from GitHub is a number there.)
        for (p, n) in theirs.iter().filter_map(|p| p.id.rsplit(':').next().and_then(|n| n.parse::<u64>().ok()).map(|n| (p, n))) {
            // (Not among those it listed, a list having its end: asked about by themselves.)
            let owns = if owners.contains(&n) { Some(true) } else if others.contains(&n) { Some(false) } else { match asks.login(n)? { Some(login) => asks.membership(&login)?, None => None } };
            if owns.is_some() { self.is_there(p, owns, &g.from()) } else { left.push(p) }
        }
        // (Given another name meanwhile, it knows nobody by the one before: nobody left it by that. The next round asks by
        // the new one.)
        if !left.is_empty() && g.asks(http, now_ms())?.called() == asks.called() { left.into_iter().for_each(|p| self.is_there(p, None, &g.from())) }
        Ok(())
    }

    /// What GitLab or Gitea says of one of the CI's people, asked with what they left here as they signed in. GitLab takes that
    /// once: what it gives in its place is kept for the next time. None: it takes theirs no more (they ended it there, or an
    /// administrator did): signed out here, they show that they are still there by signing in.
    fn asked_of(&self, http: &dyn Http, g: &Group, p: &Person) -> Result<Option<Came>> {
        let Some(r) = lock(&self.state).renewals.get(&p.id).cloned() else { return Ok(None) };
        let came = g.gives(http, &self.at, By::Renewal(&r.token)).and_then(|(token, renews)| {
            self.changes(|s| s.renewals.extend(renews.map(|token| (p.id.clone(), Renewal { token, asked_ms: now_ms() }))));
            g.whose(http, &token, None)
        });
        match came {
            Ok(c) => { self.changes(|s| { s.unproven.remove(&p.id); }); Ok(Some(c)) }
            Err(Not::Ended) => { self.changes(|s| { s.renewals.remove(&p.id); s.end(|x| x.person == p.id); }); Ok(None) }
            Err(Not::Said(e) | Not::Busy(e)) => Err(format!("{} does not say who is still in {}: {e}", g.called(), g.group())),
        }
    }

    /// Whether any of them is in the group: ten are asked about, the first ones first. None: none of them could be. An error:
    /// it did not say of each, and of nobody that they are.
    pub(super) fn any_in(&self, http: &dyn Http, g: &Group, of: &[Person]) -> Result<Option<bool>> {
        let mut said = Ok(None);
        for p in of.iter().filter(|p| g.has(&p.id) && lock(&self.state).renewals.contains_key(&p.id)).take(10).collect::<Vec<_>>() {
            match self.asked_of(http, g, p) {
                Ok(Some(c)) if c.from.is_some() => return Ok(Some(true)),
                Ok(Some(_)) => said = said.map(|_| Some(false)),
                Ok(None) => {}
                Err(e) => { said = Err(e); if self.is_away(http, g) { break } }
            }
        }
        said
    }

    /// Whether it says nothing of anybody now. (Else it answers, and only says nothing of the one it was asked about: the
    /// others are asked about all the same.)
    fn is_away(&self, http: &dyn Http, g: &Group) -> bool { g.is_known(http, &self.at).is_err() }

    pub(super) fn who_left_the_group(&self, http: &dyn Http, g: &Group, mut theirs: Vec<Person>, now: u64) -> Result<()> {
        let _one = lock(&self.asking_who);
        // (Called something else while this waited: what is said by its old name is of no matter, and the next round asks.)
        if Group::of(&lock(&self.setup), g.with()).as_ref() != Some(g) { return Ok(()) }
        let (mut there, mut left, mut said) = (vec![], vec![], Ok(()));
        let mut asked = BTreeSet::new();
        while let Some(p) = theirs.pop() {
            asked.insert(p.id.clone());
            match self.asked_of(http, g, &p) {
                Ok(Some(c)) if c.from.is_some() => there.push((p, c.owner)),
                Ok(Some(_)) => left.push(p),
                Ok(None) => self.unproven(&p, now),
                Err(e) => { said = Err(e); if self.is_away(http, g) { break } }
            }
            // (Whoever came in while the others were asked about is one of them too: without them, one alone seems to have
            // left where the group has another name.)
            if theirs.is_empty() && there.is_empty() && !left.is_empty() {
                theirs = lock(&self.state).people.as_ref().map(|k| from_there(&k.people, g)).unwrap_or_default();
                theirs.retain(|p| !asked.contains(&p.id));
            }
        }
        // (Given another name meanwhile, whoever was asked about after that seems to have left, beside others who were in it
        // just before. So one of those is asked about once more: in it no more, nobody is out by what was said of the
        // others, and the next round finds nobody in it.)
        if !there.is_empty() && !left.is_empty() {
            let before: Vec<Person> = there.iter().map(|(p, _)| p.clone()).collect();
            if self.any_in(http, g, &before)? != Some(true) { left.clear() }
        }
        if there.is_empty() && !left.is_empty() {
            // (Not of everybody, and of nobody that they are there: asked again before anything is made of it.)
            said?;
            self.nobody_is_in(g, now);
            said = Ok(());
        }
        let nobody = *lock(&self.state).nobody(g);
        match nobody {
            None => {
                for (p, owns) in there { self.is_there(&p, Some(owns), &g.from()) }
                for p in left { self.is_there(&p, None, &g.from()) }
            }
            // (Their group has another name, sooner than that all of them left at once: an Admin has a day to say it. One
            // alone has left, unless there is no other Admin to say it. What is said of whoever is in what is called so now
            // is of no matter meanwhile.)
            Some(at) => if now >= at + day() || (there.is_empty() && left.len() == 1 && self.has_an_admin_but(&left[0].id)) { left.iter().for_each(|p| self.is_there(p, None, &g.from())) },
        }
        said
    }

    fn nobody_is_in(&self, g: &Group, now: u64) {
        if lock(&self.state).nobody(g).is_some() { return }
        println!("{} says that nobody who came in from {} is in it any more: nobody new comes in from there, until an Admin says what it is called now.", g.called(), g.group());
        self.changes(|s| *s.nobody(g) = Some(now));
    }

    /// What an Admin is to know of that, as long as it is so.
    pub(super) fn nobody_said(&self) -> Option<String> {
        let all = Group::all(&lock(&self.setup));
        let mut s = lock(&self.state);
        all.iter().find_map(|g| {
            let until = (*s.nobody(g))? + day();
            let stay = now_ms() < until && s.people.as_ref().is_some_and(|k| !from_there(&k.people, g).is_empty());
            Some(format!("{} says that nobody who came in from {} is in it any more, so nobody new comes in from there. Say what it is called now, even if that is the same, under How people sign in{}", g.called(), g.group(), if stay { ", within a day: after that they are all out." } else { "." }))
        })
    }

    /// What GitLab or Gitea says of somebody who signs in, by what it says of those who came in from the group before them. It knows a
    /// group by its name alone: once it has another, they all look as if they had left, and what is called so from then on
    /// is whoever's took the name. So before someone new comes in from it, and before one of them is out for not being in it,
    /// another of them is asked about. With none of them in it any more, they stay what they were and nobody new comes in,
    /// until an Admin says what the group is called now.
    pub(super) fn of_the_group(&self, g: &Group, mut c: Came) -> Result<Came> {
        if !self.knows_people(DOES_MS) { return Err("The CI does not say who its people are now. Try again in a moment".into()) }
        let is = self.one(&c.id);
        let was = is.clone().filter(|p| p.from.as_deref().is_some_and(|f| f.starts_with(g.begins())));
        let nobody = *lock(&self.state).nobody(g);
        if nobody.is_none() {
            // (As it was: one of them is in it, someone else is not. And whom an Admin added comes from nowhere.)
            if if c.from.is_some() { is.is_some() } else { was.is_none() } { return Ok(c) }
            let mut others = lock(&self.state).people.as_ref().map(|k| from_there(&k.people, g)).unwrap_or_default();
            others.retain(|p| p.id != c.id);
            if others.is_empty() && was.is_none() { return Ok(c) }
            { let s = lock(&self.state); others.sort_by_key(|p| std::cmp::Reverse(s.renewals.get(&p.id).map(|r| r.asked_ms))) }
            let _one = lock(&self.asking_who);
            if Group::of(&lock(&self.setup), g.with()).as_ref() != Some(g) { return Err(format!("How people sign in with {} was changed just now. Try again", g.called())) }
            match self.any_in(&Blocking::new(), g, &others)? {
                Some(true) => return Ok(c),
                None if was.is_none() => {
                    (c.from, c.owner, c.first) = (None, false, Some(format!("Somebody who came in from {} before you signs in first: {} says by them whether it is still the same group.", g.group(), g.called())));
                    return Ok(c)
                }
                _ => self.nobody_is_in(g, now_ms()),
            }
        }
        if c.from.is_some() && is.is_none() {
            let first = if self.has_an_admin_but("") { "an Admin has to say first that it is still your group, under How people sign in." } else { "no Admin is left to say that it is still your group. Start the server again: it prints a link to set it up with." };
            c.first = Some(format!("Nobody new comes in from {} now: {first}", g.group()));
        }
        (c.from, c.owner) = was.map_or((None, false), |p| (p.from, p.owner));
        Ok(c)
    }

    /// The group is called this now, or still: those who came in from it go along, each with their role and their keys, and
    /// are asked about under that name from here on. Somebody who signs in here has to be in it: with one mistyped, all of
    /// them would be out within the hour. `who`: the Admin who says so. (Broken off half way, it is done again by saying it
    /// again; and whoever was left behind goes along the next time they are asked about.)
    pub(super) fn group_is_now(&self, with: &str, group: &str, who: &str) -> Result<()> {
        let _one = lock(&self.asking_who);
        let was = Group::of(&lock(&self.setup), with).ok_or_else(|| format!("People do not sign in with {} here", crate::people::with_name(with)))?;
        let is = was.renamed(group);
        let known = Some(()).filter(|_| self.reads_people()).and_then(|_| lock(&self.state).people.clone()).ok_or("The CI does not say who its people are now. Try again in a moment")?;
        // (Whoever says it first of all. With nobody left who could be asked about, their word is enough, as it was when it
        // was added.)
        let mut asked = known.people.clone();
        asked.sort_by_key(|p| p.id != who);
        if self.any_in(&Blocking::new(), &is, &asked)? == Some(false) { return Err(format!("{} does not say of anybody who signs in here that they are in {group}. Look at how its address has it there", is.called())) }
        // (Somebody gone meanwhile stays gone.)
        let tells = |path: &str, v: Value, by: Option<&str>| match self.asks("POST", path, &v, by) { (200, _) => Ok(()), (404, _) if path == "/people/seen" => Ok(()), (_, v) => Err(why(&v)) };
        let from = is.from();
        if from != was.from() { tells("/people/access", json!({ "from": { (from.as_str()): known.access.level(&was.from()) } }), Some(who))? }
        { let mut s = lock(&self.setup); is.clone().put(&mut s); self.keeps_setup(&s)? }
        self.changes(|s| *s.nobody(&is) = None);
        for p in from_there(&known.people, &is).iter().filter(|p| p.from.as_ref() != Some(&from)) {
            tells("/people/seen", json!({ "id": p.id, "name": p.name, "login": p.login, "picture": p.picture, "from": from, "owner": p.owner, "here": false }), None)?;
        }
        let before: serde_json::Map<String, Value> = known.access.from.keys().filter(|f| f.starts_with(is.begins()) && **f != from).map(|f| (f.clone(), Value::Null)).collect();
        if !before.is_empty() { tells("/people/access", json!({ "from": before }), Some(who))? }
        self.reads_people();
        Ok(())
    }

    /// What was said of somebody: they are still there, and own it or not; or (none) they have left it.
    pub(super) fn is_there(&self, p: &Person, owns: Option<bool>, from: &str) {
        let place = from.split_once(':').map_or(from, |(_, place)| place);
        match owns {
            None => {
                let one = lock(&self.reading);
                let (status, v) = self.asks("DELETE", &format!("/people/{}", p.id), &json!({}), None);
                if status != 200 { println!("{} is no longer in {place}, and is still one of the CI's people: {}", p.name, why(&v)); return }
                self.is_out(&p.id);
                println!("{} is no longer in {place}: they are out, with their keys.", p.name);
                drop(one);
                self.reads_people();
            }
            Some(owns) if owns != p.owner || p.from.as_deref() != Some(from) => {
                let seen = json!({ "id": p.id, "name": p.name, "login": p.login, "picture": p.picture, "from": from, "owner": owns, "here": false });
                // (Or gone meanwhile.)
                if [200, 404].contains(&self.asks("POST", "/people/seen", &seen, None).0) { self.reads_people(); }
            }
            _ => {}
        }
    }

    /// GitLab does not say of somebody any more that they are still there: a day later their keys end. (They stay one of
    /// the CI's people: signing in again shows it.)
    pub(super) fn unproven(&self, p: &Person, now: u64) {
        let mut since = now;
        self.changes(|s| since = *s.unproven.entry(p.id.clone()).or_insert(now));
        if now < since + day() { return }
        let (200, v) = self.asks("GET", "/keys", &Value::Null, None) else { return };
        for k in v["people"].as_array().into_iter().flatten().filter(|k| k["person"] == p.id.as_str()) {
            let Some(id) = k["id"].as_str() else { continue };
            if self.asks("DELETE", &format!("/keys/{id}"), &json!({}), None).0 == 200 { println!("Ended the key {} of {}: {} has not said for a day that they are still there.", k["name"].as_str().unwrap_or_default(), p.name, if p.id.starts_with("gt:") { "Gitea" } else { "GitLab" }) }
        }
    }
}

/// Those who came in from a group there. (There is one at a time; of an earlier name of it, whoever was not told of the new
/// one yet.)
fn from_there(people: &[Person], g: &Group) -> Vec<Person> { people.iter().filter(|p| p.role.is_some() && p.from.as_deref().is_some_and(|f| f.starts_with(g.begins()))).cloned().collect() }

/// Where a picture is asked for: GitHub makes one as small as it is shown.
fn small(picture: &str) -> String {
    if picture.starts_with("https://avatars.githubusercontent.com/") { format!("{picture}{}s=96", if picture.contains('?') { "&" } else { "?" }) } else { picture.to_string() }
}

/// A picture from where it is: an image, and not a large one.
pub(super) fn fetched(picture: &str) -> Option<(String, Vec<u8>)> {
    let agent: net::Agent = net::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(Duration::from_secs(8))).build().into();
    let mut r = agent.get(&crate::aws::stand_in(&small(picture))).header("user-agent", "superci").call().ok().filter(|r| r.status().as_u16() == 200)?;
    let kind = r.headers().get("content-type")?.to_str().ok()?.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    if !["image/png", "image/jpeg", "image/gif", "image/webp"].contains(&kind.as_str()) { return None }
    Some((kind, r.body_mut().with_config().limit(300_000).read_to_vec().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn a_picture_is_asked_for_as_small_as_it_is_shown() {
        for (is, asked) in [("https://avatars.githubusercontent.com/u/11", "https://avatars.githubusercontent.com/u/11?s=96"), ("https://avatars.githubusercontent.com/u/11?v=4", "https://avatars.githubusercontent.com/u/11?v=4&s=96"), ("https://gitlab.acme.dev/a.png", "https://gitlab.acme.dev/a.png")] { assert_eq!(small(is), asked) }
    }

    /// What is no picture, or not whole, or elsewhere, or too large, is none.
    #[test]
    fn a_picture_is_an_image_whole_and_small() {
        let of = |answer: Vec<u8>| {
            let there = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let at = format!("http://{}/a", there.local_addr().unwrap());
            let served = std::thread::spawn(move || { let (mut s, _) = there.accept().unwrap(); let _ = s.read(&mut [0u8; 2048]); let _ = s.write_all(&answer); });
            let got = fetched(&at);
            served.join().unwrap();
            got
        };
        let said = |status: &str, more: &str, body: &[u8]| [format!("HTTP/1.1 {status}\r\n{more}content-length: {}\r\nconnection: close\r\n\r\n", body.len()).as_bytes(), body].concat();
        assert_eq!(of(said("200 OK", "content-type: Image/PNG; charset=binary\r\n", b"png")), Some(("image/png".into(), b"png".to_vec())));
        for no in [said("404 Not Found", "content-type: image/png\r\n", b""), said("302 Found", "location: http://127.0.0.1:1/\r\n", b""), said("200 OK", "", b"png"), said("200 OK", "content-type: \u{17d}\r\n", b"png"), said("200 OK", "content-type: text/html\r\n", b"<p>"), said("200 OK", "content-type: image/svg+xml\r\n", b"<svg>"),
            said("200 OK", "content-type: image/png\r\n", &vec![b'a'; 300_001]), b"HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 9\r\nconnection: close\r\n\r\npng".to_vec(), b"no answer".to_vec()] { assert_eq!(of(no.clone()), None, "{}", String::from_utf8_lossy(&no[..no.len().min(120)])) }
        assert_eq!(fetched("http://127.0.0.1:1/a"), None);
    }
}
