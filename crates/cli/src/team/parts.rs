//! What a team's server does with what its control plane, GitHub or its own disk seldom answers: each part by itself, its
//! control plane a stand-in that says what the test has it say. (What people see of it is in `tests/team.rs`.)
use super::*;
use super::kept::Known;
use super::ways::Came;
use crate::place::Place;
use crate::aws::Blocking;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

const DAY: u64 = 86_400_000;
const AT: &str = "https://ci.acme.dev";

/// Somebody as a control plane says them.
fn person(id: &str, role: Option<&str>, from: Option<&str>) -> Value {
    json!({ "id": id, "name": id, "login": id, "picture": "", "role": role, "from": from, "owner": false, "by_hand": false, "added_ms": 1, "last_ms": 0 })
}
fn of(v: Value) -> Person { serde_json::from_value(v).unwrap() }
fn people(all: &[Value]) -> Value { json!({ "people": all, "access": { "at": null, "from": {} } }) }
fn github() -> Value { json!({ "owner": "acme", "owner_id": 9, "owner_is_org": true, "id": 7, "slug": "sign-in-acme", "client_id": "a", "client_secret": "b", "pem": "" }) }
/// (Nothing listens there: whatever is asked of it is not answered.)
fn gitlab() -> Value { json!({ "host": "127.0.0.1", "group": "acme", "client_id": "a", "client_secret": "b" }) }
fn came(id: &str, login: &str, from: Option<&str>) -> Came { Came { id: id.into(), name: "Ann".into(), login: login.into(), from: from.map(str::to_string), ..Came::default() } }

struct Its { team: Team, root: PathBuf, asked: Arc<Mutex<Vec<String>>> }
impl Its {
    /// Its folder is a file now: nothing can be kept in it.
    fn keeps_nothing(&self) { std::fs::remove_dir_all(&self.root).unwrap(); std::fs::write(&self.root, "").unwrap(); }
    /// What was asked to change since the last look.
    fn changes(&self) -> Vec<String> { std::mem::take(&mut *lock(&self.asked)).into_iter().filter(|a| !a.starts_with("GET ")).collect() }
}
impl Drop for Its { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.root); let _ = std::fs::remove_file(&self.root); } }

/// A server set up as `setup` says, with a key to a control plane that answers as `says` does (what it says nothing of:
/// nothing, well), who knows of the people `known`.
fn server(mut setup: Value, known: Option<Value>, says: impl Fn(&str, &str) -> Option<(u16, Value)> + Send + Sync + 'static) -> Its {
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let notes = asked.clone();
    let at = superci_testkit::front("http://127.0.0.1:1", move |method, target, _, _| {
        lock(&notes).push(format!("{method} {target}"));
        let (status, v) = says(method, target).unwrap_or((200, json!({})));
        (status, v.to_string().into_bytes())
    });
    let now = now_ms();
    if setup["key"].is_null() { setup["key"] = json!({ "value": "superci_server_x", "id": "aaaaaaaaaaaaaaaa", "made_ms": now, "until_ms": now + 90 * DAY, "at": at, "plane_id": "acme1", "label": "AWS" }) }
    if setup["key"] == "none" { setup["key"] = Value::Null }
    if setup["url"].is_null() { setup["url"] = AT.into() }
    let root = std::env::temp_dir().join(format!("superci-team-{}", superci_core::crypto::random_id(12)));
    let store = Store::under(&root, "default");
    store.make().unwrap();
    store.put_beside(SETUP, &setup).unwrap();
    if let Some(mut k) = known { k["at_ms"] = now.into(); store.put_beside(STATE, &json!({ "people": k })).unwrap() }
    let team = Team::new(Dashboard::signed_in(Some(store)), AT.into(), "ci.acme.dev".into(), true).unwrap();
    Its { team, root, asked }
}

/// Those a control plane says when it is asked who its people are.
fn says_them(all: &'static [(&'static str, Option<&'static str>, Option<&'static str>)]) -> impl Fn(&str, &str) -> Option<(u16, Value)> { move |method, target| (method == "GET" && target == "/people").then(|| (200, people(&all.iter().map(|(id, role, from)| person(id, *role, *from)).collect::<Vec<_>>()))) }

#[test]
fn a_server_that_can_keep_nothing_here_says_so_and_changes_nothing_it_would_forget() {
    assert!(Team::new(Dashboard::new(), AT.into(), "ci.acme.dev".into(), true).is_err_and(|e| e.starts_with("SuperCI keeps nothing on this computer")));
    let s = server(json!({ "github": github(), "gitlab": gitlab(), "url": "https://before.dev" }), None, |method, target| match (method, target) {
        ("POST", "/people/seen") => Some((200, json!({ "person": person("gh:1", Some("admin"), None) }))),
        _ => says_them(&[("gh:1", Some("admin"), None)])(method, target) });
    s.keeps_nothing();
    let t = &s.team;
    let not = |r: Result<()>| assert!(r.as_ref().is_err_and(|e| e.starts_with("could not write ")), "{r:?}");
    not(t.adds(|s| s.tailscale = true, "tailscale:acme.dev", false, None));
    assert_eq!(s.changes(), ["POST /people/access"]);
    // (An App GitHub just made is kept first: with nowhere to keep it, the CI is not told of it either.)
    not(t.adds(|_| {}, "github:globex", false, None));
    assert!(s.changes().is_empty());
    not(t.group_is_now("gitlab", "acme/platform", "gh:1"));
    not(t.removes("github", None));
    // Whoever signs in is signed in all the same, until it starts again.
    lock(&t.setup).url = "https://before.dev".into();
    let r = t.lets_in(&Asked::with(&[]), came("gh:1", "ann", None), "github", "/", false);
    assert!(r.status == 303 && lock(&t.setup).url == AT, "{}", r.body_text());
    t.has_key(None);
    assert!(lock(&t.setup).key.is_none());
}

