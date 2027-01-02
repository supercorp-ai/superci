//! A team's own server as people use it (`superci server --url=…`): the program itself, set up from the link it prints,
//! signed in to with GitHub, GitLab, Gitea or Tailscale (the test kit stands in for the four), each doing there what their role
//! says; their computers, which join it and work as them; and whoever leaves, out with their keys. The test plays the
//! browsers and the terminals.
mod common;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{words, Team, Visitor};
use serde_json::{json, Value};
use superci_testkit::people::APPLICATION;
use superci_testkit::{serve, Browser, Served};

const AT: &str = "https://ci.acme.dev";
/// The control plane read anew for each page.
const FRESH: (&str, &str) = ("SUPERCI_VIEWS_S", "0");
/// An hour of the server's upkeep over in 0.6 s: what it does each hour, and after a day (14.4 s).
const HOUR: (&str, &str) = ("SUPERCI_HOUR_MS", "600");
const DAY_MS: u64 = 86_400_000;

/// A CI, and a computer signed in to its cloud to serve it from. On GitHub Ann owns its organization, Ben and Dana are in
/// it, Cyd is not; on GitLab Eve owns its group and Finn is in it; on Gitea so are Ivy and Jon of theirs.
fn ci() -> (Served, PathBuf) {
    let served = serve(|_| {});
    served.connect_github();
    let home = common::signed_in(&served);
    lives(&served);
    (served, home)
}
fn lives(served: &Served) {
    for (id, login, name, role) in [(11, "ann", "Ann Smith", Some("admin")), (12, "ben", "Ben Okafor", Some("member")), (13, "cyd", "Cyd Lee", None), (14, "dana", "Dana Ruiz", Some("member"))] { served.github.somebody(id, login, name, role) }
    for (id, login, name, role) in [(31, "ivy", "Ivy Cole", Some("owner")), (32, "jon", "Jon Reed", Some("member"))] { served.gitea.somebody(id, login, name, role) }
    for (id, login, name, role) in [(21, "eve", "Eve Park", Some("owner")), (22, "finn", "Finn Berg", Some("developer"))] { served.gitlab.somebody(id, login, name, role) }
}

/// Asks its control plane with a key.
fn asks(served: &Served, method: &str, path: &str, key: &str, body: Value) -> (u16, Value) { superci::cloudflare::plane_send(method, &served.url, key, path, &body) }
/// Whether it still takes a key.
fn takes(served: &Served, key: &str) -> bool { asks(served, "GET", "/me", key, Value::Null).0 == 200 }
/// Someone as the control plane has them (null: it does not).
fn person(served: &Served, login: &str) -> Value { asks(served, "GET", "/people", &served.key, Value::Null).1["people"].as_array().into_iter().flatten().find(|p| p["login"] == login).cloned().unwrap_or_default() }
/// The keys of the team's server itself, by their ids.
fn its_keys(served: &Served) -> Vec<String> { asks(served, "GET", "/keys", &served.key, Value::Null).1["people"].as_array().into_iter().flatten().filter(|k| k["kind"] == "server").map(|k| k["id"].as_str().unwrap().to_string()).collect() }

/// Whether it comes to hold, within twenty seconds.
fn comes_to(mut holds: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(20);
    loop { if holds() { return true } if Instant::now() > until { return false } std::thread::sleep(Duration::from_millis(40)) }
}

/// Opens the link the server printed, in a browser of its own, and begins to set it up.
fn begins(t: &mut Team) -> Visitor {
    let (v, link) = (Visitor::of(t), t.link());
    assert_eq!(v.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap())]).to(), "/setup");
    v
}

/// Set up with GitHub by Ann, who owns the organization: her browser, signed in as the first Admin.
fn set_up(served: &Served, t: &mut Team) -> Visitor {
    let ann = begins(t);
    let form = ann.post("/setup/github", &[("org", "acme")]);
    assert_eq!(form.status, 200, "{}", form.words());
    let install = ann.get(&served.github.makes(&form.body)).to().to_string();
    assert_eq!(ann.get(&served.github.installs(&install, "ann")).to(), "/");
    ann
}

/// Somebody signed in with GitHub or GitLab, in a browser of theirs.
fn comes(served: &Served, t: &Team, with: &str, login: &str) -> Visitor {
    let v = Visitor::of(t);
    let r = v.signs_in(served, with, login);
    assert_eq!((r.status, r.header("location")), (303, "/"), "{login}: {}", r.words());
    v
}

/// A page of the dashboard's as somebody has it, once it is there: its part, asked for as its own script does.
fn part(v: &Visitor, at: &str) -> String {
    let at = format!("{at}{}fragment=1", if at.contains('?') { '&' } else { '?' });
    for _ in 0..150 {
        let r = v.get(&at);
        assert_eq!(r.status, 200, "{at}: {}", r.words());
        // (A job's log says of itself that it is read: its own script does that. And the changelog tells of these words.)
        if !r.body.contains(r#"<span class="mini-spin"></span>Reading your control plane…"#) && !r.body.contains("data-loading=") { return r.body }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("{at} is still not there after fifteen seconds")
}
/// What its first page says.
fn first(v: &Visitor) -> String { words(&part(v, "/")) }
const ACCESS: &str = "/?p=settings&tab=access";

/// Who a page says is signed in, and as what.
fn who(v: &Visitor) -> (String, String) {
    let r = v.get("/");
    assert_eq!(r.status, 200, "{} {}", r.header("location"), r.words());
    let foot = r.body.split_once(r#"<details class="menu whose">"#).unwrap_or_else(|| panic!("nobody is said to be signed in: {}", r.words())).1;
    let between = |from: &str, to: &str| foot.split_once(from).unwrap().1.split_once(to).unwrap().0.to_string();
    (between("<strong>", "</strong>"), between("<small>", "</small>"))
}
fn is(name: &str, role: &str) -> (String, String) { (name.into(), role.into()) }

/// The key a page or a command shows, this once.
fn key_in(text: &str) -> String {
    let at = ["superci_read_", "superci_run_"].iter().find_map(|k| text.find(k)).unwrap_or_else(|| panic!("no key in: {}", words(text)));
    text[at..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect()
}
/// A key somebody makes on their page.
fn makes_key(v: &Visitor, kind: &str, name: &str) -> String {
    let r = v.post("/people/key", &[("kind", kind), ("name", name), ("days", "30")]);
    assert!(r.status == 200 && r.words().contains("Copy it now: it is not shown again."), "{} {}", r.status, r.words());
    key_in(&r.body)
}

/// A server started anew where the one before it ran, once that is over.
fn again(t: &mut Team, home: &Path, url: &str, envs: &[(&str, &str)]) -> Team { t.child.kill().unwrap(); common::team(home, url, envs) }

#[test]
fn it_is_set_up_from_its_link_and_people_sign_in_with_github_each_with_their_role() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    // Nobody is let in before that, or told anything of the CI.
    let someone = Visitor::of(&t);
    assert_eq!((someone.get("/").to(), someone.get("/?p=jobs&c=1").to()), ("/signin", "/signin?next=%2F%3Fp%3Djobs%26c%3D1"));
    assert!(someone.get("/signin").words().contains("This dashboard is not set up yet") && someone.get("/?p=jobs&fragment=1").status == 403);

    // Its link is looked at as often as one likes (whatever checks links does), and begun with once.
    let link = t.link();
    for _ in 0..2 { let r = someone.get(&link); assert!(r.status == 200 && r.words().contains("Set up SuperCI for your team") && r.words().contains("Start"), "{} {}", r.status, r.words()) }
    // (A name it cannot have is said, and the link is still good.)
    let r = someone.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap()), ("name", "!")]);
    assert!(r.status == 400 && r.words().contains("A name is 2 to 24 letters"), "{} {}", r.status, r.words());
    let ann = begins(&mut t);
    // (This CI is there, with a name of its own: one said now is not its.)
    let named = || asks(&served, "GET", "/status", &served.key, Value::Null).1["name"].clone();
    let had = named();
    assert_eq!((ann.post("/setup/name", &[("name", "Another")]).to(), named()), ("/", had));
    for r in [someone.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap())]), someone.get(&link), someone.post("/setup/open", &[("k", "")])] { assert!(r.status == 410 && r.words().contains("This link is over"), "{} {}", r.status, r.words()) }
    assert!(someone.holds().is_empty() && someone.get("/setup").to() == "/signin?next=%2Fsetup");

    // Its CI is there; what is left is how people sign in, with the organization its jobs come from filled in.
    let steps = ann.get("/setup");
    assert!(steps.words().contains("How does your team sign in?") && steps.words().contains("is running") && steps.body.contains(r#"name="org" value="acme""#), "{}", steps.words());
    // (It goes one way: every page of the dashboard's leads there until somebody is in.)
    assert_eq!((ann.get("/").to(), ann.get("/?p=runs").to(), part(&ann, "/?p=plane")), ("/setup", "/setup", r#"<div data-go="/setup"></div>"#.to_string()));
    let r = ann.post("/setup/github", &[("org", "not one!")]);
    assert!(r.status == 400 && r.words().contains("Say your organization as GitHub's addresses have it: acme"), "{}", r.words());

    // The App GitHub is asked for reads who is in the organization, and nothing else.
    let form = ann.post("/setup/github", &[("org", "@acme")]);
    let manifest = form.body.split_once(r#"name="manifest" value=""#).unwrap().1.split_once('"').unwrap().0.replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&");
    let manifest: Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!((&manifest["default_permissions"], &manifest["callback_urls"], &manifest["public"]), (&json!({ "members": "read" }), &json!([format!("{AT}/signin/github/done")]), &json!(false)));
    // What GitHub sends back is for the browser that went there alone, and good once.
    let made = served.github.makes(&form.body);
    let r = someone.get(&made);
    assert!(r.status == 400 && r.words().contains("This sign-in is over"), "{} {}", r.status, r.words());
    let install = ann.get(&made).to().to_string();
    assert!(install.starts_with("https://github.com/apps/superci-sign-in-acme/installations/new?state="), "{install}");
    // Installed: she comes back signed in, its first Admin, and that is the end of setting it up.
    assert_eq!(ann.get(&served.github.installs(&install, "ann")).to(), "/");
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    assert_eq!((ann.holds().into_keys().collect::<Vec<_>>(), ann.get(&link).status), (vec!["__Host-superci-team".to_string()], 410));
    assert!(ann.get("/setup").words().contains("Members of acme, through the App superci-sign-in-acme"), "{}", ann.get("/setup").words());

    // A member comes in as a Viewer. Whoever is only invited reads what to do first; whoever is not in it, whom to ask.
    let ben = comes(&served, &t, "github", "ben");
    assert_eq!(who(&ben), is("Ben Okafor", "Viewer"));
    served.github.invited("dana");
    for (login, says) in [("dana", "Accept the invitation to acme on GitHub first, then sign in again."), ("cyd", "You are not one of this CI's people yet. Ask an Admin to add you. (cyd on GitHub)")] {
        let v = Visitor::of(&t);
        let r = v.signs_in(&served, "github", login);
        assert!(r.status == 403 && r.words().contains(says) && r.words().contains("Continue with GitHub") && v.holds().is_empty(), "{login}: {} {}", r.status, r.words());
    }
    assert!(person(&served, "cyd").is_null() && person(&served, "dana").is_null());
    // (To the page they came for, and to none of another site's.)
    for (asked, to) in [("%2F%3Fp%3Djobs", "/?p=jobs"), ("https%3A%2F%2Felsewhere.dev", "/"), ("%2F%2Felsewhere.dev", "/")] {
        let v = Visitor::of(&t);
        let there = v.get(&format!("/signin/github?next={asked}")).to().to_string();
        assert_eq!(v.get(&served.github.signs_in(&there, "ben")).to(), to);
    }

    // What he may not do does nothing; made an Operator he may stop a run, from that moment on.
    let stops = |v: &Visitor| v.post("/run/cancel", &[("run", "1"), ("repo", "acme/app")]);
    for (path, says) in [("/people/role", "Only an Admin can do this"), ("/routing", "Only an Admin can do this"), ("/anything", "Only an Admin can do this")] {
        let r = ben.post(path, &[("id", "gh:12"), ("role", "admin")]);
        assert!(r.status == 403 && r.words().contains(says), "{path}: {} {}", r.status, r.words());
    }
    assert!(stops(&ben).words().contains("Only an Operator or an Admin can do this"));
    assert_eq!(ann.post("/people/role", &[("id", "gh:12"), ("role", "operator")]).to(), ACCESS);
    assert_eq!(who(&ben), is("Ben Okafor", "Operator"));
    assert!(!stops(&ben).words().contains("can do this"), "{}", stops(&ben).words());
    // The last Admin stays one.
    let r = ann.post("/people/role", &[("id", "gh:11"), ("role", "viewer")]);
    assert!(r.status == 409 && r.words().contains("They are the last Admin. Make someone else one first."), "{} {}", r.status, r.words());
    // Somebody else changes him each time right before she does; and the control plane's store takes nothing: what is said
    // is that it did not go through, and why, not that nothing has changed.
    let makes_viewer = || ann.post("/people/role", &[("id", "gh:12"), ("role", "viewer")]);
    served.written_meanwhile("person:gh:12", 5, |was| was.map(|w| { let mut p: Value = serde_json::from_str(w).unwrap(); p["added_ms"] = (p["added_ms"].as_u64().unwrap() + 1).into(); p.to_string() }));
    let r = makes_viewer();
    assert!(r.status == 502 && r.words().contains("That did not go through") && r.words().contains("Somebody else changed this at the same moment. Try again"), "{} {}", r.status, r.words());
    served.store_refuses(Some("person:gh:12"));
    let r = makes_viewer();
    assert!(r.status == 502 && r.words().contains("The control plane answered 500. Look at how it is now, and try again."), "{} {}", r.status, r.words());
    served.store_refuses(None);
    assert_eq!(who(&ben), is("Ben Okafor", "Operator"));

    // Kept out, he is out at once, and reads who may let him in.
    let key = makes_key(&ben, "run", "deploy-bot");
    assert!(takes(&served, &key));
    assert_eq!(ann.post("/people/role", &[("id", "gh:12"), ("role", "")]).to(), ACCESS);
    let r = ben.get("/");
    assert!(r.status == 403 && r.words().contains("You are not one of this CI's people any more") && ben.holds().is_empty() && !takes(&served, &key), "{} {}", r.status, r.words());
    let r = ben.signs_in(&served, "github", "ben");
    assert!(r.status == 403 && r.words().contains("An Admin of this CI keeps you out. Ask one to let you in. (ben on GitHub)"), "{}", r.words());

    // A page of hers has somebody in it, and is none of set-up's; and nothing was said of an address without https.
    let page = ann.get("/").body;
    assert!(page.contains("You are signed out.") && page.contains("The dashboard does not answer. Try again in a moment.") && !page.contains(r#"<div class="solo" data-solo>"#));
    assert!(!t.heard().iter().any(|l| l.contains("not https")), "{:?}", t.heard());

    // She signs out: here, and for whoever has a copy of what her browser held.
    let copy = Visitor::of(&t);
    for (k, v) in ann.holds() { copy.hold(&k, &v) }
    assert_eq!(who(&copy), is("Ann Smith", "Admin"));
    assert_eq!((ann.post("/signin/end", &[]).to(), ann.get("/").to()), ("/signin", "/signin"));
    assert_eq!(copy.get("/").to(), "/signin");
    assert!(ann.holds().is_empty());
}

/// Whoever has the link sets it up, and is its Admin whatever they are where they sign in.
#[test]
fn whoever_sets_it_up_is_its_admin_also_as_an_ordinary_member() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let finn = begins(&mut t);
    assert_eq!((finn.post("/setup/gitlab", &GROUP).to(), finn.signs_in(&served, "gitlab", "finn").to()), ("/setup", "/"));
    assert_eq!((who(&finn), person(&served, "finn")["role"].clone()), (is("Finn Berg", "Admin"), json!("admin")));
}

/// Started with no Admin left, it prints a link again. That one is over as soon as an Admin signs in, whoever else does
/// before: nobody sets it up behind their back.
#[test]
fn a_link_for_want_of_an_admin_is_over_once_there_is_one() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    set_up(&served, &mut t);
    let is_now = |id: &str, role: &str| assert_eq!(asks(&served, "POST", "/people", &served.key, json!({ "id": id, "role": role })).0, 200);
    is_now("gh:11", "viewer");
    let mut t = again(&mut t, &home, AT, &[FRESH]);
    let (link, someone) = (t.link(), Visitor::of(&t));
    comes(&served, &t, "github", "ann");
    assert_eq!(someone.get(&link).status, 200, "a Viewer is no Admin");
    is_now("gh:11", "admin");
    comes(&served, &t, "github", "ann");
    assert_eq!((someone.get(&link).status, someone.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap())]).status), (410, 410));
    assert_eq!(someone.get("/setup").to(), "/signin?next=%2Fsetup");
}

#[test]
fn whoever_leaves_the_organization_is_out_within_the_hour_with_their_keys() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    let ann = set_up(&served, &mut t);
    let (ben, dana) = (comes(&served, &t, "github", "ben"), comes(&served, &t, "github", "dana"));
    let key = makes_key(&ben, "read", "deploy-bot");

    // GitHub does not say who is still in it: nobody is out, and after two hours of that an Admin reads it.
    let warned = |says: &str| first(&ann).contains(says);
    served.github.fail("GET", "/orgs/acme/members", 502, "Server Error");
    assert!(comes_to(|| warned("Whoever leaves meanwhile stays in here.")), "{:?}", t.heard());
    assert!(ben.get("/").status == 200 && takes(&served, &key) && !first(&ben).contains("Whoever leaves meanwhile"));
    served.github.fail_none();
    assert!(comes_to(|| !warned("Whoever leaves meanwhile")));
    // Its App taken off the organization is theirs to put back: said at once, with where.
    served.github.set_installed(false, true);
    assert!(comes_to(|| warned("the App superci-sign-in-acme is not installed there. An owner of it installs it again: https://github.com/apps/superci-sign-in-acme/installations/new")), "{:?}", t.heard());
    served.github.set_installed(false, false);
    assert!(comes_to(|| !warned("is not installed there")) && ben.get("/").status == 200);

    // Not among those it lists, and not said to be gone either: he stays, whichever of the two GitHub does not answer.
    for asked in ["/user/12", "/orgs/acme/memberships/ben"] {
        served.github.fail("GET", asked, 502, "Server Error");
        served.github.somebody(12, "ben", "Ben Okafor", None);
        assert!(comes_to(|| warned("Whoever leaves meanwhile stays in here.")), "{asked}: {:?}", t.heard());
        assert!(ben.get("/").status == 200 && takes(&served, &key), "{asked}");
        served.github.somebody(12, "ben", "Ben Okafor", Some("member"));
        served.github.fail_none();
        assert!(comes_to(|| !warned("Whoever leaves meanwhile")), "{asked}");
    }

    // He leaves: signed out, and his key is over.
    served.github.somebody(12, "ben", "Ben Okafor", None);
    t.says("Ben Okafor is no longer in acme: they are out, with their keys.");
    assert!(ben.get("/").to() == "/signin" && !takes(&served, &key) && person(&served, "ben").is_null());
    let r = ben.signs_in(&served, "github", "ben");
    assert!(r.status == 403 && r.words().contains("You are not one of this CI's people yet."), "{}", r.words());

    // She goes by another name there and owns it now: still herself, and an Admin.
    served.github.somebody(14, "dana-r", "Dana Ruiz", Some("admin"));
    assert!(comes_to(|| who(&dana) == is("Dana Ruiz", "Admin")), "{:?}", who(&dana));
    assert_eq!(person(&served, "dana")["id"], "gh:14");
    // (Her role said by hand is hers whatever she is there.)
    assert_eq!(ann.post("/people/role", &[("id", "gh:14"), ("role", "operator")]).to(), ACCESS);
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!((who(&dana), who(&ann)), (is("Dana Ruiz", "Operator"), is("Ann Smith", "Admin")));
    // Her account ended there, she has left too, whatever was said of her here.
    served.github.ends(14);
    t.says("Dana Ruiz is no longer in acme: they are out, with their keys.");
    assert!(dana.get("/").to() == "/signin" && person(&served, "dana-r").is_null());
}

#[test]
fn a_gitlab_groups_people_show_each_hour_that_they_are_still_in_it() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let mut t = common::team(&home, AT, &[FRESH, HOUR, ("SUPERCI_LATER", &later)]);
    let eve = begins(&mut t);
    // An application GitLab does not know, or with another secret, is refused before anything is kept.
    for (host, group, id, secret, says) in [("gitlab.com", "acme", APPLICATION.0, "another", "gitlab.com does not know this application with this secret."), ("not a host", "acme", "a", "b", "Say where your GitLab is"),
        ("gitlab.com", "-acme", "a", "b", "Say your group as GitLab's addresses have it"), ("gitlab.com", "acme", "", "", "are both on its page on GitLab")] {
        let r = eve.post("/setup/gitlab", &[("host", host), ("group", group), ("client_id", id), ("client_secret", secret)]);
        assert!(r.status == 400 && r.words().contains("This did not work") && r.words().contains(says), "{host} {group}: {} {}", r.status, r.words());
    }
    assert_eq!(eve.post("/setup/gitlab", &[("host", "https://gitlab.com/"), ("group", "acme"), ("client_id", APPLICATION.0), ("client_secret", APPLICATION.1)]).to(), "/setup");
    assert_eq!(eve.signs_in(&served, "gitlab", "eve").to(), "/");
    let finn = comes(&served, &t, "gitlab", "finn");
    assert_eq!((who(&eve), who(&finn)), (is("Eve Park", "Admin"), is("Finn Berg", "Viewer")));
    assert!(words(&part(&eve, ACCESS)).contains("acme on GitLab"));

    // Hours go by, each asking GitLab with what the hour before it gave: both are still in. So they are while GitLab does
    // not answer.
    std::thread::sleep(Duration::from_millis(2_000));
    served.gitlab.fail("POST", "/oauth/token", 500);
    std::thread::sleep(Duration::from_millis(1_000));
    served.gitlab.fail_none();
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!((who(&eve), who(&finn)), (is("Eve Park", "Admin"), is("Finn Berg", "Viewer")));

    // The application's access taken away there: signed out here, still one of the CI's people; a day later their keys end.
    let key = makes_key(&finn, "read", "deploy-bot");
    served.gitlab.takes_away("finn");
    assert!(comes_to(|| finn.get("/").header("location") == "/signin"), "{:?}", t.heard());
    assert!(person(&served, "finn")["role"] == "viewer" && takes(&served, &key));
    common::later(&home, 14_400);
    t.says("Ended the key deploy-bot of Finn Berg: GitLab has not said for a day that they are still there.");
    assert!(!takes(&served, &key) && person(&served, "finn")["role"] == "viewer");
    // Signing in shows it again. Out of the group, they are out.
    assert_eq!(finn.signs_in(&served, "gitlab", "finn").to(), "/");
    served.gitlab.somebody(22, "finn", "Finn Berg", None);
    t.says("Finn Berg is no longer in gitlab.com/acme: they are out, with their keys.");
    assert!(finn.get("/").to() == "/signin" && person(&served, "finn").is_null() && who(&eve) == is("Eve Park", "Admin"));
    // (She is in it: it is still their group, and someone new comes in from it.)
    served.gitlab.somebody(23, "gus", "Gus Lane", Some("developer"));
    assert!(!first(&eve).contains("GitLab says that nobody") && who(&comes(&served, &t, "gitlab", "gus")) == is("Gus Lane", "Viewer"));
}

