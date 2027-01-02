//! A team's server with each call and store operation of what is done on it failing in turn
//! (`superci_testkit::sweep_with_outages`: each failing once, and each failing from then on): GitHub's and GitLab's, the
//! cloud's, and the control plane's store. Whatever fails, nobody comes in or may more than they should, the server keeps
//! answering and nothing in it panics, whoever is refused is told why; and with nothing failing any more, the same done
//! again works.
mod common;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use common::{Answered, Team, Visitor};
use serde_json::Value;
use superci_testkit::people::{APPLICATION, AT_GITEA};
use superci_testkit::{serve, sweep_with_outages, Fault, Outcome, Served};

const AT: &str = "https://ci.acme.dev";
/// The control plane read anew for each page, and what is waited for not waited for long.
const FRESH: [(&str, &str); 2] = [("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "20")];
const GITLAB: [(&str, &str); 4] = [("host", "gitlab.com"), ("group", "acme"), ("client_id", APPLICATION.0), ("client_secret", APPLICATION.1)];
const GITEA: [(&str, &str); 4] = [("url", "https://gitea.com"), ("group", "acme"), ("client_id", AT_GITEA.0), ("client_secret", AT_GITEA.1)];

/// A CI, the computer its team's server runs on, and that server. Ann owns its GitHub organization and Ben is in it; Eve
/// owns its GitLab group.
struct Acme { served: Served, home: PathBuf, t: Team }

fn acme(envs: &[(&str, &str)]) -> Acme {
    let served = serve(|_| {});
    served.connect_github();
    served.github.somebody(11, "ann", "Ann Smith", Some("admin"));
    served.github.somebody(12, "ben", "Ben Okafor", Some("member"));
    served.gitlab.somebody(21, "eve", "Eve Park", Some("owner"));
    served.gitea.somebody(31, "ivy", "Ivy Cole", Some("owner"));
    let home = common::signed_in(&served);
    let t = common::team(&home, AT, &[&FRESH[..], envs].concat());
    Acme { served, home, t }
}

/// Its link opened.
fn begins(a: &mut Acme) -> Visitor {
    let (v, link) = (Visitor::of(&a.t), a.t.link());
    assert_eq!(v.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap())]).to(), "/setup");
    v
}

/// Set up with GitHub as far as it goes: what each step was answered, the last one last.
fn with_github(served: &Served, v: &Visitor) -> Vec<Answered> {
    let form = v.post("/setup/github", &[("org", "acme")]);
    if form.status != 200 || !form.body.contains("manifest") { return vec![form] }
    let made = v.get(&served.github.makes(&form.body));
    if made.status != 303 { return vec![form, made] }
    let ended = v.get(&served.github.installs(made.to(), "ann"));
    vec![form, made, ended]
}

fn set_up(a: &mut Acme) -> Visitor {
    let ann = begins(a);
    let steps = with_github(&a.served, &ann);
    assert_eq!(steps.last().unwrap().to(), "/", "{}", steps.last().unwrap().words());
    ann
}

/// Signs in as far as it goes: what each step was answered.
fn signs_in(served: &Served, v: &Visitor, with: &str, login: &str) -> Vec<Answered> {
    let to = v.get(&format!("/signin/{with}"));
    if to.status != 303 || !to.to().starts_with("https://") { return vec![to] }
    let back = match with { "github" => served.github.signs_in(to.to(), login), "gitea" => served.gitea.signs_in(to.to(), login), _ => served.gitlab.signs_in(to.to(), login) };
    let ended = v.get(&back);
    vec![to, ended]
}

/// Who a browser is signed in as, and what they are. None: nobody, or the page did not come.
fn who(v: &Visitor) -> Option<(String, String)> {
    let r = v.get("/");
    if r.status != 200 { return None }
    let foot = r.body.split_once(r#"<details class="menu whose">"#)?.1;
    let between = |from: &str, to: &str| Some(foot.split_once(from)?.1.split_once(to)?.0.to_string());
    Some((between("<strong>", "</strong>")?, between("<small>", "</small>")?))
}
fn is(v: &Visitor, name: &str, role: &str) -> bool { who(v) == Some((name.into(), role.into())) }

/// Whether it comes to hold, within fifteen seconds.
fn comes_to(mut holds: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        if holds() { return true }
        if Instant::now() > until { return false }
        std::thread::sleep(Duration::from_millis(40))
    }
}

