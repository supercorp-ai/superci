//! What a team's server keeps, beside its workspace's sign-ins: how people sign in to it, with the key its control plane
//! gave it (`team.json`), and who is signed in (`team-state.json`). Secrets are in both: they are the server's alone.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use superci_core::github::App;
use superci_core::people::{Access, Person};

/// How it was set up.
#[derive(Serialize, Deserialize, Clone, Default)]
pub struct Setup {
    /// Where people opened it when somebody last signed in: what GitHub, GitLab and Gitea were told to send them back to.
    #[serde(default)] pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub key: Option<Own>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub github: Option<GitHub>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub gitlab: Option<GitLab>,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub gitea: Option<Gitea>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub tailscale: bool,
}

impl Setup {
    /// What people sign in with, in the order they are offered it.
    pub fn ways(&self) -> Vec<&'static str> {
        [("github", self.github.is_some()), ("gitlab", self.gitlab.is_some()), ("gitea", self.gitea.is_some()), ("tailscale", self.tailscale)].into_iter().filter(|(_, on)| *on).map(|(w, _)| w).collect()
    }
}

/// This server's key to its control plane (`superci_core::people::Kind::Server`), and which one that is: enough to go on
/// with once no cloud's sign-in is left here.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Own {
    pub value: String, pub id: String, pub made_ms: u64, pub until_ms: u64, pub at: String, pub plane_id: String,
    /// Where the control plane runs, in words.
    #[serde(default)] pub label: String,
    /// The key it was made anew from, to be ended once this one is in use everywhere here.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub before: Option<String>,
}

/// The GitHub App people sign in with: the team's own, of one organization (or of one person's account).
#[derive(Serialize, Deserialize, Clone)]
pub struct GitHub {
    /// Its own GitHub's name (none: github.com), whose App it is, and whether that is an organization. Whose it is goes by
    /// the number GitHub has them by: their name may be another's one day, and they go on under a new one.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub host: Option<String>,
    pub owner: String,
    pub owner_id: u64,
    pub owner_is_org: bool,
    pub id: u64,
    pub slug: String,
    pub client_id: String,
    pub client_secret: String,
    pub pem: String,
}

impl GitHub {
    /// The App, as what calls GitHub as it knows it.
    pub fn app(&self) -> App { App { id: self.id, slug: self.slug.clone(), pem: self.pem.clone(), webhook_secret: String::new(), owner: self.owner.clone(), owner_is_org: self.owner_is_org, host: self.host.clone() } }
    /// Where its people come in from, as the control plane keeps it (`superci_core::people::Access`).
    pub fn from(&self) -> String { match &self.host { Some(h) => format!("github:{h}/{}", self.owner), None => format!("github:{}", self.owner) } }
}

/// The application people sign in with on GitLab, made there by hand, and the group whose people come in by themselves.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct GitLab { pub host: String, pub group: String, pub client_id: String, pub client_secret: String }

/// The same on a Gitea of one's own, by its address, and the organization whose people come in by themselves.
#[derive(Serialize, Deserialize, Clone, PartialEq)]
pub struct Gitea { pub url: String, pub group: String, pub client_id: String, pub client_secret: String }

/// Where a group's people come in from by themselves: GitLab or Gitea. Both say a group by its name alone, and say who is in
/// it only of whoever signed in, so that all that follows from that holds of both (`upkeep`).
#[derive(Clone, PartialEq)]
pub enum Group { GitLab(GitLab), Gitea(Gitea) }

impl Group {
    /// The one people sign in with here, by its word; and every one there is.
    pub fn of(s: &Setup, with: &str) -> Option<Group> { match with { "gitlab" => s.gitlab.clone().map(Group::GitLab), "gitea" => s.gitea.clone().map(Group::Gitea), _ => None } }
    pub fn all(s: &Setup) -> Vec<Group> { ["gitlab", "gitea"].iter().filter_map(|w| Group::of(s, w)).collect() }
    pub fn put(self, s: &mut Setup) { match self { Group::GitLab(g) => s.gitlab = Some(g), Group::Gitea(g) => s.gitea = Some(g) } }