/// GitLab fails at what it is asked of somebody blocked or deleted there. They are signed out here, and their keys end a day
/// later; and the hourly round goes on past them, without a break: whoever left the group is out, and someone new comes in.
#[test]
fn whoever_gitlab_blocks_is_signed_out_here_and_the_others_are_asked_about() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let mut t = common::team(&home, AT, &[FRESH, HOUR, ("SUPERCI_LATER", &later)]);
    let eve = set_up_with_gitlab(&served, &mut t);
    served.gitlab.somebody(20, "dot", "Dot Hale", Some("developer"));
    let (finn, dot) = (comes(&served, &t, "gitlab", "finn"), comes(&served, &t, "gitlab", "dot"));
    let key = makes_key(&finn, "read", "deploy-bot");
    served.gitlab.blocks("finn");
    assert!(comes_to(|| finn.get("/").header("location") == "/signin"), "{:?}", t.heard());
    assert!(person(&served, "finn")["role"] == "viewer" && takes(&served, &key));
    served.gitlab.somebody(20, "dot", "Dot Hale", None);
    t.says("Dot Hale is no longer in gitlab.com/acme: they are out, with their keys.");
    assert_eq!(dot.get("/").to(), "/signin");
    served.gitlab.somebody(23, "gus", "Gus Lane", Some("developer"));
    assert_eq!(who(&comes(&served, &t, "gitlab", "gus")), is("Gus Lane", "Viewer"));
    common::later(&home, 14_400);
    t.says("Ended the key deploy-bot of Finn Berg: GitLab has not said for a day that they are still there.");
    assert!(!takes(&served, &key) && who(&eve) == is("Eve Park", "Admin"));
    let breaks: Vec<String> = t.heard().into_iter().filter(|l| l.contains("does not say who")).collect();
    assert!(breaks.is_empty(), "{breaks:?}");
}

/// The organization `acme` on gitea.com, as an Admin gives it.
const AT_GITEA: [(&str, &str); 4] = [("url", "https://gitea.com"), ("group", "acme"), ("client_id", superci_testkit::people::AT_GITEA.0), ("client_secret", superci_testkit::people::AT_GITEA.1)];

/// People sign in with a Gitea as with GitLab: its organization's come in by themselves, each hour shows that they are still
/// there, and one renamed keeps them.
#[test]
fn a_gitea_organizations_people_sign_in_and_show_each_hour_that_they_are_still_in_it() {
    let (served, home) = ci();
    served.connect_gitea();
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    let ivy = begins(&mut t);
    // The Gitea the CI has is filled in, and what comes back is asked for as Gitea is told it.
    let page = ivy.get("/setup").body;
    assert!(page.contains(r#"name="url" value="https://gitea.com""#) && page.contains("https://ci.acme.dev/signin/gitea/done"), "{}", words(&page));
    for (k, v, says) in [("url", "gitea", "Say where your Gitea is, as https://git.acme.dev"), ("group", "acme/platform", "Say your organization as Gitea's addresses have it: acme"), ("client_id", "", "are both on its page on Gitea"), ("client_secret", "", "are both on its page on Gitea"),
        ("client_id", "another", "gitea.com does not know this application with this secret."), ("client_secret", "another", "gitea.com does not know this application with this secret.")] {
        let sent: Vec<(&str, &str)> = AT_GITEA.iter().map(|(name, is)| (*name, if *name == k { v } else { *is })).collect();
        let r = ivy.post("/setup/gitea", &sent);
        assert!(r.status == 400 && r.words().contains(says), "{k}={v}: {} {}", r.status, r.words());
    }
    assert_eq!((ivy.post("/setup/gitea", &AT_GITEA).to(), ivy.signs_in(&served, "gitea", "ivy").to(), who(&ivy)), ("/setup", "/", is("Ivy Cole", "Admin")));
    let jon = comes(&served, &t, "gitea", "jon");
    assert_eq!((who(&jon), person(&served, "jon")["id"].as_str()), (is("Jon Reed", "Viewer"), Some("gt:gitea.com:32")));
    let access = part(&ivy, ACCESS);
    assert!(words(&access).contains("jon · acme on gitea.com") && access.contains(r#"src="/picture/gt:gitea.com:32""#) && jon.get("/picture/gt:gitea.com:32").status == 200, "{}", words(&access));
    // Somebody outside it is told so; added by name, they come in.
    served.gitea.somebody(33, "kit", "Kit Moss", None);
    let kit = Visitor::of(&t);
    let r = kit.signs_in(&served, "gitea", "kit");
    assert!(r.status == 403 && r.words().contains("You are not one of this CI's people yet."), "{} {}", r.status, r.words());
    assert_eq!(ivy.post("/people/add", &[("with", "gitea"), ("login", "nobody"), ("role", "viewer")]).status, 400);
    assert_eq!(ivy.post("/people/add", &[("with", "gitea"), ("login", "Kit"), ("role", "operator")]).to(), ACCESS);
    assert_eq!((kit.signs_in(&served, "gitea", "kit").to(), who(&kit)), ("/", is("Kit Moss", "Operator")));

    // Hours go by, also some it does not answer in: everybody stays.
    std::thread::sleep(Duration::from_millis(1_500));
    served.gitea.fail("POST", "/login/oauth/access_token", 500);
    std::thread::sleep(Duration::from_millis(1_000));
    served.gitea.fail_none();
    assert_eq!((who(&ivy), who(&jon), who(&kit)), (is("Ivy Cole", "Admin"), is("Jon Reed", "Viewer"), is("Kit Moss", "Operator")));

    // Its organization renamed: said to its Admin, and all go along with what it is called now.
    served.gitea.organization_is_called("acme-inc");
    assert!(comes_to(|| first(&ivy).contains("Gitea says that nobody who came in from acme is in it any more")), "{:?}", t.heard());
    assert!(ivy.get("/setup").words().contains("What the organization is called now") && who(&jon) == is("Jon Reed", "Viewer"));
    for (group, says) in [("acme/x", "Say your organization as Gitea's addresses have it: acme"), ("acme-ink", "Gitea does not say of anybody who signs in here that they are in acme-ink.")] {
        let r = ivy.post("/setup/gitea/group", &[("group", group)]);
        assert!(r.status == 400 && r.words().contains(says), "{} {}", r.status, r.words());
    }
    assert_eq!(ivy.post("/setup/gitea/group", &[("group", "acme-inc")]).to(), "/setup");
    assert_eq!((person(&served, "ivy")["from"].as_str(), person(&served, "jon")["from"].as_str()), (Some("gitea:gitea.com/acme-inc"), Some("gitea:gitea.com/acme-inc")));
    assert!(!first(&ivy).contains("Gitea says that nobody"));

    // Out of it, they are out.
    let key = makes_key(&jon, "read", "deploy-bot");
    served.gitea.somebody(32, "jon", "Jon Reed", None);
    t.says("Jon Reed is no longer in gitea.com/acme-inc: they are out, with their keys.");
    assert!(jon.get("/").to() == "/signin" && !takes(&served, &key) && who(&ivy) == is("Ivy Cole", "Admin"));
}

/// Whom a Gitea's administrator keeps from signing in is signed out here within the hour, as each version says it: a refusal,
/// or a page in place of an answer. GitLab's people beside them are asked about at GitLab.
#[test]
fn whoever_gitea_keeps_from_signing_in_is_signed_out_here() {
    for version in ["1.26.2", "29.0.0"] {
        let (served, home) = ci();
        served.gitea.version(version);
        let later = home.join("later-ms").display().to_string();
        let mut t = common::team(&home, AT, &[FRESH, HOUR, ("SUPERCI_LATER", &later)]);
        let ivy = begins(&mut t);
        assert_eq!((ivy.post("/setup/gitea", &AT_GITEA).to(), ivy.signs_in(&served, "gitea", "ivy").to()), ("/setup", "/"));
        assert_eq!(ivy.post("/setup/gitlab", &GROUP).to(), "/setup");
        let (jon, eve) = (comes(&served, &t, "gitea", "jon"), comes(&served, &t, "gitlab", "eve"));
        let key = makes_key(&jon, "read", "deploy-bot");
        served.gitea.keeps_out("jon");
        assert!(comes_to(|| jon.get("/").header("location") == "/signin") && takes(&served, &key), "{version}: {:?}", t.heard());
        assert_eq!((who(&ivy), who(&eve), person(&served, "jon")["role"].as_str()), (is("Ivy Cole", "Admin"), is("Eve Park", "Admin"), Some("viewer")));
        // The other taken away ends nothing of these.
        assert_eq!(ivy.post("/setup/remove", &[("with", "gitlab")]).to(), "/setup");
        std::thread::sleep(Duration::from_millis(1_300));
        assert!(eve.get("/").to() == "/signin" && who(&ivy) == is("Ivy Cole", "Admin") && person(&served, "eve").is_null());
        // A day later their keys end; they are one of the CI's people still.
        common::later(&home, 14_400);
        t.says("Ended the key deploy-bot of Jon Reed: Gitea has not said for a day that they are still there.");
        assert!(!takes(&served, &key) && person(&served, "jon")["role"] == "viewer" && who(&ivy) == is("Ivy Cole", "Admin"));
    }
}

/// Somebody an Admin takes out, from another computer too, is told so here. Added again, they sign in again: a browser of
/// theirs that was shut all along is as signed out as the one that was told.
#[test]
fn whoever_was_taken_out_signs_in_again_once_they_are_added_again() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_LATER", &later)]);
    let ann = set_up(&served, &mut t);
    let (ben, shut) = (comes(&served, &t, "github", "ben"), comes(&served, &t, "github", "ben"));
    assert_eq!(asks(&served, "DELETE", "/people/gh:12", &served.key, json!({})).0, 200);
    // (Known here a minute later at most, whoever looks.)
    common::later(&home, 61_000);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    let r = ben.get("/");
    assert!(r.status == 403 && r.words().contains("You are not one of this CI's people any more"), "{} {}", r.status, r.words());

    assert_eq!(asks(&served, "POST", "/people", &served.key, json!({ "id": "gh:12", "name": "Ben Okafor", "login": "ben", "role": "operator" })).0, 200);
    common::later(&home, 61_000);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    assert_eq!((ben.get("/").to(), shut.get("/").to()), ("/signin", "/signin"));
    assert_eq!((shut.signs_in(&served, "github", "ben").to(), who(&shut), ben.get("/").to()), ("/", is("Ben Okafor", "Operator"), "/signin"));
}

/// The group `acme` on gitlab.com, as an Admin gives it.
const GROUP: [(&str, &str); 4] = [("host", "gitlab.com"), ("group", "acme"), ("client_id", APPLICATION.0), ("client_secret", APPLICATION.1)];
/// Set up with GitLab by Eve, who owns the group: her browser, signed in as the first Admin.
fn set_up_with_gitlab(served: &Served, t: &mut Team) -> Visitor {
    let eve = begins(t);
    assert_eq!((eve.post("/setup/gitlab", &GROUP).to(), eve.signs_in(served, "gitlab", "eve").to(), who(&eve)), ("/setup", "/", is("Eve Park", "Admin")));
    eve
}
/// Says what the group is called.
fn is_called(v: &Visitor, group: &str) -> common::Answered { v.post("/setup/gitlab/group", &[("group", group)]) }

/// GitLab says a group by its name alone. One renamed looks as if everybody had left it at once: they stay for a day, for an
/// Admin to say its new name, and go along with it.
#[test]
fn a_renamed_gitlab_groups_people_stay_for_a_day_and_go_along_with_its_new_name() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let envs = [FRESH, HOUR, ("SUPERCI_LATER", later.as_str())];
    let mut t = common::team(&home, AT, &envs);
    let eve = set_up_with_gitlab(&served, &mut t);
    let finn = comes(&served, &t, "gitlab", "finn");
    let key = makes_key(&finn, "read", "deploy-bot");
    assert!(eve.get("/setup").words().contains("Renamed?") && is_called(&finn, "acme-inc").status == 403);
    let its = |login: &str| { let p = person(&served, login); (p["from"].as_str().unwrap_or_default().to_string(), p["role"].as_str().unwrap_or_default().to_string()) };
    let from = |group: &str, role: &str| (format!("gitlab:gitlab.com/{group}"), role.to_string());
    // (Somebody still under an earlier name of it, as after a change broken off half way, goes along as they are asked about.)
    let left_behind = json!({ "id": "gl:gitlab.com:22", "name": "Finn Berg", "login": "finn", "from": "gitlab:gitlab.com/acme-old", "owner": false, "here": false });
    assert_eq!(asks(&served, "POST", "/people/seen", &served.key, left_behind).0, 200);
    assert!(comes_to(|| its("finn") == from("acme", "viewer")), "{:?}", its("finn"));

    // The hour after: said to its Admin, and nobody is out.
    served.gitlab.group_is_called("acme-inc");
    let warned = |v: &Visitor, says: &str| first(v).contains(&format!("GitLab says that nobody who came in from {says}"));
    let a_day = "is in it any more, so nobody new comes in from there. Say what it is called now, even if that is the same, under How people sign in, within a day: after that they are all out.";
    assert!(comes_to(|| warned(&eve, &format!("acme {a_day}"))), "{:?}", t.heard());
    assert!(!warned(&finn, "acme") && who(&finn) == is("Finn Berg", "Viewer") && takes(&served, &key));

    // Its new name, once somebody who signs in here is in what is called so; and everybody goes along.
    for (group, says) in [("acme-ink", "GitLab does not say of anybody who signs in here that they are in acme-ink."), ("-acme", "Say your group as GitLab's addresses have it")] {
        let r = is_called(&eve, group);
        assert!(r.status == 400 && r.words().contains(says), "{} {}", r.status, r.words());
    }
    assert_eq!(is_called(&eve, "acme-inc").to(), "/setup");
    assert_eq!((its("eve"), its("finn")), (from("acme-inc", "admin"), from("acme-inc", "viewer")));
    assert!(comes_to(|| !warned(&eve, "acme")) && takes(&served, &key) && who(&finn) == is("Finn Berg", "Viewer"));
    let access = words(&part(&eve, ACCESS));
    assert!(access.contains("acme-inc on GitLab") && !access.contains("acme on GitLab") && !access.contains("acme-old"), "{access}");
    // From then on it is that group people are in, or have left.
    served.gitlab.somebody(23, "gus", "Gus Lane", Some("developer"));
    let gus = comes(&served, &t, "gitlab", "gus");
    served.gitlab.somebody(22, "finn", "Finn Berg", None);
    t.says("Finn Berg is no longer in gitlab.com/acme-inc: they are out, with their keys.");
    assert!(!takes(&served, &key) && who(&gus) == is("Gus Lane", "Viewer"));

    // Renamed again, and nobody says so: a day later they are out, and whoever has its old name does not come in by it.
    served.gitlab.group_is_called("acme-group");
    assert!(comes_to(|| warned(&eve, "acme-inc")), "{:?}", t.heard());
    common::later(&home, 14_400);
    t.says("Gus Lane is no longer in gitlab.com/acme-inc: they are out, with their keys.");
    assert!(comes_to(|| person(&served, "eve").is_null() && eve.get("/").header("location") == "/signin"), "{:?}", t.heard());
    served.gitlab.somebody(66, "mal", "Mal Ory", None);
    served.gitlab.makes_a_group("mal", "acme-inc");
    let r = Visitor::of(&t).signs_in(&served, "gitlab", "mal");
    assert!(r.status == 403 && r.words().contains("Nobody new comes in from acme-inc now: no Admin is left to say that it is still your group. Start the server again: it prints a link to set it up with."), "{} {}", r.status, r.words());
    // Started again, its link lets her in as its first Admin; and she says it.
    let mut t = again(&mut t, &home, AT, &envs);
    let eve = begins(&mut t);
    assert_eq!((eve.signs_in(&served, "gitlab", "eve").to(), who(&eve)), ("/", is("Eve Park", "Admin")));
    assert!(warned(&eve, "acme-inc is in it any more, so nobody new comes in from there. Say what it is called now, even if that is the same, under How people sign in."), "{}", first(&eve));
    assert_eq!(is_called(&eve, "acme-group").to(), "/setup");
    assert_eq!((who(&comes(&served, &t, "gitlab", "gus")), warned(&eve, "acme")), (is("Gus Lane", "Viewer"), false));
}

/// Given another name in the middle of the hourly round: whoever was asked about before that is in it, and whoever is asked
/// about after that seems to have left it. Nobody is out: the round after finds nobody in it, and that is said.
#[test]
fn a_group_renamed_in_the_middle_of_a_round_puts_nobody_out() {
    for with in ["gitlab", "gitea"] {
        let (served, home) = ci();
        let mut t = common::team(&home, AT, &[FRESH, HOUR]);
        served.gitlab.somebody(23, "gus", "Gus Lane", Some("developer"));
        served.gitea.somebody(33, "kim", "Kim Ode", Some("member"));
        let (first_in, more, called) = if with == "gitlab" { ("eve", ["finn", "gus"], "GitLab") } else { ("ivy", ["jon", "kim"], "Gitea") };
        let admin = begins(&mut t);
        assert_eq!(if with == "gitlab" { admin.post("/setup/gitlab", &GROUP) } else { admin.post("/setup/gitea", &AT_GITEA) }.to(), "/setup");
        assert_eq!(admin.signs_in(&served, with, first_in).to(), "/");
        // (Three of them: the only Admin stays whatever is said of them.)
        let others = more.map(|login| comes(&served, &t, with, login));
        let keys: Vec<String> = [&admin].into_iter().chain(&others).map(|v| makes_key(v, "read", "its-bot")).collect();
        if with == "gitlab" { served.gitlab.group_is_called_after(1, "acme-inc") } else { served.gitea.organization_is_called_after(1, "acme-inc") }
        assert!(comes_to(|| first(&admin).contains(&format!("{called} says that nobody who came in from acme is in it any more"))), "{with}: {:?}", t.heard());
        assert!(who(&admin).1 == "Admin" && others.iter().all(|v| who(v).1 == "Viewer") && keys.iter().all(|k| takes(&served, k)), "{with}: {:?}", t.heard());
    }
}

/// Whoever takes a group's old name is in what GitLab calls so, and owns it: they do not come in by that, from the moment the
/// group has another. (No hour goes by here.)
#[test]
fn whoever_takes_a_gitlab_groups_old_name_does_not_come_in_by_it() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let eve = set_up_with_gitlab(&served, &mut t);
    let finn = comes(&served, &t, "gitlab", "finn");
    // While another is still in it, someone new comes in, and someone who left does not any more.
    served.gitlab.somebody(23, "gus", "Gus Lane", Some("developer"));
    let gus = comes(&served, &t, "gitlab", "gus");
    served.gitlab.somebody(22, "finn", "Finn Berg", None);
    let r = finn.signs_in(&served, "gitlab", "finn");
    assert!(r.status == 403 && r.words().contains("You are not one of this CI's people yet.") && person(&served, "finn").is_null(), "{} {}", r.status, r.words());
    assert_eq!(finn.get("/").to(), "/signin");

    served.gitlab.group_is_called("acme-inc");
    served.gitlab.somebody(66, "mal", "Mal Ory", None);
    served.gitlab.makes_a_group("mal", "acme");
    let mal = Visitor::of(&t);
    let refused = |says: &str| { let r = mal.signs_in(&served, "gitlab", "mal"); assert!(r.status == 403 && r.words().contains(says) && person(&served, "mal").is_null(), "{} {}", r.status, r.words()) };
    refused("Nobody new comes in from acme now: an Admin has to say first that it is still your group, under How people sign in.");
    // (Who is in nothing that is called so is told what they always are.)
    served.gitlab.somebody(67, "pat", "Pat Quinn", None);
    let r = Visitor::of(&t).signs_in(&served, "gitlab", "pat");
    assert!(r.status == 403 && r.words().contains("You are not one of this CI's people yet."), "{} {}", r.status, r.words());
    assert!(first(&eve).contains("GitLab says that nobody who came in from acme is in it any more"));
    // Nor with somebody from here made a member of theirs. Who was in stays what they were, whatever is said of what is
    // called so now.
    served.gitlab.makes_a_group("gus", "acme");
    assert_eq!((gus.signs_in(&served, "gitlab", "gus").to(), who(&gus)), ("/", is("Gus Lane", "Viewer")));
    assert_eq!((eve.signs_in(&served, "gitlab", "eve").to(), who(&eve)), ("/", is("Eve Park", "Admin")));
    refused("Nobody new comes in from acme now");
    // Its new name said, it is that group's people who come in: who left it before is not taken along.
    assert_eq!(is_called(&eve, "acme-inc").to(), "/setup");
    assert!(person(&served, "finn").is_null());
    refused("You are not one of this CI's people yet.");
    served.gitlab.somebody(24, "hal", "Hal Voss", Some("developer"));
    assert_eq!(who(&comes(&served, &t, "gitlab", "hal")), is("Hal Voss", "Viewer"));

    // With none of them that GitLab could be asked about, someone new waits for one who can be.
    for login in ["eve", "gus", "hal"] { served.gitlab.takes_away(login) }
    served.gitlab.somebody(25, "ida", "Ida Moor", Some("developer"));
    let ida = Visitor::of(&t);
    let r = ida.signs_in(&served, "gitlab", "ida");
    assert!(r.status == 403 && r.words().contains("Somebody who came in from acme-inc before you signs in first"), "{} {}", r.status, r.words());
    assert_eq!((eve.get("/").to(), eve.signs_in(&served, "gitlab", "eve").to(), ida.signs_in(&served, "gitlab", "ida").to()), ("/signin", "/", "/"));
}

/// One alone who leaves a group is out as anybody is, where another Admin is left. Whether they left it or it changed its
/// name, GitLab does not say: an Admin does, before someone new comes in from it.
#[test]
fn one_alone_who_leaves_a_gitlab_group_is_out_and_an_admin_says_what_it_is_called() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    let ann = set_up(&served, &mut t);
    assert_eq!(ann.post("/setup/gitlab", &GROUP).to(), "/setup");
    let finn = comes(&served, &t, "gitlab", "finn");
    served.gitlab.somebody(22, "finn", "Finn Berg", None);
    t.says("Finn Berg is no longer in gitlab.com/acme: they are out, with their keys.");
    let warned = || first(&ann).contains("GitLab says that nobody who came in from acme is in it any more, so nobody new comes in from there. Say what it is called now, even if that is the same, under How people sign in.");
    assert!(finn.get("/").to() == "/signin" && comes_to(warned), "{}", first(&ann));
    let r = Visitor::of(&t).signs_in(&served, "gitlab", "eve");
    assert!(r.status == 403 && r.words().contains("Nobody new comes in from acme now: an Admin has to say first that it is still your group"), "{} {}", r.status, r.words());
    assert_eq!(is_called(&ann, "acme").to(), "/setup");
    let eve = comes(&served, &t, "gitlab", "eve");
    assert_eq!((who(&eve), warned()), (is("Eve Park", "Admin"), false));

    // Two of them at once is a group with another name: they stay for the day, also with an Admin from elsewhere to say it.
    served.gitlab.somebody(23, "gus", "Gus Lane", Some("developer"));
    let gus = comes(&served, &t, "gitlab", "gus");
    served.gitlab.group_is_called("acme-inc");
    assert!(comes_to(|| first(&ann).contains("GitLab says that nobody who came in from acme is in it any more") && first(&ann).contains("within a day: after that they are all out.")), "{}", first(&ann));
    assert_eq!((who(&eve), who(&gus)), (is("Eve Park", "Admin"), is("Gus Lane", "Viewer")));
    // Its new name said, whoever comes in with GitHub does so as an Admin said for there.
    assert_eq!(ann.post("/people/access", &[("from", "github:acme"), ("owner", "admin"), ("member", "operator")]).to(), ACCESS);
    assert_eq!(is_called(&ann, "acme-inc").to(), "/setup");
    assert_eq!((who(&comes(&served, &t, "github", "ben")), who(&gus)), (is("Ben Okafor", "Operator"), is("Gus Lane", "Viewer")));
}