/// Its control plane says nothing of who its people are: nobody is let in, taken out or moved by a guess.
#[test]
fn nothing_is_done_with_people_nobody_says_who_they_are() {
    let s = server(json!({ "github": github(), "gitlab": gitlab(), "tailscale": true }), None, |_, _| Some((500, json!({ "error": "The store did not answer." }))));
    let t = &s.team;
    let not = "The CI does not say who its people are now. Try again in a moment";
    assert_eq!(t.removes("github", None).unwrap_err(), not);
    assert_eq!(t.of_the_group(&Group::of(&lock(&t.setup), "gitlab").unwrap(), came("gl:127.0.0.1:1", "ann", None)).unwrap_err(), not);
    assert_eq!(t.group_is_now("gitlab", "acme", "gh:1").unwrap_err(), not);
    assert_eq!(t.group_is_now("gitea", "acme", "gh:1").unwrap_err(), "People do not sign in with Gitea here");
    assert_eq!(t.person("gitlab", "a b").unwrap_err(), "Say their name on GitLab: ann");
    s.changes();
    t.upkeep();
    t.starts();
    assert!(s.changes().is_empty() && matches!(&*lock(&t.trouble), Some(Trouble::Quiet(w)) if w == "The store did not answer (500)"));
    // Whoever sets it up is not made an Admin by an answer that is none, nor told that they are out.
    for setting_up in [true, false] { assert_eq!(t.lets_in(&Asked::with(&[]), came("gh:1", "ann", None), "github", "/", setting_up).status, 503) }
    assert_eq!(s.changes(), ["POST /people/seen", "POST /people/seen"]);
}

#[test]
fn whoever_is_let_in_first_is_known_before_the_others_are_read() {
    let s = server(json!({ "github": github() }), None, |_, target| Some(match target {
        "/people/seen" => (200, json!({ "person": person("gh:1", Some("viewer"), None) })),
        _ => (500, json!({})) }));
    assert_eq!(s.team.lets_in(&Asked::with(&[]), came("gh:1", "ann", None), "github", "/", false).status, 303);
    assert!(lock(&s.team.state).people.is_none() && lock(&s.team.state).sessions.len() == 1);
    // Somebody the CI does not let in, by whatever they are called there.
    let s = server(json!({ "github": github() }), None, |_, target| (target == "/people/seen").then(|| (403, json!({ "error": "Nobody has added you yet." }))));
    for (login, says) in [("ann", "(ann on GitHub)"), ("", "(Ann on GitHub)")] {
        let r = s.team.lets_in(&Asked::with(&[]), came("gh:1", login, None), "github", "/", false);
        assert!(r.status == 403 && r.body_text().contains(&format!("Nobody has added you yet. {says}")), "{}", r.body_text());
    }
}

/// A link that begins set-up is the one it printed, within its hour.
#[test]
fn only_the_link_it_printed_begins_set_up() {
    let s: &'static Its = Box::leak(Box::new(server(json!({ "key": "none", "github": github() }), None, |_, _| None)));
    let t = &s.team;
    assert_eq!(t.begins_set_up("", "").status, 410);
    // (No control plane yet, though people can sign in: that is set up too.)
    t.starts();
    let link = lock(&t.setting_up).link.clone().unwrap().0;
    assert_eq!(t.begins_set_up("another", "").status, 410);
    lock(&t.setting_up).link.as_mut().unwrap().1 = now_ms() - 1;
    assert_eq!(t.begins_set_up(&link, "").status, 410);
    lock(&t.setting_up).link.as_mut().unwrap().1 = now_ms() + MINUTE;
    assert_eq!(t.begins_set_up(&link, "").status, 303);
    assert_eq!(t.begins_set_up(&link, "").status, 410);
    // It lasts an hour from when it was last used. Left longer, a press says so and what to do, with no button to sign
    // in by, as nobody can yet.
    let held = lock(&t.setting_up).by.clone().unwrap().0;
    let sets = Asked::with(&[("cookie", &format!("{}={held}", t.cookie("-setup")))]);
    lock(&t.setting_up).by.as_mut().unwrap().1 = now_ms() + MINUTE;
    assert!(matches!(t.whoever(&sets, true, 0), Who::SettingUp) && lock(&t.setting_up).by.as_ref().unwrap().1 > now_ms() + 50 * MINUTE);
    lock(&t.setting_up).by.as_mut().unwrap().1 = now_ms() - 1;
    *lock(&t.setup) = Setup::default();
    let at = url::Url::parse("https://ci.acme.dev/setup/github").unwrap();
    let page = t.answered(&sets, true, false, &at, &[], &[]).body_text();
    assert!(page.contains("This dashboard is not set up yet") && page.contains("Nothing has changed.") && page.contains("docker compose restart superci") && !page.contains("/signin") && !page.contains("signed out"), "{page}");
    // A computer that would join meanwhile reads why it cannot.
    let r = t.joins("/join", b"{}", "");
    assert!(r.status == 503 && r.body_text().contains("The dashboard at https://ci.acme.dev is not set up yet"));
    assert!(s.changes().is_empty());
}

#[test]
fn what_a_control_plane_refuses_on_the_way_is_said_and_stops_there() {
    use std::sync::atomic::AtomicUsize;
    let all: &[_] = &[("gh:1", Some("admin"), Some("github:acme")), ("gl:127.0.0.1:2", Some("viewer"), Some("gitlab:127.0.0.1/acme"))];
    let no = || (500, json!({ "error": "Not now." }));
    // The group's new name: refused as it is told, or as the first of its people is, or as the old one is taken out.
    for (refused, asked) in [(1, vec!["/people/access"]), (2, vec!["/people/access", "/people/seen"]), (3, vec!["/people/access", "/people/seen", "/people/access"])] {
        let n = AtomicUsize::new(0);
        let s = server(json!({ "gitlab": gitlab() }), None, move |method, target| if method == "GET" {
            (target == "/people").then(|| (200, json!({ "people": all.iter().map(|(id, role, from)| person(id, *role, *from)).collect::<Vec<_>>(), "access": { "at": AT, "from": { "gitlab:127.0.0.1/acme": { "owner": "admin", "member": "viewer" } } } })))
        } else { (n.fetch_add(1, Ordering::SeqCst) + 1 == refused).then(no) });
        assert_eq!(s.team.group_is_now("gitlab", "acme/platform", "gh:1").unwrap_err(), "Not now");
        assert_eq!(s.changes(), asked.iter().map(|a| format!("POST {a}")).collect::<Vec<_>>());
    }
    // (Somebody gone meanwhile is no reason to stop; an address the control plane does not have is.)
    for (gone, ends) in [("/people/seen", Ok(())), ("/people/access", Err("Not found".to_string()))] {
        let s = server(json!({ "gitlab": gitlab() }), None, move |method, target| if method == "GET" { says_them(&[("gl:127.0.0.1:2", Some("viewer"), Some("gitlab:127.0.0.1/acme"))])(method, target) } else { (target == gone).then(|| (404, json!({ "error": "Not found" }))) });
        assert_eq!(s.team.group_is_now("gitlab", "acme/platform", "gh:1"), ends);
    }
    let s = server(json!({ "github": github() }), None, |_, _| None);
    assert_eq!(s.team.group_is_now("gitlab", "acme", "gh:1").unwrap_err(), "People do not sign in with GitLab here");
}