    pub fn with(&self) -> &'static str { match self { Group::GitLab(_) => "gitlab", Group::Gitea(_) => "gitea" } }
    pub fn called(&self) -> &'static str { crate::people::with_name(self.with()) }
    pub fn group(&self) -> &str { match self { Group::GitLab(g) => &g.group, Group::Gitea(g) => &g.group } }
    /// The same place, its group called this.
    pub fn renamed(&self, group: &str) -> Group {
        let group = group.to_string();
        match self.clone() { Group::GitLab(g) => Group::GitLab(GitLab { group, ..g }), Group::Gitea(g) => Group::Gitea(Gitea { group, ..g }) }
    }
    /// Where it is, as people read it.
    pub fn place(&self) -> &str { match self { Group::GitLab(g) => &g.host, Group::Gitea(g) => crate::people::place_of(&g.url) } }
    /// Where its people come in from, as the control plane keeps it, and what that begins with for any group there.
    pub fn from(&self) -> String { format!("{}{}/{}", self.begins(), self.place(), self.group()) }
    pub fn begins(&self) -> &'static str { match self { Group::GitLab(_) => "gitlab:", Group::Gitea(_) => "gitea:" } }
    /// Whether somebody signs in there, by who they are.
    pub fn has(&self, id: &str) -> bool { id.starts_with(match self { Group::GitLab(_) => "gl:", Group::Gitea(_) => "gt:" }) }
}