#[test]
fn a_tailnets_people_are_who_tailscale_says_with_each_request() {
    let (served, home) = ci();
    let mut t = common::team(&home, "https://ci.tail1.ts.net", &[FRESH]);
    let begun = begins(&mut t);
    let from = |login: &str, name: &str| vec![("tailscale-user-login".to_string(), login.to_string()), ("tailscale-user-name".into(), name.into())];
    let device = |login: &str, name: &str| { let mut v = Visitor::of(&t); v.adds = from(login, name); v };
    // Asked from a device that is nobody's (a tagged one): it says nobody, and cannot be what people sign in with.
    let r = begun.post("/setup/tailscale", &[]);
    assert!(r.status == 400 && r.words().contains("Tailscale does not say who you are. Open this page on a device signed in to your tailnet"), "{}", r.words());
    let mut ann = begun;
    ann.adds = from("ann@acme.dev", "=?utf-8?q?Ann_=C5=BDemait=C4=97?=");
    const HERS: &str = "https://lh3.googleusercontent.com/a/ann";
    ann.adds.push(("tailscale-user-profile-pic".into(), HERS.into()));
    assert!(ann.get("/setup").words().contains("It says you are Ann Žemaitė (ann@acme.dev)."), "{}", ann.get("/setup").words());
    assert_eq!((ann.post("/setup/tailscale", &[]).to(), ann.post("/signin/tailscale", &[]).to()), ("/setup", "/"));
    assert_eq!(who(&ann), is("Ann Žemaitė", "Admin"));
    // (Her picture is the one it says, and a page has it from this server; who is added is asked for by their name there.)
    let she = person(&served, "ann@acme.dev");
    let its = format!(r#"src="/picture/{}""#, she["id"].as_str().unwrap());
    let access = part(&ann, ACCESS);
    assert!(she["picture"] == HERS && ann.get("/").body.contains(&its) && access.contains(&its) && access.contains("Their name on Tailscale") && access.contains("Add or remove"), "{she} {}", words(&access));

    // Nobody else of the tailnet is in until an Admin says so: one person, or everyone of the team's domain.
    let ben = device("ben@acme.dev", "Ben Okafor");
    assert!(ben.get("/signin").words().contains("Continue as Ben Okafor ben@acme.dev on Tailscale"), "{}", ben.get("/signin").words());
    let r = ben.post("/signin/tailscale", &[]);
    assert!(r.status == 403 && r.words().contains("Ask an Admin to add you. (ben@acme.dev on Tailscale)"), "{}", r.words());
    let r = ann.post("/people/add", &[("with", "tailscale"), ("login", "ben"), ("role", "operator")]);
    assert!(r.status == 400 && r.words().contains("Not added"), "{} {}", r.status, r.words());
    assert_eq!(ann.post("/people/add", &[("with", "tailscale"), ("login", "Ben@acme.dev"), ("role", "operator")]).to(), ACCESS);
    assert_eq!((ben.post("/signin/tailscale", &[]).to(), who(&ben)), ("/", is("Ben Okafor", "Operator")));
    let (cyd, elsewhere) = (device("cyd@acme.dev", "Cyd"), device("cyd@gmail.com", "Cyd"));
    assert_eq!(cyd.post("/signin/tailscale", &[]).status, 403);
    assert_eq!(ann.post("/people/access", &[("from", "tailscale:acme.dev"), ("owner_too", "1"), ("member", "viewer")]).to(), ACCESS);
    assert_eq!((cyd.post("/signin/tailscale", &[]).to(), who(&cyd), elsewhere.post("/signin/tailscale", &[]).status), ("/", is("Cyd", "Viewer"), 403));

    // Somebody else at her device is somebody else here; so is a device that is nobody's.
    let mut shared = device("cyd@acme.dev", "Cyd");
    for (k, v) in ann.holds() { shared.hold(&k, &v) }
    assert_eq!(shared.get("/").to(), "/signin");
    shared.adds.clear();
    assert_eq!(shared.get("/").to(), "/signin");
    assert!(shared.get("/signin").words().contains("Open this page on a device signed in to your tailnet"), "{}", shared.get("/signin").words());
    // Said twice, it is not known who it is.
    let mut twice = device("ann@acme.dev", "Ann");
    twice.adds.extend(from("ben@acme.dev", "Ben"));
    assert_eq!(twice.post("/signin/tailscale", &[]).status, 403);
}

/// Where Tailscale is not in front of it, nobody is who they say they are in its headers.
#[test]
fn what_says_it_is_tailscale_elsewhere_is_not_believed() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[]);
    let mut ann = begins(&mut t);
    ann.adds = vec![("tailscale-user-login".into(), "ann@acme.dev".into())];
    assert!(ann.get("/setup").words().contains("Tailscale says who somebody is at an address of your tailnet's: https://NAME.TAILNET.ts.net. This server is at https://ci.acme.dev."), "{}", ann.get("/setup").words());
    assert_eq!((ann.post("/setup/tailscale", &[]).status, ann.post("/signin/tailscale", &[]).status), (400, 403));
    assert!(person(&served, "ann@acme.dev").is_null());
}

#[test]
fn nothing_but_its_own_pages_changes_anything() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let ann = set_up(&served, &mut t);
    let ends = |from: &[(&str, &str)]| ann.asks("POST", "/people/key/end", &[&[("content-type", "application/x-www-form-urlencoded")][..], from].concat(), b"id=0123456789abcdef");
    // Another site's page in her browser, or a browser that does not say whose page it is.
    for from in [&[("sec-fetch-site", "cross-site")][..], &[("sec-fetch-site", "same-site")], &[("sec-fetch-site", "none")], &[("sec-fetch-site", ""), ("origin", "https://elsewhere.dev")], &[("sec-fetch-site", "")]] {
        let r = ends(from);
        assert!(r.status == 403 && r.words().contains("This did not come from the dashboard"), "{from:?}: {} {}", r.status, r.words());
    }
    // (Its own page's, also from a browser that says only where that is: it goes on to the control plane, which has no such key.)
    for from in [&[][..], &[("sec-fetch-site", ""), ("origin", AT)]] { let r = ends(from); assert!(r.status == 404 && r.words().contains("No such key of yours"), "{from:?}: {} {}", r.status, r.words()) }

    // By another name it is not this dashboard, but for whatever asks whether it is well.
    for host in ["elsewhere.dev", "ci.acme.dev:8977", ""] {
        let r = ann.asks("GET", "/", &[("host", host)], b"");
        assert!(r.status == 421 && r.words().contains("This dashboard is at https://ci.acme.dev"), "{host}: {} {}", r.status, r.words());
        assert_eq!(ann.asks("GET", "/health", &[("host", host)], b"").json(), json!({ "ok": true }));
    }
    assert_eq!(ann.asks("GET", "/", &[("host", "CI.ACME.dev")], b"").status, 200);
    assert_eq!((ann.asks("DELETE", "/", &[], b"").status, ann.asks("PUT", "/people/key", &[], b"").status), (405, 405));
    let r = ann.asks("POST", "/workflows/check", &[("content-type", "application/x-www-form-urlencoded")], &vec![b'a'; 3 << 20]);
    assert!(r.status == 413 && r.words().contains("Too long to send"), "{} {}", r.status, r.words());
    let r = Visitor::of(&t).asks("HEAD", "/signin", &[], b"");
    assert!(r.status == 200 && r.body.is_empty() && r.header("content-length").parse::<usize>().unwrap() > 1_000);

    // What a browser may do with a page: run what is written in it, and send its forms here and to GitHub.
    for at in ["/", "/setup", "/join", "/?p=runs", "/nowhere"] {
        let r = ann.get(at);
        let csp = r.header("content-security-policy").to_string();
        let nonce = csp.split_once("script-src-elem 'nonce-").unwrap_or_else(|| panic!("{at}: {csp}")).1.split_once('\'').unwrap().0;
        assert!(nonce.len() >= 16 && !r.body.contains("<script>") && (r.body.matches("<script").count() == 0 || r.body.contains(&format!(r#"<script nonce="{nonce}">"#))), "{at}");
        for says in ["default-src 'none'", "form-action 'self' https://github.com;", "frame-ancestors 'none'", "base-uri 'none'", "connect-src 'self'"] { assert!(csp.contains(says), "{at}: {says} in {csp}") }
        for (name, is) in [("x-frame-options", "DENY"), ("x-content-type-options", "nosniff"), ("x-robots-tag", "noindex"), ("referrer-policy", "same-origin"), ("cross-origin-opener-policy", "same-origin"), ("cache-control", "no-store")] { assert_eq!(r.header(name), is, "{at}: {name}") }
        assert_ne!(ann.get(at).header("content-security-policy"), csp, "a nonce is good for one page");
    }
    // What her browser holds is sent here alone, over https, and read by no page.
    let there = Visitor::of(&t);
    let r = there.signs_in(&served, "github", "ann");
    let given: Vec<&String> = r.headers.iter().filter(|(k, v)| k == "set-cookie" && !v.contains("Max-Age=0")).map(|(_, v)| v).collect();
    assert!(given.len() == 1 && given[0].starts_with("__Host-superci-team=") && given[0].ends_with("; Path=/; Max-Age=2592000; HttpOnly; SameSite=Lax; Secure"), "{given:?}");
    // (Known here by its hash alone, in files that are this computer's user's.)
    let kept = home.join("workspaces/default/team-state.json");
    assert!(!std::fs::read_to_string(&kept).unwrap().contains(&there.holds()["__Host-superci-team"]));
    #[cfg(unix)]
    for file in ["team-state.json", "team.json"] { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(kept.with_file_name(file)).unwrap().permissions().mode() & 0o077, 0, "{file}") }

    // Pictures come from here: its people's alone, and a letter where there is none.
    let r = ann.get("/picture/gh:11");
    assert!(r.status == 200 && r.header("content-type") == "image/png" && r.header("cache-control") == "private, max-age=86400", "{} {:?}", r.status, r.headers);
    assert_eq!((ann.get("/picture/gh:99").status, ann.get("/picture/..%2Fteam.json").status, Visitor::of(&t).get("/picture/gh:11").status), (404, 404, 403));
}

#[test]
fn what_has_its_time_is_over_after_it_and_its_own_key_is_renewed_before() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    // (A day of upkeep is 57.6 s here: long enough to see what waits for one.)
    let envs = [FRESH, ("SUPERCI_HOUR_MS", "2400"), ("SUPERCI_LATER", later.as_str())];
    let hour = 3_600_000;
    let mut t = common::team(&home, AT, &envs);
    // Its link: an hour. Whoever opened it: an hour more.
    let link = t.link();
    assert_eq!(Visitor::of(&t).get(&link).status, 200);
    common::later(&home, hour - 60_000);
    assert_eq!(Visitor::of(&t).get(&link).status, 200);
    common::later(&home, 61_000);
    assert_eq!(Visitor::of(&t).get(&link).status, 410);
    let mut t = again(&mut t, &home, AT, &envs);
    let v = begins(&mut t);
    assert_eq!(v.get("/setup").status, 200);
    common::later(&home, hour + 1_000);
    assert_eq!(v.get("/setup").to(), "/signin?next=%2Fsetup");
    let mut t = again(&mut t, &home, AT, &envs);
    let ann = set_up(&served, &mut t);
    // Ten minutes to sign in there and come back.
    let ben = Visitor::of(&t);
    let goes = ben.get("/signin/github");
    assert!(goes.header("set-cookie").contains("Max-Age=600;"), "{}", goes.header("set-cookie"));
    let there = goes.to().to_string();
    let back = served.github.signs_in(&there, "ben");
    common::later(&home, 11 * 60_000);
    let r = ben.get(&back);
    assert!(r.status == 400 && r.words().contains("It took longer than ten minutes, or was begun in another browser."), "{}", r.words());

    // Thirty days signed in.
    common::later(&home, 29 * DAY_MS);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    let first = its_keys(&served);
    assert_eq!(first.len(), 1);
    common::later(&home, 2 * DAY_MS);
    assert_eq!(ann.get("/").to(), "/signin");
    // Its own key lasts ninety: from the half of that on it has another, made with the first, which ends a day later.
    common::later(&home, 15 * DAY_MS);
    assert!(comes_to(|| its_keys(&served).len() == 2), "{:?}", t.heard());
    // (There a moment before the server has written down when it was made: the day counts from that.)
    let second = its_keys(&served).into_iter().find(|id| !first.contains(id)).unwrap();
    assert!(comes_to(|| std::fs::read_to_string(home.join("workspaces/default/team.json")).is_ok_and(|kept| kept.contains(&second))), "{:?}", t.heard());
    common::later(&home, 60_000);
    assert!(comes_to(|| its_keys(&served).len() == 1) && its_keys(&served) != first, "{:?}", t.heard());
    assert_eq!((ann.signs_in(&served, "github", "ann").to(), who(&ann)), ("/", is("Ann Smith", "Admin")));
}

#[test]
fn a_server_started_again_goes_on_where_it_was() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let mut ann = set_up(&served, &mut t);
    let key = its_keys(&served);
    assert_eq!(key.len(), 1);
    // Whoever was signed in is, with no link printed and the key it had. (It ends well when it is asked to.)
    assert_eq!(t.child.stops(), Some(0));
    let mut t = again(&mut t, &home, AT, &[FRESH, ("SUPERCI_KEY_WAIT_S", "1")]);
    ann.at(&t);
    assert_eq!((who(&ann), its_keys(&served)), (is("Ann Smith", "Admin"), key.clone()));
    assert!(!t.heard().iter().any(|l| l.contains("/setup") || l.contains("still sends people to")), "{:?}", t.heard());

    // Its key ended by an Admin: nobody new comes in, she reads why, and started again it has another.
    assert_eq!(asks(&served, "DELETE", &format!("/keys/{}", key[0]), &served.key, Value::Null).0, 200);
    let r = Visitor::of(&t).signs_in(&served, "github", "ben");
    assert!(r.status == 503 && r.words().contains("Nobody can sign in now") && r.words().contains("Start the server again: it asks for another."), "{} {}", r.status, r.words());
    ann.post("/workflows/check", &[]);
    let says = || words(&ann.get("/?fragment=1").body);
    assert!(comes_to(|| { let s = says(); s.contains("The control plane does not take this server's key any more. Start the server again: it asks for another.") && s.contains("The control plane does not take this server's key (it expired or was replaced). Start the server again: it asks for another.") }), "{}", says());
    let mut t = again(&mut t, &home, AT, &[FRESH]);
    ann.at(&t);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    assert!(its_keys(&served).len() == 1 && its_keys(&served) != key);
    comes(&served, &t, "github", "ben");

    // At another address: said there, with what to change on GitHub.
    let moved = "On GitHub, the App superci-sign-in-acme still sends people to https://ci.acme.dev: change its callback URL to https://two.acme.dev/signin/github/done.";
    let mut t = again(&mut t, &home, "https://two.acme.dev", &[FRESH]);
    t.says(moved);
    let r = Visitor::of(&t).get("/");
    assert_eq!(r.to(), "/signin");
    let ann = comes(&served, &t, "github", "ann");
    // (She signed in there: that is where it is from now on.)
    assert!(!first(&ann).contains("still sends people to") && comes_to(|| asks(&served, "GET", "/people", &served.key, Value::Null).1["access"]["at"] == "https://two.acme.dev"));
}

/// Signed out of every provider where it runs, it goes on with its own key: people come in and are kept as before, and what
/// only the provider can change says where to sign in. Signed in again, that is changed too, and it can be given another key.
#[test]
fn signed_out_of_every_provider_it_goes_on_with_its_own_key() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let mut ann = set_up(&served, &mut t);
    let key = its_keys(&served);
    let file = home.join("workspaces/default/sign-ins.json");
    let aws = serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap()["aws"].clone();
    t.child.kill().unwrap();
    says(&home, "logout --workspace=default", 0, "no longer takes this machine's key");
    assert!(!file.exists() && !takes(&served, &served.key));
    // (What this test looks with, as a key of another computer's.)
    let device_keys = || served.aws.settings(superci_testkit::PLANE).into_iter().filter(|(k, _)| k.starts_with("DEVICE_KEY_")).count();
    assert_eq!(device_keys(), 0);
    served.aws.put(&format!("/superci/{}/DEVICE_KEY_4102444800_LOOKS", superci_testkit::PLANE), &served.key);

    let mut t = common::team(&home, AT, &[FRESH]);
    ann.at(&t);
    assert_eq!((who(&ann), its_keys(&served)), (is("Ann Smith", "Admin"), key.clone()));
    assert!(!t.heard().iter().any(|l| l.contains("/setup") || l.contains("control plane")), "{:?}", t.heard());
    comes(&served, &t, "github", "ben");
    assert_eq!(ann.post("/people/role", &[("id", "gh:12"), ("role", "operator")]).to(), ACCESS);
    assert_eq!(person(&served, "ben")["role"], "operator");
    let r = ann.post("/name", &[("name", "Acme CI")]);
    assert!(r.status >= 400 && r.words().contains("Sign in where this control plane runs first (AWS · 111111111111 · us-east-1): on its page under Providers."), "{} {}", r.status, r.words());

    // Signed in there again, as `superci login aws` on the server leaves it: changed from here again.
    std::fs::write(&file, json!({ "aws": aws }).to_string()).unwrap();
    assert!(comes_to(|| { part(&ann, "/?p=providers"); device_keys() == 2 }), "its folder's key was not handed over");
    let r = ann.post("/name", &[("name", "Acme CI")]);
    assert_eq!((r.status, r.header("location")), (303, "/?p=settings&tab=general"), "{}", r.words());
    // Its own key ended: started again, it has another, made with its folder's.
    assert_eq!(asks(&served, "DELETE", &format!("/keys/{}", key[0]), &served.key, Value::Null).0, 200);
    let t = again(&mut t, &home, AT, &[FRESH]);
    ann.at(&t);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    assert!(its_keys(&served).len() == 1 && its_keys(&served) != key, "{:?}", t.heard());
}

/// Another control plane in the folder, with nobody in it: whoever were Admins are its first people, and the others come in
/// as they did.
#[test]
fn a_new_control_plane_in_the_place_of_the_one_before_has_its_admins() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let mut ann = set_up(&served, &mut t);
    let mut ben = comes(&served, &t, "github", "ben");
    assert_eq!(ann.post("/people/access", &[("from", "github:acme"), ("owner", "admin"), ("member", "operator")]).to(), ACCESS);
    t.child.kill().unwrap();
    let other = superci_testkit::serve_as("testplane0002", |_| {});
    other.connect_github();
    lives(&other);
    let there = common::signed_in(&other);
    let file = there.join("workspaces/default/sign-ins.json");
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace("testplane0001", "testplane0002")).unwrap();
    for f in ["team.json", "team-state.json"] { std::fs::copy(home.join("workspaces/default").join(f), there.join("workspaces/default").join(f)).unwrap(); }
    let t = common::team(&there, AT, &[FRESH]);
    (ann.at(&t), ben.at(&t));
    assert_eq!((who(&ann), person(&other, "ann")["role"].clone(), person(&other, "ben")), (is("Ann Smith", "Admin"), json!("admin"), Value::Null));
    assert_eq!(ben.get("/").status, 403);
    // (Whom GitHub knows here is the first CI's stand-in's App, made there: it is asked about there.)
    assert_eq!(asks(&other, "GET", "/people", &other.key, Value::Null).1["access"]["from"]["github:acme"], json!({ "owner": "admin", "member": "operator" }));
}