/// The people and keys of the CI, as its control plane has them.
fn kept(served: &Served, path: &str) -> Value { superci::cloudflare::plane_send("GET", &served.url, &served.key, path, &Value::Null).1["people"].clone() }
fn role(served: &Served, login: &str) -> Option<String> { kept(served, "/people").as_array()?.iter().find(|p| p["login"] == login).map(|p| p["role"].as_str().unwrap_or("none").to_string()) }
fn keys(served: &Served, name: &str) -> Vec<String> { kept(served, "/keys").as_array().into_iter().flatten().filter(|k| k["name"] == name).filter_map(|k| k["id"].as_str().map(str::to_string)).collect() }

/// What must hold after anything: each answer came and says something, the server did not panic, and it answers.
fn holds(out: &Outcome, t: &Team, answers: &[Answered]) {
    for r in answers {
        out.check(r.status != 0, || format!("the server dropped the connection; it said: {:?}", t.heard()));
        out.check(r.status < 400 || r.words().len() > 12, || format!("refused ({}) without saying why: {}", r.status, r.words()));
    }
    out.check(!t.heard().iter().any(|l| l.contains("panicked")), || format!("the server panicked: {}", t.heard().join("\n")));
    out.check(Visitor::of(t).get("/health").status == 200, || format!("the server no longer answers; it said: {:?}", t.heard()));
}