/// A way to sign in is ended: whoever ends it, being of it themselves, goes last; and each refusal stops it before the way
/// is gone.
#[test]
fn whoever_ends_the_way_they_came_in_by_goes_last() {
    let all = || json!({ "people": [
        { "id": "gh:1", "name": "Ann", "login": "ann", "picture": "", "role": "admin", "from": "github:acme", "owner": true, "by_hand": true, "added_ms": 1, "last_ms": 0 },
        { "id": "gh:2", "name": "Ben", "login": "ben", "picture": "", "role": "viewer", "from": "github:acme", "owner": false, "by_hand": true, "added_ms": 1, "last_ms": 0 },
        { "id": "gh:3", "name": "Cyd", "login": "cyd", "picture": "", "role": null, "from": "github:acme", "owner": false, "by_hand": true, "added_ms": 1, "last_ms": 0 },
        { "id": "gl:127.0.0.1:4", "name": "Eve", "login": "eve", "picture": "", "role": "admin", "from": null, "owner": false, "by_hand": true, "added_ms": 1, "last_ms": 0 }], "access": { "at": AT, "from": {} } });
    let steps = ["DELETE /people/gh:2", "POST /people/access", "DELETE /people/gh:1"];
    for refused in [None, Some(0), Some(1), Some(2)] {
        let s = server(json!({ "github": github(), "gitlab": gitlab() }), None, move |method, target| match method {
            "GET" => (target == "/people").then(|| (200, all())),
            _ => refused.filter(|n| steps[*n] == format!("{method} {target}")).map(|_| (403, json!({ "error": "Only an Admin can do this." }))) });
        let r = s.team.removes("github", Some("gh:1"));
        assert_eq!((r.is_ok(), lock(&s.team.setup).github.is_none()), (refused.is_none(), refused.is_none()), "{r:?}");
        assert_eq!(s.changes(), steps[..refused.map_or(3, |n| n + 1)]);
    }
    // (While it is set up also the only one goes, with nobody in by it and nothing said of it: then there is nothing to tell.)
    let s = server(json!({ "github": github() }), None, says_them(&[]));
    assert_eq!((s.team.removes("github", None), s.changes()), (Ok(()), vec![]));
}

#[test]
fn whoever_left_is_out_only_once_the_ci_says_so() {
    let gl = "gitlab:127.0.0.1/acme";
    let s = server(json!({ "github": github(), "gitlab": gitlab() }), Some(people(&[person("gh:1", None, Some("github:acme")), person("gh:2", Some("viewer"), None), person("gl:127.0.0.1:3", None, Some(gl))])), |method, target| match (method, target) {
        ("GET", "/keys") => Some((200, json!({ "people": [{ "person": "gh:2", "name": "no id" }, { "person": "gh:2", "id": "k1", "name": "bot" }, { "person": "gh:9", "id": "k2", "name": "another's" }] }))),
        ("GET", _) => None,
        _ => Some((500, json!({ "error": "Not now." }))) });
    let t = &s.team;
    // Of those who are kept out nobody is asked: GitHub would not answer here.
    t.who_left();
    assert!(lock(&t.not_said).is_none() && lock(&t.state).looked_ms > 0);
    let ben = of(person("gh:2", Some("viewer"), Some("github:acme")));
    t.is_there(&ben, None, "github:acme");
    t.is_there(&ben, Some(true), "github:acme");
    assert_eq!(s.changes(), ["DELETE /people/gh:2", "POST /people/seen"]);
    assert!(t.one("gh:2").is_some(), "still in, as the CI has them");
    // Their keys, a day after GitLab last said that they are there: each that is theirs, and none that is not ended is said to be.
    let now = now_ms();
    t.unproven(&ben, now);
    assert!(s.changes().is_empty());
    t.unproven(&ben, now + 2 * DAY);
    assert_eq!(s.changes(), ["DELETE /keys/k1"]);
    // (Kept out, somebody stays known as that; and with nobody known there is nobody to forget.)
    t.is_out("gh:1");
    assert!(t.one("gh:1").is_some());
    t.is_out("gh:2");
    assert!(t.one("gh:2").is_none());
    lock(&t.state).people = None;
    t.is_out("gh:1");
    let quiet = server(json!({}), None, |_, _| Some((500, json!({}))));
    quiet.team.unproven(&ben, 0);
    quiet.team.unproven(&ben, 2 * DAY);
    assert_eq!(*lock(&quiet.asked), ["GET /keys"]);
}

/// Somebody who came in from the group and is not in what is called so now, with nobody left who could be asked about it:
/// they stay what they were, and nobody new comes in from there.
#[test]
fn a_group_nobody_can_be_asked_about_lets_nobody_new_in() {
    let s = server(json!({ "gitlab": gitlab() }), None, says_them(&[("gl:127.0.0.1:1", Some("operator"), Some("gitlab:127.0.0.1/acme")), ("gl:127.0.0.1:2", Some("viewer"), Some("gitlab:127.0.0.1/acme"))]));
    let g = Group::GitLab(serde_json::from_value(gitlab()).unwrap());
    let c = s.team.of_the_group(&g, came("gl:127.0.0.1:1", "ann", None)).unwrap();
    assert!(c.from.as_deref() == Some("gitlab:127.0.0.1/acme") && lock(&s.team.state).nobody_ms.is_some());
    // (Said to an Admin for as long as it is so: with a day to say its name, and after that.)
    assert!(s.team.nobody_said().unwrap().ends_with("within a day: after that they are all out."));
    lock(&s.team.state).nobody_ms = Some(now_ms() - 2 * DAY);
    assert!(s.team.nobody_said().unwrap().ends_with("under How people sign in."));
    let c = s.team.of_the_group(&g, came("gl:127.0.0.1:9", "new", Some("gitlab:127.0.0.1/acme"))).unwrap();
    assert!(c.from.is_none() && c.first.unwrap().contains("no Admin is left to say that it is still your group"));
    // GitLab does not answer of whoever could be asked: that is said, and nothing is made of it.
    let s = server(json!({ "gitlab": gitlab() }), None, says_them(&[("gl:127.0.0.1:1", Some("operator"), Some("gitlab:127.0.0.1/acme")), ("gl:127.0.0.1:2", Some("viewer"), Some("gitlab:127.0.0.1/acme"))]));
    lock(&s.team.state).renewals.insert("gl:127.0.0.1:2".into(), serde_json::from_value(json!({ "token": "r1", "asked_ms": 1 })).unwrap());
    // (Read first: whoever is not one of its people is forgotten.)
    assert!(s.team.of_the_group(&g, came("gl:127.0.0.1:1", "ann", None)).is_err() || lock(&s.team.state).renewals.is_empty());
    assert!(s.team.who_left_the_group(&Blocking::new(), &g, vec![], now_ms()).is_ok());
    // (Nor is the group called something else on the word of whoever cannot be asked about now.)
    lock(&s.team.state).renewals.insert("gl:127.0.0.1:2".into(), serde_json::from_value(json!({ "token": "r1", "asked_ms": 1 })).unwrap());
    assert!(s.team.group_is_now("gitlab", "acme/platform", "gl:127.0.0.1:1").is_err_and(|e| e.starts_with("GitLab does not say who is still in acme/platform: ")) && s.changes().is_empty());
    // The only one there ever was, and not in it now.
    let s = server(json!({ "gitlab": gitlab() }), None, says_them(&[("gl:127.0.0.1:1", Some("operator"), Some("gitlab:127.0.0.1/acme"))]));
    let c = s.team.of_the_group(&g, came("gl:127.0.0.1:1", "ann", None)).unwrap();
    assert!(c.from.as_deref() == Some("gitlab:127.0.0.1/acme") && lock(&s.team.state).nobody_ms.is_some());
}