/// Set up before there is a CI, or with one from before it kept people, or one that does not answer: each said, with what
/// is next.
#[test]
fn what_it_is_set_up_for_is_said_when_that_is_not_ready() {
    // No CI yet: that is the first step, and the others wait for it.
    let aws = superci_testkit::Aws::serve();
    let mut t = common::team(&common::aws_only(&aws), AT, &[FRESH]);
    // (What it will be called may be said with the link.)
    let (v, link) = (Visitor::of(&t), t.link());
    assert_eq!(v.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap()), ("name", "First CI")]).to(), "/setup");
    assert_eq!(v.get("/setup").to(), "/");
    assert!(first(&v).contains("It will be called First CI"), "{}", first(&v));
    assert_eq!(v.post("/setup/name", &[("name", "SuperCI")]).to(), "/");
    // One question, and nothing beside it: where it runs, with the account signed in to; and what it will be called.
    let page = v.get("/");
    assert!(page.status == 200 && page.body.contains(r#"class="layout only""#) && page.words().contains("One moment…"), "{}", page.words());
    let asked = part(&v, "/");
    assert!(words(&asked).contains("Where should your control plane run?") && words(&asked).contains("Account 111111111111") && asked.contains(r#"action="/plane/aws""#) && words(&asked).contains("It will be called SuperCI") && !asked.contains(r#"action="/setup/github""#), "{}", words(&asked));
    let r = v.post("/setup/name", &[("name", "9 lives!")]);
    assert!(r.status == 400 && r.words().contains("A name is 2 to 24 letters"), "{}", r.words());
    assert_eq!(v.post("/setup/name", &[("name", "Acme CI")]).to(), "/");
    assert!(first(&v).contains("It will be called Acme CI"), "{}", first(&v));
    assert!(!t.heard().iter().any(|l| l.contains("control plane")), "nothing is said of one that is not there: {:?}", t.heard());
    let (served, home) = ci();
    // From before it kept people.
    let old = superci_testkit::without_routes(&served.url, &["/people", "/me", "/keys", "/join"]);
    common::kept_at(&home, &old);
    let mut t = common::team(&home, AT, &[FRESH]);
    t.says("Its control plane is from before it kept people: update it first.");
    let v = begins(&mut t);
    assert!(v.get("/setup").words().contains("Its control plane is from before it kept people. Update it: running jobs go on.") && v.get("/").to() == "/setup" && words(&part(&v, "/?p=planes")).contains("Your team can sign in once the control plane is updated."), "{}", words(&part(&v, "/?p=planes")));
    // Updated meanwhile: the next look finds it.
    drop(t);
    // Not answering.
    common::kept_at(&home, "http://127.0.0.1:1");
    let mut t = common::team(&home, AT, &[FRESH]);
    t.says("Its control plane does not answer now: ");
    let v = begins(&mut t);
    assert!(v.get("/setup").words().contains("Its control plane does not answer this server:"), "{}", v.get("/setup").words());
}

/// Its control plane away for a while: whoever is signed in goes on looking, for a day; and nobody new comes in.
#[test]
fn while_its_control_plane_does_not_answer_people_stay_for_a_day() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let envs = [FRESH, ("SUPERCI_LATER", later.as_str())];
    let mut t = common::team(&home, AT, &envs);
    let mut ann = set_up(&served, &mut t);
    // (Half a day later nothing about them has changed. The day counts from here all the same.)
    common::later(&home, DAY_MS / 2);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    t.child.kill().unwrap();
    // (The key it has is for where the control plane was: it is there still, and answers nothing.)
    let file = home.join("workspaces/default/team.json");
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace(&served.url, "http://127.0.0.1:1")).unwrap();
    common::kept_at(&home, "http://127.0.0.1:1");
    let t = common::team(&home, AT, &envs);
    ann.at(&t);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    let r = ann.post("/people/role", &[("id", "gh:11"), ("role", "viewer")]);
    assert!(r.status >= 400, "{} {}", r.status, r.words());
    let r = Visitor::of(&t).signs_in(&served, "github", "ben");
    assert!(r.status == 503 && r.words().contains("Its control plane is asked who may come in"), "{} {}", r.status, r.words());
    common::later(&home, DAY_MS - 10 * 60_000);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    common::later(&home, 11 * 60_000);
    let r = ann.get("/");
    assert!(r.status == 503 && r.words().contains("Its control plane has not said for a day who its people are."), "{} {}", r.status, r.words());
    // (Asked for at once again, it is not waited for again.)
    assert_eq!(ann.get("/").status, 503);
}

/// Ways to sign in are added and taken away by an Admin; the only one there is stays.
#[test]
fn an_admin_adds_and_removes_ways_to_sign_in() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    assert!(ben.get("/setup").status == 403 && ben.post("/setup/gitlab", &[]).status == 403);
    assert!(!ann.get("/setup").body.contains(r#"action="/setup/remove""#));
    assert_eq!(ann.post("/setup/gitlab", &GROUP).to(), "/setup");
    assert!(ann.get("/setup").body.contains(r#"action="/setup/remove""#) && Visitor::of(&t).get("/signin").words().contains("Continue with GitLab"));
    assert_eq!(ann.post("/setup/gitea", &AT_GITEA).to(), "/setup");
    assert!(ann.get("/setup").body.matches(r#"action="/setup/remove""#).count() == 3 && Visitor::of(&t).get("/signin").words().contains("Continue with Gitea"));
    // (Nobody has come in from there yet: that is no reason to say that everybody left.)
    assert!(!first(&ann).contains("GitLab says that nobody"), "{}", first(&ann));
    // Not over the one there is: whoever came in from there would be asked about by nobody.
    for (path, sent, says) in [("/setup/gitlab", &GROUP[..], "GitLab"), ("/setup/gitea", &AT_GITEA[..], "Gitea"), ("/setup/github", &[("org", "globex")][..], "GitHub")] {
        let r = ann.post(path, sent);
        assert!(r.status == 400 && r.words().contains(&format!("People sign in with {says} already. Remove that first")), "{}", r.words());
    }
    // Not the one the only Admins sign in with: nobody could change anything here.
    let r = ann.post("/setup/remove", &[("with", "github")]);
    assert!(r.status == 400 && r.words().contains("Nobody who signs in another way is an Admin yet: make one of them that first"), "{}", r.words());
    let eve = comes(&served, &t, "gitlab", "eve");
    assert_eq!(who(&eve), is("Eve Park", "Admin"));
    // (Also one whose role an Admin said since.)
    let dana = comes(&served, &t, "github", "dana");
    assert_eq!(ann.post("/people/role", &[("id", "gh:14"), ("role", "operator")]).to(), ACCESS);
    let keys = [makes_key(&ben, "read", "deploy-bot"), makes_key(&dana, "read", "notes-bot")];
    assert_eq!(ann.post("/setup/remove", &[("with", "github")]).to(), "/setup");
    // Whoever came in with it is out, with their keys; and it is offered to nobody.
    assert!([&ann, &ben, &dana].iter().all(|v| v.get("/").to() == "/signin"));
    assert!(keys.iter().all(|k| !takes(&served, k)) && ["ann", "ben", "dana"].iter().all(|p| person(&served, p).is_null()));
    assert!(!ann.get("/signin").words().contains("GitHub") && ann.get("/signin/github").to() == "/signin" && who(&eve) == is("Eve Park", "Admin"));
    let r = eve.post("/setup/remove", &[("with", "tailscale")]);
    assert!(r.status == 400 && r.words().contains("People do not sign in with that here"), "{}", r.words());
    let jon = comes(&served, &t, "gitea", "jon");
    assert_eq!(eve.post("/setup/remove", &[("with", "gitea")]).to(), "/setup");
    assert!(jon.get("/").to() == "/signin" && person(&served, "jon").is_null() && !jon.get("/signin").words().contains("Gitea") && who(&eve) == is("Eve Park", "Admin"));
}

/// Every form of every page, as a Viewer and as an Operator have it: one they may send is not refused for who they are, and
/// one they may not is switched off, says who may, and does nothing when it is sent all the same.
#[test]
fn every_button_is_one_whoever_looks_may_press_or_is_switched_off() {
    let served = serve(|_| {});
    let (home, _) = common::everything(&served);
    // (A run of GitHub's under way, to stop, its repository no longer pinned to a queue with no runner connected; and a
    // repository's cache, to clear, in the AWS account that keeps it.)
    says(&home, "queues update release --pins=none", 0, "");
    let (id, queued) = served.github.queue("test", "superci", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    let job = served.store.under(&format!("job:{id}"));
    assert!(job.iter().any(|(_, j)| ["waiting", "launching", "launched"].iter().any(|s| j["state"] == *s)), "{job:?}");
    let account = serde_json::json!({ "account_id": "111111111111", "region": "us-east-1", "role_arn": "arn:aws:iam::111111111111:role/superci-plane", "connected": true, "error": null });
    let deps = serde_json::json!({ "id": "deps", "region": "us-east-1", "size": 1_000, "made": served.now_ms(), "done": true });
    for (key, kept) in [("aws", account), ("cache:gh123:refs/heads/main:v1:deps", deps)] { served.store.0.lock().unwrap().insert(key.into(), kept.to_string()); }
    lives(&served);
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_PAUSE_MS", "1")]);
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    let (own, operators, admins) = (["/people/key", "/people/key/end", "/workflows/check"], ["/run/cancel", "/caches/delete"],
        ["/queue", "/routing", "/plane/update", "/plane/aws", "/aws/signin", "/aws/image", "/modal/signin", "/cloudflare/signin", "/gitlab/disconnect", "/gitlab/project"]);
    for role in ["viewer", "operator"] {
        assert_eq!(ann.post("/people/role", &[("id", "gh:12"), ("role", role)]).to(), ACCESS);
        makes_key(&ben, "read", "deploy-bot");
        let (_, pages) = common::crawled_by(&|path| ben.get(path).body);
        assert!(pages.len() > 25, "{pages:?}");
        let (mut on, mut off, mut leads) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for at in &pages {
            let html = part(&ben, at);
            for form in html.split("<form ").skip(1) {
                let a = common::attributes(&format!("form {}", form.split_once('>').unwrap().0));
                if !a.get("method").is_some_and(|m| m.eq_ignore_ascii_case("post")) { continue }
                let action = a["action"].split('?').next().unwrap().to_string();
                match a.get("data-only") { Some(says) => { off.insert((action, says.clone())); } None => { on.insert(action); } }
            }
            leads.extend(html.split(r#" href=""#).skip(1).map(|h| h.split('"').next().unwrap()).filter(|h| h.starts_with('/') && !h.starts_with("/?")).map(|h| h.replace("&amp;", "&")));
        }
        for path in own { assert!(on.contains(path), "{role}: {path} is not among {on:?}") }
        for path in operators {
            if role == "operator" { assert!(on.contains(path), "{role}: {path} is not among {on:?}") } else { assert!(off.contains(&(path.into(), "Only an Operator or an Admin can do this".into())), "{role}: {path} is not among {off:?}") }
        }
        for path in admins { assert!(off.contains(&(path.into(), "Only an Admin can do this".into())), "{role}: {path} is not among {off:?}") }
        for path in &on { let r = ben.post(path, &[]); assert!(!r.words().contains("can do this"), "{role}: {path} is offered, and refused: {} {}", r.status, r.words()) }
        for (path, says) in &off { let r = ben.post(path, &[]); assert!(r.status == 403 && r.words().contains(says.as_str()), "{role}: {path}: {} {}", r.status, r.words()) }
        for to in &leads { let r = ben.get(to); assert!(r.status != 403, "{role}: a link leads to {to}, where they may not go: {}", r.words()) }
    }
}

/// A provider signed in to from a browser on another computer than the server: its page says what to bring back from there,
/// what is not it is said with the sign-in still there, and the record has who signed in to what.
#[test]
fn a_provider_is_signed_in_to_from_another_computer() {
    let served = serve(|_| {});
    served.connect_github();
    lives(&served);
    // (No provider's sign-in on the server: its control plane's address, and a key to it.)
    let home = common::home(&served);
    std::fs::write(home.join("aws-at"), &served.aws.url).unwrap();
    served.aws.replaying(&[include_str!("../fixtures/aws/sign-in/sign-in.jsonl"), include_str!("../fixtures/cloudflare/01-look.jsonl"), include_str!("../fixtures/cloudflare/sign-in/sign-in.jsonl"), include_str!("../fixtures/modal/sign-in/token-flow.jsonl")].concat(), &[]);
    let mut t = common::team(&home, AT, &[FRESH]);
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    for path in ["/aws/signin", "/connect/pasted"] { assert_eq!(ben.post(path, &[("with", "aws")]).status, 403) }

    // Begun, on its page: where it opens the provider, and that sign-in's own word.
    let begins = |with: &str| {
        let steps = format!("/connect/steps?with={with}");
        assert_eq!(ann.post(&format!("/{with}/signin"), &[("next", "?p=providers")]).to(), steps);
        let r = ann.get(&steps);
        let link = r.body.split(r#"<a class="button primary" href=""#).nth(1).unwrap_or_else(|| panic!("{}", r.words())).split('"').next().unwrap().replace("&amp;", "&");
        let state = link.split("state=").nth(1).unwrap_or_default().split('&').next().unwrap().to_string();
        (link, state, r.words())
    };
    let pasted = |with: &str, what: &str| ann.post("/connect/pasted", &[("with", with), ("pasted", what)]);
    let gave = |url: &str| served.aws.asked.lock().unwrap().iter().rev().find(|a| a["url"].as_str().is_some_and(|u| u.ends_with(url))).map(|a| a["asked"].as_str().unwrap_or_default().to_string()).unwrap_or_default();

    // AWS shows a code: a query of its own, in base64.
    let (link, state, says) = begins("aws");
    assert!(link.contains("devtools%2Fcross-device") && says.contains("Paste the code it shows"), "{link} {says}");
    for wrong in ["hello", &superci_core::crypto::b64(b"state=another&code=x")] { let r = pasted("aws", wrong); assert!(r.status == 400 && r.words().contains("That is not it"), "{wrong}: {}", r.words()) }
    let r = pasted("aws", "https://signin.aws.amazon.com/?error=access_denied");
    assert!(r.status == 400 && r.words().contains("AWS sign-in was not completed") && r.words().contains("access_denied"), "{}", r.words());
    assert!(first(&ann).contains("Your AWS sign-in is not finished."), "{}", first(&ann));
    let code_of = |state: &str| superci_core::crypto::b64(format!("state={state}&code=a-code-from-aws").as_bytes());
    // (One AWS does not take is said, and begun again.)
    served.aws.fail("signin.aws.amazon.com/v1/token", 400, r#"{"error":"INVALID_REQUEST","message":"The provided authorization grant is invalid, expired, revoked, or malformed"}"#, Some(1));
    let r = pasted("aws", &code_of(&state));
    assert!(r.status == 400 && r.words().contains("AWS did not finish the sign-in"), "{}", r.words());
    let code = code_of(&begins("aws").1);
    assert_eq!(pasted("aws", &format!(" {code}\n")).to(), "/?p=providers");
    let asked = gave("/v1/token");
    assert!(asked.contains("devtools/cross-device") && asked.contains("a-code-from-aws") && asked.contains("/v1/sessions/confirmation"), "{asked}");
    // (Over with that: the same code again is of no sign-in.)
    let r = pasted("aws", &code);
    assert!(r.status == 400 && r.words().contains("This sign-in has expired"), "{}", r.words());

    // Cloudflare ends on a page that does not open: its address.
    let (link, state, says) = begins("cloudflare");
    assert!(link.starts_with("https://dash.cloudflare.com/oauth2/auth?") && says.contains("Paste the address it ends on"), "{link} {says}");
    let r = pasted("cloudflare", "http://localhost:8976/oauth/callback?error=access_denied&error_description=no");
    assert!(r.status == 400 && r.words().contains("Cloudflare sign-in was not completed"), "{}", r.words());
    assert_eq!(pasted("cloudflare", &format!("http://localhost:8976/oauth/callback?code=a-code-from-cloudflare&scope=account%3Aread&state={state}")).to(), "/?p=providers");
    assert!(gave("/oauth2/token").contains("a-code-from-cloudflare"));
    // (A code it does not take is said, and begun again.)
    let state = begins("cloudflare").1;
    served.aws.fail("dash.cloudflare.com/oauth2/token", 400, r#"{"error":"invalid_grant","error_description":"The authorization code is invalid"}"#, Some(1));
    let r = pasted("cloudflare", &format!("http://localhost:8976/oauth/callback?code=another&state={state}"));
    assert!(r.status == 400 && r.words().contains("Cloudflare did not finish the sign-in") && r.words().contains("Sign in again."), "{} {}", r.status, r.words());

    // Modal is waited for, on a page that goes on by itself.
    let (link, _, says) = begins("modal");
    assert!(link.starts_with("https://modal.com/token-flow/tf-EXAMPLE") && says.contains("Waiting for Modal. This page goes on by itself."), "{link} {says}");
    assert_eq!(ann.get("/connect/steps?with=modal").status, 200);
    served.aws.modal_approve();
    assert!(comes_to(|| ann.get("/connect/steps?with=modal").status == 303));
    let r = ann.get("/connect/steps?with=modal");
    assert!(r.words().contains("This sign-in has expired"), "{}", r.words());
}

/// github.com's pictures of organizations (`/acme.png`): none until `drawn`, one of a dot then.
fn pictures(drawn: &Arc<AtomicBool>) -> String {
    let (there, drawn) = (std::net::TcpListener::bind("127.0.0.1:0").unwrap(), drawn.clone());
    let at = format!("http://{}", there.local_addr().unwrap());
    std::thread::spawn(move || for mut s in there.incoming().flatten() {
        let _ = s.read(&mut [0u8; 2048]);
        let (status, kind, body) = if drawn.load(Ordering::SeqCst) { ("200 OK", "image/png", superci_testkit::people::dot()) } else { ("404 Not Found", "text/html", b"Not Found".to_vec()) };
        let _ = s.write_all(format!("HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).as_bytes()).and_then(|()| s.write_all(&body));
    });
    at
}

/// The pages in a browser: nothing on any of them is stopped by what they allow, and what is pressed is done.
#[test]
fn in_a_browser_every_page_works_within_what_it_allows() {
    let Some(mut b) = Browser::open(1300, 900) else { eprintln!("no Chrome here: skipped"); return };
    let served = serve(|_| {});
    let (home, _) = common::everything(&served);
    lives(&served);
    let at = format!("http://localhost:{}", superci_testkit::free_port());
    let drawn = Arc::new(AtomicBool::new(false));
    let later = home.join("later-ms").display().to_string();
    let mut t = common::team(&home, &at, &[FRESH, ("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_LATER", &later), ("SUPERCI_PICTURES_AT", &pictures(&drawn))]);
    let ann = set_up(&served, &mut t);
    comes(&served, &t, "github", "ben");
    for (name, value) in ann.holds() { b.call("Network.setCookie", json!({ "name": name, "value": value, "url": at, "httpOnly": true, "sameSite": "Lax" })).unwrap(); }
    // (Whatever a page's policy stops, and every error of its script, noted as it happens.)
    b.call("Page.addScriptToEvaluateOnNewDocument", json!({ "source": "window.__stopped=[];document.addEventListener('securitypolicyviolation',e=>__stopped.push(e.violatedDirective+' '+e.blockedURI+' '+e.sample));addEventListener('error',e=>__stopped.push(String(e.message)));addEventListener('unhandledrejection',e=>__stopped.push(String(e.reason)))" })).unwrap();
    let there = "document.querySelector('main') && !document.querySelector('main .loading-note, main[data-loading], main [data-loading]')";
    let (_, pages) = common::crawled_by(&|path| ann.get(path).body);
    for page in pages.iter().map(String::as_str).chain(["/setup", "/join"]) {
        b.goto(&format!("{at}{page}"));
        b.wait(there);
        assert_eq!(b.eval("window.__stopped"), json!([]), "{page}");
    }
    // The CI has no name yet, and none stands under SuperCI's. Named, it does, with one mark beside it.
    let named = "[...document.querySelectorAll('.side .brand-name > *')].filter(x => x.getClientRects().length).map(x => x.tagName + ' ' + x.textContent.trim()).join()";
    assert_eq!(b.eval(named), "");
    assert_eq!(ann.post("/name", &[("name", "Acme CI")]).status, 303);
    b.goto(&format!("{at}/"));
    b.wait("document.querySelector('.brand-name span')?.innerText === 'Acme CI'");
    assert_eq!(b.eval(named), "svg ,SPAN Acme CI");
    // Its organization's picture, which GitHub did not have, is asked for again ten minutes later: this page, left open, has it then.
    drawn.store(true, Ordering::SeqCst);
    common::later(&home, 11 * 60_000);
    b.wait(&format!("{named} === 'IMG ,SPAN Acme CI'"));
    // Ben's role, by its select: said with nothing more pressed.
    b.goto(&format!("{at}{ACCESS}"));
    b.wait("document.querySelector('select[aria-label=\"Role of Ben Okafor\"]')");
    b.eval("(() => { const s = document.querySelector('select[aria-label=\"Role of Ben Okafor\"]'); s.dataset.before = 1; s.value = 'operator'; s.dispatchEvent(new Event('change', { bubbles: true })) })()");
    assert!(comes_to(|| person(&served, "ben")["role"] == "operator"));
    // A key made in its dialog, shown once.
    // (As the answer has it, in the place of what is shown now: a dialog opened before that would go with it.)
    b.wait("document.querySelector('select[aria-label=\"Role of Ben Okafor\"]:not([data-before])')?.value === 'operator'");
    b.click("button", "New key");
    b.fill("#new-key input[name=name]", "deploy-bot");
    b.click("#new-key button", "Make the key");
    b.wait("document.body.innerText.includes('Copy it now: it is not shown again.')");
    let key = key_in(&b.text("main"));
    assert!(takes(&served, &key));
    // (The key as it is, and below it a command: only that has a prompt's sign before it.)
    assert_eq!(b.eval("[...document.querySelectorAll('.msg-cmd span')].map(s => getComputedStyle(s, '::before').content)"), json!(["none", "\"$ \""]));
    // Somebody added from there, and signed out from the menu.
    b.goto(&format!("{at}{ACCESS}"));
    b.wait("[...document.querySelectorAll('button')].some(x => x.innerText.includes('Add someone'))");
    b.click("button", "Add someone");
    b.fill("#add-person input[name=login]", "dana");
    b.click("#add-person button.primary", "");
    assert!(comes_to(|| person(&served, "dana")["role"] == "viewer"), "{}", b.text("main"));
    b.wait("document.querySelector('main')?.innerText.includes('Dana Ruiz')");
    assert_eq!(b.eval("window.__stopped"), json!([]));
    b.click("details.whose summary", "");
    b.click("details.whose button", "Sign out");
    b.wait("location.pathname === '/signin' && document.body.innerText.includes('Continue with GitHub')");
    b.goto(&format!("{at}/"));
    assert_eq!(b.eval("location.pathname"), "/signin");
}

// ---- Their computers

/// A teammate's computer with nothing of SuperCI's on it yet.
fn computer(served: &Served) -> PathBuf {
    let home = common::temp("theirs");
    std::fs::write(home.join("aws-at"), &served.aws.url).unwrap();
    home
}

/// `superci join` there, the code it shows given to whoever approves it: how it ended, and what it said (out, and errors).
fn joins(home: &Path, at: &str, more: &[&str], approves: impl FnOnce(&str)) -> (i32, String, String) {
    let mut c = common::command(home).args([&["join", at, "--no-browser"][..], more].concat()).env("SUPERCI_PAUSE_MS", "50").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (out, errors) = (BufReader::new(c.stdout.take().unwrap()), BufReader::new(c.stderr.take().unwrap()));
    // (With --json its code is said among the errors: what it prints is one object, at the end.)
    let (first, mut other): (Box<dyn BufRead>, Box<dyn Read>) = if more.contains(&"--json") { (Box::new(errors), Box::new(out)) } else { (Box::new(out), Box::new(errors)) };
    let (mut said, mut rest, mut approves) = (String::new(), String::new(), Some(approves));
    for l in first.lines().map_while(Result::ok) {
        if let Some(code) = l.trim().strip_prefix("Your code: ") { if let Some(f) = approves.take() { f(code) } }
        said += &(l + "\n");
    }
    let _ = other.read_to_string(&mut rest);
    let ended = c.wait().unwrap().code().unwrap_or(-1);
    if more.contains(&"--json") { (ended, rest, said) } else { (ended, said, rest) }
}

/// Approved by whoever is signed in there, on the page the command names.
fn approves(v: &Visitor) -> impl FnOnce(&str) + '_ {
    |code| {
        let r = v.get(&format!("/join?code={code}"));
        assert!(r.status == 200 && r.words().contains("yours?") && r.words().contains(&format!("it shows {code}")), "{}", r.words());
        let r = v.post("/people/computer", &[("code", code)]);
        assert!(r.status == 200 && r.words().contains("works as you now"), "{} {}", r.status, r.words());
    }
}

/// A command there: how it ended, and all it said.
fn runs(home: &Path, line: &str) -> (i32, String) {
    let o = common::command(home).args(line.split_whitespace()).env("SUPERCI_PAUSE_MS", "1").output().unwrap();
    (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}
#[track_caller]
fn says(home: &Path, line: &str, ends: i32, says: &str) -> String {
    let (ended, said) = runs(home, line);
    assert!(ended == ends && said.contains(says), "superci {line}: {ended}, not {ends} with {says:?}: {said}");
    said
}
/// The key a joined computer has, as its folder keeps it.
fn kept_key(home: &Path, workspace: &str) -> String { serde_json::from_str::<Value>(&std::fs::read_to_string(home.join("workspaces").join(workspace).join("sign-ins.json")).unwrap()).unwrap()["joined"]["key"].as_str().unwrap().to_string() }

#[test]
fn a_teammates_computer_joins_and_works_as_them() {
    let (served, home) = ci();
    let at = format!("http://localhost:{}", superci_testkit::free_port());
    let bens = computer(&served);
    // Before it is set up there is nobody to join as.
    let mut t = common::team(&home, &at, &[FRESH]);
    assert!(says(&bens, "join", 2, "Say where your team's dashboard is").contains("superci join URL"));
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    says(&bens, &format!("join {at} --dry-run"), 0, &format!("Would ask to join the CI at {at}, in a new workspace. Nothing was changed."));
    says(&bens, "join http://127.0.0.1:1", 1, "http://127.0.0.1:1 did not answer: Connection refused");
    says(&bens, "join ftp://ci.acme.dev", 1, "ftp://ci.acme.dev is not where a CI is joined");
    assert!(!bens.join("workspaces").exists(), "nothing is kept of what was not joined");

    let (ended, said, errors) = joins(&bens, &format!("{at}/join?code=BCDF-GHJK"), &[], approves(&ben));
    assert!(ended == 0 && said.contains("as Ben Okafor (Viewer), until ") && said.contains(&format!("Approve it at {at}/join?code=")), "{ended} {said}{errors}");
    let workspace = std::fs::read_dir(bens.join("workspaces")).unwrap().next().unwrap().unwrap().file_name().into_string().unwrap();
    assert_eq!(workspace, at.trim_start_matches("http://").replace(':', "-"));

    // He looks, as him: with no cloud's sign-in, and what needs one is done elsewhere.
    let place = at.trim_start_matches("http://").to_string();
    says(&bens, "status", 0, &format!("Signed in     Ben Okafor, at {place}"));
    let (ended, status) = common::json(&bens, &["status"]);
    assert_eq!((ended, &status["control_plane"]["ready"], &status["control_plane"]["id"], &status["signed_in"]), (0, &json!(true), &json!("testplane0001"), &json!(format!("Ben Okafor, at {place}"))));
    says(&bens, "workspaces list", 0, &format!("SuperCI · GitHub acme · {place}"));
    says(&bens, "jobs list", 0, "");
    let (_, people) = common::json(&bens, &["people", "list"]);
    assert_eq!((&people["dashboard"], &people["by_themselves"]), (&json!(at), &json!([{ "id": "github:acme", "owners": "admin", "members": "viewer" }])));
    assert_eq!(people["people"].as_array().unwrap().iter().map(|p| (p["login"].as_str().unwrap(), p["role"].as_str().unwrap())).collect::<Vec<_>>(), [("ann", "admin"), ("ben", "viewer")]);
    says(&bens, "dashboard --no-browser", 0, &format!("Your team's dashboard: {at}"));
    says(&bens, "server --url=https://ci.acme.dev", 1, &format!("The dashboard of this CI is served already, at {at}."));
    for line in ["login aws", "login", "runners create aws", "connections create github acme", "planes update --confirm"] { says(&bens, line, 3, &format!("This is done where the CI's clouds are signed in to, by an Admin: {at} (`superci dashboard` opens it).")); }
    let (ended, said) = common::json(&bens, &["login", "aws"]);
    assert_eq!((ended, &said["ok"], &said["needs"]), (3, &json!(false), &json!("superci dashboard")));
    // What his role does not let him do is refused in the control plane's words.
    for line in ["limits update --max-cpu=8", "people update gh:12 --role=admin", "people create github dana --role=viewer", "people update github:acme --members=admin"] { says(&bens, line, 1, "Only an Admin can do this."); }
    says(&bens, "keys create runner --runs", 1, "Only an Operator or an Admin can make a key that starts runs.");
    // His own keys: made, listed with this computer, ended.
    let made = says(&bens, "keys create bot --days=7", 0, "A read key, until ");
    let (key, listed) = (key_in(&made), says(&bens, "keys list", 0, "bot · reads · Ben Okafor · until "));
    assert!(takes(&served, &key) && listed.contains(" · this computer · Ben Okafor · until "));
    let day = |said: &str, after: &str| said.split(after).nth(1).unwrap().chars().take(10).collect::<String>();
    assert_eq!(day(&made, "A read key, until "), day(&listed, "bot · reads · Ben Okafor · until "));
    let (made, other) = asks(&served, "POST", "/keys", &kept_key(&bens, &workspace), json!({ "kind": "read", "name": "bot", "days": 1 }));
    assert_eq!(made, 200, "{other}");
    says(&bens, "keys delete bot", 1, "Several keys are called bot: say which id, of ");
    says(&bens, &format!("keys delete {}", other["id"].as_str().unwrap()), 0, "The key bot no longer works.");
    says(&bens, "keys delete Bot", 0, "The key bot no longer works.");
    says(&bens, "keys delete bot", 1, "bot");
    assert!(!takes(&served, &key));
    // It is on the page beside the server itself, and named with what he did with it.
    let page = words(&part(&ann, ACCESS));
    assert!(page.contains(" · 89 more days · last used") && page.contains("This server") && page.contains("Your team signs in here") && page.contains("Running"), "{page}");

    // An Admin from her own computer: people, their keys, what was changed.
    let anns = computer(&served);
    let (ended, said, errors) = joins(&anns, &at, &["--json"], approves(&ann));
    let said: Value = serde_json::from_str(&said).unwrap_or_else(|_| panic!("{said}{errors}"));
    assert_eq!((ended, &said["ok"], &said["person"], &said["role"], &said["at"]), (0, &json!(true), &json!("Ann Smith"), &json!("admin"), &json!(at)));
    says(&anns, "people update ben --role=operator --dry-run", 0, "make Ben Okafor an Operator");
    assert_eq!(person(&served, "ben")["role"], "viewer");
    says(&anns, "people update ben --role=operator", 0, "Ben Okafor is an Operator now.");
    let runner = key_in(&says(&bens, "keys create runner --runs", 0, "A run key, until "));
    says(&anns, "people update ben", 2, "Say their role: --role=viewer, operator, admin, or none (keeps them out).");
    says(&anns, "people update ben --role=owner", 2, "owner is not a role");
    says(&anns, "people update nobody --role=viewer", 1, "Nobody here is called nobody");
    says(&anns, "people create github dana --role=viewer", 0, &format!("dana is in, as a Viewer.\nThey sign in at {at}"));
    says(&anns, "people create github nobody-there --role=viewer", 1, "GitHub has nobody called nobody-there.");
    says(&anns, "people create slack dana --role=viewer", 2, "Say where they sign in and what they are called there");
    says(&anns, "people delete dana", 2, "This would remove Dana Ruiz: their keys and computers end now. Add --confirm to do it");
    says(&anns, "people delete dana --confirm", 0, "Dana Ruiz is removed, and their keys have ended.");
    says(&anns, "people delete ben --confirm", 1, "Ben Okafor comes in by themselves, from acme on GitHub, and would again. To keep them out: `superci people update gh:12 --role=none`.");
    says(&anns, "people update ann --role=viewer", 1, "They are the last Admin. Make someone else one first.");
    says(&anns, "people update github:acme --members=operator", 0, "From acme on GitHub, owners: Admin, members: Operator. Whoever's role was set by hand keeps it.");
    says(&anns, "people update github:other --members=operator", 1, "Nobody comes in from github:other");
    says(&anns, "people approve BCDF-GHJK --as=ben", 1, &format!("A computer is approved in the browser: {at}/join?code=BCDF-GHJK"));
    says(&anns, "keys delete runner", 0, "The key runner no longer works.");
    assert!(!takes(&served, &runner));

    // Kept out, his computer is too, and says how to ask again.
    says(&anns, "people update gh:12 --role=none", 0, "Ben Okafor is kept out, and their keys have ended.");
    says(&bens, "status", 3, &format!("This computer's access has ended (its time was over, or someone ended it). Ask again: `superci join {at}`."));
    // (What would change something says that too, and not that the CI does not answer.)
    says(&bens, "limits update --max-cpu=8", 3, &format!("This computer's access has ended (its time was over, or someone ended it). Ask again: `superci join {at}`."));
    let (ended, said) = common::json(&bens, &["jobs", "list"]);
    assert_eq!((ended, &said["needs"]), (3, &json!(format!("superci join {at}"))));

    // Asked for again, it goes on in the same workspace, and the key it had is over. Left, its key ends there.
    let was = kept_key(&anns, &workspace);
    let (ended, said, _) = joins(&anns, &at, &[], approves(&ann));
    assert!(ended == 0 && kept_key(&anns, &workspace) != was && !takes(&served, &was) && std::fs::read_dir(anns.join("workspaces")).unwrap().count() == 1, "{said}");
    let now = kept_key(&anns, &workspace);
    says(&anns, "logout", 0, &format!("{place} no longer takes this computer's key."));
    assert!(!takes(&served, &now) && runs(&anns, "status").0 == 3);
}

/// A computer that looks after a CI of its own joins another beside it: each is a workspace, and neither is taken for the
/// other.
#[test]
fn a_ci_is_joined_beside_one_looked_after_from_the_same_computer() {
    let (served, home) = ci();
    let at = format!("http://localhost:{}", superci_testkit::free_port());
    let mut t = common::team(&home, &at, &[FRESH]);
    let ann = set_up(&served, &mut t);
    // (Its own is on the same stand-in: another folder that keeps the CI as the computer that looks after it does.)
    let own = common::signed_in(&served);
    let (ended, said, _) = joins(&own, &at, &["--workspace=default"], |_| panic!("nothing is asked for"));
    assert!(ended == 1 && said.is_empty(), "{said}");
    let (ended, said, errors) = joins(&own, &at, &["--workspace=team"], approves(&ann));
    assert!(ended == 0 && said.contains("It is the workspace team: `superci status --workspace=team`."), "{ended} {said}{errors}");
    says(&own, "status --workspace=team", 0, "Ann Smith, at localhost:");
    assert!(!says(&own, "status --workspace=default", 0, "Control plane").contains("Ann Smith"));
    says(&own, "status", 1, "team");
    // (No server is started where it is not said which it is for, or for one that is not here.)
    says(&own, "server --url=https://ci.acme.dev", 1, "Say which: --workspace=ID");
    says(&own, "server --url=https://ci.acme.dev --workspace=nod", 1, "none is called that on this machine");
    // The dashboard here lists both, and opens the team's where that is.
    let (_child, link) = common::dashboard_args(&own, &[], &[FRESH]);
    let (status, to, body) = common::get(&link, "/?p=overview&w=team");
    assert!(status == 303 && to == at, "{status} {to} {}", words(&body));
    let (status, _, body) = common::post(&link, "/routing?w=team", &[]);
    assert!(status == 409 && words(&body).contains(&at), "{status} {}", words(&body));
    // Left, the other stays as it was.
    says(&own, "logout --workspace=team", 0, "no longer takes this computer's key.");
    says(&own, "status --workspace=default", 0, "Control plane");
}

/// A CI with no team's dashboard has people too: added, and their computers approved, from the computer that looks after it.
#[test]
fn a_ci_without_a_teams_dashboard_has_people_from_the_command_line() {
    let (served, home) = ci();
    let anns = computer(&served);
    says(&home, "people list", 0, "Nobody yet: this CI is looked after from a computer. Add someone: `superci people create github LOGIN --role=viewer`.");
    says(&anns, &format!("join {}", served.url), 1, "This CI has no people yet");
    let added = says(&home, "people create github ann --role=operator", 0, "ann is in, as an Operator.");
    assert!(!added.contains("They sign in at"), "{added}");
    says(&home, "people list", 0, "Ann Smith (ann) · Operator · added here · has not signed in yet");
    // Its code is approved there, for whoever it is of.
    let (ended, said, errors) = joins(&anns, &served.url, &[], |code| {
        says(&home, &format!("people approve {code}"), 2, "Say whose computer it is: --as=ID");
        says(&home, &format!("people approve {code} --as=ben"), 1, "Nobody here is called ben");
        says(&home, &format!("people approve {code} --as=ann --days=5 --dry-run"), 0, &format!("let the computer showing {code} work as Ann Smith"));
        says(&home, &format!("people approve {code} --as=ann --days=5"), 0, &format!("The computer showing {code} works as Ann Smith now."));
        says(&home, &format!("people approve {code} --as=ann"), 1, "No computer is waiting with this code");
    });
    assert!(ended == 0 && said.contains("as Ann Smith (Operator), until ") && said.contains("superci people approve"), "{ended} {said}{errors}");
    says(&home, "people approve nonsense", 2, "Give the code their computer shows");
    // She works there; what needs the cloud's sign-in is on the computer that has it.
    says(&anns, "status", 0, "Ann Smith, at 127.0.0.1:");
    for line in ["dashboard --no-browser", "login", "runners create aws", "people approve BCDF-GHJK --as=ann"] { says(&anns, line, 1, "This is done where the CI's clouds are signed in to: on the computer of whoever looks after it."); }
    says(&anns, "keys create bot --runs", 0, "A run key, until ");
    // (The computer that looks after it lists hers after its own.)
    let keys = says(&home, "keys list", 0, "run key: reads and starts runs from a computer, until ");
    assert!(keys.find("agent").unwrap() < keys.find("bot · ").unwrap() && keys.contains("\n\n"), "{keys}");
    served.down.store(true, Ordering::SeqCst);
    says(&anns, "status", 0, "not answering");
    served.down.store(false, Ordering::SeqCst);
    says(&anns, "planes list", 0, "");
    // (A key of hers that only reads changes nobody.)
    let workspace = std::fs::read_dir(anns.join("workspaces")).unwrap().next().unwrap().unwrap().file_name().into_string().unwrap();
    let (status, v) = asks(&served, "POST", "/keys", &kept_key(&anns, &workspace), json!({ "kind": "read", "name": "reads", "days": 1 }));
    assert_eq!(status, 200, "{v}");
    assert_eq!(asks(&served, "POST", "/people/access", &served.key, json!({ "from": { "github:globex": { "owner": null, "member": null } } })).0, 200);
    let bare = computer(&served);
    for line in ["people create github ben --role=viewer", "people update github:globex --members=viewer", "people update ann --role=viewer", "people delete ann --confirm", "people approve BCDF-GHJK --as=ann"] {
        let o = common::command(&bare).args(line.split(' ')).env("SUPERCI_PLANE", &served.url).env("SUPERCI_KEY", v["key"].as_str().unwrap()).output().unwrap();
        assert!(o.status.code() == Some(3) && String::from_utf8_lossy(&o.stderr).contains("SUPERCI_KEY only reads."), "{line}: {o:?}");
    }
    assert_eq!(asks(&served, "POST", "/people/access", &served.key, json!({ "from": { "github:globex": null } })).0, 200);
    // On a computer with a workspace of its own beside it, the dashboard there says that this one has none.
    let own = common::signed_in(&served);
    let (ended, said, errors) = joins(&own, &served.url, &["--workspace=team"], |code| { says(&home, &format!("people approve {code} --as=ann"), 0, "works as Ann Smith now."); });
    assert_eq!(ended, 0, "{said}{errors}");
    let (_beside, link) = common::dashboard_args(&own, &[], &[FRESH]);
    let (status, _, page) = common::get(&link, "/?p=overview&w=team");
    assert!(status == 200 && words(&page).contains("You work in it as Ann Smith") && words(&page).contains("superci jobs list --workspace=team"), "{status} {}", words(&page));
    // The page of the computer that looks after it lists her, and approves one more.
    let (_child, link) = common::dashboard_with(&home, &[FRESH]);
    let page = words(&common::part(&link, "/?p=settings&tab=access&fragment=1").1);
    assert!(page.contains("Ann Smith") && page.contains("bot"), "{page}");
    // (And says how the whole team gets a dashboard.)
    assert!(page.contains("Share with your team"), "{page}");
    let share = words(&common::part(&link, "/?p=share&fragment=1").1);
    assert!(share.contains("superci server --url=https://ci.acme.dev") && share.contains("sign in to AWS there, and it finds this CI"), "{share}");
    // (Somebody whose name there is what they sign in as, and one of whom only the number is known, are said once.)
    served.github.somebody(15, "erin", "", None);
    says(&home, "people create github erin --role=viewer", 0, "erin is in, as a Viewer.");
    assert_eq!(asks(&served, "POST", "/people", &served.key, json!({ "id": "gh:99", "role": "viewer" })).0, 200);
    let list = says(&home, "people list", 0, "erin · Viewer");
    assert!(list.contains("gh:99 · Viewer") && !list.contains("(erin)"), "{list}");
    // A computer of hers is approved on that page too, by whoever looks after the CI: as whoever they say it is of.
    let more = computer(&served);
    let (ended, said, errors) = joins(&more, &served.url, &[], |code| {
        let r = common::get(&link, &format!("/join?code={code}"));
        assert!(r.0 == 200 && words(&r.2).contains("Whose is ") && [r#"<option value="gh:11">Ann Smith (ann)</option>"#, r#"<option value="gh:15">erin</option>"#, r#"<option value="gh:99">gh:99</option>"#].iter().all(|o| r.2.contains(o)), "{}", words(&r.2));
        assert!(words(&common::get(&link, "/join?code=BCDF-GHJK").2).contains("No computer is waiting with this code. Look at the code it shows now."));
        let r = common::post(&link, "/people/computer", &[("code", "BCDF-GHJK"), ("person", "gh:11")]);
        assert!((400..500).contains(&r.0) && words(&r.2).contains("Nothing has changed"), "{} {}", r.0, words(&r.2));
        let r = common::post(&link, "/people/computer", &[("code", code), ("person", "gh:11"), ("days", "5")]);
        assert!(r.0 == 200 && words(&r.2).contains("works as them now"), "{} {}", r.0, words(&r.2));
    });
    assert!(ended == 0 && said.contains("as Ann Smith (Operator), until "), "{ended} {said}{errors}");
    // (Left while its control plane does not answer, its key is said to be taken there still.)
    served.down.store(true, Ordering::SeqCst);
    says(&more, "logout", 0, "still takes this computer's key; it ends by itself by ");
    served.down.store(false, Ordering::SeqCst);
    // What no form of it sends is not there, and what the control plane refuses is said in its words.
    for (path, id) in [("/people/remove", "nobody"), ("/people/key/end", "0123456789abcde"), ("/people/key/end", "zzzzzzzzzzzzzzzz"), ("/people/nod", "")] { assert_eq!(common::post(&link, path, &[("id", id)]).0, 404, "{path} {id}") }
    let r = common::post(&link, "/people/add", &[("with", "github"), ("login", "nobody-there"), ("role", "viewer")]);
    assert!(r.0 == 400 && words(&r.2).contains("Not added GitHub has nobody called nobody-there."), "{} {}", r.0, words(&r.2));
    // What is typed wrongly is said, and nothing is done.
    for (line, ends, why) in [("people", 2, "takes an operation"), ("people nod", 2, "`nod` is not an operation"), ("people create", 2, "Say where they sign in"), ("people create github", 2, "Say where they sign in"), ("people create mail ben --role=viewer", 2, "Say where they sign in"),
        ("people create github ben", 2, "Say what they may do"), ("people create github ben --role=none", 2, "Someone added has a role"), ("people create github ben --role=owner", 2, "owner is not a role"), ("people update", 2, "Say who"), ("people delete", 2, "Say who"),
        ("people update ann", 2, "Say their role"), ("people update ann --role=owner", 2, "owner is not a role"), ("people update ben --role=viewer", 1, "Nobody here is called ben"), ("people delete ben --confirm", 1, "Nobody here is called ben"), ("people update github:acme", 2, "Say what its owners and members may do"),
        ("people update tailscale:acme.dev", 2, "Say what everyone there may do"), ("people update tailscale:acme.dev --owners=admin --members=viewer", 2, "Say what everyone there may do"), ("people update github:acme --members=viewer", 1, "Nobody comes in from github:acme")] { says(&home, line, ends, why); }
    assert!(person(&served, "ben").is_null());
    // Who comes in from a tailnet's domain is one kind of people, from an organization two.
    assert_eq!(asks(&served, "POST", "/people/access", &served.key, json!({ "from": { "tailscale:acme.dev": { "owner": null, "member": null }, "github:acme": { "owner": "admin", "member": null } } })).0, 200);
    for (line, ends, why) in [("people update github:acme --members=owner", 2, "owner is not a role"), ("people update github:acme --owners=owner", 2, "owner is not a role"), ("people update tailscale:acme.dev --members=viewer", 0, "From @acme.dev on Tailscale, everyone: Viewer."),
        ("people update github:acme --members=operator", 0, "From acme on GitHub, owners: Admin, members: Operator."), ("people list", 0, "everyone: Viewer")] { says(&home, line, ends, why); }
    assert_eq!(asks(&served, "GET", "/people", &served.key, Value::Null).1["access"]["from"], json!({ "tailscale:acme.dev": { "owner": "viewer", "member": "viewer" }, "github:acme": { "owner": "admin", "member": "operator" } }));
    // (Whom nobody said the name of is called as they are there.)
    says(&home, "people create tailscale dana@acme.dev --role=viewer", 0, "dana@acme.dev is in, as a Viewer.");
    says(&home, "people list", 0, "dana (dana@acme.dev) · Viewer");
    says(&home, "people create gitlab eve --role=viewer", 0, "eve is in, as a Viewer.");
    // (Whoever looks after it may leave it with no Admin: it has its own way in.)
    says(&home, "people update ann --role=none", 0, "Ann Smith is kept out, and their keys have ended.");
    says(&anns, "status", 3, &format!("Ask again: `superci join {}`.", served.url));
    says(&home, "people delete ann --confirm", 0, "Ann Smith is removed, and their keys have ended.");
}

/// What a server is not started with.
#[test]
fn a_server_is_not_started_where_it_could_not_serve() {
    let (_served, home) = ci();
    for (line, ends, why) in [("dashboard --url=https://ci.acme.dev", 2, "For a team it is `superci server --url=https://ci.acme.dev`."), ("server --url=ci.acme.dev", 1, "https://"), ("server --url=https://acme.dev/ci", 1, "after its host"), ("server --listen=127.0.0.1:0", 2, "Say where people open it: `superci server --url=https://ci.acme.dev`."), ("server --url=https://ci.acme.dev --listen=ci.acme.dev:80", 1, "ci.acme.dev:80 is no address to listen on: say it as 127.0.0.1:8977")] { says(&home, line, ends, why); }
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    says(&home, &format!("server --url=https://ci.acme.dev --listen={}", taken.local_addr().unwrap()), 1, "Nothing can listen on 127.0.0.1:");
}

/// A certificate for `localhost` by a company's own authority (itself, here), good for a hundred years, and its key.
const COMPANYS: (&str, &str) = ("MIIBhzCCASygAwIBAgIUSzqOFFUMQAkQztXGfKmspjBQV7QwCgYIKoZIzj0EAwIwFDESMBAGA1UEAwwJQSBjb21wYW55MCAXDTI2MTIyNjE3MjQwMloYDzIxMjYxMjAyMTcyNDAyWjAUMRIwEAYDVQQDDAlBIGNvbXBhbnkwWTATBgcqhkjOPQIBBggqhkjOPQMBBwNCAAQl9Jj3sumUdJCBCzYSHNf2tGjtHtgl122Mle1FqCjuUUVNHoUNgp+sOdDMMmn0defiyLBL5ud4rhB1xf0I8uOEo1owWDAdBgNVHQ4EFgQUAYrBtIiA2fomdjiSpJoOl5GptLowFAYDVR0RBA0wC4IJbG9jYWxob3N0MAwGA1UdEwEB/wQCMAAwEwYDVR0lBAwwCgYIKwYBBQUHAwEwCgYIKoZIzj0EAwIDSQAwRgIhALHmgnErknwyTeXwW00YSvtKdInss+0fJJU2RZlSEucgAiEAwYbyD75UjeOHE43Q/Yw3t1zS54L+XB4O1mCiuAYLyEg=",
    "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQg7CpQZEBkGUlmyQnfrOMHYyORi84w/ng1k2azLG+l1zyhRANCAAQl9Jj3sumUdJCBCzYSHNf2tGjtHtgl122Mle1FqCjuUUVNHoUNgp+sOdDMMmn0defiyLBL5ud4rhB1xf0I8uOE");

/// A server over HTTPS with that certificate, and no CI to join.
fn of_a_company() -> String {
    let of = |s: &str| { use base64::Engine; base64::engine::general_purpose::STANDARD.decode(s).unwrap() };
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions().unwrap()
        .with_no_client_auth().with_single_cert(vec![of(COMPANYS.0).into()], of(COMPANYS.1).try_into().unwrap()).unwrap();
    let (config, listens) = (Arc::new(config), std::net::TcpListener::bind("127.0.0.1:0").unwrap());
    let at = format!("https://localhost:{}", listens.local_addr().unwrap().port());
    std::thread::spawn(move || for s in listens.incoming().flatten() {
        let mut tls = rustls::StreamOwned::new(rustls::ServerConnection::new(config.clone()).unwrap(), s);
        // (Whoever does not trust it says so and goes.)
        if BufReader::new(&mut tls).read_line(&mut String::new()).is_err() { continue }
        let _ = tls.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 2\r\nconnection: close\r\n\r\nno");
        tls.conn.send_close_notify();
        let _ = tls.flush();
    });
    at
}

/// Where somebody joins may have a certificate of their company's own: what this computer trusts is trusted, as by its
/// browsers. What is wrong is said where it does not, or where nothing answers.
#[test]
fn a_computer_joins_where_it_trusts_the_certificate_and_says_why_it_cannot() {
    let home = common::temp("nobody");
    let says = |at: &str, trusts: Option<&Path>| {
        let mut c = common::command(&home);
        if let Some(file) = trusts { c.env("SSL_CERT_FILE", file); }
        let o = c.args(["join", at, "--no-browser"]).output().unwrap();
        assert_eq!(o.status.code(), Some(1), "{o:?}");
        String::from_utf8_lossy(&o.stderr).into_owned()
    };
    let at = of_a_company();
    let said = says(&at, None);
    assert!(said.contains(&format!("This computer does not trust the certificate of {at} (")), "{said}");
    // (Linux's authorities are in a file, which can be said to be another; a Mac's are in its keychain.)
    if cfg!(target_os = "linux") {
        let file = common::temp("authority").join("authority.pem");
        std::fs::write(&file, format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", COMPANYS.0.as_bytes().chunks(64).map(|l| std::str::from_utf8(l).unwrap()).collect::<Vec<_>>().join("\n"))).unwrap();
        let said = says(&at, Some(&file));
        assert!(said.contains(&format!("There is no CI to join at {at}")), "{said}");
    }
    // Nothing listens there any more.
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let said = says(&format!("http://{gone}"), None);
    assert!(said.contains(&format!("http://{gone} did not answer: ")) && said.to_lowercase().contains("refused"), "{said}");
}

// ---- What seldom happens

/// Its control plane as somebody made it answer: how each request is answered from now on (`says`: by its method and target,
/// the status and body in place of its own; none: as it is).
type Instead = Arc<std::sync::Mutex<Option<fn(&str, &str) -> Option<(u16, &'static str)>>>>;
fn in_front(served: &Served) -> (String, Instead) {
    let instead = Instead::default();
    let says = instead.clone();
    (superci_testkit::front(&served.url, move |method, target, status, body| {
        let says = *says.lock().unwrap();
        says.and_then(|f| f(method, target)).map_or((status, body), |(status, body)| (status, body.as_bytes().to_vec()))
    }), instead)
}

/// Its control plane as one that refuses, without doing it, what `says` answers.
fn refusing(served: &Served) -> (String, Instead) {
    let instead = Instead::default();
    let says = instead.clone();
    (superci_testkit::front_refusing(&served.url, move |method, target| {
        let says = *says.lock().unwrap();
        says.and_then(|f| f(method, target)).map(|(status, body)| (status, body.as_bytes().to_vec()))
    }), instead)
}

/// What is wrong as it starts is said there, and it serves all the same: an address others can listen in on, whom it knows
/// lost, its key ended with nobody signed in to its cloud to make another. What it was set up with lost is no server.
#[test]
fn what_is_wrong_as_it_starts_is_said() {
    let (served, home) = ci();
    let mut t = common::team(&home, "http://ci.acme.dev", &[FRESH]);
    t.says("This address is not https: whoever is on the way to it can read what people sign in with.");
    let mut ann = set_up(&served, &mut t);
    assert_eq!(ann.holds().into_keys().collect::<Vec<_>>(), ["superci-team"]);
    t.child.kill().unwrap();
    let folder = home.join("workspaces/default");
    std::fs::write(folder.join("team-state.json"), "{").unwrap();
    let mut t = common::team(&home, "http://ci.acme.dev", &[FRESH]);
    assert!(t.says("Everybody signs in again.").contains("team-state.json cannot be read"));
    ann.at(&t);
    assert_eq!((ann.get("/").to(), ann.signs_in(&served, "github", "ann").to()), ("/signin", "/"));

    // Its key ended, and its cloud's sign-in with it.
    let (key, own) = (its_keys(&served), served.key.clone());
    t.child.kill().unwrap();
    assert_eq!(asks(&served, "DELETE", &format!("/keys/{}", key[0]), &own, Value::Null).0, 200);
    std::fs::remove_file(folder.join("sign-ins.json")).unwrap();
    let mut t = common::team(&home, "http://ci.acme.dev", &[FRESH]);
    t.says("Its control plane does not take this server's key.");
    ann.at(&t);
    assert_eq!(who(&ann), is("Ann Smith", "Admin"));
    // (Nobody signs in there any more: set up again, it says the same.)
    t.child.kill().unwrap();
    let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("team.json")).unwrap()).unwrap();
    kept.as_object_mut().unwrap().remove("github");
    std::fs::write(folder.join("team.json"), kept.to_string()).unwrap();
    let mut t = common::team(&home, "http://ci.acme.dev", &[FRESH]);
    let v = begins(&mut t);
    assert!(v.get("/setup").words().contains("Its control plane does not answer this server:"), "{}", v.get("/setup").words());

    t.child.kill().unwrap();
    std::fs::write(folder.join("team.json"), "{").unwrap();
    says(&home, "server --url=http://ci.acme.dev --listen=127.0.0.1:0 --workspace=default", 1, "team.json cannot be read");
}

/// What nobody's browser sends, or an old one: each has its answer, and none of it does anything.
#[test]
fn what_is_asked_oddly_is_answered() {
    let (served, home) = ci();
    let mut t = common::team(&home, "https://ci.tail1.ts.net", &[FRESH]);
    // Another link than the one it printed; and a browser that holds what it was not given.
    let v = Visitor::of(&t);
    let r = v.get("/setup?k=another");
    assert!(r.status == 410 && r.words().contains("This link is over"), "{}", r.words());
    let ann = begins(&mut t);
    v.hold("__Host-superci-team-setup", "another");
    v.hold("__Host-superci-team", "another");
    assert_eq!((v.get("/setup").to(), v.post("/signin/end", &[]).to(), ann.get("/setup").status, ann.get("/setup/nowhere").status), ("/signin?next=%2Fsetup", "/signin", 200, 404));
    let v = Visitor::of(&t);
    assert_eq!((v.get("/favicon.ico").status, v.get("/setup/github").to()), (403, "/signin?next=%2Fsetup%2Fgithub"));
    assert_eq!((v.asks("GET", "nowhere", &[], b"").status, v.asks("GET", "http://ci.acme.dev/", &[], b"").status), (400, 400));
    drop(std::net::TcpStream::connect(("127.0.0.1", t.port)).unwrap());

    // Told that it did not go through there, in GitHub's and GitLab's words.
    let said = |v: &Visitor, state: &str, at: &str, more: &str| { let r = v.get(&format!("{at}?state={state}{more}")); (r.status, r.words()) };
    let state = |to: &str| url::Url::parse(to).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.into_owned();
    let form = ann.post("/setup/github", &[("org", "acme")]);
    let of = form.body.split_once("state=").unwrap().1.split(['"', '&']).next().unwrap().to_string();
    let (status, words) = said(&ann, &of, "/signin/github/made", "&error=access_denied&error_description=You+said+no.");
    assert!(status == 400 && words.contains("This did not work") && words.contains("GitHub said: You said no.") && words.contains("Back to set-up"), "{status} {words}");
    let form = ann.post("/setup/github", &[("org", "acme")]);
    // (Another state, none, and an answer of another kind than was asked for.)
    for wrong in ["another", ""] { let v = Visitor::of(&t); ann.holds().iter().for_each(|(k, held)| v.hold(k, held)); let (status, words) = said(&v, wrong, "/signin/github/made", ""); assert!(status == 400 && words.contains("This sign-in is over"), "{status} {words}") }
    let v = Visitor::of(&t);
    ann.holds().iter().for_each(|(k, held)| v.hold(k, held));
    let of = form.body.split_once("state=").unwrap().1.split(['"', '&']).next().unwrap().to_string();
    let (status, words) = said(&v, &of, "/signin/gitlab/done", "&code=c0de");
    assert!(status == 400 && words.contains("What came back is not what was asked for"), "{status} {words}");
    let made = ann.get(&served.github.makes(&form.body));
    assert_eq!(ann.get(&served.github.installs(made.to(), "ann")).to(), "/");

    assert_eq!(ann.post("/setup/gitlab", &GROUP).to(), "/setup");
    let ben = Visitor::of(&t);
    let to = ben.get("/signin/gitlab").to().to_string();
    let (status, words) = said(&ben, &state(&to), "/signin/gitlab/done", "&error=access_denied");
    assert!(status == 400 && words.contains("You are not signed in") && words.contains("GitLab said: access_denied."), "{status} {words}");
    // Tailscale says who they are, and nobody signs in with it here.
    let mut dana = Visitor::of(&t);
    dana.adds = vec![("tailscale-user-login".into(), "dana@acme.dev".into()), ("tailscale-user-name".into(), "Dana Ruiz".into())];
    let r = dana.post("/signin/tailscale", &[]);
    assert!(r.status == 403 && r.words().contains("Tailscale does not say who you are"), "{} {}", r.status, r.words());
    // Taken away while somebody is on their way there.
    let to = ben.get("/signin/gitlab").to().to_string();
    let back = served.gitlab.signs_in(&to, "finn");
    assert_eq!(ann.post("/setup/remove", &[("with", "gitlab")]).to(), "/setup");
    let r = ben.get(&back);
    assert!(r.status == 400 && r.words().contains("People do not sign in with GitLab here any more"), "{} {}", r.status, r.words());

    // Added by hand: whoever could not sign in is not, and says why.
    for (with, login, says) in [("github", "cyd", "cyd is not in acme on GitHub, and only its members can sign in here. Invite them there first."), ("gitlab", "finn", "People do not sign in with GitLab here yet."), ("tailscale", "ben@acme.dev", "People do not sign in with Tailscale here yet."), ("github", "no one!", "")] {
        let r = ann.post("/people/add", &[("with", with), ("login", login), ("role", "viewer")]);
        assert!(r.status >= 400 && r.words().contains(says) && person(&served, login).is_null(), "{with} {login}: {} {}", r.status, r.words());
    }
}

/// As many as it answers at once are open and say nothing: the next is turned away, and once they are gone it answers.
#[cfg(target_os = "linux")]
#[test]
fn more_than_it_answers_at_once_are_turned_away() {
    let (_served, home) = ci();
    let t = common::team(&home, AT, &[FRESH]);
    let open: Vec<_> = (0..256).map(|_| std::net::TcpStream::connect(("127.0.0.1", t.port)).unwrap()).collect();
    let answers = || Visitor::of(&t).get("/health").status;
    assert!(comes_to(|| answers() == 0));
    drop(open);
    assert!(comes_to(|| answers() == 200), "{:?}", t.heard());
}

/// A stranger who keeps connections open leaves room for the others: so many of one network, by what the proxy says of it.
/// Whoever is signed in is answered from there too.
#[test]
fn one_network_does_not_take_every_connection() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let mut ann = set_up(&served, &mut t);
    let from = |v: &Visitor, network: &str| v.asks("GET", "/signin", &[("x-forwarded-for", network)], b"").status;
    let slow = b"POST /setup/open HTTP/1.1\r\nHost: ci.acme.dev\r\nX-Forwarded-For: 198.51.100.7, 203.0.113.9\r\nContent-Length: 9\r\n\r\nk=";
    let begins = || { let mut c = std::net::TcpStream::connect(("127.0.0.1", t.port)).unwrap(); std::io::Write::write_all(&mut c, slow).unwrap(); c };
    let mut open: Vec<_> = (0..32).map(|_| begins()).collect();
    // (Whoever asks before all of these are counted has the place of one of them, which is refused in its stead: one more.)
    assert!(comes_to(|| {
        let r = Visitor::of(&t).asks("GET", "/signin", &[("x-forwarded-for", "192.0.2.1, 203.0.113.9, 10.0.0.1")], b"");
        if r.status != 429 { open.push(begins()) }
        r.status == 429 && r.words().contains("Too many at once")
    }), "{:?}", t.heard());
    assert_eq!((from(&Visitor::of(&t), "198.51.100.7"), from(&Visitor::of(&t), "")), (200, 200));
    ann.adds.push(("x-forwarded-for".into(), "203.0.113.9".into()));
    assert_eq!(ann.get("/").status, 200);
    drop(open);
    assert!(comes_to(|| from(&Visitor::of(&t), "203.0.113.9") == 200), "{:?}", t.heard());
}

/// A stranger who has as many computers waiting as may be does not keep a teammate's from joining.
#[test]
fn a_stranger_does_not_take_every_place_to_join() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[]);
    set_up(&served, &mut t);
    let v = Visitor::of(&t);
    let joins = |network: &str, body: &[u8]| v.asks("POST", "/join", &[("x-forwarded-for", network), ("content-type", "application/json")], body);
    for i in 0..20 { assert_eq!(joins(&format!("198.51.100.{i}, 203.0.113.9"), format!(r#"{{"name":"box","from":"192.0.2.{i}"}}"#).as_bytes()).status, 200) }
    let r = joins("203.0.113.9", br#"{"name":"box"}"#);
    assert!(r.status == 429 && r.body.contains("Too many computers are waiting"), "{} {}", r.status, r.body);
    assert_eq!((joins("198.51.100.1", br#"{"name":"box"}"#).status, joins("198.51.100.1", b"[1]").status), (200, 400));
}

/// Somebody sees where they are signed in, and signs out of a browser they no longer have; nobody else's sign-in is theirs
/// to see or to end.
#[test]
fn somebody_signs_out_where_they_no_longer_are() {
    const MAC: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";
    const PHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 26_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.1 Mobile/15E148 Safari/604.1";
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[]);
    let ann = set_up(&served, &mut t);
    let on = |t: &Team, login: &str, agent: &str| {
        let mut v = Visitor::of(t);
        v.adds.push(("user-agent".into(), agent.into()));
        assert_eq!(v.signs_in(&served, "github", login).status, 303);
        v
    };
    let (mut mac, mut phone, lost, mut other) = (on(&t, "ben", MAC), on(&t, "ben", PHONE), on(&t, "ben", "a-robot"), on(&t, "ann", MAC));
    let access = |v: &Visitor| part(v, ACCESS);
    // The names of those a page has to end, in the order it has them; and what it says of them.
    let ids = |v: &Visitor| -> Vec<String> { access(v).split(r#"action="/signin/elsewhere""#).skip(1).map(|p| p.split(r#"name="id" value=""#).nth(1).unwrap().split('"').next().unwrap().to_string()).collect() };
    let says = words(&access(&mac));
    for part in ["Where you are signed in", "Chrome on a Mac", "This browser", "Safari on an iPhone", "A browser", "GitHub · signed in just now · last used just now", "Sign out everywhere else"] { assert!(says.contains(part), "{part}: {says}") }
    assert_eq!(ids(&mac).len(), 3);
    assert!(ids(&other).len() == 2 && !words(&access(&other)).contains("iPhone"));
    // What a page calls a sign-in is not what lets anybody in.
    let (thief, cookie, all) = (Visitor::of(&t), mac.holds().into_iter().next().unwrap().0, ids(&mac));
    for id in &all { thief.hold(&cookie, id); assert_eq!(thief.get("/").status, 303); }
    // Somebody else ends none of them, not even by its name.
    for id in all.iter().filter(|id| !id.is_empty()) { assert_eq!(other.post("/signin/elsewhere", &[("id", id)]).to(), ACCESS); }
    assert!([&mac, &phone, &lost, &other, &ann].iter().all(|v| v.get("/").status == 200));
    // One: the last signed in on stands first (after the button for all of them).
    assert_eq!(mac.post("/signin/elsewhere", &[("id", &all[1])]).to(), ACCESS);
    assert_eq!((mac.get("/").status, phone.get("/").status, lost.get("/").status), (200, 200, 303));
    // Signed in to again, a browser is there once.
    assert_eq!(phone.signs_in(&served, "github", "ben").status, 303);
    assert_eq!(ids(&mac).len(), 2);
    let t = again(&mut t, &home, AT, &[]);
    (mac.at(&t), phone.at(&t), other.at(&t));
    assert_eq!(mac.post("/signin/elsewhere", &[]).to(), ACCESS);
    assert_eq!((mac.get("/").status, phone.get("/").status, other.get("/").status), (200, 303, 200));
    assert!(ids(&mac).is_empty() && !words(&access(&mac)).contains("everywhere else"));
    // Another site cannot, and nobody signed out can.
    assert_eq!((mac.asks("POST", "/signin/elsewhere", &[("sec-fetch-site", "cross-site")], b"").status, Visitor::of(&t).post("/signin/elsewhere", &[]).status), (403, 403));
}

/// Somebody's pages are kept ready for half an hour after they last looked, and made again when they come back.
#[test]
fn whoever_was_away_for_a_while_finds_everything_as_it_was() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_LATER", &later)]);
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    assert!(first(&ben).contains("Overview") && first(&ann).contains("Overview"));
    common::later(&home, 31 * 60_000);
    assert_eq!((who(&ann), who(&ben)), (is("Ann Smith", "Admin"), is("Ben Okafor", "Viewer")));
    assert!(first(&ben).contains("Overview"));
}

/// Its control plane went back to one that keeps no people, or says what nobody understands, or moved: whoever is in stays,
/// started again it says what is wrong, and at the other address it goes on with the key it has.
#[test]
fn a_control_plane_that_answers_otherwise_is_said_and_one_that_moved_is_gone_along_with() {
    let (served, home) = ci();
    let (at, instead) = in_front(&served);
    common::kept_at(&home, &at);
    let mut t = common::team(&home, AT, &[FRESH]);
    let mut ann = set_up(&served, &mut t);
    let key = its_keys(&served);
    let answers: [fn(&str, &str) -> Option<(u16, &'static str)>; 2] = [|_, target| target.starts_with("/people").then_some((404, r#"{"error":"Not found"}"#)), |_, target| target.starts_with("/people").then_some((200, "{}"))];
    for says in answers {
        *instead.lock().unwrap() = Some(says);
        t = again(&mut t, &home, AT, &[FRESH]);
        t.says("Its control plane is from before it kept people: update it first.");
        ann.at(&t);
        assert_eq!(who(&ann), is("Ann Smith", "Admin"));
        // (Nobody is let in by it, nor is another way to sign in added.)
        let r = Visitor::of(&t).signs_in(&served, "github", "ben");
        assert!(r.status == 503 && r.words().contains("The CI does not answer"), "{} {}", r.status, r.words());
        // (What it answers with 200 it took.)
        if says("POST", "/people/access").is_some_and(|(status, _)| status == 200) { continue }
        let r = ann.post("/setup/gitlab", &GROUP);
        assert!(r.status == 400 && r.words().contains("This did not work"), "{} {}", r.status, r.words());
        assert!(!Visitor::of(&t).get("/signin").words().contains("GitLab"));
    }
    *instead.lock().unwrap() = None;
    // The same control plane at another address, as after a move.
    let (moved, _) = in_front(&served);
    t.child.kill().unwrap();
    common::kept_at(&home, &moved);
    let t = common::team(&home, AT, &[FRESH]);
    ann.at(&t);
    assert_eq!((who(&ann), its_keys(&served)), (is("Ann Smith", "Admin"), key));
    assert!(std::fs::read_to_string(home.join("workspaces/default/team.json")).unwrap().contains(&moved));
}

/// How often the control plane was told where the dashboard is, and whether it takes that.
static TOLD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static TAKES: AtomicBool = AtomicBool::new(false);

/// Where the dashboard is, is said until the control plane takes it, and no more after that: whoever joins is sent there.
#[test]
fn where_it_is_is_said_until_the_control_plane_takes_it() {
    let (served, home) = ci();
    let (at, instead) = refusing(&served);
    common::kept_at(&home, &at);
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    set_up(&served, &mut t);
    let is_at = || asks(&served, "GET", "/people", &served.key, Value::Null).1["access"]["at"].clone();
    assert!(comes_to(|| is_at() == AT), "{}", is_at());
    *instead.lock().unwrap() = Some(|method, target| {
        if (method, target) != ("POST", "/people/access") { return None }
        TOLD.fetch_add(1, Ordering::SeqCst);
        (!TAKES.load(Ordering::SeqCst)).then_some((500, "{}"))
    });
    let t = again(&mut t, &home, "https://two.acme.dev", &[FRESH, HOUR]);
    assert!(comes_to(|| TOLD.load(Ordering::SeqCst) >= 2), "{:?}", t.heard());
    assert_eq!(is_at(), AT);
    TAKES.store(true, Ordering::SeqCst);
    assert!(comes_to(|| is_at() == "https://two.acme.dev"), "{:?}", t.heard());
    let told = TOLD.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!(TOLD.load(Ordering::SeqCst), told);
}

/// A control plane that does not take the workspace's key yet is not an old one: said, with what to do, and gone on with once
/// it does.
#[test]
fn a_control_plane_that_does_not_take_its_key_yet_is_said_and_waited_for() {
    let (served, home) = ci();
    let (at, instead) = refusing(&served);
    common::kept_at(&home, &at);
    *instead.lock().unwrap() = Some(|method, target| (method == "POST" && target == "/keys").then_some((401, "{}")));
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    t.says("Its control plane does not answer now: it does not take this workspace's key yet. Sign in again where it runs, on its page under Providers.");
    assert!(its_keys(&served).is_empty());
    *instead.lock().unwrap() = None;
    assert!(comes_to(|| its_keys(&served).len() == 1), "{:?}", t.heard());
    set_up(&served, &mut t);
}

/// GitHub not answering for a moment is its own to get over: an Admin reads of it after two hours, not at once.
#[test]
fn a_service_that_does_not_answer_for_a_moment_is_not_said_to_an_admin() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_HOUR_MS", "3000")]);
    let ann = set_up(&served, &mut t);
    served.github.fail("GET", "/orgs/acme/members", 502, "Server Error");
    let began = t.heard().len();
    assert!(comes_to(|| t.heard()[began..].iter().any(|l| l.contains("502"))), "{:?}", t.heard());
    let warned = || first(&ann).contains("Whoever leaves meanwhile stays in here.");
    assert!(!warned(), "{}", first(&ann));
    assert!(comes_to(warned), "{:?}", t.heard());
}

/// Its key is renewed half way through its time, and the one before it ended a day later: each as soon as the control plane
/// takes it, and with the one it has until then.
#[test]
fn its_key_is_renewed_and_the_one_before_it_ended_as_soon_as_that_is_taken() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_HOUR_MS", "2400"), ("SUPERCI_LATER", &later)]);
    set_up(&served, &mut t);
    let first = its_keys(&served);
    let answers = |yes: bool| served.down.store(!yes, Ordering::SeqCst);
    answers(false);
    common::later(&home, 46 * DAY_MS);
    std::thread::sleep(Duration::from_millis(1_500));
    let kept = || serde_json::from_str::<Value>(&std::fs::read_to_string(home.join("workspaces/default/team.json")).unwrap()).unwrap()["key"].clone();
    assert_eq!(kept()["id"], first[0].as_str());
    answers(true);
    assert!(comes_to(|| kept()["before"] == first[0].as_str()), "{} {:?}", kept(), t.heard());
    // (A day of it, of which an hour and more goes by here: what began with the one before ends with it.)
    std::thread::sleep(Duration::from_millis(3_500));
    assert!(kept()["before"] == first[0].as_str() && its_keys(&served).contains(&first[0]), "{} {:?}", kept(), t.heard());
    answers(false);
    common::later(&home, 60_000);
    std::thread::sleep(Duration::from_millis(1_500));
    assert_eq!(kept()["before"], first[0].as_str());
    answers(true);
    assert!(comes_to(|| kept()["before"].is_null()) && !its_keys(&served).contains(&first[0]), "{} {:?}", kept(), t.heard());
}

/// Where it joins answers what no CI does, or its code is over, or the control plane is not to be reached from here: each is
/// said, and nothing is kept.
#[test]
fn what_is_no_ci_is_not_joined() {
    let served = serve(|_| {});
    served.connect_github();
    lives(&served);
    let home = common::signed_in(&served);
    says(&home, "people create github ann --role=admin", 0, "ann is in, as an Admin.");
    let anns = computer(&served);
    let instead = |of: &'static str, status: u16, change: fn(&mut Value)| superci_testkit::front(&served.url, move |_, target, was, body| {
        if target != of { return (was, body) }
        let mut v = serde_json::from_slice(&body).unwrap_or_default();
        change(&mut v);
        (if status == 0 { was } else { status }, v.to_string().into_bytes())
    });
    let no_ci = instead("/join", 0, |v| *v = json!({ "hello": "there" }));
    says(&anns, &format!("join {no_ci} --no-browser"), 1, "There is no CI to join at");
    let broken = instead("/join", 500, |v| *v = json!("Internal error"));
    says(&anns, &format!("join {broken} --no-browser"), 1, "There is no CI to join at");
    // (A code that is over at once.)
    let over = instead("/join", 0, |v| v["until_ms"] = 1.into());
    says(&anns, &format!("join {over} --no-browser"), 1, "was not approved in time: `superci join ");
    let approves = |code: &str| { says(&home, &format!("people approve {code} --as=ann"), 0, "works as Ann Smith now."); };
    // Approved, and its control plane is where this computer cannot reach it.
    let away = instead("/join/poll", 0, |v| if v["key"].is_string() { v["plane"] = "http://127.0.0.1:1".into(); v["plane_id"] = superci_testkit::PLANE.into() });
    let (ended, said, errors) = joins(&anns, &away, &[], approves);
    assert!(ended == 1 && errors.contains("Approved, but the control plane at http://127.0.0.1:1 does not answer from this computer."), "{ended} {said}{errors}");
    assert!(!anns.join("workspaces").exists());
    // (What it says besides the answer is of no matter: where it is approved is an address, or none is said.)
    let odd = instead("/join", 0, |v| v["at"] = "nowhere".into());
    let (ended, said, errors) = joins(&anns, &odd, &[], approves);
    assert!(ended == 0 && said.contains("superci people approve"), "{ended} {said}{errors}");
}

/// A dashboard on one's own computer whose control plane keeps no people, or breaks off, or is not there yet: each is said
/// for what it is.
#[test]
fn what_is_changed_where_no_people_are_kept_is_said_not_to_be() {
    let (served, home) = ci();
    let (at, instead) = in_front(&served);
    common::kept_at(&home, &at);
    let (_child, link) = common::dashboard_with(&home, &[FRESH]);
    common::part(&link, "/?p=settings&tab=access&fragment=1");
    let changes = || { let r = common::post(&link, "/people/role", &[("id", "gh:11"), ("role", "viewer")]); (r.0, words(&r.2)) };
    let answers: [(fn(&str, &str) -> Option<(u16, &'static str)>, u16, &str); 3] = [
        (|_, target| target.starts_with("/people").then_some((404, "")), 404, "This control plane keeps no people yet: update it first."),
        (|_, target| target.starts_with("/people").then_some((500, "")), 502, "The control plane answered 500. Look at how it is now, and try again."),
        (|_, target| target.starts_with("/people").then_some((500, r#"{"error":"The store did not answer"}"#)), 502, "The store did not answer")];
    for (says, status, words) in answers {
        *instead.lock().unwrap() = Some(says);
        let r = changes();
        assert!(r.0 == status && r.1.contains(words), "{r:?}");
    }
    *instead.lock().unwrap() = Some(|_, target| (target == "/people").then_some((200, "{}")));
    for line in ["people list", "people update ann --role=viewer", "people delete ann --confirm", "people approve BCDF-GHJK --as=ann"] { says(&home, line, 1, "This control plane keeps no people yet: `superci planes update` first."); }
    // No control plane at all: nobody to join, and nobody to change.
    let before = common::aws_only(&superci_testkit::Aws::serve());
    for line in ["people list", "people create github ann --role=viewer", "people update ann --role=viewer", "people delete ann --confirm", "people approve BCDF-GHJK --as=ann"] { says(&before, line, 1, "There is no control plane yet."); }
    let nothing = computer(&served);
    let (_other, link) = common::dashboard_args(&nothing, &[], &[FRESH]);
    let r = common::get(&link, "/join?code=BCDF-GHJK");
    assert!(words(&r.2).contains("This CI has no control plane yet."), "{} {} {}", r.0, r.1, words(&r.2));
    let r = common::post(&link, "/people/add", &[("with", "github"), ("login", "ann"), ("role", "viewer")]);
    assert!(r.0 >= 400 && !words(&r.2).is_empty(), "{} {}", r.0, words(&r.2));
}

/// Whoever sets it up may end that, or take back the only way there is before anybody has signed in with it.
#[test]
fn whoever_sets_it_up_takes_back_what_they_began() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let v = begins(&mut t);
    // (What is no GitHub is said; one of the team's own is where the form may go on to.)
    let r = v.post("/setup/github", &[("org", "acme"), ("host", "not a host")]);
    assert!(r.status == 400 && r.words().contains("not a host is not a host name"), "{}", r.words());
    let r = v.post("/setup/github", &[("org", "a/b"), ("host", "github.acme.dev")]);
    assert!(r.status == 400 && r.header("content-security-policy").contains("form-action 'self' https://github.com https://github.acme.dev;"), "{:?}", r.headers);
    // GitHub's page left again, with nothing made there.
    let form = v.post("/setup/github", &[("org", "acme")]);
    let made = served.github.makes(&form.body);
    let state = url::Url::parse(&made).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.into_owned();
    let r = v.get(&format!("/signin/github/made?error=access_denied&state={state}"));
    assert!(r.status == 400 && r.words().contains("This did not work GitHub said: access_denied. Back to set-up"), "{} {}", r.status, r.words());
    assert_eq!(v.post("/setup/gitlab", &GROUP).to(), "/setup");
    assert_eq!(v.post("/setup/remove", &[("with", "gitlab")]).to(), "/setup");
    assert!(!Visitor::of(&t).get("/signin").words().contains("GitLab"));
    // (The dashboard's own are answered meanwhile, as to whoever looks after it.)
    assert_eq!((v.get("/job/tests").status, v.post("/workflows/check", &[("yaml", "jobs: {}")]).status), (400, 303));
    // (What a group is called now is for whoever is signed in to say: there is nobody yet.)
    assert_eq!(v.post("/setup/gitlab/group", &[("group", "acme")]).status, 404);
    let r = v.post("/setup/end", &[]);
    assert!(r.status == 200 && r.words().contains("Set-up has ended"), "{} {}", r.status, r.words());
    assert_eq!(v.get("/setup").to(), "/signin?next=%2Fsetup");
}

/// An Admin who is signed in adds GitHub, and stays who they are; what was begun meanwhile and comes back later is told how
/// it is now.
#[test]
fn what_comes_back_to_a_way_that_changed_meanwhile_is_told_so() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let eve = begins(&mut t);
    assert_eq!((eve.post("/setup/gitlab", &GROUP).to(), eve.signs_in(&served, "gitlab", "eve").to()), ("/setup", "/"));
    assert_eq!(eve.get("/signin?next=/setup").to(), "/setup");
    // In two browsers of hers, one after the other.
    let too = comes(&served, &t, "gitlab", "eve");
    let (one, two) = (eve.post("/setup/github", &[("org", "acme")]), too.post("/setup/github", &[("org", "acme")]));
    let (one, two) = (served.github.makes(&one.body), served.github.makes(&two.body));
    let install = eve.get(&one).to().to_string();
    assert_eq!(eve.get(&served.github.installs(&install, "ann")).to(), "/setup");
    assert_eq!(who(&eve), is("Eve Park", "Admin"));
    let r = too.get(&two);
    assert!(r.status == 400 && r.words().contains("People sign in with GitHub already."), "{} {}", r.status, r.words());
    // One who is signed in goes to sign in again, and is told no there: they are not told of set-up.
    assert_eq!(eve.post("/setup/gitea", &AT_GITEA).to(), "/setup");
    for (with, says) in [("github", "GitHub said: no."), ("gitlab", "GitLab said: no."), ("gitea", "Gitea said: no.")] {
        let to = eve.get(&format!("/signin/{with}")).to().to_string();
        let state = url::Url::parse(&to).unwrap().query_pairs().find(|(k, _)| k == "state").unwrap().1.into_owned();
        let r = eve.get(&format!("/signin/{with}/done?error=no&state={state}"));
        assert!(r.status == 400 && r.words().contains(&format!("You are not signed in {says} Back")), "{} {}", r.status, r.words());
    }
    // Signed out while GitHub makes an App, it is made for nobody.
    let form = eve.post("/setup/github", &[("org", "acme")]);
    assert!(form.status == 400, "{}", form.words());
    // On the way to sign in when that way is taken out.
    let ben = Visitor::of(&t);
    let back = served.github.signs_in(ben.get("/signin/github").to(), "ben");
    let cyd = Visitor::of(&t);
    let from_gitlab = served.gitlab.signs_in(cyd.get("/signin/gitlab").to(), "finn");
    assert_eq!(eve.post("/setup/remove", &[("with", "github")]).to(), "/setup");
    let r = ben.get(&back);
    assert!(r.status == 400 && r.words().contains("People do not sign in with GitHub here any more"), "{} {}", r.status, r.words());
    assert_eq!(cyd.get(&from_gitlab).to(), "/");
}

/// GitHub or GitLab lets nobody in for a moment: whoever comes back from there waits on a page that asks again by itself,
/// and begins nothing anew. The App GitHub just made is theirs to have once, so that waits too. (GitHub answers 429 now and
/// then: it counts what it is asked by the address, and where many servers are hosted they have one in common.)
#[test]
fn whoever_comes_back_while_github_or_gitlab_is_busy_waits_and_is_let_in() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH]);
    let waits = |v: &Visitor, at: &str, says: &str| for _ in 0..2 {
        let r = v.get(at);
        assert_eq!((r.status, r.header("refresh"), r.header("retry-after")), (503, "3", "3"), "{at}: {}", r.words());
        assert!(r.words().contains(&format!("One moment {says} Leave this page open: it goes on by itself. Trying again")), "{}", r.words());
    };
    let ann = begins(&mut t);
    let form = ann.post("/setup/github", &[("org", "acme")]);
    let made = served.github.makes(&form.body);
    served.github.fail("POST", "/conversions", 503, "Service Unavailable");
    waits(&ann, &made, "GitHub is busy (it answered 503), and lets nobody in for a moment.");
    served.github.fail_none();
    let back = served.github.installs(ann.get(&made).to(), "ann");
    served.github.fail("POST", "/login/oauth/access_token", 429, "Too Many Requests");
    waits(&ann, &back, "GitHub is busy (it answered 429), and lets nobody in for a moment.");
    served.github.fail_none();
    assert_eq!((ann.get(&back).to(), who(&ann)), ("/", is("Ann Smith", "Admin")));
    assert_eq!(ann.post("/setup/gitlab", &GROUP).to(), "/setup");
    let finn = Visitor::of(&t);
    let back = served.gitlab.signs_in(finn.get("/signin/gitlab").to(), "finn");
    served.gitlab.fail("POST", "/oauth/token", 502);
    waits(&finn, &back, "GitLab is busy (it answered 502), and lets nobody in for a moment.");
    served.gitlab.fail_none();
    assert_eq!(finn.get(&back).to(), "/");
    // Their code is spent once it was taken: who they are is asked again there and then.
    let ben = Visitor::of(&t);
    let back = served.github.signs_in(ben.get("/signin/github").to(), "ben");
    let asked = || served.github.asked.lock().unwrap().iter().filter(|a| *a == "GET https://api.github.com/user").count();
    let before = asked();
    served.github.fail("GET", "https://api.github.com/user", 502, "Server Error");
    std::thread::scope(|s| {
        s.spawn(|| { assert!(comes_to(|| asked() > before)); served.github.fail_none() });
        assert_eq!(ben.get(&back).to(), "/");
    });
    // And when that goes on, they are told, and begin again.
    let back = served.github.signs_in(ben.get("/signin/github?again=1").to(), "ben");
    served.github.fail("GET", "https://api.github.com/user", 502, "Server Error");
    let r = ben.get(&back);
    assert!(r.status == 400 && r.words().contains("GitHub did not say who you are: Server Error."), "{} {}", r.status, r.words());
}

/// Nobody but Eve is left who could say what the group is called: when she leaves it, that waits for a day too.
#[test]
fn the_only_admin_who_leaves_a_gitlab_group_is_not_out_at_once() {
    let (served, home) = ci();
    let later = home.join("later-ms").display().to_string();
    let mut t = common::team(&home, AT, &[FRESH, HOUR, ("SUPERCI_LATER", &later)]);
    let eve = begins(&mut t);
    assert_eq!((eve.post("/setup/gitlab", &GROUP).to(), eve.signs_in(&served, "gitlab", "eve").to()), ("/setup", "/"));
    served.gitlab.somebody(21, "eve", "Eve Park", None);
    assert!(comes_to(|| t.heard().iter().any(|l| l.contains("nobody who came in from acme is in it any more"))), "{:?}", t.heard());
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(who(&eve), is("Eve Park", "Admin"));
    // In it again, an Admin says all the same that it is still their group: another may have its name by then.
    served.gitlab.somebody(21, "eve", "Eve Park", Some("owner"));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(who(&eve) == is("Eve Park", "Admin") && first(&eve).contains("GitLab says that nobody"), "{}", first(&eve));
    assert_eq!(is_called(&eve, "acme").to(), "/setup");
    assert!(!first(&eve).contains("GitLab says that nobody"), "{}", first(&eve));
}

/// GitLab says that Eve has left, and then does not say of Finn: that is not everybody, so nobody is out yet.
#[test]
fn half_an_answer_of_gitlabs_puts_nobody_out() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    let ann = set_up(&served, &mut t);
    assert_eq!(ann.post("/setup/gitlab", &GROUP).to(), "/setup");
    // (A code that GitLab did not give is no sign-in.)
    let v = Visitor::of(&t);
    let back = served.gitlab.signs_in(v.get("/signin/gitlab").to(), "eve");
    let r = v.get(&back.replace("code=", "code=x"));
    assert!(r.status == 400 && r.words().contains("GitLab does not take the code it came back with: start again"), "{} {}", r.status, r.words());
    let (eve, finn) = (comes(&served, &t, "gitlab", "eve"), comes(&served, &t, "gitlab", "finn"));
    // (Whoever is asked about as Finn is nobody GitLab knows by then.)
    served.gitlab.somebody(22, "finn-b", "Finn Berg", Some("developer"));
    served.gitlab.somebody(21, "eve", "Eve Park", None);
    // (Hour after hour: what GitLab gave for asking again is kept also when it does not say who that is.)
    assert!(comes_to(|| t.heard().iter().filter(|l| l.contains("GitLab does not say who is still in acme: ")).count() >= 3), "{:?}", t.heard());
    assert_eq!((who(&eve), who(&finn)), (is("Eve Park", "Admin"), is("Finn Berg", "Viewer")));
    assert!(!first(&ann).contains("GitLab says that nobody"), "{}", first(&ann));
    // (Said again, one of them has left, and the other is there.)
    served.gitlab.somebody(22, "finn", "Finn Berg", Some("developer"));
    t.says("Eve Park is no longer in gitlab.com/acme: they are out, with their keys.");
    assert_eq!((eve.get("/").to(), who(&finn)), ("/signin", is("Finn Berg", "Viewer")));
}

/// What one Admin does with the CI's control planes is so on everybody's pages.
#[test]
fn a_control_plane_one_admin_deletes_is_gone_for_the_others() {
    let (served, home) = ci();
    served.aws.put(&format!("/superci/{}/CONTAINERS", superci_testkit::PLANE), "off");
    let aws = served.aws.clone();
    let other = superci_testkit::serve_as("testplane0002", move |c| c.read_settings(&aws.settings("testplane0002")));
    for (k, v) in other.aws.settings("testplane0002") { served.aws.put(&format!("/superci/testplane0002/{k}"), &v) }
    let file = home.join("workspaces/default/sign-ins.json");
    let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    kept["planes_more"] = json!([{ "Aws": { "account_id": "111111111111", "region": "us-east-1", "url": other.url, "plane_id": "testplane0002", "label": "superci" } }]);
    kept["key"]["planes"] = json!(["testplane0001", "testplane0002"]);
    std::fs::write(&file, kept.to_string()).unwrap();
    served.aws.replaying(include_str!("../fixtures/aws/planes/delete.jsonl"), &[("http://new-plane.test", &other.url)]);
    let mut t = common::team(&home, AT, &[FRESH]);
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    assert_eq!(ann.post("/people/role", &[("id", "gh:12"), ("role", "admin")]).to(), ACCESS);
    let listed = |v: &Visitor| part(v, "/?p=planes").contains(&other.url);
    assert!(comes_to(|| listed(&ann) && listed(&ben)), "{}", words(&part(&ben, "/?p=planes")));
    // (How many there are, with no word of a workspace: a server has none.)
    let its = words(&part(&ann, "/?p=planes"));
    assert!(its.contains("2 deployments") && !its.contains("workspace"), "{its}");
    let r = ann.post("/plane/delete", &[("plane", "testplane0002")]);
    assert_eq!(r.status, 303, "{}", r.words());
    assert!(!listed(&ann) && !listed(&ben));
    assert_eq!((who(&ann), who(&ben), its_keys(&served).len()), (is("Ann Smith", "Admin"), is("Ben Okafor", "Admin"), 1));
}

/// A CI with a name of its own is joined by it, and the browser is opened where the code is approved; what cannot be kept is
/// said, and what one who works there may not do there is said to be done elsewhere.
#[test]
fn a_named_ci_is_joined_by_its_name_and_opens_the_page_that_approves() {
    let (served, home) = ci();
    let at = format!("http://localhost:{}", superci_testkit::free_port());
    let mut t = common::team(&home, &at, &[FRESH]);
    let ann = set_up(&served, &mut t);
    assert_eq!(ann.post("/name", &[("name", "Acme CI")]).status, 303);
    let anns = computer(&served);
    // (What a browser is here: a program that notes what it was given.)
    let (opens, opened) = (anns.join("opens"), anns.join("opened"));
    std::fs::write(&opens, format!("#!/bin/sh\necho \"$1\" >> '{}'\n", opened.display())).unwrap();
    std::process::Command::new("chmod").arg("+x").arg(&opens).status().unwrap();
    let mut c = common::command(&anns).args(["join", &at]).env("SUPERCI_PAUSE_MS", "50").env("SUPERCI_BROWSER", &opens).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let mut said = String::new();
    for l in BufReader::new(c.stdout.take().unwrap()).lines().map_while(Result::ok) {
        if let Some(code) = l.trim().strip_prefix("Your code: ") { approves(&ann)(code) }
        said += &(l + "\n");
    }
    assert!(c.wait().unwrap().success() && said.contains("This computer works in Acme CI as Ann Smith (Admin), until "), "{said}");
    assert!(anns.join("workspaces/acme-ci").is_dir());
    let o = common::command(&anns).arg("dashboard").env("SUPERCI_BROWSER", &opens).output().unwrap();
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains(&format!("Your team's dashboard: {at}")), "{o:?}");
    let opened = std::fs::read_to_string(&opened).unwrap();
    let opened: Vec<&str> = opened.lines().collect();
    assert!(opened.len() == 2 && opened[0].starts_with(&format!("{at}/join?code=")) && opened[1] == at, "{opened:?}");
    // Nowhere to keep it: approved, and said not to be kept.
    let more = computer(&served);
    let (ended, said, errors) = joins(&more, &at, &[], |code| { let _ = std::fs::remove_dir_all(more.join("workspaces")); std::fs::write(more.join("workspaces"), "").unwrap(); approves(&ann)(code) });
    assert!(ended == 1 && errors.contains("could not"), "{ended} {said}{errors}");
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_superci")).args(["join", &at, "--no-browser"]).env_remove("SUPERCI_HOME").env_remove("HOME").env_remove("USERPROFILE").output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("it has no home folder"), "{o:?}");
}

// ---- Everything there is, at its worst

/// Every route the program answers, as its own source has them: `("POST", "/a" | "/b")`, and set-up's `(false, "/setup/a")`.
fn its_routes() -> BTreeSet<(&'static str, String)> {
    let source = |file: &str| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(file)).unwrap();
    let mut out = BTreeSet::new();
    let mut takes = |text: &str, begins: &str, method: &'static str| for at in text.split(begins).skip(1) {
        for path in at.split(')').next().unwrap().split('|').filter_map(|p| p.trim().strip_prefix('"')?.strip_suffix('"')).filter(|p| p.starts_with('/')) { out.insert((method, path.to_string())); }
    };
    let dashboard = source("dashboard.rs");
    let dashboard = dashboard.split("\nmod tests {").next().unwrap();
    for method in ["GET", "POST"] { takes(dashboard, &format!("(\"{method}\", "), method) }
    takes(&source("team.rs"), "(false, ", "POST");
    for path in ["add", "role", "remove", "access", "key", "key/end", "computer"] { out.insert(("POST", format!("/people/{path}"))); }
    // (Other workspaces, which a team's server has none of; and what is asked by whoever is not signed in.)
    out.retain(|(_, p)| !p.starts_with("/workspaces") && !p.starts_with("/signin") && !p.starts_with("/join/") && p != "/setup/open");
    out
}

/// Every route as each role: what theirs is, is let through; everything else, also one somebody adds and says nothing of,
/// is refused in words, however its address is written. Whoever is not signed in gets nothing at all.
#[test]
fn every_route_there_is_is_refused_to_whoever_may_not() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_PAUSE_MS", "1")]);
    let ann = set_up(&served, &mut t);
    let (ben, nobody) = (comes(&served, &t, "github", "ben"), Visitor::of(&t));
    let mut routes = its_routes();
    assert!(routes.len() > 70, "{} {routes:?}", routes.len());
    let looks = ["GET /", "GET /job/view", "GET /job/raw", "GET /job/tests", "GET /run/artifact", "GET /workflows/idle", "GET /join", "POST /workflows/check", "POST /people/key", "POST /people/key/end", "POST /people/computer"];
    let operates = ["POST /run/cancel", "POST /caches/delete", "POST /images/forget", "POST /xcodes/again", "POST /hosts/clear"];
    // (The first page and a job's own are answered before the others.)
    for named in looks.iter().chain(&operates) { let (m, p) = named.split_once(' ').unwrap(); routes.insert((if m == "GET" { "GET" } else { "POST" }, p.into())); }
    let sends = |v: &Visitor, method: &str, path: &str| v.asks(method, path, &[("content-type", "application/x-www-form-urlencoded")], b"");
    for role in ["viewer", "operator"] {
        assert_eq!(ann.post("/people/role", &[("id", "gh:12"), ("role", role)]).to(), ACCESS);
        for (method, path) in &routes {
            let named = format!("{method} {path}");
            let may = looks.contains(&named.as_str()) || (role == "operator" && operates.contains(&named.as_str()));
            let r = sends(&ben, method, path);
            let refused = r.status == 403 && r.words().contains("can do this");
            assert_eq!(refused, !may, "{role}: {named}: {} {}", r.status, r.words());
        }
        // (The same, written otherwise: none of it is let through.)
        for path in ["/routing", "/plane/delete", "/people/role", "/setup/remove"] {
            for written in [format!("/{path}"), format!("{path}/"), format!("/x/..{path}"), format!("/.{path}"), path.to_uppercase(), path.replacen("/", "/%2e/", 1), format!("{path}?x=/people/key"), format!("{path};/people/key"), format!("{path}%00"), format!("{path}#/")] {
                let r = sends(&ben, "POST", &written);
                assert!([400, 403, 404].contains(&r.status), "{role}: {written}: {} {} {}", r.status, r.header("location"), r.words());
            }
        }
        assert_eq!((sends(&ben, "HEAD", "/connect/aws").status, sends(&ben, "HEAD", "/setup").status), (403, 403));
    }
    for (method, path) in &routes {
        let r = sends(&nobody, method, path);
        assert!(if *method == "GET" { r.header("location").starts_with("/signin") } else { r.status == 403 && r.words().contains("You are signed out") }, "{method} {path}: {} {} {}", r.status, r.header("location"), r.words());
    }
    assert_eq!((who(&ann), who(&ben)), (is("Ann Smith", "Admin"), is("Ben Okafor", "Operator")));
}

/// What is a secret in a file of SuperCI's: each text under a name that says so.
fn secrets_in(v: &Value, named: &str, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(o) => for (k, v) in o { secrets_in(v, &k.to_lowercase(), out) },
        Value::Array(a) => for v in a { secrets_in(v, named, out) },
        Value::String(s) if s.len() >= 12 && ["secret", "token", "pem", "password", "value", "refresh", "session", "key"].iter().any(|w| named.contains(w)) && !["access_key_id", "key_id", "token_id"].contains(&named) => { out.insert(s.clone()); }
        _ => {}
    }
}

/// No page, to anybody, an Admin too, nor a line of the server's log, has a secret in it that this server or its control plane keeps.
#[test]
fn no_page_and_no_line_of_its_log_has_a_secret_in_it() {
    let served = serve(|_| {});
    let (home, _) = common::everything(&served);
    lives(&served);
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_PAUSE_MS", "1")]);
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    let made = makes_key(&ann, "run", "deploy-bot");
    let mut secrets = BTreeSet::new();
    for file in ["sign-ins.json", "team.json", "team-state.json"] { secrets_in(&serde_json::from_str(&std::fs::read_to_string(home.join("workspaces/default").join(file)).unwrap()).unwrap(), "", &mut secrets) }
    secrets.extend([made, served.key.clone(), served.run_key.clone()]);
    secrets.extend([&ann, &ben].iter().flat_map(|v| v.holds().into_values()));
    assert!(secrets.len() >= 8, "{} secrets", secrets.len());
    for (v, whose) in [(&ann, "Ann"), (&ben, "Ben")] {
        let read = std::cell::RefCell::new(0);
        let (_, pages) = common::crawled_by(&|path| {
            let r = v.get(path);
            for s in &secrets { assert!(!r.body.contains(s.as_str()), "{whose}: {path} has a secret that begins with {}", &s[..6]) }
            *read.borrow_mut() += 1;
            r.body
        });
        assert!(pages.len() > 25 && *read.borrow() > 50, "{pages:?}");
    }
    for line in t.heard() { for s in &secrets { assert!(!line.contains(s.as_str()), "the log has a secret that begins with {}: {}", &s[..6], line.replace(s.as_str(), "…")) } }
}

/// Every form there is, sent with what no page of the dashboard's sends: nothing breaks, and nothing of it is ever a part of a
/// page (kept and shown later too).
#[test]
fn whatever_is_typed_into_any_form_breaks_nothing_and_is_only_ever_text() {
    let served = serve(|_| {});
    let (home, _) = common::everything(&served);
    lives(&served);
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_KEY_WAIT_S", "1")]);
    let ann = set_up(&served, &mut t);
    let ben = comes(&served, &t, "github", "ben");
    let source: String = ["dashboard.rs", "dashboard/people_view.rs", "dashboard/keys_view.rs", "dashboard/images_view.rs", "team.rs"].iter().map(|f| std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join(f)).unwrap()).collect();
    let fields: Vec<String> = source.split("field(\"").skip(1).map(|f| f.split('"').next().unwrap().to_string()).filter(|f| !f.is_empty() && f != "c").collect::<BTreeSet<_>>().into_iter().collect();
    assert!(fields.len() > 40, "{fields:?}");
    let long = "a".repeat(5_000);
    let odd = ["", "a", "<script>odd(1)</script>", "'\"><img src=x onerror=odd(1)>", "x' onmouseover='odd(1)", "javascript:odd(1)", "../../etc", "\u{0}\r\nset-cookie: odd=1", "\u{202e}Ž\u{1f980}", "-1", "0", "18446744073709551616", "NaN", "null", "{}", "[]", "on", "aws", "modal", "cloudflare", "github", "standard", "acme/app", "gh:12", long.as_str()];
    // (Those that end what the others are asked of come last.)
    let mut routes: Vec<String> = its_routes().into_iter().filter(|(m, _)| *m == "POST").map(|(_, p)| p).chain(["/people/add", "/people/role", "/people/remove", "/people/access", "/people/key", "/people/key/end", "/people/computer", "/join", "/join/poll", "/signin/tailscale"].map(String::from)).collect();
    let ends = |p: &str| ["/signout", "/plane/delete", "/plane/leave", "/plane/start-over", "/plane/move", "/setup/remove", "/setup/end", "/github/remove", "/gitlab/disconnect", "/gitea/disconnect"].contains(&p);
    routes.sort_by_key(|p| ends(p));
    let mut dice = 88_172_645_463_325_252u64;
    let mut below = |n: usize| { dice ^= dice << 13; dice ^= dice >> 7; dice ^= dice << 17; (dice >> 11) as usize % n };
    let raw = |body: &str| ["<script>odd(1)", "<img src=x onerror=odd(1)", "' onmouseover='odd(1)", "href=\"javascript:odd", "href='javascript:odd"].into_iter().find(|w| body.contains(w));
    let began = Instant::now();
    for path in &routes {
        for _ in 0..5 {
            let form: Vec<(&str, &str)> = (0..1 + below(7)).map(|_| (fields[below(fields.len())].as_str(), odd[below(odd.len())])).collect();
            let r = ann.post(path, &form);
            assert!(r.status >= 200 && !r.headers.iter().any(|(k, v)| k == "set-cookie" && v.starts_with("odd")), "{path} {form:?}: {} {:?} {:?}", r.status, r.headers, t.heard().iter().rev().take(4).collect::<Vec<_>>());
            if let Some(w) = raw(&r.body) { panic!("{path} {form:?} is answered with {w} as it was typed: {}", r.words()) }
            assert!(!r.header("location").starts_with("//") && !r.header("location").starts_with("javascript"), "{path} {form:?} leads to {}", r.header("location"));
        }
        assert!(began.elapsed() < Duration::from_secs(240), "{path}: {:?}", began.elapsed());
        let broke: Vec<String> = t.heard().into_iter().filter(|l| l.contains("panicked at")).collect();
        assert!(broke.is_empty(), "{path}: {broke:?}");
    }
    // What is asked of a page, the same; and every page after all that.
    for at in ["/?p=", "/?p=job&id=", "/?p=queue&name=", "/?p=provider&id=", "/?p=runs&find=", "/?p=settings&tab=", "/?usage=", "/?fragment=1&p=", "/join?code=", "/signin?next=", "/job/view?id=", "/job/raw?id=", "/run/artifact?name=", "/setup?k=", "/signin/github/done?state=&error=", "/signin/gitlab/done?error=x&error_description="] {
        for o in &odd { for v in [&ann, &ben] {
            let r = v.get(&format!("{at}{}", url::form_urlencoded::byte_serialize(o.as_bytes()).collect::<String>()));
            assert!(r.status >= 200 && raw(&r.body).is_none() && !r.header("location").starts_with("//"), "{at} {o}: {} {}", r.status, r.header("location"));
        } }
    }
    let _ = common::crawled_by(&|path| { let r = ben.get(path); if let Some(w) = raw(&r.body) { panic!("{path} has {w} as it was typed: {}", r.words()) } r.body });
    let broke: Vec<String> = t.heard().into_iter().filter(|l| l.contains("panicked at")).collect();
    assert!(broke.is_empty(), "{broke:?}");
}

/// Sixty people sign in and look at the same moment, while an Admin says what each of them is: each is let in as themself,
/// and is in the end what was said last.
#[test]
fn a_whole_company_signs_in_at_once() {
    let (served, home) = ci();
    let logins: Vec<String> = (0..60).map(|n| format!("person-{n}")).collect();
    for (n, login) in logins.iter().enumerate() { served.github.somebody(100 + n as u64, login, &format!("Person {n}"), Some("member")) }
    let mut t = common::team(&home, AT, &[]);
    let ann = set_up(&served, &mut t);
    let began = Instant::now();
    let (served, t) = (&served, &t);
    let people: Vec<(String, Visitor, Duration)> = std::thread::scope(|s| {
        let all: Vec<_> = logins.iter().map(|login| s.spawn(move || {
            let v = comes(served, t, "github", login);
            let mut slowest = Duration::ZERO;
            for at in ["/", "/?fragment=1", "/?p=runs&fragment=1", "/?p=settings&tab=access&fragment=1"] { let asked = Instant::now(); let r = v.get(at); assert_eq!(r.status, 200, "{login} {at}: {}", r.words()); slowest = slowest.max(asked.elapsed()) }
            (login.clone(), v, slowest)
        })).collect();
        all.into_iter().map(|p| p.join().unwrap()).collect()
    });
    println!("60 people in {:?}; the slowest page {:?}", began.elapsed(), people.iter().map(|(.., d)| *d).max());
    assert!(began.elapsed() < Duration::from_secs(60), "{:?}", began.elapsed());
    // (Nothing: kept out.)
    let said = ["viewer", "operator", "admin", ""];
    std::thread::scope(|s| for part in 0..4 { let (ann, held) = (Visitor::of(t), ann.holds()); s.spawn(move || {
        for (k, v) in &held { ann.hold(k, v) }
        for n in (part..60).step_by(4) { let r = ann.post("/people/role", &[("id", &format!("gh:{}", 100 + n)), ("role", said[(n / 4) % 4])]); assert_eq!(r.header("location"), ACCESS, "{n}: {} {}", r.status, r.words()) }
    }); });
    for (n, (login, v, _)) in people.iter().enumerate() {
        match said[(n / 4) % 4] {
            "" => { let r = v.post("/people/key", &[("kind", "read"), ("name", "k")]); assert!(r.status == 403, "{login}: {} {}", r.status, r.words()) }
            role => assert_eq!(who(v).1.to_lowercase(), role, "{login}"),
        }
    }
}

/// Ended without a word (`kill -9`, no more memory), whatever it was doing: whoever was told they are signed in still is, its
/// key is the one it had, and nothing it keeps is broken.
#[test]
fn ended_without_a_word_it_forgets_nobody_it_let_in() {
    let (served, home) = ci();
    for n in 0..40u64 { served.github.somebody(100 + n, &format!("person-{n}"), &format!("Person {n}"), Some("member")) }
    let mut t = common::team(&home, AT, &[HOUR]);
    let mut ann = set_up(&served, &mut t);
    let key = its_keys(&served);
    let mut inside: Vec<Visitor> = vec![];
    for round in 0..8u64 {
        // (Five at once: the server ends at whatever step each is, those told so are in.)
        let (served, now) = (&served, &t);
        let done: Vec<Option<Visitor>> = std::thread::scope(|s| {
            let all: Vec<_> = (0..5).map(|n| s.spawn(move || { let v = Visitor::of(now); let r = v.signs_in(served, "github", &format!("person-{}", round * 5 + n)); (r.status == 303 && r.header("location") == "/").then_some(v) })).collect();
            std::thread::sleep(Duration::from_millis(15 * round + 5));
            unsafe { libc::kill(now.child.id() as libc::pid_t, libc::SIGKILL); }
            all.into_iter().map(|v| v.join().ok().flatten()).collect()
        });
        inside.extend(done.into_iter().flatten());
        t = again(&mut t, &home, AT, &[HOUR]);
        assert!(!t.heard().iter().any(|l| l.contains("cannot be read") || l.contains("/setup")), "{:?}", t.heard());
        ann.at(&t);
        assert_eq!((who(&ann), its_keys(served)), (is("Ann Smith", "Admin"), key.clone()), "round {round}");
        for v in &mut inside { v.at(&t); assert_eq!(who(v).1, "Viewer", "round {round}") }
    }
    println!("{} of 40 were told they are in", inside.len());
    let left: Vec<String> = std::fs::read_dir(home.join("workspaces/default")).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).filter(|f| f.starts_with("team")).collect();
    assert!(left.len() < 2 + 8, "what was half written is still there: {left:?}");
}

/// Bytes that are nearly a request, or none at all, from many at once who are not signed in: each is refused or let go,
/// nobody comes in by any, and it goes on answering.
#[test]
fn whatever_bytes_a_stranger_sends_it_goes_on_answering() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[]);
    set_up(&served, &mut t);
    let whole: &[&[u8]] = &[
        b"GET /?p=settings&tab=access HTTP/1.1\r\nHost: ci.acme.dev\r\nCookie: superci=abc; b=2\r\nSec-Fetch-Site: same-origin\r\n\r\n",
        b"POST /people/role HTTP/1.1\r\nHost: ci.acme.dev\r\nSec-Fetch-Site: same-origin\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 18\r\n\r\nid=gh:12&role=admin",
        b"GET /signin/github?next=%2F%3Fp%3Druns HTTP/1.1\r\nHost: ci.acme.dev\r\nX-Forwarded-For: 1.2.3.4\r\nTailscale-User-Login: =?utf-8?q?a=C5=BD?=\r\n\r\n",
        b"POST /setup/open HTTP/1.1\r\nHost: ci.acme.dev\r\nOrigin: https://ci.acme.dev\r\nContent-Length: 9\r\n\r\nk=%00%ff%",
    ];
    let odd: &[&[u8]] = &[b"\r\n", b"\n\n", b"\0", b"\xff\xfe", b"%", b"%zz", b": ", b" ", b"//", b"..%2f", b"99999999999999999999", b"-1", b"Host: other\r\n", b"Content-Length: 5\r\n", b"Transfer-Encoding: chunked\r\n", b"=?utf-8?b?//?=", "\u{202e}ž".as_bytes()];
    let port = t.port;
    std::thread::scope(|s| for part in 0..8u64 { s.spawn(move || {
        let mut dice = (part + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut below = |n: usize| { dice ^= dice << 13; dice ^= dice >> 7; dice ^= dice << 17; (dice >> 11) as usize % n };
        for n in 0..120 {
            let mut sent = whole[below(whole.len())].to_vec();
            for _ in 0..=below(4) {
                let at = below(sent.len() + 1);
                match below(4) { 0 => sent.truncate(at.max(1)), 1 => if at < sent.len() { sent[at] = below(256) as u8 }, 2 => { sent.splice(at..at, odd[below(odd.len())].iter().copied()); } _ => { let to = (at + below(40)).min(sent.len()); sent.drain(at..to); if sent.is_empty() { sent.push(b'G') } } }
            }
            let mut c = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let _ = std::io::Write::write_all(&mut c, &sent);
            let _ = c.shutdown(std::net::Shutdown::Write);
            let mut back = vec![];
            // (Refused before all of it is read, the connection may be reset: that is an end too. Kept waiting is none.)
            if let Err(e) = std::io::Read::read_to_end(&mut c, &mut back) { assert!(![std::io::ErrorKind::WouldBlock, std::io::ErrorKind::TimedOut].contains(&e.kind()), "{part}.{n} is kept waiting: {:?}", String::from_utf8_lossy(&sent)) }
            let said = String::from_utf8_lossy(&back);
            assert!(back.is_empty() || (said.starts_with("HTTP/1.1 ") && !said.starts_with("HTTP/1.1 5") && !said.contains("Ann Smith")), "{part}.{n}: {:?} is answered {}", String::from_utf8_lossy(&sent), &said.chars().take(300).collect::<String>());
        }
    }); });
    assert!(t.child.running());
    assert_eq!(Visitor::of(&t).get("/signin").status, 200);
}

/// Its disk takes nothing any more: whoever is in stays, others come in, and an Admin reads it on each page until it does.
#[test]
fn a_disk_that_takes_nothing_is_said_to_its_admins_and_keeps_nobody_out() {
    let (served, home) = ci();
    let mut t = common::team(&home, AT, &[]);
    let ann = set_up(&served, &mut t);
    let kept = home.join("workspaces/default/team-state.json");
    let says = "This server cannot keep who signs in or out: could not write";
    assert!(!first(&ann).contains(says));
    // (A folder where its file would be: no file takes its place, whoever this runs as.)
    std::fs::remove_file(&kept).unwrap();
    std::fs::create_dir_all(kept.join("full")).unwrap();
    let ben = comes(&served, &t, "github", "ben");
    assert!(who(&ben) == is("Ben Okafor", "Viewer") && who(&ann) == is("Ann Smith", "Admin"));
    assert!(first(&ann).contains(says) && !first(&ben).contains(says), "{}", first(&ann));
    std::fs::remove_dir_all(&kept).unwrap();
    comes(&served, &t, "github", "ben");
    assert!(!first(&ann).contains(says) && kept.is_file());
}

/// What a CI, GitHub or whoever fills in a form gets wrong on the way to a new way to sign in: said, and there is none.
#[test]
fn a_way_to_sign_in_that_does_not_come_about_is_said_not_to() {
    let (served, home) = ci();
    let (at, instead) = in_front(&served);
    common::kept_at(&home, &at);
    let mut t = common::team(&home, AT, &[FRESH]);
    let ann = begins(&mut t);
    let not = |r: common::Answered, says: &str| assert!(r.status == 400 && r.words().contains(says), "{says}: {} {}", r.status, r.words());
    assert_eq!(ann.get("/signin/gitlab").to(), "/signin");
    not(ann.post("/setup/github", &[("org", "no-such-company")]), "There is no GitHub organization or user named no-such-company");
    let half: Vec<(&str, &str)> = GROUP.iter().map(|(k, v)| (*k, if *k == "client_secret" { "" } else { v })).collect();
    not(ann.post("/setup/gitlab", &half), "The application's ID and its secret are both on its page on GitLab");
    // The CI does not take who comes in from there: the App that GitHub made is kept all the same.
    let form = ann.post("/setup/github", &[("org", "acme")]);
    let made = served.github.makes(&form.body);
    *instead.lock().unwrap() = Some(|method, target| (method == "POST" && target == "/people/access").then_some((403, r#"{"error":"Not today"}"#)));
    not(ann.get(&made), "Not today");
    *instead.lock().unwrap() = None;
    not(ann.post("/setup/github", &[("org", "acme")]), "People sign in with GitHub already");
}

/// Somebody GitHub does not say of whether they are in the organization is not added.
#[test]
fn nobody_is_added_whom_github_says_nothing_of() {
    let (served, home) = ci();
    served.github.somebody(77, "gina", "Gina", Some("member"));
    served.github.fail("GET", "/orgs/acme/memberships/gina", 502, "Server Error");
    let mut t = common::team(&home, AT, &[FRESH]);
    let ann = set_up(&served, &mut t);
    let r = ann.post("/people/add", &[("with", "github"), ("login", "gina"), ("role", "viewer")]);
    assert!(r.status == 400 && r.words().contains("Not added"), "{} {}", r.status, r.words());
    assert!(person(&served, "gina").is_null());
}

/// A CI that has not said for days who its people are: nobody comes in from a group on what was so before.
#[test]
fn nobody_comes_in_from_a_group_while_the_ci_says_nothing_of_its_people() {
    let (served, home) = ci();
    let later = home.join("later-ms").to_str().unwrap().to_string();
    let (at, instead) = in_front(&served);
    common::kept_at(&home, &at);
    let mut t = common::team(&home, AT, &[FRESH, ("SUPERCI_LATER", &later)]);
    let ann = set_up(&served, &mut t);
    assert_eq!(ann.post("/setup/gitlab", &GROUP).to(), "/setup");
    *instead.lock().unwrap() = Some(|method, target| (method == "GET" && target == "/people").then_some((500, "")));
    common::later(&home, 3 * 86_400_000);
    assert!(comes_to(|| { let r = Visitor::of(&t).signs_in(&served, "gitlab", "eve"); r.status == 400 && r.words().contains("The CI does not say who its people are now") }), "{:?}", t.heard());
    assert!(person(&served, "eve").is_null());
    *instead.lock().unwrap() = None;
    assert!(comes_to(|| Visitor::of(&t).signs_in(&served, "gitlab", "eve").status == 303), "{:?}", t.heard());
}