/// Something Ann, an Admin, sends from a page of hers with one thing failing (`before` was done, not swept): taken, and
/// then `took` holds, or refused saying why; and sent again with nothing failing, `took` holds.
fn sends(fault: Fault, before: impl Fn(&Acme, &Visitor), path: &str, fields: impl Fn(&Served) -> Vec<(&'static str, String)>, took: impl Fn(&Served) -> bool) -> Outcome {
    let mut a = acme(&[]);
    let ann = set_up(&mut a);
    before(&a, &ann);
    let send = |f: &[(&'static str, String)]| ann.post(path, &f.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>());
    let first = fields(&a.served);
    a.served.arm(fault);
    let r = send(&first);
    a.served.faults().stop();
    let (home, t) = (a.home, a.t);
    let out = Outcome::new(a.served);
    out.check(r.status >= 400 || took(&out.served), || format!("{path} was taken ({}), yet the control plane does not have it: {}", r.status, r.words()));
    holds(&out, &t, &[r]);
    out.check(is(&ann, "Ann Smith", "Admin"), || format!("Ann is no longer an Admin: {:?}", who(&ann)));
    if !took(&out.served) {
        let again = send(&fields(&out.served));
        out.check(took(&out.served), || format!("{path}, nothing failing, does not go through: {} {}", again.status, again.words()));
    }
    let _ = std::fs::remove_dir_all(home);
    out
}
fn ben_comes(a: &Acme, _: &Visitor) { assert_eq!(signs_in(&a.served, &Visitor::of(&a.t), "github", "ben").last().unwrap().to(), "/") }
fn nothing(_: &Acme, _: &Visitor) {}
fn eve_comes(a: &Acme, ann: &Visitor) { assert_eq!((ann.post("/setup/gitlab", &GITLAB).to(), signs_in(&a.served, &Visitor::of(&a.t), "gitlab", "eve").last().unwrap().to()), ("/setup", "/")) }
/// What a member of the GitLab group comes in as.
fn of_gitlab(served: &Served) -> Value { superci::cloudflare::plane_send("GET", &served.url, &served.key, "/people", &Value::Null).1["access"]["from"]["gitlab:gitlab.com/acme"]["member"].clone() }
fn makes_key(_: &Acme, ann: &Visitor) { assert_eq!(ann.post("/people/key", &[("kind", "read"), ("name", "bot"), ("days", "30")]).status, 200) }

macro_rules! sent {
    ($($name:ident: $what:literal, $before:expr, $path:literal, $fields:expr, $took:expr;)*) => { $(
        #[test]
        fn $name() { sweep_with_outages($what, |f| sends(f, $before, $path, $fields, $took)); }
    )* };
}
sent! {
    a_role_is_changed: "a role changed", ben_comes, "/people/role", |_| vec![("id", "gh:12".into()), ("role", "operator".into())], |s| role(s, "ben").as_deref() == Some("operator");
    somebody_is_added: "somebody added", nothing, "/people/add", |_| vec![("with", "github".into()), ("login", "ben".into()), ("role", "admin".into())], |s| role(s, "ben").as_deref() == Some("admin");
    somebody_is_removed: "somebody removed", |a, ann| { ann.post("/people/add", &[("with", "github"), ("login", "ben"), ("role", "viewer")]).to(); ben_comes(a, ann) }, "/people/remove", |_| vec![("id", "gh:12".into())], |s| role(s, "ben").is_none();
    who_comes_in_is_changed: "who comes in by themselves", nothing, "/people/access", |_| vec![("from", "github:acme".into()), ("owner", "admin".into()), ("member", "operator".into())],
        |s| superci::cloudflare::plane_send("GET", &s.url, &s.key, "/people", &Value::Null).1["access"]["from"]["github:acme"]["member"] == "operator";
    a_way_to_sign_in_is_added: "a way to sign in added", nothing, "/setup/gitlab", |_| GITLAB.iter().map(|(k, v)| (*k, v.to_string())).collect(), |s| of_gitlab(s) == "viewer";
    a_way_to_sign_in_is_removed: "a way to sign in removed", eve_comes, "/setup/remove", |_| vec![("with", "gitlab".into())], |s| role(s, "eve").is_none() && of_gitlab(s).is_null();
    a_group_has_another_name: "a group's name said again", eve_comes, "/setup/gitlab/group", |_| vec![("group", "acme".into())], |s| role(s, "eve").as_deref() == Some("admin") && of_gitlab(s) == "viewer";
    a_key_is_made: "a key made", nothing, "/people/key", |_| vec![("kind", "run".into()), ("name", "bot".into()), ("days", "30".into())], |s| !keys(s, "bot").is_empty();
    a_key_is_ended: "a key ended", makes_key, "/people/key/end", |s| vec![("id", keys(s, "bot").first().cloned().unwrap_or_default())], |s| keys(s, "bot").is_empty();
}

/// Set up from its link, with GitHub, GitLab or Gitea: with one thing failing nobody is its Admin who should not be, and the
/// same link's browser sets it up after.
#[test]
fn it_is_set_up() {
    sweep_with_outages("set up with GitHub", |fault| {
        let mut a = acme(&[]);
        let ann = begins(&mut a);
        a.served.arm(fault);
        let steps = with_github(&a.served, &ann);
        a.served.faults().stop();
        let (home, t) = (a.home, a.t);
        let out = Outcome::new(a.served);
        holds(&out, &t, &steps);
        if !is(&ann, "Ann Smith", "Admin") {
            // (Made already, and only its sign-in is left; else made anew.)
            let again = signs_in(&out.served, &ann, "github", "ann");
            if !is(&ann, "Ann Smith", "Admin") {
                let _ = ann.post("/setup/remove", &[("with", "github")]);
                let steps = with_github(&out.served, &ann);
                out.check(comes_to(|| is(&ann, "Ann Smith", "Admin")), || format!("it is not set up, nothing failing: {:?}; {:?}; {:?}", again.iter().chain(&steps).map(|r| (r.status, r.words())).collect::<Vec<_>>(), ann.get("/setup").words(), t.heard()));
            }
        }
        let _ = std::fs::remove_dir_all(home);
        out
    });
    sweep_with_outages("set up with GitLab", |fault| {
        let mut a = acme(&[]);
        let eve = begins(&mut a);
        a.served.arm(fault);
        let mut steps = vec![eve.post("/setup/gitlab", &GITLAB)];
        steps.extend(signs_in(&a.served, &eve, "gitlab", "eve"));
        a.served.faults().stop();
        let (home, t) = (a.home, a.t);
        let out = Outcome::new(a.served);
        holds(&out, &t, &steps);
        if !is(&eve, "Eve Park", "Admin") {
            let mut steps = vec![eve.post("/setup/gitlab", &GITLAB)];
            steps.extend(signs_in(&out.served, &eve, "gitlab", "eve"));
            out.check(comes_to(|| is(&eve, "Eve Park", "Admin")), || format!("it is not set up, nothing failing: {:?}; {:?}", steps.iter().map(|r| (r.status, r.words())).collect::<Vec<_>>(), t.heard()));
        }
        let _ = std::fs::remove_dir_all(home);
        out
    });
    sweep_with_outages("set up with Gitea", |fault| {
        let mut a = acme(&[]);
        let ivy = begins(&mut a);
        a.served.arm(fault);
        let mut steps = vec![ivy.post("/setup/gitea", &GITEA)];
        steps.extend(signs_in(&a.served, &ivy, "gitea", "ivy"));
        a.served.faults().stop();
        let (home, t) = (a.home, a.t);
        let out = Outcome::new(a.served);
        holds(&out, &t, &steps);
        if !is(&ivy, "Ivy Cole", "Admin") {
            let mut steps = vec![ivy.post("/setup/gitea", &GITEA)];
            steps.extend(signs_in(&out.served, &ivy, "gitea", "ivy"));
            out.check(comes_to(|| is(&ivy, "Ivy Cole", "Admin")), || format!("it is not set up, nothing failing: {:?}; {:?}", steps.iter().map(|r| (r.status, r.words())).collect::<Vec<_>>(), t.heard()));
        }
        let _ = std::fs::remove_dir_all(home);
        out
    });
}

/// Ben signs in: a Viewer, or not in and told why, never more; and in once nothing fails.
#[test]
fn a_member_signs_in() {
    sweep_with_outages("a member signs in", |fault| {
        let mut a = acme(&[]);
        let ann = set_up(&mut a);
        let ben = Visitor::of(&a.t);
        a.served.arm(fault);
        let steps = signs_in(&a.served, &ben, "github", "ben");
        a.served.faults().stop();
        let (home, t) = (a.home, a.t);
        let out = Outcome::new(a.served);
        holds(&out, &t, &steps);
        out.check(role(&out.served, "ben").is_none_or(|r| r == "viewer"), || format!("Ben is more than a Viewer: {:?}", role(&out.served, "ben")));
        out.check(who(&ben).is_none_or(|(_, r)| r == "Viewer"), || format!("Ben is taken for {:?}", who(&ben)));
        if !is(&ben, "Ben Okafor", "Viewer") {
            let again = signs_in(&out.served, &ben, "github", "ben");
            out.check(is(&ben, "Ben Okafor", "Viewer"), || format!("Ben cannot sign in, nothing failing: {:?}", again.iter().map(|r| (r.status, r.words())).collect::<Vec<_>>()));
        }
        out.check(ben.post("/people/role", &[("id", "gh:12"), ("role", "admin")]).status == 403 && is(&ann, "Ann Smith", "Admin"), || "a Viewer changed a role".into());
        let _ = std::fs::remove_dir_all(home);
        out
    });
}

/// The pages people and their keys are on, with one thing failing: each says something, and the whole of it after.
#[test]
fn its_own_pages_say_what_they_could_not_reach() {
    for (name, path, real) in [("Access", "/?p=settings&tab=access&fragment=1", "Ben Okafor"), ("the set-up page", "/setup", "GitHub"), ("the page a computer joins on", "/join?code=BCDF-GHJK", "Look at the code it shows now")] {
        sweep_with_outages(name, |fault| {
            let mut a = acme(&[]);
            let ann = set_up(&mut a);
            ben_comes(&a, &ann);
            a.served.arm(fault);
            let r = ann.get(path);
            a.served.faults().stop();
            let (home, t) = (a.home, a.t);
            let out = Outcome::new(a.served);
            holds(&out, &t, &[r]);
            out.check(comes_to(|| ann.get(path).words().contains(real)), || format!("{path}, nothing failing, does not show {real:?}: {}", ann.get(path).words()));
            let _ = std::fs::remove_dir_all(home);
            out
        });
    }
}

/// The hourly look, as somebody leaves the organization: whatever fails, whoever is still in it stays, and whoever left is
/// out once it can be known.
#[test]
fn whoever_leaves_is_out_once_it_can_be_known() {
    sweep_with_outages("the hourly look", |fault| {
        let mut a = acme(&[("SUPERCI_HOUR_MS", "700")]);
        let ann = set_up(&mut a);
        let ben = Visitor::of(&a.t);
        assert_eq!(signs_in(&a.served, &ben, "github", "ben").last().unwrap().to(), "/");
        a.served.arm(fault);
        a.served.github.somebody(12, "ben", "Ben Okafor", None);
        let until = Instant::now() + Duration::from_millis(2_500);
        while role(&a.served, "ben").is_some() && Instant::now() < until { std::thread::sleep(Duration::from_millis(60)) }
        a.served.faults().stop();
        let (home, t) = (a.home, a.t);
        let out = Outcome::new(a.served);
        holds(&out, &t, &[]);
        out.check(comes_to(|| kept(&out.served, "/people").is_array() && role(&out.served, "ben").is_none() && ben.get("/").header("location") == "/signin"), || format!("Ben has left, and is still in: {:?} {:?}; {:?}", role(&out.served, "ben"), who(&ben), t.heard()));
        out.check(comes_to(|| is(&ann, "Ann Smith", "Admin")), || format!("Ann is no longer in: {:?}; {:?}", who(&ann), t.heard()));
        let _ = std::fs::remove_dir_all(home);
        out
    });
}

/// Started again: whatever fails as it starts, it serves, and whoever was signed in is again once nothing does.
#[test]
fn it_starts_again() {
    sweep_with_outages("a server started again", |fault| {
        let mut a = acme(&[]);
        let mut ann = set_up(&mut a);
        a.t.child.kill().unwrap();
        a.served.arm(fault);
        let t = common::team(&a.home, AT, &[&FRESH[..], &[("SUPERCI_HOUR_MS", "700")]].concat());
        ann.at(&t);
        let r = ann.get("/");
        a.served.faults().stop();
        let home = a.home;
        let out = Outcome::new(a.served);
        holds(&out, &t, &[r]);
        out.check(comes_to(|| is(&ann, "Ann Smith", "Admin")), || format!("Ann is not signed in any more: {:?} {}; {:?}", who(&ann), ann.get("/").words(), t.heard()));
        let _ = std::fs::remove_dir_all(home);
        out
    });
}

/// `superci join`, approved by whoever's computer it is; how it ended and what it said.
fn joins(home: &Path, at: &str, ben: &Visitor) -> (i32, String) {
    let mut c = common::command(home).args(["join", at, "--no-browser"]).env("SUPERCI_PAUSE_MS", "50").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut said, mut errors) = (String::new(), c.stderr.take().unwrap());
    for l in BufReader::new(c.stdout.take().unwrap()).lines().map_while(Result::ok) {
        // (Refused, nobody approves it: it is not waited for till its code is over.)
        if let Some(code) = l.trim().strip_prefix("Your code: ") { if ben.post("/people/computer", &[("code", code)]).status != 200 && ben.post("/people/computer", &[("code", code)]).status != 200 { let _ = c.kill(); } }
        said += &(l + "\n");
    }
    let _ = errors.read_to_string(&mut said);
    (c.wait().unwrap().code().unwrap_or(-9), said)
}
fn runs(home: &Path, line: &str) -> (i32, String) {
    let o = common::command(home).args(line.split_whitespace()).env("SUPERCI_PAUSE_MS", "1").output().unwrap();
    (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}

/// A teammate's computer joins, and then works as them, with one thing failing: it ends saying why, and joins after.
#[test]
fn a_computer_joins_and_works_as_whoever_approved_it() {
    let ready = || {
        let served = serve(|_| {});
        served.connect_github();
        served.github.somebody(11, "ann", "Ann Smith", Some("admin"));
        served.github.somebody(12, "ben", "Ben Okafor", Some("member"));
        let home = common::signed_in(&served);
        let at = format!("http://localhost:{}", superci_testkit::free_port());
        let t = common::team(&home, &at, &FRESH);
        let mut a = Acme { served, home, t };
        let _ann = set_up(&mut a);
        let ben = Visitor::of(&a.t);
        assert_eq!(signs_in(&a.served, &ben, "github", "ben").last().unwrap().to(), "/");
        let theirs = common::temp("theirs");
        std::fs::write(theirs.join("aws-at"), &a.served.aws.url).unwrap();
        (a, ben, theirs, at)
    };
    let said_why = |out: &Outcome, what: &str, (code, said): &(i32, String)| {
        out.check(!said.contains("panicked") && *code != -1, || format!("{what} panicked: {said}"));
        out.check(*code <= 0 || said.trim().trim_start_matches("superci:").trim().len() > 8, || format!("{what} failed ({code}) without saying what: {said}"));
    };
    sweep_with_outages("a computer joins", |fault| {
        let (a, ben, theirs, at) = ready();
        a.served.arm(fault);
        let ended = joins(&theirs, &at, &ben);
        a.served.faults().stop();
        let (home, t) = (a.home, a.t);
        let out = Outcome::new(a.served);
        holds(&out, &t, &[]);
        said_why(&out, "superci join", &ended);
        if ended.0 != 0 { let again = joins(&theirs, &at, &ben); out.check(again.0 == 0, || format!("it cannot join, nothing failing: {} {}", again.0, again.1)); }
        let (code, said) = runs(&theirs, "status");
        out.check(code == 0 && said.contains("Ben Okafor"), || format!("it does not work as Ben: {code} {said}"));
        for d in [home, theirs] { let _ = std::fs::remove_dir_all(d); }
        out
    });
    for line in ["status", "keys create bot", "keys list", "people list", "logout"] {
        sweep_with_outages(&format!("superci {line}, on a computer that joined"), |fault| {
            let (a, ben, theirs, at) = ready();
            let ended = joins(&theirs, &at, &ben);
            assert_eq!(ended.0, 0, "{}", ended.1);
            a.served.arm(fault);
            let ended = runs(&theirs, line);
            a.served.faults().stop();
            let (home, t) = (a.home, a.t);
            let out = Outcome::new(a.served);
            holds(&out, &t, &[]);
            said_why(&out, line, &ended);
            // (Signed out, or not: it says which.)
            let after = runs(&theirs, "status");
            said_why(&out, "superci status", &after);
            out.check(line == "logout" || after.0 == 0, || format!("after `superci {line}` it no longer works: {} {}", after.0, after.1));
            for d in [home, theirs] { let _ = std::fs::remove_dir_all(d); }
            out
        });
    }
}

/// The people of a CI with no server, from the computer that looks after it.
#[test]
fn people_are_looked_after_from_a_terminal() {
    for (line, before) in [("people list", ""), ("people create github ann --role=admin", ""), ("people update ann --role=viewer", "people create github ann --role=admin"), ("people delete ann --confirm", "people create github ann --role=admin")] {
        sweep_with_outages(&format!("superci {line}"), |fault| {
            let served = serve(|_| {});
            served.connect_github();
            served.github.somebody(11, "ann", "Ann Smith", Some("admin"));
            let home = common::signed_in(&served);
            if !before.is_empty() { let (code, said) = runs(&home, before); assert_eq!(code, 0, "{said}"); }
            served.arm(fault);
            let (code, said) = runs(&home, line);
            served.faults().stop();
            let out = Outcome::new(served);
            out.check(code >= 0 && !said.contains("panicked"), || format!("it panicked: {said}"));
            out.check(code == 0 || said.trim().trim_start_matches("superci:").trim().len() > 8, || format!("it failed ({code}) without saying what: {said}"));
            if code != 0 {
                let (again, said) = runs(&home, line);
                // (Done though its answer was lost: there is nobody left to remove.)
                out.check(again == 0 || (line.contains("delete") && role(&out.served, "ann").is_none()), || format!("nothing failing, it still fails ({again}): {said}"));
            }
            let _ = std::fs::remove_dir_all(home);
            out
        });
    }
}