/// GitLab, saying of each renewal's owner (its number is the renewal) which groups they are in; as the first of them is
/// asked about, somebody else signs in.
struct AsOneComesIn<'a> { team: &'a Team, comes: RefCell<Option<Person>>, of: fn(&str) -> Value }
#[async_trait::async_trait(?Send)]
impl superci_core::io::Http for AsOneComesIn<'_> {
    async fn send(&self, r: superci_core::io::Request) -> Result<superci_core::io::Response> {
        let body = String::from_utf8_lossy(&r.body).into_owned();
        if r.url.ends_with("/oauth/token") {
            // (A code nobody was given.)
            let Some(of) = body.split("refresh_token=").nth(1).map(|t| t.split('&').next().unwrap()) else {
                let mut no = superci_core::io::Response::json(&json!({ "error": "invalid_grant" }));
                no.status = 400;
                return Ok(no)
            };
            if of == "away" { return Err("GitLab is away".into()) }
            return Ok(superci_core::io::Response::json(&json!({ "access_token": of, "refresh_token": of })))
        }
        if let Some(p) = self.comes.take() {
            let mut s = lock(&self.team.state);
            s.renewals.insert(p.id.clone(), serde_json::from_value(json!({ "token": "2", "asked_ms": 1 })).unwrap());
            s.people.as_mut().unwrap().people.push(p);
        }
        let who = r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("authorization")).unwrap().1.trim_start_matches("Bearer ").to_string();
        Ok(superci_core::io::Response::json(&json!({ "sub": who, "name": who, "groups": (self.of)(&who) })))
    }
}

/// Somebody comes in from the group while the hourly round asks about the only one it knew of from there. They are asked
/// about too: with neither in it, the group has another name and both stay for the day; with them in it, the other left.
#[test]
fn whoever_comes_in_during_the_hourly_round_is_asked_about_before_one_alone_is_out() {
    const FROM: Option<&str> = Some("gitlab:127.0.0.1/acme");
    let round = |of: fn(&str) -> Value| {
        let s = server(json!({ "gitlab": gitlab() }), Some(people(&[person("gh:9", Some("admin"), None), person("gl:127.0.0.1:1", Some("admin"), FROM)])), |_, _| None);
        lock(&s.team.state).renewals.insert("gl:127.0.0.1:1".into(), serde_json::from_value(json!({ "token": "1", "asked_ms": 1 })).unwrap());
        let g = Group::GitLab(serde_json::from_value(gitlab()).unwrap());
        let http = AsOneComesIn { team: &s.team, comes: RefCell::new(Some(self::of(person("gl:127.0.0.1:2", Some("viewer"), FROM)))), of };
        let one = vec![self::of(person("gl:127.0.0.1:1", Some("admin"), FROM))];
        s.team.who_left_the_group(&http, &g, one, now_ms()).unwrap();
        let out: Vec<String> = s.changes().into_iter().filter(|c| c.starts_with("DELETE ")).collect();
        let renamed = lock(&s.team.state).nobody_ms.is_some();
        (out, renamed)
    };
    assert_eq!(round(|_| json!(["acme-inc"])), (vec![], true));
    assert_eq!(round(|who| if who == "2" { json!(["acme"]) } else { json!([]) }), (vec!["DELETE /people/gl:127.0.0.1:1".to_string()], false));
}

