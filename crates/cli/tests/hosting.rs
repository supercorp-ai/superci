//! A program of somebody's who serves the dashboard for others, with what this crate gives one (`superci::dashboard`,
//! `superci::place`): a CI moved from its own control plane, on the computer that looks after it, to a workspace hosted
//! there, and back again. The test is that program, and the test kit's control planes stand for both sides.
mod common;
use std::cell::RefCell;
use std::sync::{Mutex, MutexGuard};

use serde_json::{json, Value};
use superci::cloudflare::{health, plane_get, plane_send};
use superci::dashboard::{between, Came, Given};
use superci::place::Place;
use superci::plane::Plane;
use superci_testkit::{busy_for, sandboxes, serve, serve_as, Aws, Served, PLANE};

/// The hosted workspace's control plane, and the key it takes: one only whoever hosts it has.
const THEIRS: &str = "testplane0002";
const THEIR_KEY: &str = "a-key-of-whoever-hosts-it";
const AT: &str = "ci.acme.dev";

/// Told right before the switch: the address moved from, what is there said of itself, whether the key given is taken
/// there, and whether jobs still go there.
type Told = (String, Value, bool, bool);
/// Where this program serves the dashboard, for the test in hand: what the hosted workspace's settings are kept in, what it
/// was told right before the switch, and what it answers to that. `connects`: it connects Modal then, where (its address
/// and the key it takes).
struct There { keeps: Option<Aws>, told: Vec<Told>, answers: Result<Vec<String>, String>, connects: Option<(String, String)> }
static THERE: Mutex<There> = Mutex::new(There { keeps: None, told: vec![], answers: Ok(vec![]), connects: None });
fn there() -> MutexGuard<'static, There> { THERE.lock().unwrap_or_else(|e| e.into_inner()) }

struct Hosting;
impl Place for Hosting {
    fn put_setting(&self, plane: &Plane, name: &str, value: Option<&str>) -> superci::Result<()> {
        assert_eq!(plane.plane_id(), THEIRS);
        let (aws, at) = (there().keeps.clone().unwrap(), format!("/superci/{THEIRS}/{name}"));
        match value { Some(v) => aws.put(&at, v), None => { aws.params.lock().unwrap().remove(&at); } }
        Ok(())
    }
    fn before_the_switch(&self, old: &Value, from: &Plane, key: &str) -> superci::Result<Vec<String>> {
        let seen = (from.url().to_string(), old.clone(), plane_get(from.url(), key, "/hosts").is_ok(), health(from.url()).unwrap()["moved_to"].is_null());
        let mut t = there();
        t.told.push(seen);
        if let Some((at, key)) = &t.connects { changes(at, key, json!([{ "op": "set", "path": ["launchers", "modal"], "value": { "cloud": "modal", "url": "https://acmeorg--superci-runners-x.modal.run" } }])) }
        t.answers.clone()
    }
}