/// What changes while it runs.
#[derive(Serialize, Deserialize, Default)]
pub struct State {
    /// Who is signed in, by the SHA-256 of what their browser holds.
    #[serde(default)] pub sessions: BTreeMap<String, Session>,
    /// The CI's people, as its control plane last said them: gone by while it does not answer.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub people: Option<Known>,
    /// What GitLab or Gitea is asked with whether somebody is still in the group, by who that is. (GitLab takes each once.)
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub renewals: BTreeMap<String, Renewal>,
    /// Whom they no longer say that of, and since when: they show it by signing in again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub unproven: BTreeMap<String, u64>,
    /// Since when nobody who came in from GitLab's group is in it any more: until an Admin says what it is called, nobody new
    /// comes in from there (see `Team::of_the_group`).
    #[serde(default, skip_serializing_if = "Option::is_none")] pub nobody_ms: Option<u64>,
    /// The same of Gitea's organization.
    #[serde(default, skip_serializing_if = "Option::is_none")] pub nobody_at_gitea_ms: Option<u64>,
    /// When GitHub, GitLab and Gitea last said who is still there, and since when they have not (none: they do).
    #[serde(default)] pub looked_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")] pub not_said_ms: Option<u64>,
    /// When they were last asked, and when this was last written.
    #[serde(skip)] pub tried_ms: u64,
    #[serde(skip)] pub written_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Session {
    pub person: String, pub name: String, pub with: String, pub made_ms: u64, pub until_ms: u64,
    /// They were out since: it is good for nothing but to be told so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")] pub out: bool,
    /// What it is on (`browser_of`), and when it was last used, to ten minutes.
    #[serde(default)] pub on: String,
    #[serde(default)] pub seen_ms: u64,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Known { pub people: Vec<Person>, pub access: Access, pub at_ms: u64 }

#[derive(Serialize, Deserialize, Clone)]
pub struct Renewal { pub token: String, pub asked_ms: u64 }

/// How long somebody stays signed in; in how many places at most (the one not used for longest ends for another); and how
/// often it is noted that one is used.
pub const SESSION_MS: u64 = 30 * 86_400_000;
const PLACES: usize = 30;
const SEEN_MS: u64 = 10 * 60_000;

/// What a sign-in is kept under, by what its browser holds; and what a page calls it by, which signs nobody in.
fn kept_as(held: &str) -> String { superci_core::crypto::sha256_hex(held.as_bytes()) }
pub fn id_of(held: &str) -> String { kept_as(held)[..16].to_string() }

/// A browser and what it runs on, as people say it, by what it says of itself.
pub fn browser_of(agent: &str) -> String {
    let first = |all: &[(&str, &'static str)]| all.iter().find(|(part, _)| agent.contains(part)).map(|(_, is)| *is);
    // (Each also says it is those after it.)
    let browser = first(&[("Edg", "Edge"), ("OPR/", "Opera"), ("Firefox/", "Firefox"), ("FxiOS/", "Firefox"), ("Chrome/", "Chrome"), ("CriOS/", "Chrome"), ("Safari/", "Safari")]).unwrap_or("A browser");
    match first(&[("iPhone", "an iPhone"), ("iPad", "an iPad"), ("Android", "Android"), ("Windows", "Windows"), ("CrOS", "a Chromebook"), ("Mac OS X", "a Mac"), ("Linux", "Linux")]) { Some(on) => format!("{browser} on {on}"), None => browser.into() }
}

impl State {
    /// Since when nobody who came in from that group is in it any more (`nobody_ms`).
    pub fn nobody(&mut self, of: &Group) -> &mut Option<u64> { match of { Group::GitLab(_) => &mut self.nobody_ms, Group::Gitea(_) => &mut self.nobody_at_gitea_ms } }

    /// Signs somebody in: what their browser is to hold.
    pub fn sign_in(&mut self, person: &str, name: &str, with: &str, on: &str, now: u64) -> String {
        let held = superci_core::crypto::random_token(32);
        while let Some(oldest) = self.sessions.iter().filter(|(_, s)| s.person == person).min_by_key(|(_, s)| s.seen_ms).map(|(k, _)| k.clone()).filter(|_| self.sessions.values().filter(|s| s.person == person).count() >= PLACES) { self.sessions.remove(&oldest); }
        self.sessions.insert(kept_as(&held), Session { person: person.into(), name: name.into(), with: with.into(), made_ms: now, until_ms: now + SESSION_MS, out: false, on: on.into(), seen_ms: now });
        held
    }
    pub fn who(&self, held: &str, now: u64) -> Option<&Session> { self.sessions.get(&kept_as(held)).filter(|s| now < s.until_ms) }
    pub fn sign_out(&mut self, held: &str) -> Option<Session> { self.sessions.remove(&kept_as(held)) }
    /// Notes that a sign-in is used. Whether that is to be kept.
    pub fn is_used(&mut self, held: &str, now: u64) -> bool {
        self.sessions.get_mut(&kept_as(held)).filter(|s| now.saturating_sub(s.seen_ms) >= SEEN_MS).map(|s| s.seen_ms = now).is_some()
    }
    /// Where somebody is signed in, by what a page calls each, the last used first.
    pub fn places(&self, person: &str, now: u64) -> Vec<(String, Session)> {
        let mut all: Vec<_> = self.sessions.iter().filter(|(_, s)| s.person == person && !s.out && now < s.until_ms).map(|(k, s)| (k[..16].to_string(), s.clone())).collect();
        all.sort_by_key(|(_, s)| std::cmp::Reverse((s.seen_ms, s.made_ms)));
        all
    }
    /// Signs somebody out in one of those places, or (`id` empty) in all but the one called `here`. Whether they were in any.
    pub fn sign_out_at(&mut self, person: &str, id: &str, here: &str) -> bool {
        let had = self.sessions.len();
        self.sessions.retain(|k, s| s.person != person || if id.is_empty() { k[..16] == *here } else { k[..16] != *id });
        self.sessions.len() != had
    }
    /// Whoever is not in any more is out with what they signed in with, also once they are let in again.
    pub fn keeps_only(&mut self, is_in: impl Fn(&str) -> bool) {
        self.renewals.retain(|id, _| is_in(id));
        self.unproven.retain(|id, _| is_in(id));
        for s in self.sessions.values_mut().filter(|s| !is_in(&s.person)) { s.out = true }
    }
    /// Ends the sign-ins this says are over. Whether there were any.
    pub fn end(&mut self, over: impl Fn(&Session) -> bool) -> bool {
        let had = self.sessions.len();
        self.sessions.retain(|_, s| !over(s));
        self.sessions.len() != had
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn someone_is_signed_in_until_their_time_is_over_or_they_sign_out() {
        let mut s = State::default();
        let (ann, ben) = (s.sign_in("gh:1", "Ann", "github", "", 1_000), s.sign_in("gh:2", "Ben", "github", "", 1_000));
        assert_ne!(ann, ben);
        assert_eq!(s.who(&ann, 2_000).map(|s| s.person.as_str()), Some("gh:1"));
        // (What the browser holds is not what is kept.)
        assert!(!serde_json::to_string(&s).unwrap().contains(&ann));
        assert_eq!((s.who(&ann, 1_000 + SESSION_MS), s.who("", 2_000), s.who("x", 2_000)), (None, None, None));
        assert_eq!(s.sign_out(&ann).map(|s| s.name), Some("Ann".to_string()));
        assert!(s.who(&ann, 2_000).is_none() && s.who(&ben, 2_000).is_some());
        assert!(s.end(|s| s.with == "github") && !s.end(|_| true) && s.who(&ben, 2_000).is_none());
    }

    #[test]
    fn somebody_is_out_wherever_they_say_and_nowhere_else() {
        let mut s = State::default();
        let on = |s: &mut State, at: u64, on: &str| s.sign_in("gh:1", "Ann", "github", on, at);
        let (mac, phone, old) = (on(&mut s, 1_000, "mac"), on(&mut s, 2_000, "phone"), on(&mut s, 3_000, "old"));
        let ben = s.sign_in("gh:2", "Ben", "github", "ben's", 1_000);
        let are = |s: &State, now: u64| s.places("gh:1", now).into_iter().map(|(_, x)| x.on).collect::<Vec<_>>();
        assert_eq!(are(&s, 4_000), ["old", "phone", "mac"]);
        // (Used: noted ten minutes after it last was, and first in the list from then on.)
        assert!(!s.is_used(&mac, 1_000 + SEEN_MS - 1) && s.is_used(&mac, 1_000 + SEEN_MS) && !s.is_used(&mac, 1_001 + SEEN_MS) && !s.is_used("x", 1_000 + SEEN_MS));
        assert_eq!(are(&s, 1_000 + SEEN_MS), ["mac", "old", "phone"]);
        // One; not somebody else's, nor one there is not; then all the others.
        assert!(s.sign_out_at("gh:1", &id_of(&old), &id_of(&mac)) && s.who(&old, 4_000).is_none() && s.who(&phone, 4_000).is_some());
        assert!(!s.sign_out_at("gh:1", &id_of(&ben), "") && !s.sign_out_at("gh:1", &id_of(&old), ""));
        assert!(s.sign_out_at("gh:1", "", &id_of(&mac)) && s.who(&phone, 4_000).is_none() && s.who(&mac, 4_000).is_some() && s.who(&ben, 4_000).is_some());
        assert_eq!((are(&s, 1_000 + SESSION_MS - 1).len(), are(&s, 1_000 + SESSION_MS).len()), (1, 0));
        s.keeps_only(|id| id != "gh:1");
        assert!(are(&s, 4_000).is_empty() && s.places("gh:2", 4_000).len() == 1);
        // As many places as anybody has: the one not used for longest ends for another.
        let all: Vec<String> = (0..PLACES as u64 + 1).map(|i| s.sign_in("gh:3", "Cyd", "github", "", 10_000 + i)).collect();
        assert!(s.who(&all[0], 11_000).is_none() && s.who(&all[1], 11_000).is_some() && s.places("gh:3", 11_000).len() == PLACES && s.who(&ben, 11_000).is_some());
    }

    #[test]
    fn a_browser_is_called_as_people_call_it() {
        let mac = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko)";
        for (agent, is) in [
            (format!("{mac} Chrome/143.0.0.0 Safari/537.36"), "Chrome on a Mac"), (format!("{mac} Chrome/143.0.0.0 Safari/537.36 Edg/143.0.0.0"), "Edge on a Mac"), (format!("{mac} Chrome/143.0.0.0 Safari/537.36 OPR/125.0.0.0"), "Opera on a Mac"),
            (format!("{mac} Version/26.1 Safari/605.1.15"), "Safari on a Mac"),
            ("Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:146.0) Gecko/20100101 Firefox/146.0".into(), "Firefox on Windows"),
            ("Mozilla/5.0 (X11; Linux x86_64; rv:146.0) Gecko/20100101 Firefox/146.0".into(), "Firefox on Linux"),
            ("Mozilla/5.0 (X11; CrOS x86_64 14541.0.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36".into(), "Chrome on a Chromebook"),
            ("Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Mobile Safari/537.36".into(), "Chrome on Android"),
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1".into(), "Safari on an iPhone"),
            ("Mozilla/5.0 (iPad; CPU OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) CriOS/143.0.0.0 Mobile/15E148 Safari/604.1".into(), "Chrome on an iPad"),
            ("Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) FxiOS/146.0 Mobile/15E148 Safari/605.1.15".into(), "Firefox on an iPhone"),
            ("curl/8.7.1".into(), "A browser"), (String::new(), "A browser"), ("<script>Safari/".into(), "Safari"),
        ] { assert_eq!(browser_of(&agent), is, "{agent}") }
    }

    #[test]
    fn where_people_come_in_from_is_said_as_the_control_plane_keeps_it() {
        let mut g = GitHub { host: None, owner: "acme".into(), owner_id: 9, owner_is_org: true, id: 1, slug: "acme-sign-in".into(), client_id: "c".into(), client_secret: "s".into(), pem: "p".into() };
        assert_eq!(g.from(), "github:acme");
        g.host = Some("ghe.acme.dev".into());
        assert_eq!((g.from(), Group::GitLab(GitLab { host: "gitlab.com".into(), group: "acme/platform".into(), client_id: String::new(), client_secret: String::new() }).from()), ("github:ghe.acme.dev/acme".into(), "gitlab:gitlab.com/acme/platform".to_string()));
        let gitea = |url: &str| Group::Gitea(Gitea { url: url.into(), group: "acme".into(), client_id: String::new(), client_secret: String::new() });
        assert_eq!((gitea("https://git.acme.dev").from(), gitea("https://acme.dev/git").renamed("acme-inc").from()), ("gitea:git.acme.dev/acme".into(), "gitea:acme.dev/git/acme-inc".to_string()));
        let all = Setup { github: Some(g), tailscale: true, ..Setup::default() };
        assert_eq!(all.ways(), ["github", "tailscale"]);
        // (Kept, and read again.)
        let again: Setup = serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap();
        assert_eq!((again.ways(), again.github.unwrap().from()), (vec!["github", "tailscale"], "github:ghe.acme.dev/acme".into()));
    }
}