/// GitHub, of an organization whose lists end before Ben, who is asked about apart; `then`: what it answers of the
/// organization's name after that.
struct AsItIsRenamed { then: (u16, &'static str), asked: RefCell<Vec<String>> }
#[async_trait::async_trait(?Send)]
impl superci_core::io::Http for AsItIsRenamed {
    async fn send(&self, r: superci_core::io::Request) -> Result<superci_core::io::Response> {
        let path = r.url.trim_start_matches("https://api.github.com").split('?').next().unwrap().to_string();
        let asked_before = self.asked.borrow().contains(&path);
        self.asked.borrow_mut().push(path.clone());
        let (status, v) = match path.as_str() {
            "/app/installations" => { let (status, called) = if asked_before { self.then } else { (200, "acme") }; (status, json!([{ "id": 5, "account": { "login": called, "id": 9 } }])) }
            "/app/installations/5/access_tokens" => (201, json!({ "token": "t" })),
            "/orgs/acme/members" => (200, if r.url.contains("role=admin") { json!([{ "id": 11 }]) } else { json!([]) }),
            "/user/12" => (200, json!({ "id": 12, "login": "ben" })),
            _ => (404, json!({ "message": "Not Found" })),
        };
        let mut said = superci_core::io::Response::json(&v);
        said.status = status;
        Ok(said)
    }
}

/// An organization's name is another's, or nobody's, from the moment it has a new one: whoever is asked about by it then is
/// in nothing that is called so, and has not left.
#[test]
fn nobody_is_out_of_an_organization_that_was_renamed_as_they_were_asked_about() {
    const FROM: Option<&str> = Some("github:acme");
    let round = |then: (u16, &'static str)| {
        let all = [person("gh:11", Some("admin"), FROM), person("gh:12", Some("viewer"), FROM)];
        let mut g = github();
        g["pem"] = superci_testkit::GitHub::app()["pem"].clone();
        let s = server(json!({ "github": g }), Some(people(&all)), |_, _| None);
        let http = AsItIsRenamed { then, asked: RefCell::default() };
        let github = lock(&s.team.setup).github.clone().unwrap();
        let said = s.team.who_left_github(&http, &github, &all.map(self::of));
        assert!(http.asked.borrow().contains(&"/orgs/acme/memberships/ben".to_string()));
        (said.err(), s.changes().into_iter().filter(|c| c.starts_with("DELETE ")).collect::<Vec<_>>())
    };
    assert_eq!(round((200, "acme")), (None, vec!["DELETE /people/gh:12".to_string()]));
    assert_eq!(round((200, "acme-inc")), (None, vec![]));
    let (said, out) = round((502, ""));
    assert!(out.is_empty() && said.as_ref().is_some_and(|e| e.starts_with("GitHub does not say who is in acme: ")), "{said:?}");
}

/// Of the only one there is nothing can be asked: nothing is made of that. And where one of two is not in it and GitLab
/// does not answer of the other, that is said, and nobody is out.
#[test]
fn what_gitlab_does_not_say_of_everybody_puts_nobody_out() {
    const FROM: Option<&str> = Some("gitlab:127.0.0.1/acme");
    let two = || ["1", "2"].map(|n| person(&format!("gl:127.0.0.1:{n}"), Some("viewer"), FROM));
    let s = server(json!({ "gitlab": gitlab() }), Some(people(&two())), |_, _| None);
    let g = Group::GitLab(serde_json::from_value(gitlab()).unwrap());
    let http = AsOneComesIn { team: &s.team, comes: RefCell::new(None), of: |_| json!([]) };
    let [first, second] = two().map(self::of);
    s.team.who_left_the_group(&http, &g, vec![first.clone()], now_ms()).unwrap();
    for (of, token) in [(&first, "away"), (&second, "2")] { lock(&s.team.state).renewals.insert(of.id.clone(), serde_json::from_value(json!({ "token": token, "asked_ms": 1 })).unwrap()); }
    // (The last is asked about first.)
    let said = s.team.who_left_the_group(&http, &g, vec![first, second], now_ms()).unwrap_err();
    assert_eq!(said, "GitLab does not say who is still in acme: GitLab does not answer just now.");
    assert!(lock(&s.team.state).nobody_ms.is_none() && !s.changes().iter().any(|c| c.starts_with("DELETE ")));
}

/// GitLab says nothing of Cyd, and answers of everybody else: those are asked about all the same. Whoever left is out, and
/// someone new comes in by whoever is there.
#[test]
fn one_of_whom_gitlab_says_nothing_keeps_nobody_else_from_being_asked_about() {
    const FROM: Option<&str> = Some("gitlab:127.0.0.1/acme");
    let three = || ["1", "2", "3"].map(|n| person(&format!("gl:127.0.0.1:{n}"), Some("viewer"), FROM));
    let g = Group::GitLab(serde_json::from_value(gitlab()).unwrap());
    let with = |of: fn(&str) -> Value, does: &dyn Fn(&Team, &AsOneComesIn) -> String| {
        let s = server(json!({ "gitlab": gitlab() }), Some(people(&three())), |_, _| None);
        // (Who was asked about last is asked about first as somebody signs in.)
        for (n, token) in [(1, "1"), (2, "2"), (3, "away")] { lock(&s.team.state).renewals.insert(format!("gl:127.0.0.1:{n}"), serde_json::from_value(json!({ "token": token, "asked_ms": n })).unwrap()); }
        let said = does(&s.team, &AsOneComesIn { team: &s.team, comes: RefCell::new(None), of });
        (said, s.changes().into_iter().filter(|c| c.starts_with("DELETE ")).collect::<Vec<_>>())
    };
    const NOT: &str = "GitLab does not say who is still in acme: GitLab does not answer just now.";
    let round = |t: &Team, http: &AsOneComesIn| t.who_left_the_group(http, &g, three().map(self::of).to_vec(), now_ms()).unwrap_err();
    assert_eq!(with(|who| if who == "1" { json!([]) } else { json!(["acme"]) }, &round), (NOT.into(), vec!["DELETE /people/gl:127.0.0.1:1".to_string()]));
    let any = |t: &Team, http: &AsOneComesIn| { let mut all = three().map(self::of).to_vec(); all.reverse(); format!("{:?}", t.any_in(http, &g, &all)) };
    assert_eq!(with(|who| if who == "1" { json!(["acme"]) } else { json!([]) }, &any).0, "Ok(Some(true))");
    // (Not said of each, and of nobody that they are in it: nothing is made of that.)
    assert_eq!(with(|_| json!([]), &any).0, format!("Err({NOT:?})"));
}

/// The group was given its new name while the hourly round, or somebody signing in, waited for their turn to ask GitLab:
/// what they would ask by its old name is not asked, and nothing is made of it.
#[test]
fn what_was_begun_by_a_groups_old_name_is_let_go_once_it_has_another() {
    let group = |called: &str| { let mut g = gitlab(); g["group"] = called.into(); g };
    let s = server(json!({ "gitlab": group("acme-inc") }), None, says_them(&[("gl:127.0.0.1:1", Some("operator"), Some("gitlab:127.0.0.1/acme-inc")), ("gl:127.0.0.1:2", Some("viewer"), Some("gitlab:127.0.0.1/acme-inc"))]));
    let was = Group::GitLab(serde_json::from_value(group("acme")).unwrap());
    assert_eq!(s.team.of_the_group(&was, came("gl:127.0.0.1:1", "ann", None)).unwrap_err(), "How people sign in with GitLab was changed just now. Try again");
    let known = lock(&s.team.state).people.clone().unwrap().people;
    assert!(known.len() == 2 && s.team.who_left_the_group(&Blocking::new(), &was, known, now_ms()).is_ok());
    let state = lock(&s.team.state);
    assert!(state.nobody_ms.is_none() && state.unproven.is_empty() && s.changes().is_empty());
}

/// Another control plane in the place of the one before: with people in it, it has its own Admins.
#[test]
fn a_control_plane_with_people_in_it_is_given_nobody() {
    let known = |all: &[Value]| Some(people(all));
    let full = server(json!({}), known(&[person("gh:1", Some("admin"), None)]), says_them(&[("gh:9", Some("admin"), None)]));
    let own = lock(&full.team.setup).key.clone().unwrap();
    full.team.takes_admins_along(&own);
    assert!(full.changes().is_empty());
    let empty = server(json!({}), known(&[person("gh:2", Some("viewer"), None)]), says_them(&[]));
    let own = lock(&empty.team.setup).key.clone().unwrap();
    empty.team.takes_admins_along(&own);
    assert_eq!(empty.changes(), ["POST /people/access"]);
    // Not knowing who the people were, or are there, it adds nobody.
    let nobody = server(json!({}), None, says_them(&[]));
    nobody.team.takes_admins_along(&own);
    let quiet = server(json!({}), known(&[person("gh:1", Some("admin"), None)]), |_, _| Some((500, json!({}))));
    let its = lock(&quiet.team.setup).key.clone().unwrap();
    quiet.team.takes_admins_along(&its);
    assert!(nobody.changes().is_empty() && quiet.changes().is_empty() && empty.changes().is_empty());
    // Deleted here, there is no control plane any more, and no key to one.
    empty.team.first.with(|d| d.deletes("acme1"));
    empty.team.its_key(false);
    assert!(lock(&empty.team.setup).key.is_none() && lock(&empty.team.plane).is_none());
    empty.team.says_where();
    assert!(empty.changes().is_empty());
}

#[test]
fn a_picture_comes_from_where_people_sign_in_and_from_nowhere_else() {
    let mut g = github();
    g["host"] = "github.acme.dev".into();
    let s = server(json!({ "github": g, "gitlab": gitlab() }), None, |_, _| None);
    let t = &s.team;
    for (at, may) in [("https://github.acme.dev/a.png", true), ("https://avatars.github.acme.dev/u/1", true), ("https://avatars.githubusercontent.com/u/1", true), ("https://127.0.0.1/a.png", true), ("https://elsewhere.dev/a.png", false),
        ("http://github.acme.dev/a.png", false), ("https://github.acme.dev:8443/a.png", false), ("https://ann@github.acme.dev/a.png", false), ("nowhere", false)] { assert_eq!(t.may_be_fetched(at), may, "{at}") }
    let mut ann = person("gh:1", Some("viewer"), None);
    ann["picture"] = "https://127.0.0.1/a.png".into();
    lock(&t.state).people = Some(Known { people: vec![of(ann)], access: Default::default(), at_ms: now_ms() });
    // One that does not come is a letter, and is not asked for again at once; one that came is shown as it is.
    for _ in 0..2 { let r = t.shows_picture("gh:1"); assert!(r.status == 200 && r.header("content-type") == Some("image/svg+xml")) }
    let again = lock(&t.pictures).get("https://127.0.0.1/a.png").unwrap().0;
    assert!(lock(&t.pictures).len() == 1 && again > now_ms() + 59 * MINUTE && again <= now_ms() + 60 * MINUTE);
    lock(&t.pictures).insert("https://127.0.0.1/a.png".into(), (now_ms() + MINUTE, Some(("image/png".into(), b"png".to_vec()))));
    assert_eq!(t.shows_picture("gh:1").header("content-type"), Some("image/png"));
    // (As many as it keeps are kept: one more is shown, and not kept.)
    *lock(&t.pictures) = (0..2_000).map(|n| (n.to_string(), (now_ms() + MINUTE, None))).collect();
    assert_eq!((t.shows_picture("gh:1").status, lock(&t.pictures).len()), (200, 2_000));
}

#[test]
fn what_an_admin_is_to_know_is_said_to_an_admin() {
    let s = server(json!({ "github": github(), "gitlab": gitlab(), "url": "https://before.dev" }), None, |_, _| None);
    let as_a = |role| asking::by(Some(asking::Person { id: "gh:1".into(), name: "Ann".into(), picture: String::new(), role }), || s.team.notice());
    let said = as_a(Role::Admin);
    for says in ["the App sign-in-acme still sends people to https://before.dev", "On 127.0.0.1, change the application&#39;s redirect URI to https://ci.acme.dev/signin/gitlab/done."] { assert!(said.contains(says), "{said}") }
    assert!(as_a(Role::Operator).is_empty());
    lock(&s.team.setup).url = AT.into();
    assert!(as_a(Role::Admin).is_empty());
}

#[test]
fn somebody_is_looked_up_where_they_would_sign_in() {
    let mut own = github();
    (own["owner_is_org"], own["host"]) = (false.into(), "127.0.0.1".into());
    let s = server(json!({ "github": own, "gitlab": gitlab() }), None, |_, _| None);
    for (with, says) in [("github", "GitHub did not answer: "), ("gitlab", "GitLab did not answer: "), ("gitea", "People do not sign in with Gitea here yet."), ("tailscale", "People do not sign in with Tailscale here yet.")] { assert!(s.team.person(with, "ann").is_err_and(|e| e.starts_with(says)), "{with}") }
    // (With an organization's App, GitHub is asked as that: this one has no key to ask with.)
    let s = server(json!({ "github": github() }), None, |_, _| None);
    assert!(s.team.person("github", "ann").is_err() && s.team.person("gitlab", "ann").is_err());
}

/// Back from GitHub or GitLab, for whom it is not: said. With neither answering, the page waits and asks again. Either way
/// nothing has changed. And what is shown to nobody signed in is nothing.
#[test]
fn what_goes_wrong_on_the_way_back_is_said() {
    let mut own = github();
    own["host"] = "127.0.0.1".into();
    let s = server(json!({ "github": own, "gitlab": gitlab() }), None, says_them(&[("gh:1", Some("admin"), None), ("gh:2", Some("viewer"), None)]));
    let t = &s.team;
    let (ann, ben) = { let mut k = lock(&t.state); (k.sign_in("gh:1", "Ann", "github", "", now_ms()), k.sign_in("gh:2", "Ben", "github", "", now_ms())) };
    let back = |held: &str, what: &str, path: &str| {
        let going = Going { state: "s".into(), what: what.into(), next: "/".into(), until_ms: now_ms() + MINUTE, verifier: Some("v".into()), host: Some("127.0.0.1".into()) };
        let cookies = format!("{}={held}; {}={}", t.cookie(""), t.cookie("-signin"), b64url(serde_json::to_string(&going).unwrap().as_bytes()));
        let r = t.comes_from_there(&Asked::with(&[("cookie", &cookies)]), true, path, &|k| match k { "state" => "s", "code" => "c0de-of-theirs", _ => "" });
        (r.status, r.body_text())
    };
    let app = |held: &str| back(held, "app", ways::GITHUB_MADE);
    for ((status, text), says) in [(app(&ben), "What came back is not what was asked for"), (app(&ann), "People sign in with GitHub already.")] { assert!(status == 400 && text.contains(says), "{says}: {text}") }
    let waits = |(status, text): (u16, String), who: &str| assert!(status == 503 && text.contains("One moment") && text.contains(&format!("{who} does not answer just now.")), "{who}: {status} {text}");
    for (from, who) in [(back(&ann, "github", ways::GITHUB_DONE), "GitHub"), (back(&ben, "install", ways::GITHUB_DONE), "GitHub"), (back(&ann, "gitlab", ways::GITLAB_DONE), "GitLab")] { waits(from, who) }
    lock(&t.setup).github = None;
    waits(app(&ann), "GitHub");
    assert!(lock(&t.setup).github.is_none());
    assert_eq!((s.changes(), t.signed_in()), (vec![], String::new()));
}

/// A CI that does not take who comes in from a tailnet: that is said, and people do not sign in with it.
#[test]
fn a_tailnet_the_ci_does_not_take_is_no_way_in() {
    let mut s = server(json!({}), None, |method, target| (method == "POST" && target == "/people/access").then(|| (403, json!({ "error": "Not today" }))));
    s.team.host = "ci.tail1234.ts.net".into();
    let r = s.team.set_up(&Asked::with(&[("tailscale-user-login", "ann@acme.dev")]), true, false, "/setup/tailscale", None, &|_| "");
    assert!(r.status == 400 && r.body_text().contains("Not today") && !lock(&s.team.setup).tailscale, "{}", r.body_text());
}

/// Signed in by Tailscale, at the address there is now: GitHub's and GitLab's are still told the one before. And a way
/// ends only with an Admin left who has another that is there.
#[test]
fn tailscale_is_one_way_of_several() {
    let s = server(json!({ "github": github(), "tailscale": true, "url": "https://before.dev" }), None, |method, target| match (method, target) {
        ("POST", "/people/seen") => Some((200, json!({ "person": person("ts:ann@acme.dev", Some("admin"), None) }))),
        _ => says_them(&[("ts:ann@acme.dev", Some("admin"), None), ("gl:127.0.0.1:2", Some("admin"), None), ("gh:3", Some("viewer"), None)])(method, target) });
    assert_eq!(s.team.lets_in(&Asked::with(&[]), came("ts:ann@acme.dev", "ann@acme.dev", None), "tailscale", "/", false).status, 303);
    assert_eq!(lock(&s.team.setup).url, "https://before.dev");
    assert!(s.team.removes("tailscale", Some("ts:ann@acme.dev")).is_err_and(|e| e.starts_with("Nobody who signs in another way is an Admin yet")) && lock(&s.team.setup).tailscale);
    let s = server(json!({ "github": github(), "tailscale": true }), None, says_them(&[("ts:ann@acme.dev", Some("admin"), None), ("gh:3", Some("admin"), None)]));
    assert_eq!((s.team.removes("tailscale", Some("gh:3")), lock(&s.team.setup).ways()), (Ok(()), vec!["github"]));
}

/// What Tailscale is said to say counts only where it alone passes on what is asked.
#[test]
fn who_tailscale_says_somebody_is_counts_only_behind_it() {
    let mut s = server(json!({ "tailscale": true }), None, |_, _| None);
    let ann = Asked::with(&[("tailscale-user-login", "ann@acme.dev"), ("tailscale-user-name", "Ann")]);
    assert!(s.team.tailscale(&ann, true).is_err(), "not at a tailnet's address");
    s.team.host = "ci.tail1234.ts.net".into();
    assert!(s.team.tailscale(&ann, true).unwrap().is_some_and(|c| c.id == "ts:ann@acme.dev"));
    assert!(s.team.tailscale(&ann, false).is_err());
    s.team.alone = false;
    assert!(s.team.tailscale(&ann, true).is_err());
    // Nobody who was signed in signs out; and people from nowhere are not let in from there.
    s.team.signs_out(&ann);
    assert_eq!((s.team.lets_come("", false, None), s.changes()), (Ok(()), vec![]));
}

#[test]
fn people_who_come_in_already_are_not_let_in_anew() {
    let s = server(json!({}), None, |method, target| (method == "GET" && target == "/people").then(|| (200, json!({ "people": [], "access": { "at": null, "from": {
        "github:acme": { "owner": "admin", "member": null }, "github:members": { "owner": null, "member": "viewer" }, "github:nobody": { "owner": null, "member": null } } } }))));
    for (from, told) in [("github:acme", 0), ("github:members", 0), ("github:nobody", 1), ("github:new", 1)] { assert_eq!((s.team.lets_come(from, false, None), s.changes().len()), (Ok(()), told), "{from}") }
}

/// An address is this computer's by its name or its number, on either kind of network.
#[test]
fn an_address_on_this_computer_is_known_as_one() {
    for at in ["http://localhost:8977", "http://127.0.0.1", "http://[::1]:8977"] { assert!(on_this_computer(at), "{at}") }
    for at in ["https://ci.acme.dev", "http://10.0.0.7", "http://[2001:db8::1]", "nowhere"] { assert!(!on_this_computer(at), "{at}") }
}

/// Somebody the control plane does not have any more is out already; and one that has people is given nobody.
#[test]
fn what_is_so_already_is_not_done_again() {
    let mut ann = person("gh:1", Some("operator"), Some("github:acme"));
    ann["by_hand"] = true.into();
    let known = people(&[ann, person("gl:gitlab.com:2", Some("admin"), None)]);
    let its = known.clone();
    let s = server(json!({ "github": github(), "gitlab": gitlab() }), Some(known), move |method, target| match (method, target) {
        ("GET", "/people") => Some((200, its.clone())),
        ("DELETE", _) => Some((404, json!({ "error": "Not one of the CI's people" }))),
        _ => None });
    let t = &s.team;
    t.removes("github", Some("gl:gitlab.com:2")).unwrap();
    assert_eq!(s.changes()[0], "DELETE /people/gh:1");
    let to = lock(&t.setup).key.clone().unwrap();
    t.takes_admins_along(&to);
    // (With no keys to their name, nothing ends a day later either.)
    let finn = of(person("gl:gitlab.com:3", Some("viewer"), None));
    for now in [now_ms(), now_ms() + DAY + 1] { t.unproven(&finn, now) }
    assert!(s.changes().is_empty());
}

/// What breaks on the way to one answer is that one's alone.
#[test]
fn an_answer_that_breaks_is_said_to_have() {
    let s = server(json!({ "github": github() }), None, |_, _| None);
    let r = s.team.whole(|| panic!("broke"));
    assert!(r.status == 500 && r.body_text().contains("Something went wrong"), "{}", r.body_text());
    assert_eq!(s.team.whole(|| Response::text(200, "well")).status, 200);
}

/// Whoever comes straight here is counted by where they are; what a proxy passes on is counted by what that says.
#[test]
fn a_connection_is_counted_by_its_network_where_that_is_known() {
    for (peer, is) in [("203.0.113.9", "203.0.113.9"), ("::ffff:203.0.113.9", "203.0.113.9"), ("2001:db8:1:2::3", "2001:db8:1::/48"), ("127.0.0.1", ""), ("10.0.0.2", ""), ("100.64.0.2", ""), ("fd00::2", "")] { assert_eq!(network_at(peer.parse().unwrap()), is, "{peer}") }
    let room = Room::of(AT_ONCE, OF_ONE);
    let held: Vec<_> = (0..OF_ONE).map(|_| takes(&room, "203.0.113.9")).collect();
    assert!(held.iter().all(|h| matches!(h, Some(Some(_)))) && takes(&room, "203.0.113.9").is_none() && matches!(takes(&room, ""), Some(None)));
    // One more straight from there has no place, and one from elsewhere has two.
    assert!(comes(&room, "203.0.113.9").is_none() && comes(&room, "192.0.2.1").is_some_and(|(_, its)| its.is_some()) && comes(&room, "").is_some_and(|(_, its)| its.is_none()));
    let asked = Asked::with(&[("x-forwarded-for", "203.0.113.9")]);
    let passed_on = |from: &str, signed_in: bool| { let mut from = from.to_string(); let taken = passes(&room, &mut from, &asked, signed_in).map(|p| p.is_some()); (taken, from) };
    assert_eq!((passed_on("", false), passed_on("", true)), ((None, "203.0.113.9".into()), (Some(false), "203.0.113.9".into())));
    // (What one who comes straight here says of where they are is not read.)
    assert_eq!(passed_on("192.0.2.1", false), (Some(false), "192.0.2.1".into()));
}

/// A control plane that does not answer is asked again after a while, not with every page; one that answers, whenever what
/// it said is too old.
#[test]
fn one_that_does_not_answer_is_not_asked_with_every_page() {
    for (status, asked) in [(503, 1), (200, 2)] {
        let ann = people(&[person("gh:1", Some("admin"), None)]);
        let its = ann.clone();
        let s = server(json!({ "github": github() }), Some(ann), move |_, _| Some((status, its.clone())));
        let t = &s.team;
        for _ in 0..2 {
            lock(&t.state).people.as_mut().unwrap().at_ms = now_ms() - 10 * MINUTE;
            assert!(t.knows_people(MINUTE), "{status}: ten minutes old, she is still one of them");
        }
        assert_eq!(lock(&s.asked).iter().filter(|a| *a == "GET /people").count(), asked, "{status}");
    }
}

/// What is known of the people is written when it is another, and every ten minutes: not each time somebody was seen.
#[test]
fn who_the_people_are_is_written_when_that_changes() {
    let s = server(json!({ "github": github() }), None, |_, _| None);
    let t = &s.team;
    let file = s.root.join("workspaces/default").join(STATE);
    let written = |k: Known| { let _ = std::fs::remove_file(&file); t.has_people(k); file.exists() };
    let now = now_ms();
    let known = |role: &str, seen: u64, at_ms: u64| { let mut p = person("gh:1", Some(role), None); p["last_ms"] = seen.into(); Known { people: vec![of(p)], access: Default::default(), at_ms } };
    assert!(written(known("viewer", 1, now)));
    assert!(!written(known("viewer", 2, now + 9 * MINUTE)), "she was seen again, and that is all");
    assert!(written(known("admin", 2, now + 9 * MINUTE)));
    let mut elsewhere = known("admin", 2, now + 9 * MINUTE);
    elsewhere.access.at = Some("https://ci.acme.dev".into());
    assert!(written(elsewhere.clone()) && !written(elsewhere.clone()));
    elsewhere.at_ms = now + 11 * MINUTE;
    assert!(written(elsewhere));
}

/// Somebody's pages are kept for half an hour after they last asked for one, and nobody else's looking ends them.
#[test]
fn pages_are_let_go_half_an_hour_after_somebody_was_last_here() {
    let s = server(json!({ "github": github() }), None, |_, _| None);
    let t = &s.team;
    let there = || { let mut all: Vec<String> = lock(&t.boards).keys().cloned().collect(); all.sort(); all };
    let was_here = |id: &str, ago: u64| lock(&t.boards).get_mut(id).unwrap().1 = now_ms() - ago;
    (t.board("gh:1"), t.board("gh:2"));
    was_here("gh:1", 29 * MINUTE);
    t.board("gh:2");
    assert_eq!(there(), ["gh:1", "gh:2"]);
    was_here("gh:1", 31 * MINUTE);
    t.board("gh:2");
    assert_eq!(there(), ["gh:2"]);
}

/// Gitea is not added before the control plane can have its people: it would turn each of them away. What is not known, or not
/// answered, adds nothing either.
#[test]
fn gitea_waits_for_a_control_plane_that_knows_it() {
    let at = superci_testkit::front("http://127.0.0.1:1", |_, _, _, _| (400, json!({ "error": "unauthorized_client", "error_description": "client is not authorized" }).to_string().into_bytes()));
    let gitea = || Group::Gitea(Gitea { url: at.clone(), group: "acme".into(), client_id: "a".into(), client_secret: "b".into() });
    for (status, v, says) in [(200, json!({ "people": [] }), "The control plane is from before people signed in with Gitea. Update it first, on its page, then add Gitea here"),
        (200, json!({ "people": [], "where": ["gh", "gl", "ts"] }), "The control plane is from before people signed in with Gitea. Update it first, on its page, then add Gitea here"), (500, json!({ "error": "The store did not answer." }), "The store did not answer")] {
        let s = server(json!({ "github": github() }), None, move |_, target| (target == "/people").then(|| (status, v.clone())));
        assert_eq!(s.team.adds_a_group(gitea(), None).unwrap_err(), says);
        assert!(s.changes().is_empty() && lock(&s.team.setup).gitea.is_none());
    }
    let s = server(json!({ "github": github() }), None, |_, target| (target == "/people").then(|| (200, json!({ "people": [], "where": ["gh", "gt"] }))));
    assert_eq!(s.team.adds_a_group(gitea(), None), Ok(()));
    assert!(s.changes() == ["POST /people/access"] && lock(&s.team.setup).gitea.is_some());
}