/// A CI on a control plane of its own in AWS, a hosted workspace that is still empty (`at`: where it is reached), and what
/// the computer that looks after the first keeps. (This program asks both as itself: one test at a time.)
struct Both { own: Served, theirs: Served, at: String, kept: Value, _alone: MutexGuard<'static, ()> }

fn both() -> Both {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let (own, theirs) = (serve(|_| {}), serve_as(THEIRS, |_| {}));
    let key = |id: &str| format!("/superci/{THEIRS}/{id}");
    theirs.aws.params.lock().unwrap().remove(&key("DEVICE_KEY_4102444800_TEST"));
    [("DEVICE_KEY_4102444800_THEIRS", THEIR_KEY), ("CONTAINERS", "off")].into_iter().for_each(|(k, v)| theirs.aws.put(&key(k), v));
    // (In AWS there are no containers of its own: those are a Cloudflare control plane's.)
    own.aws.put(&format!("/superci/{PLANE}/CONTAINERS"), "off");
    let home = common::signed_in(&own);
    let kept = serde_json::from_str(&std::fs::read_to_string(home.join("workspaces/default/sign-ins.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&home);
    for (k, v) in [("SUPERCI_STAND_IN", own.aws.url.as_str()), ("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_MOVE_PAUSE_MS", "1")] { std::env::set_var(k, v) }
    superci::place::at(&Hosting);
    *there() = There { keeps: Some(theirs.aws.clone()), told: vec![], answers: Ok(vec![]), connects: None };
    let at = theirs.url.clone();
    Both { own, theirs, at, kept, _alone: alone }
}

impl Both {
    /// A move to the hosted workspace (`comes`) or back: looked at, or done, each step told to `go`. (What the computer keeps
    /// of its sign-ins comes back as it was.)
    fn move_it(&self, comes: bool, go: Option<&dyn Fn(usize)>) -> superci::Result<Came> {
        let plane = Plane::Given { url: self.at.clone(), plane_id: THEIRS.into(), label: AT.into() };
        let (came, after) = between(serde_json::from_value(self.kept.clone()).unwrap(), Given { key: THEIR_KEY.into(), plane: Some(plane), ..Given::default() }, comes, go);
        let after = serde_json::to_value(after).unwrap();
        for k in ["key", "plane", "modal"] { assert_eq!(after[k], self.kept[k], "{k}") }
        came
    }
    /// The same, done: the steps it went through, and what stayed behind.
    fn moves(&self, comes: bool) -> (Vec<usize>, Vec<String>) {
        let steps = RefCell::new(vec![]);
        match self.move_it(comes, Some(&|n| steps.borrow_mut().push(n))) { Ok(Came::Moved(left)) => (steps.into_inner(), left), Ok(Came::Not(why)) | Err(why) => panic!("{why}"), Ok(_) => panic!("it only looked") }
    }
    /// Why it does not go on: said when looked at and when it is to be done, with nothing begun.
    fn stops(&self, comes: bool) -> String {
        let said = |go| match self.move_it(comes, go) { Ok(Came::Not(why)) => why, Ok(Came::Needs(p)) => format!("needs {p}"), Err(e) => e, Ok(_) => panic!("it goes on") };
        let why = said(None);
        assert_eq!(said(Some(&|_| panic!("begun"))), why);
        for (of, id) in [(&self.own, PLANE), (&self.theirs, THEIRS)] { assert!(!of.aws.settings(id).iter().any(|(k, _)| k == "MOVE_TOKEN"), "{id}: begun") }
        why
    }
    fn own_has(&self, name: &str, value: &str) { self.own.aws.put(&format!("/superci/{PLANE}/{name}"), value) }
    /// What each says of itself, to the key it takes.
    fn own_says(&self) -> Value { plane_get(&self.own.url, &self.own.key, "/status").unwrap() }
    fn they_say(&self) -> Value { plane_get(&self.theirs.url, THEIR_KEY, "/status").unwrap() }
}

fn changes(at: &str, key: &str, changes: Value) { let (status, said) = plane_send("POST", at, key, "/settings", &json!({ "changes": changes })); assert_eq!(status, 200, "{said}") }
/// A further AWS account connected to a control plane, as its store has it.
fn connected(to: &Served) { to.store.0.lock().unwrap().insert("aws:connection:aws-two".into(), json!({ "account_id": "222222222222", "region": "eu-west-1", "role_arn": "arn:aws:iam::222222222222:role/superci-plane", "connected": true, "error": null, "name": "aws-two", "regions": ["eu-west-1"] }).to_string()); }

/// A CI moves to where it is hosted, with its code hosts, its name, a provider's key and what it ran; then back, the same way.
/// Looked at first, which changes nothing. What the move cannot do itself is told to whoever hosts it right before the
/// switch, and what stays behind is said by both. Asked for again once it is done, nothing more is.
#[test]
fn a_ci_moves_to_where_it_is_hosted_and_back_again() {
    let b = both();
    b.own.connect_github();
    b.own.connect_gitlab();
    // (A job on its way while it moves: started where this stand-in has machines, which it has no more after.)
    b.own_has("CONTAINERS", "on");
    let (job, queued) = b.own.github.queue("tests", "superci", b.own.now_ms());
    assert_eq!(b.own.webhook(queued), 202);
    b.own_has("CONTAINERS", "off");
    b.own_has("NAME", "Acme CI");
    b.own_has("SANDBOX_KEY_E2B", sandboxes::KEY);
    // (A further Modal workspace's runner and a further AWS account, neither signed in to on this computer.)
    changes(&b.own.url, &b.own.key, json!([
        { "op": "set", "path": ["accounts", "modal-two"], "value": { "name": "modal-two", "provider": "modal", "cloud_id": "acme-two" } }, { "op": "set", "path": ["runners", "modal-two"], "value": { "name": "modal-two", "account": "modal-two" } },
        { "op": "set", "path": ["launchers", "modal-two"], "value": { "cloud": "modal-two", "url": format!("https://acme-two--superci-runners-{PLANE}.modal.run") } },
        { "op": "set", "path": ["accounts", "aws-two"], "value": { "name": "aws-two", "provider": "aws", "cloud_id": "222222222222" } }, { "op": "set", "path": ["runners", "aws-two"], "value": { "name": "aws-two", "account": "aws-two" } },
    ]));
    connected(&b.own);

    let Ok(Came::Can { name, place, running, comes, aws, github, gitlab, gitea }) = b.move_it(true, None) else { panic!("it could move") };
    assert_eq!((name.as_str(), place.as_str(), running, comes, aws, github, gitlab, gitea), ("Acme CI", "AWS · 111111111111 · us-east-1", 1, vec!["E2B".to_string()], false, true, true, false));
    assert!(b.they_say()["app"].is_null() && there().told.is_empty());

    assert_eq!(b.own.webhook(b.own.github.start(job)), 202);
    assert_eq!(b.own.webhook(b.own.github.finish(job, "success", "ok", b.own.now_ms())), 202);
    // (And a history that no one request would carry: it goes over in pieces, each with a token of its own.)
    let long: Vec<String> = (1..=3).map(|n| format!("job:900{n}")).collect();
    let mut one = b.own.store.under(&format!("job:{job}")).into_iter().next().unwrap().1;
    one["pad"] = "x".repeat(1_600_000).into();
    long.iter().for_each(|k| { b.own.store.0.lock().unwrap().insert(k.clone(), one.to_string()); });
    there().answers = Ok(vec!["build-1 is asked over.".into()]);
    let (steps, left) = b.moves(true);
    long.iter().for_each(|k| assert!(!b.theirs.store.under(k).is_empty(), "{k} came along"));
    assert_eq!(steps, [0, 1, 2, 3]);
    assert!(left.len() == 2 && left[0].starts_with("modal-two stayed behind: sign in to the Modal workspace acme-two") && left[1] == "build-1 is asked over.", "{left:?}");
    let told = std::mem::take(&mut there().told);
    assert_eq!((told.len(), &told[0].0, &told[0].1["name"], told[0].2, told[0].3), (1, &b.own.url, &json!("Acme CI"), true, true));
    let theirs = b.they_say();
    assert_eq!((&theirs["name"], &theirs["app"]["id"], &theirs["sandboxes"], &theirs["jobs"][0]["name"], theirs["gitlab"].is_null()), (&json!("Acme CI"), &superci_testkit::GitHub::app()["id"], &json!(["e2b"]), &json!("tests"), false), "{theirs}");
    assert_eq!(health(&b.own.url).unwrap()["moved_to"], json!(b.theirs.url));
    match b.move_it(true, Some(&|_| panic!("begun again"))) { Ok(Came::Moved(left)) => assert!(left.is_empty()), _ => panic!("it has moved") }

    // Back, to the control plane it came from: what ran for it there is whoever hosts it's to see to.
    connected(&b.theirs);
    let Ok(Came::Can { name, place, running, comes, .. }) = b.move_it(false, None) else { panic!("it could move back") };
    assert_eq!((name.as_str(), place.as_str(), running, comes), ("Acme CI", "AWS · 111111111111 · us-east-1", 0, vec!["E2B".to_string()]));
    there().answers = Ok(vec!["AWS is connected anew.".into()]);
    assert_eq!(b.moves(false), (vec![0, 1, 2, 3], vec!["AWS is connected anew.".to_string()]));
    assert!(matches!(there().told.as_slice(), [(from, ..)] if *from == b.theirs.url));
    let (theirs, own) = (health(&b.theirs.url).unwrap(), health(&b.own.url).unwrap());
    assert_eq!((&theirs["moved_to"], own["moved_to"].is_null(), own["standby"] == true, own["github"] == true), (&json!(b.own.url), true, false, true));
    assert_eq!(b.own_says()["sandboxes"], json!(["e2b"]));
}

/// Where its jobs go comes along whole: every queue with its runners, machine, limits and rules, the default one by whatever
/// name it has. A provider its people had taken out of the order stays out, though it is connected anew where it goes.
#[test]
fn a_cis_queues_come_along_and_what_was_taken_out_of_its_order_stays_out() {
    let b = both();
    b.own.connect_github();
    b.own_has("SANDBOX_KEY_E2B", sandboxes::KEY);
    let queues = json!([
        { "name": "builds", "order": ["github", "e2b"], "machine": {}, "allow": { "forks": true } },
        { "name": "release", "order": ["modal", "aws-on-demand"], "machine": { "cpu": 4 }, "max_jobs": 2, "monthly_usd": 50.0, "allow": { "repos": ["acme/app"], "branches": ["main"] }, "was": ["ship"] },
    ]);
    changes(&b.own.url, &b.own.key, json!([
        { "op": "set", "path": ["routing"], "value": { "order": [{ "cloud": "github", "monthly_usd": 0.0 }, { "cloud": "e2b" }], "known": ["github", "e2b", "modal"], "default_queue": "builds" } },
        { "op": "set", "path": ["queues"], "value": queues },
    ]));
    let goes = |s: &Value| (s["routing"].clone(), s["queues"].clone());
    let before = goes(&b.own_says());
    assert_eq!((&before.0["default_queue"], &before.0["order"][1]["cloud"], &before.0["order"][2], &before.1), (&json!("builds"), &json!("e2b"), &Value::Null, &queues));

    there().connects = Some((b.theirs.url.clone(), THEIR_KEY.into()));
    b.moves(true);
    let theirs = b.they_say();
    assert_eq!((goes(&theirs), &theirs["launchers"][0]["cloud"]), (before.clone(), &json!("modal")));

    // And back, with a queue deleted there meanwhile: it goes here too.
    changes(&b.theirs.url, THEIR_KEY, json!([{ "op": "set", "path": ["queues", "release"], "value": null }]));
    there().connects = Some((b.own.url.clone(), b.own.key.clone()));
    b.moves(false);
    let own = b.own_says();
    assert_eq!((goes(&own), &own["launchers"][0]["cloud"]), ((before.0, json!([queues[0]])), &json!("modal")));
}

/// A move that breaks off changes nothing that jobs notice, and is gone on with when asked again: before the switch, where
/// whoever hosts it could not do its part; and in the middle of it, where GitHub was not taken over.
#[test]
fn a_move_that_broke_off_is_gone_on_with() {
    let mut b = both();
    b.own.connect_github();
    // (Its first thirty claims are answered busy, before they reach it.)
    b.at = busy_for(&b.theirs.url, "/move/claim", 30);
    let steps = RefCell::new(vec![]);
    let went = |n| steps.borrow_mut().push(n);
    there().answers = Err("The stack in AWS was not made.".into());
    assert!(matches!(b.move_it(true, Some(&went)), Err(e) if e == "The stack in AWS was not made."));
    let (own, theirs) = (health(&b.own.url).unwrap(), health(&b.theirs.url).unwrap());
    assert_eq!((own["moved_to"].is_null(), &theirs["standby"], std::mem::take(&mut *steps.borrow_mut())), (true, &json!(true), vec![0, 1]));

    there().answers = Ok(vec![]);
    assert!(matches!(b.move_it(true, Some(&went)), Err(e) if e.starts_with("The new control plane has not taken GitHub over yet.")));
    let (own, theirs) = (health(&b.own.url).unwrap(), health(&b.theirs.url).unwrap());
    assert_eq!((&own["moved_to"], &theirs["standby"]), (&json!(b.at), &json!(true)));
    assert_eq!(b.moves(true), (vec![0, 1, 2, 3], vec![]));
    let theirs = health(&b.theirs.url).unwrap();
    assert_eq!((&theirs["github"], theirs["standby"].is_null()), (&json!(true), true));
}

/// What a move to a hosted workspace needs first, or cannot be: said before anything is changed, to look at and to do alike.
#[test]
fn a_move_that_cannot_be_says_why_before_anything_is_changed() {
    let signed_in = || json!({ "access": "cloudflare-access-for-tests", "expires_at_ms": 4102444800000u64, "refresh": "cloudflare-refresh-for-tests" });
    let accounts = |b: &Both, all: Value| b.own.aws.fail("/client/v4/accounts?", 200, &json!({ "result": all, "success": true, "errors": [], "messages": [] }).to_string(), None);
    let mut b = both();
    // Nobody sends jobs to the one it is to move from; then GitHub does.
    assert_eq!(b.stops(true), "Your control plane is in use by nobody: neither GitHub nor GitLab sends it jobs. There is nothing to move.");
    b.own.connect_github();
    // The one hosted does not answer; does not take the key given any more; and has a code host of its own.
    b.theirs.down.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(b.stops(true), format!("The workspace at {AT} does not answer. Try again in a minute."));
    b.theirs.down.store(false, std::sync::atomic::Ordering::SeqCst);
    let its_key = format!("/superci/{THEIRS}/DEVICE_KEY_4102444800_THEIRS");
    b.theirs.aws.put(&its_key, "a-newer-key");
    assert_eq!(b.stops(true), format!("The workspace at {AT} does not let this in any more. Get another command on its page."));
    b.theirs.aws.put(&its_key, THEIR_KEY);
    b.theirs.connect_github();
    assert_eq!(b.stops(true), format!("The workspace at {AT} has a code host already, and a move would replace it. Make another one there, and move to that one."));
    // (And so has the one to move back to.)
    assert_eq!(b.stops(false), "Your control plane serves a code host already, and a move would replace it. Set up another one, in a workspace of its own.");
    b.theirs.aws.params.lock().unwrap().remove(&format!("/superci/{THEIRS}/GITHUB_APP"));
    // This computer's key is not taken; the version is another.
    let key = std::mem::replace(&mut b.kept["key"]["value"], json!("a-key-from-before"));
    assert_eq!(b.stops(true), "Your control plane does not take this computer's key. Open `superci dashboard` once, then run this again.");
    b.kept["key"]["value"] = key;
    for (version, then) in [("0.20.0", "Update it first: `superci planes update --confirm`."), ("99.0.0", "Try again in a few days.")] {
        b.own.answer_as(version, &[]);
        assert_eq!(b.stops(true), format!("Your control plane runs SuperCI {version}, and this moves {}. {then}", env!("CARGO_PKG_VERSION")));
    }
    b.own.answer_as("", &[]);
    // Runners come along of a provider that is not signed in to here; then it is, to accounts they are not in; and
    // Cloudflare does not say which it reaches.
    b.own_has("LAUNCHERS", &json!([{ "cloud": "modal", "url": format!("https://acmeorg--superci-runners-{PLANE}.modal.run") }]).to_string());
    assert_eq!(b.stops(true), "needs modal");
    b.own_has("LAUNCHERS", &json!([{ "cloud": "cloudflare", "url": format!("https://superci-runners-{PLANE}.acme.workers.dev") }]).to_string());
    assert_eq!(b.stops(true), "needs cloudflare");
    b.kept["cloudflare"] = signed_in();
    accounts(&b, json!([{ "id": "1111111111111111111111111111111b", "name": "Initech" }, { "id": "2222222222222222222222222222222b", "name": "Globex" }]));
    b.own.aws.fail("/workers/subdomain", 200, r#"{"result":{"subdomain":"globex"},"success":true,"errors":[],"messages":[]}"#, None);
    assert_eq!(b.stops(true), "Its Cloudflare runners are in an account that this computer's Cloudflare sign-in does not reach. Run `superci login cloudflare`, then this again.");
    b.own.aws.fail_none();
    // (The only one it reaches is the one they are in: they come along.)
    accounts(&b, json!([{ "id": "1111111111111111111111111111111b", "name": "Initech" }]));
    assert!(matches!(b.move_it(true, None), Ok(Came::Can { comes, .. }) if comes == ["Cloudflare"]));
    b.own.aws.fail_none();
    b.own.aws.fail("/client/v4/accounts?", 403, &json!({ "success": false, "errors": [{ "code": 10000, "message": "Authentication error" }], "messages": [], "result": null }).to_string(), None);
    assert!(b.stops(true).contains("Authentication error"));
    // The sign-in is to another AWS account, or another Cloudflare account, than the control plane's.
    b.kept.as_object_mut().unwrap().remove("cloudflare");
    b.kept["aws"]["account_id"] = "222222222222".into();
    assert!(b.stops(true).starts_with("Sign in with AWS to account 111111111111 first"));
    b.kept.as_object_mut().unwrap().remove("aws");
    b.kept["cloudflare"] = signed_in();
    b.kept["plane"] = json!({ "Cloudflare": { "account_id": "1111111111111111111111111111111a", "account_name": "Acme", "script": "superci", "url": b.own.url, "plane_id": PLANE, "label": "superci" } });
    b.own.aws.fail_none();
    accounts(&b, json!([{ "id": "2222222222222222222222222222222b", "name": "Globex", "type": "standard" }]));
    assert!(b.stops(true).starts_with("This control plane is in the Cloudflare account Acme, which the Cloudflare sign-in kept does not reach."));
}
