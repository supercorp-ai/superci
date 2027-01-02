//! The people of a CI, asked of a whole control plane: who comes in and as what, what each may ask, the keys they make, a
//! teammate's computer that joins, and all of it going along when the CI moves; what a control plane on a server of
//! somebody's own takes itself, and its first computer; and with the store failing at each step.
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::executor::block_on;
use futures::{Future, FutureExt};
use serde_json::{json, Value};
use superci_core::io::{self, Clock, Http, Request, Response, Store, Timer};
use superci_core::keeps::{self, Keeps};
use superci_core::people::{self, Asker, By, Need, Role};
use superci_core::plane::{Cache, Config, ControlPlane};

/// Records in memory, each with when it goes by itself. The operation numbered `fail_at` fails; `meanwhile` is what others
/// do right before one: told which it is, by its number and as `get person:gh:1`.
#[derive(Default, Clone)]
struct Memory { kept: RefCell<BTreeMap<String, String>>, until: RefCell<BTreeMap<String, u64>>, ops: Cell<usize>, fail_at: Cell<Option<usize>>, done: RefCell<Vec<String>>, meanwhile: RefCell<Option<Meanwhile>> }
type Meanwhile = Rc<dyn Fn(&Memory, usize, &str)>;

impl Memory {
    fn step(&self, op: &str, key: &str) -> io::Result<()> {
        let n = self.ops.get();
        // (What others do then is not looked at itself, not counted, and does not fail.)
        if let Some(others) = self.meanwhile.take() { let fails = self.fail_at.take(); others(self, n, &format!("{op} {key}")); self.fail_at.set(fails); self.meanwhile.replace(Some(others)); }
        self.ops.set(n + 1);
        self.done.borrow_mut().push(format!("{op} {key}"));
        if self.fail_at.get() == Some(n) { return Err(format!("operation {n} failed")) }
        Ok(())
    }
    /// A record as somebody else wrote it.
    fn change(&self, key: &str, what: impl FnOnce(&mut Value)) { let mut kept = self.kept.borrow_mut(); let mut v: Value = serde_json::from_str(&kept[key]).unwrap(); what(&mut v); kept.insert(key.into(), v.to_string()); }
    fn under(&self, prefix: &str) -> Vec<(String, Value)> { self.kept.borrow().iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.clone(), serde_json::from_str(v).unwrap_or_default())).collect() }
}

#[async_trait(?Send)]
impl Store for Memory {
    async fn get(&self, key: &str) -> io::Result<Option<String>> { self.step("get", key)?; Ok(self.kept.borrow().get(key).cloned()) }
    async fn put(&self, key: &str, value: String) -> io::Result<()> { self.step("put", key)?; self.kept.borrow_mut().insert(key.into(), value); self.until.borrow_mut().remove(key); Ok(()) }
    async fn put_if_absent(&self, key: &str, value: String) -> io::Result<bool> { self.swap(key, None, value).await }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> io::Result<bool> {
        self.step("swap", key)?;
        let mut kept = self.kept.borrow_mut();
        if kept.get(key).map(String::as_str) != was { return Ok(false) }
        kept.insert(key.into(), value);
        self.until.borrow_mut().remove(key);
        Ok(true)
    }
    async fn delete(&self, key: &str) -> io::Result<()> { self.step("delete", key)?; self.kept.borrow_mut().remove(key); self.until.borrow_mut().remove(key); Ok(()) }
    async fn list(&self, prefix: &str) -> io::Result<Vec<(String, String)>> {
        self.step("list", prefix)?;
        Ok(self.kept.borrow().iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.clone(), v.clone())).collect())
    }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> io::Result<()> { self.put(key, value).await?; self.until.borrow_mut().insert(key.into(), until_ms); Ok(()) }
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> io::Result<bool> {
        let swapped = self.swap(key, was, value).await?;
        if let (true, Some(t)) = (swapped, until_ms) { self.until.borrow_mut().insert(key.into(), t); }
        Ok(swapped)
    }
}

/// The settings of a control plane that keeps them itself, each with when it was put. While it `fails`, nothing of a change
/// is kept and nothing is read.
#[derive(Default)]
struct Kept { all: Mutex<BTreeMap<String, (String, u64)>>, fails: AtomicBool }
impl Kept {
    fn settings(&self) -> Vec<(String, String)> { self.all.lock().unwrap().iter().map(|(n, (v, _))| (n.clone(), v.clone())).collect() }
    fn has(&self, name: &str) -> bool { self.all.lock().unwrap().contains_key(name) }
    fn works(&self) -> io::Result<()> { if self.fails.load(SeqCst) { Err("no room for the settings".into()) } else { Ok(()) } }
}
#[async_trait(?Send)]
impl Keeps for Kept {
    async fn set(&self, changes: &[(String, Option<String>)]) -> io::Result<()> {
        self.works()?;
        let mut all = self.all.lock().unwrap();
        for (name, value) in changes { match value { Some(v) => { all.insert(name.clone(), (v.clone(), T)); } None => { all.remove(name); } } }
        Ok(())
    }
    async fn names(&self) -> io::Result<Vec<(String, u64)>> { self.works().map(|()| self.all.lock().unwrap().iter().map(|(n, (_, at))| (n.clone(), *at)).collect()) }
}

/// No cloud and no code host: whatever is asked of one, there is none.
struct Nowhere;
#[async_trait(?Send)]
impl Http for Nowhere { async fn send(&self, r: Request) -> io::Result<Response> { Err(format!("nobody at {}", r.url)) } }
#[async_trait(?Send)]
impl Timer for Nowhere { async fn wake_in(&self, _: u64) -> io::Result<()> { Ok(()) } }

/// GitHub, GitLab and a Gitea, as they answer of an address (its end), and what each was asked. Anything else: nobody is there.
#[derive(Default, Clone)]
struct Web { says: RefCell<Vec<(&'static str, u16, String)>>, asked: RefCell<Vec<(String, String)>> }
impl Web { fn say(&self, of: &'static str, status: u16, body: impl ToString) { let mut all = self.says.borrow_mut(); all.retain(|(o, ..)| *o != of); all.push((of, status, body.to_string())) } }
#[async_trait(?Send)]
impl Http for Web {
    async fn send(&self, r: Request) -> io::Result<Response> {
        self.asked.borrow_mut().push((r.url.clone(), String::from_utf8_lossy(&r.body).into()));
        // (GitLab's addresses end as Gitea's do.)
        self.says.borrow().iter().filter(|(of, ..)| r.url.ends_with(of)).max_by_key(|(of, ..)| of.len()).map(|(_, status, body)| Response::text(*status, body)).ok_or_else(|| format!("nobody at {}", r.url))
    }
}

struct Now(Cell<u64>);
impl Clock for Now { fn now_ms(&self) -> u64 { self.0.get() } }

const PLANE: &str = "https://plane.acme.example";
const T: u64 = 1_790_000_000_000;
const DAY: u64 = 86_400_000;
const DEVICE: &str = "the-key-of-a-computer-signed-in";
const READ: &str = "superci-read-key-of-a-script-0001";
const RUN: &str = "superci-run-key-of-a-script-00001";

/// A CI with nobody in it yet: a computer signed in to its cloud, and a read and a run key made there. `kept`: its settings,
/// where it keeps them itself.
struct Ci { store: Memory, now: Now, config: Config, cache: Cache, kept: Option<Arc<Kept>>, web: Web }

impl Default for Ci {
    fn default() -> Self {
        let mut config = Config::new("abc123def456".into());
        config.device_keys = vec![(u64::MAX, DEVICE.into())];
        config.device_key_names = vec![("DEVICE_KEY_LAPTOP".into(), DEVICE.into())];
        let hash = |k: &str| superci_core::crypto::sha256_hex(k.as_bytes());
        config.read_keys = vec![(u64::MAX, "AGENT".into(), hash(READ)), (u64::MAX, "BOT".into(), format!("{}:runs", hash(RUN)))];
        Ci { store: Memory::default(), now: Now(Cell::new(T)), config, cache: Cache::default(), kept: None, web: Web::default() }
    }
}

impl Ci {
    /// On a server of somebody's own. `standing`: the key they gave it, if they did.
    fn on_a_server(standing: Option<&str>) -> Ci {
        let mut ci = Ci { kept: Some(Arc::default()), ..Ci::default() };
        ci.config.device_keys = standing.iter().map(|k| (u64::MAX, k.to_string())).collect();
        ci.config.device_key_names = standing.iter().map(|k| ("ADMIN_KEY".into(), k.to_string())).collect();
        ci
    }
    /// Its settings as they are now: a server's own are read for each request, and the key whoever runs it gave is there too.
    fn settings(&self) -> Config {
        let Some(kept) = &self.kept else { return self.config.clone() };
        let mut c = Config { keeps: Some(kept.clone()), ..self.config.clone() };
        c.read_settings(&kept.settings());
        c.device_keys.extend(self.config.device_keys.iter().cloned());
        c.device_key_names.extend(self.config.device_key_names.iter().cloned());
        c
    }
    /// (What changes something takes a millisecond: no two changes are of one.)
    fn handle(&self, r: Request) -> Response {
        let changes = r.method != "GET";
        let answer = block_on(ControlPlane { store: &self.store, http: &self.web, clock: &self.now, timer: &Nowhere, config: &self.settings(), cache: &self.cache, containers: None }.handle(r));
        if changes { self.now.0.set(self.now.0.get() + 1) }
        answer
    }
    /// Asked with a key (none: an empty one), for a person (`KEY|PERSON`: as a team's dashboard asks).
    fn ask(&self, key: &str, method: &str, path: &str, body: Value) -> (u16, Value) { told(self.handle(asks(key, method, path, body))) }
    /// The same CI from here on, by itself.
    fn again(&self) -> Ci {
        let kept = self.kept.as_ref().map(|k| Arc::new(Kept { all: Mutex::new(k.all.lock().unwrap().clone()), fails: AtomicBool::new(k.fails.load(SeqCst)) }));
        Ci { store: self.store.clone(), now: Now(Cell::new(self.now.0.get())), config: self.config.clone(), cache: Cache::default(), kept, web: self.web.clone() }
    }
    /// What is asked, while something else is asked by others: right before the store's operation numbered `n` (asked on
    /// another machine of the control plane's: with nothing remembered). Both answers; none to the others, when that is
    /// done before then.
    fn at_once(&self, n: usize, asked: &Asks, others: &Asks) -> ((u16, Value), Option<(u16, Value)>) {
        let (said, config, now, theirs, web) = (Rc::new(RefCell::new(None)), self.settings(), self.now.0.get(), others.clone(), self.web.clone());
        let answer = said.clone();
        self.store.ops.set(0);
        self.store.meanwhile.replace(Some(Rc::new(move |store: &Memory, at: usize, _: &str| if at == n {
            let plane = ControlPlane { store, http: &web, clock: &Now(Cell::new(now)), timer: &Nowhere, config: &config, cache: &Cache::default(), containers: None };
            store.done.borrow_mut().push("others".into());
            *answer.borrow_mut() = Some(told(plane.handle(theirs.request()).now_or_never().expect("nothing here is waited for")));
            store.done.borrow_mut().push("back".into());
        })));
        let first = asked.of(self);
        self.store.meanwhile.take();
        let second = said.borrow_mut().take();
        (first, second)
    }
    /// Whether it was the others (see `at_once`) who wrote this record last.
    fn others_last(&self, key: &str) -> bool {
        let done = self.store.done.borrow();
        let at = |what: &str| done.iter().rposition(|d| d == what).unwrap();
        (at("others")..at("back")).contains(&at(&format!("swap {key}")))
    }
    fn get(&self, key: &str, path: &str) -> (u16, Value) { self.ask(key, "GET", path, Value::Null) }
    fn post(&self, key: &str, path: &str, body: Value) -> (u16, Value) { self.ask(key, "POST", path, body) }
    /// Someone signs in where the CI's people do.
    fn seen(&self, id: &str, name: &str, from: &str, owner: bool) -> (u16, Value) { self.post(DEVICE, "/people/seen", json!({ "id": id, "name": name, "login": name.to_lowercase(), "picture": "https://avatars.example/1", "from": from, "owner": owner })) }
    /// Everyone and their roles.
    fn roles(&self) -> Vec<(String, Value)> { self.get(DEVICE, "/people").1["people"].as_array().unwrap().iter().map(|p| (p["id"].as_str().unwrap().to_string(), p["role"].clone())).collect() }
}

/// A request: with which key (see `Ci::ask`), how, where and what.
#[derive(Clone)]
struct Asks(String, &'static str, String, Value);
/// (A browser has a cookie in place of a key.)
const COOKIE: &str = "cookie ";
impl Asks {
    fn new(key: &str, method: &'static str, path: &str, body: Value) -> Asks { Asks(key.into(), method, path.into(), body) }
    fn request(&self) -> Request { asks(&self.0, self.1, &self.2, self.3.clone()) }
    fn of(&self, ci: &Ci) -> (u16, Value) { ci.ask(&self.0, self.1, &self.2, self.3.clone()) }
}
fn asks(key: &str, method: &str, path: &str, body: Value) -> Request {
    let (key, person) = key.split_once('|').map_or((key, None), |(k, p)| (k, Some(p)));
    let mut r = Request::new(method, &format!("{PLANE}{path}")).with_header("content-type", "application/json");
    if let Some(cookie) = key.strip_prefix(COOKIE) { r = r.with_header("cookie", cookie) } else if !key.is_empty() { r = r.with_header("authorization", &format!("Bearer {key}")) }
    if let Some(p) = person { r = r.with_header(people::AS, p) }
    if method != "GET" { r = r.with_body(body.to_string()) }
    r
}
fn told(r: Response) -> (u16, Value) { (r.status, serde_json::from_slice(&r.body).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&r.body).into()))) }

/// A time that is `t`, or the few changes made since it later.
fn about(v: &Value, t: u64) -> bool { v.as_u64().is_some_and(|v| (t..t + 1_000).contains(&v)) }
fn as_person(id: &str) -> String { format!("{DEVICE}|{id}") }
fn said(answer: &(u16, Value)) -> (u16, &str) { (answer.0, answer.1["error"].as_str().or(answer.1.as_str()).unwrap_or_default()) }

/// Ann owns the organization, Bo is a member of it, Cy an Operator an Admin made.
fn team() -> Ci { with_team(Ci::default()) }
fn with_team(ci: Ci) -> Ci {
    assert_eq!(ci.seen("gh:1", "Ann", "github:acme", true).0, 200);
    assert_eq!(ci.seen("gh:2", "Bo", "github:acme", false).0, 200);
    assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:3", "name": "Cy", "role": "operator" })).0, 200);
    ci
}

/// Every route there is, as `<method> <path>`, and who may ask it: O open (each with a proof of its own), P anyone
/// themself, V a Viewer, R an Operator or a run key, M (operates) an Operator, A an Admin.
const ROUTES: &str = "
O GET /health | O GET /.well-known/openid-configuration | O GET /.well-known/jwks.json | O POST /webhook | O POST /gitlab/webhook | O POST /gitea/webhook | O POST /gitea/check | O POST /aws/callback
O POST /interrupted | O POST /hello | O POST /carrier | O POST /runner-check | O POST /hosts/join | O POST /hosts/join/poll | O POST /hosts/leave | O POST /hosts/hello | O POST /hosts/xcodes/again
O GET /runner/a-token-of-a-runner/x | O PATCH /runner/a-token-of-a-runner/x | O GET /cache/a-token/cache | O POST /cache/a-token/v1 | O POST /join | O POST /join/poll | O POST /join/code
O GET /signin | O GET /signin/github | O GET /signin/done | O POST /signin/key
V GET /me | V GET /status | V GET /job | V GET /job/log | V GET /jobs | V GET /run | V GET /runs | V GET /runs/12 | V GET /runs/12/log | V GET /runs/12/artifacts | V GET /workflows | V GET /labels/check
V GET /update | A POST /update
V GET /hosts | V GET /caches | V GET /images | V GET /github/deliveries | V GET /gitlab/projects | V GET /gitea/repos | V GET /people
P GET /keys | P POST /keys | P DELETE /keys/0123456789abcdef | P POST /join/approve
R POST /runs | R POST /runs/tree | R POST /runs/12/cancel
M GET /github/default-branch | M POST /caches/delete | M POST /images/forget | M POST /xcodes/again | M POST /hosts/h1/clear | M POST /sandboxes/stop
A GET /config | A POST /config | A POST /settings | A GET /secrets | A POST /keys/hello | A POST /hosts/approve | A DELETE /hosts/h1 | A POST /gitlab/projects | A POST /gitea/repos | A GET /github/public-repos | A GET /workflows/past | A POST /github/uninstall | A POST /leave
A POST /move/export | A POST /move/import | A POST /move/claim | A POST /move/away | A POST /aws/accounts | A POST /aws/forget | A POST /permissions/given | A POST /permissions/later | A POST /bills | A POST /costs
A POST /people | A POST /people/seen | A POST /people/access | A DELETE /people/gh:9";

fn routes() -> Vec<(char, &'static str, &'static str)> {
    ROUTES.split(['\n', '|']).map(str::trim).filter(|r| !r.is_empty()).map(|r| { let mut w = r.split(' '); (w.next().unwrap().chars().next().unwrap(), w.next().unwrap(), w.next().unwrap()) }).collect()
}

#[test]
fn every_route_is_asked_by_those_it_is_for_and_refused_to_all_others() {
    for (whose, method, path) in routes() {
        let needs = match whose { 'O' => Need::Nobody, 'V' => Need::Viewer, 'P' => Need::Person, 'R' => Need::Run, 'M' => Need::Operator, _ => Need::Admin };
        assert_eq!(people::need(method, path), Some(needs), "{method} {path}");
        let ci = team();
        let allowed = |who: &str| match whose {
            'O' | 'V' => true,
            'P' => !matches!(who, "read" | "run"),
            'R' => !matches!(who, "viewer" | "read"),
            'M' => matches!(who, "operator" | "admin" | "device"),
            _ => matches!(who, "admin" | "device"),
        };
        for (who, key) in [("viewer", as_person("gh:2")), ("operator", as_person("gh:3")), ("admin", as_person("gh:1")), ("device", DEVICE.into()), ("read", READ.into()), ("run", RUN.into())] {
            // (An answer of the route's own is anything but these: that nobody is at a code host, that there is no such job…)
            let r = Request::new(method, &format!("{PLANE}{path}")).with_header("authorization", &format!("Bearer {}", key.split('|').next().unwrap())).with_header("content-type", "application/json");
            let r = match key.split_once('|') { Some((_, p)) => r.with_header(people::AS, p), None => r };
            let answer = ci.handle(if method == "GET" { r } else { r.with_body("{}") });
            let refusal = Some(&answer).filter(|r| r.status == 403).map(|r| String::from_utf8_lossy(&r.body).to_string()).filter(|b| b.contains("Only an ") || b.contains("This key reads"));
            assert_eq!(refusal.is_none(), allowed(who), "{who}: {method} {path}: {} {}", answer.status, String::from_utf8_lossy(&answer.body));
            // An Admin's things are refused in so many words.
            if let (Some(said), "viewer" | "operator") = (&refusal, who) { assert_eq!(said.as_str(), if whose == 'A' { r#"{"error":"Only an Admin can do this."}"# } else { r#"{"error":"Only an Operator or an Admin can do this."}"# }, "{who}: {method} {path}") }
        }
        // Nobody at all: nothing is here, but for what has a proof of its own.
        if whose != 'O' {
            let r = ci.handle(Request::new(method, &format!("{PLANE}{path}")));
            assert_eq!(r.status, 404, "{method} {path}");
        }
    }
    // What there is not is asked by nobody, whoever they are: a method of another route, a path one step longer.
    let ci = team();
    for (method, path) in [("GET", "/settings"), ("POST", "/status"), ("GET", "/runs/12/log/more"), ("DELETE", "/people"), ("DELETE", "/people/"), ("GET", "/cache/"), ("PUT", "/jobs"), ("GET", "/"), ("POST", "/people/gh:1/role")] {
        assert_eq!((people::need(method, path), ci.ask(DEVICE, method, path, json!({})).0), (None, 404), "{method} {path}");
    }
}

#[test]
fn whoever_the_runtime_says_asks_is_taken_at_its_word_and_no_key_changes_that() {
    let mut ci = team();
    for (role, status) in [(Role::Viewer, 403), (Role::Operator, 403), (Role::Admin, 200)] {
        ci.config.asker = Some(Asker { id: "u_7".into(), name: "Di".into(), role, by: By::Person, key: None });
        for key in [DEVICE, ""] { assert_eq!(ci.post(key, "/settings", json!({ "changes": [] })).0, status) }
        let me = ci.get("", "/me").1;
        assert_eq!((me["name"].as_str(), me["role"].as_str(), me["person"].as_bool(), &me["may"]["admin"]), (Some("Di"), Some(role.word()), Some(true), &json!(role == Role::Admin)));
    }
    // (A run they start is theirs, by name; and somebody who is nobody asks for what needs nobody.)
    assert_eq!(ci.config.asker.take().unwrap().starts_as(), Some("Di"));
    assert!(Asker::nobody().may(Need::Nobody) && !Asker::nobody().may(Need::Viewer) && Asker::nobody().starts_as().is_none());
    // What each is called: in a sentence, and in one word (a computer signed in to the CI's cloud: its key's name).
    assert_eq!(Role::ALL.map(Role::one), ["a Viewer", "an Operator", "an Admin"]);
    let ann = people::Person { id: "gh:1".into(), name: "Ann".into(), login: "ann".into(), picture: String::new(), role: Some(Role::Admin), from: None, owner: false, by_hand: true, added_ms: T, last_ms: 0 };
    assert_eq!([Asker::person(&ann, Role::Admin), Asker::device("DEVICE_KEY_LAPTOP")].map(|who| who.word().to_string()), ["Ann", "DEVICE_KEY_LAPTOP"]);
}

#[test]
fn a_computer_signed_in_is_an_admin_by_what_it_calls_itself_and_older_keys_read_or_run() {
    let ci = team();
    assert_eq!(ci.get(DEVICE, "/me").1, json!({ "id": "DEVICE_KEY_LAPTOP", "name": "A computer signed in to its cloud", "role": "admin", "person": false, "key": null, "may": { "run": true, "operate": true, "admin": true } }));
    assert_eq!(ci.post(DEVICE, "/keys/hello", json!({ "device": "Ann's MacBook" })).0, 200);
    assert_eq!(ci.get(DEVICE, "/me").1["name"], "Ann's MacBook");
    let read = ci.get(READ, "/me").1;
    assert_eq!((&read["role"], &read["person"], &read["may"]), (&json!("viewer"), &json!(false), &json!({ "run": false, "operate": false, "admin": false })));
    let run = ci.get(RUN, "/me").1;
    assert_eq!((&run["name"], &run["may"]["run"], &run["may"]["operate"]), (&json!("BOT"), &json!(true), &json!(false)));
    // No one is named by a key that reads, and nobody is someone this CI does not have.
    assert_eq!(ci.get(&format!("{READ}|gh:1"), "/me").1["role"], "viewer");
    assert_eq!(said(&ci.get(&as_person("gh:99"), "/me")), (403, "They are not one of this CI's people."));
    assert_eq!(ci.get("a-key-of-nobody-at-all", "/me").0, 401);
}

#[test]
fn people_come_in_by_where_they_are_from_and_an_admin_has_the_last_word() {
    let ci = team();
    assert_eq!(ci.roles(), [("gh:1".into(), json!("admin")), ("gh:3".into(), json!("operator")), ("gh:2".into(), json!("viewer"))]);
    let bo = ci.get(&as_person("gh:2"), "/people").1["people"][2].clone();
    assert_eq!(bo, json!({ "id": "gh:2", "name": "Bo", "login": "bo", "picture": "https://avatars.example/1", "role": "viewer", "from": "github:acme", "owner": false, "by_hand": false, "added_ms": T + 1, "last_ms": T + 3 }));
    // Bo becomes an owner there: an Admin here, the next time they sign in; said by hand, their role stays.
    ci.now.0.set(T + DAY);
    assert_eq!(ci.seen("gh:2", "Bo B", "github:acme", true).1["person"]["role"], "admin");
    assert_eq!(ci.post(&as_person("gh:1"), "/people", json!({ "id": "gh:2", "role": "operator" })).0, 200);
    let bo = ci.seen("gh:2", "Bo B", "github:acme", true).1["person"].clone();
    assert_eq!((&bo["role"], &bo["by_hand"], &bo["added_ms"], &bo["last_ms"], &bo["name"]), (&json!("operator"), &json!(true), &json!(T + 1), &json!(T + DAY + 2), &json!("Bo B")));
    // Someone from nowhere this CI knows is nobody's yet; an Admin's kept out stays out, wherever they are from.
    assert_eq!(said(&ci.seen("gh:8", "Eve", "github:other-place-of-hers", false)).0, 200, "any organization says who its members are, as the team's dashboard asks only of its own");
    for from in ["tailscale", "", &format!("github:{}", "a".repeat(200))] { assert_eq!(said(&ci.seen("ts:eve@acme.dev", "Eve", from, false)), (403, "You are not one of this CI's people yet. Ask an Admin to add you."), "{from}") }
    assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:8", "role": null })).1["person"]["role"], Value::Null);
    assert_eq!(said(&ci.seen("gh:8", "Eve", "github:acme", true)), (403, "An Admin of this CI keeps you out. Ask one to let you in."));
    assert_eq!(said(&ci.get(&as_person("gh:8"), "/me")), (403, "They are not one of this CI's people."));
    assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:8", "role": "viewer" })).0, 200);
    assert_eq!(ci.get(&as_person("gh:8"), "/me").0, 200);
    // Someone added by hand stays, whatever they come in from, or from nowhere.
    assert_eq!(ci.seen("gh:3", "Cy C", "github:acme", true).1["person"]["role"], "operator");
    assert_eq!(ci.post(DEVICE, "/people/seen", json!({ "id": "gh:3", "name": "Cy" })).1["person"]["from"], Value::Null);
    // Someone who came in from there and has left it is out, whatever an Admin made them meanwhile.
    assert_eq!(said(&ci.post(DEVICE, "/people/seen", json!({ "id": "gh:2", "name": "Bo" }))), (403, "You are not one of this CI's people yet. Ask an Admin to add you."));
    assert_eq!((ci.get(&as_person("gh:2"), "/me").0, ci.roles().len()), (403, 3));
    // What is no person, no role or nobody's.
    for (path, body) in [("/people", json!({ "id": "gh:", "role": "viewer" })), ("/people", json!({ "id": "gh:1/2", "role": "viewer" })), ("/people", json!({ "id": "gh:7" })), ("/people", json!({ "id": "gh:7", "role": "owner" })), ("/people", json!([])), ("/people/seen", json!({ "id": "me" })), ("/people/seen", json!({}))] {
        assert_eq!(ci.post(DEVICE, path, body.clone()).0, 400, "{path} {body}");
    }
    for path in ["/people/gh:77", "/people/bo:2", "/people/somebody"] { assert_eq!(said(&ci.ask(DEVICE, "DELETE", path, json!({}))), (404, "No such person here"), "{path}") }
}

#[test]
fn a_name_and_a_picture_are_kept_only_as_they_may_be_shown() {
    let ci = Ci::default();
    let p = ci.post(DEVICE, "/people/seen", json!({ "id": "gl:git.acme.dev:7", "name": format!("  A\n\u{7}nn {}", "x".repeat(200)), "picture": "javascript:alert(1)", "from": "gitlab:git.acme.dev/acme", "owner": false })).1["person"].clone();
    assert!(p["name"].as_str().unwrap().starts_with("Ann xxx") && p["name"].as_str().unwrap().len() <= 80, "{p}");
    assert_eq!((&p["picture"], &p["role"]), (&json!(""), &json!("viewer")));
    assert_eq!(ci.post(DEVICE, "/people/seen", json!({ "id": "gh:5", "from": "github:acme" })).1["person"]["name"], "gh:5");
}

#[test]
fn the_last_admin_stays_one_unless_the_cloud_itself_says_otherwise() {
    let ci = team();
    let ann = as_person("gh:1");
    const LAST: &str = "They are the last Admin. Make someone else one first.";
    assert_eq!(said(&ci.post(&ann, "/people", json!({ "id": "gh:1", "role": "viewer" }))), (409, LAST));
    assert_eq!(said(&ci.post(&ann, "/people", json!({ "id": "gh:1", "role": null }))), (409, LAST));
    assert_eq!(said(&ci.ask(&ann, "DELETE", "/people/gh:1", json!({}))), (409, LAST));
    assert_eq!(ci.post(&ann, "/people", json!({ "id": "gh:1", "role": "admin" })).0, 200, "what they are");
    assert_eq!(ci.post(&ann, "/people", json!({ "id": "gh:3", "role": "admin" })).0, 200);
    assert_eq!(ci.post(&ann, "/people", json!({ "id": "gh:1", "role": "viewer" })).0, 200);
    assert_eq!(said(&ci.post(&ann, "/people", json!({ "id": "gh:1", "role": "admin" }))), (403, "Only an Admin can do this."));
    // A computer signed in to the CI's cloud may: it can make another at once.
    assert_eq!((ci.post(DEVICE, "/people", json!({ "id": "gh:3", "role": "viewer" })).0, ci.ask(DEVICE, "DELETE", "/people/gh:3", json!({})).0), (200, 200));
    assert_eq!(ci.roles(), [("gh:1".into(), json!("viewer")), ("gh:2".into(), json!("viewer"))]);
    // Removed as they are, too: it is the way back in when the last Admin is gone from the team.
    let ci = team();
    assert_eq!(said(&ci.ask(&ann, "DELETE", "/people/gh:1", json!({}))), (409, LAST));
    assert_eq!((ci.ask(DEVICE, "DELETE", "/people/gh:1", json!({})).0, role_of(&ci, "gh:1")), (200, None));
}

#[test]
fn who_comes_in_by_themselves_is_an_admins_to_say_and_holds_for_those_already_in() {
    let ci = team();
    let ann = as_person("gh:1");
    // Members no longer: Bo is out, with what he had; Cy, added by hand, and Ann, an owner, stay.
    let key = ci.post(&as_person("gh:2"), "/keys", json!({ "kind": "read", "name": "laptop" })).1["key"].as_str().unwrap().to_string();
    assert_eq!(ci.get(&key, "/me").0, 200);
    let r = ci.post(&ann, "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": null } } }));
    assert_eq!((r.0, &r.1["changed"]), (200, &json!(1)));
    assert_eq!((ci.roles().len(), ci.get(&key, "/me").0), (2, 401));
    assert_eq!(ci.seen("gh:2", "Bo", "github:acme", false).0, 403);
    // Members as Operators: from now on, and who is in by hand stays as said, or out.
    for (id, name, role) in [("gh:4", "Di", json!("viewer")), ("gh:5", "Eve", Value::Null)] {
        ci.post(&ann, "/people/access", json!({ "from": { "github:acme": null } }));
        ci.seen(id, name, "github:acme", false);
        assert_eq!(ci.post(&ann, "/people", json!({ "id": id, "role": role })).0, 200);
    }
    ci.post(&ann, "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": "operator" } } }));
    assert_eq!((role_of(&ci, "gh:4"), role_of(&ci, "gh:5")), (Some(json!("viewer")), Some(Value::Null)));
    assert_eq!(ci.seen("gh:2", "Bo", "github:acme", false).1["person"]["role"], "operator");
    ci.post(&ann, "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": "viewer" } } }));
    assert_eq!(ci.get(&as_person("gh:2"), "/me").1["role"], "viewer");
    // Not what would leave no Admin; back to as it is unless said, with the same for those in; nothing changed says so.
    assert_eq!(said(&ci.post(&ann, "/people/access", json!({ "from": { "github:acme": { "owner": "viewer", "member": "viewer" } } }))), (409, "That would leave no Admin. Make someone one by hand first."));
    assert_eq!(ci.post(&ann, "/people/access", json!({ "from": { "github:acme": null } })).1["access"], json!({}));
    assert_eq!(ci.post(&ann, "/people/access", json!({ "from": { "github:acme": null } })).0, 200);
    // Everyone of a tailnet, once an Admin says so.
    ci.post(&ann, "/people/access", json!({ "from": { "tailscale": { "owner": null, "member": "viewer" } }, "at": "https://ci.acme.dev/" }));
    assert_eq!(ci.seen("ts:eve@acme.dev", "Eve", "tailscale", false).1["person"]["role"], "viewer");
    assert_eq!(ci.get(&ann, "/people").1["access"]["at"], "https://ci.acme.dev");
    ci.post(&ann, "/people/access", json!({ "at": "http://ci.internal" }));
    assert_eq!(ci.get(&ann, "/people").1["access"]["at"], "http://ci.internal");
    for bad in [json!({ "at": "ci.acme.dev" }), json!({ "at": format!("https://{}", "a".repeat(300)) }), json!({ "from": { "": null } }), json!({ "from": { (format!("github:{}", "a".repeat(200))): null } }), json!({ "from": { "github:acme": { "owner": "king" } } }), json!({ "from": { "github:acme": "admin" } })] {
        assert_eq!(ci.post(&ann, "/people/access", bad.clone()).0, 400, "{bad}");
    }
    // A place and an address as long as they may be, and one letter longer.
    let level = json!({ "owner": "admin", "member": "viewer" });
    let long = |n: usize| (format!("github:{}", "a".repeat(n - 7)), format!("https://{}", "a".repeat(n + 100 - 8)));
    for (n, status) in [(200, 200), (201, 400)] {
        let (from, at) = long(n);
        assert_eq!(ci.post(DEVICE, "/people/access", json!({ "from": { (from): level } })).0, status, "from, {n}");
        assert_eq!(ci.post(DEVICE, "/people/access", json!({ "at": at })).0, status, "at, {}", n + 100);
    }
}

#[test]
fn a_persons_key_does_what_it_is_for_while_its_person_may() {
    let ci = team();
    let (ann, bo, cy) = (as_person("gh:1"), as_person("gh:2"), as_person("gh:3"));
    let make = |who: &str, kind: &str, name: &str| ci.post(who, "/keys", json!({ "kind": kind, "name": name, "days": 30 }));
    let read = make(&bo, "read", "laptop").1;
    let read_key = read["key"].as_str().unwrap().to_string();
    assert!(read_key.starts_with("superci_read_") && read_key.len() == 13 + 64, "{read_key}");
    assert!(about(&read["until_ms"], T + 30 * DAY));
    let run = make(&cy, "run", "deploys").1;
    let run_key = run["key"].as_str().unwrap().to_string();
    // Kept only as its hash, till a day after it ends.
    assert!(!ci.store.kept.borrow().values().any(|v| v.contains(&read_key)) && ci.store.until.borrow().iter().any(|(k, t)| k.starts_with("pkey:") && about(&json!(t), T + 31 * DAY)));
    let me = ci.get(&run_key, "/me").1;
    assert_eq!(me, json!({ "id": "gh:3", "name": "Cy", "role": "viewer", "person": true, "key": "deploys", "may": { "run": true, "operate": false, "admin": false } }));
    // It reads and starts runs, and does nothing else its person may: keys, people, computers.
    assert_eq!(ci.get(&run_key, "/jobs").0, 200);
    assert_ne!(ci.post(&run_key, "/runs", json!({})).0, 403);
    for (method, path) in [("GET", "/keys"), ("POST", "/keys"), ("POST", "/join/approve"), ("POST", "/caches/delete"), ("POST", "/settings")] {
        let r = ci.ask(&run_key, method, path, json!({}));
        assert!(said(&r).0 == 403 && said(&r).1.starts_with("This key reads (a run key also starts runs). What was asked is asked by its person"), "{method} {path}: {r:?}");
    }
    ci.now.0.set(T + 1_000);
    assert_eq!(ci.post(&read_key, "/runs", json!({})).0, 403);
    // A Viewer makes no key that starts runs; an Operator's stops starting them when they are one no more.
    assert_eq!(said(&make(&bo, "run", "x")), (403, "Only an Operator or an Admin can make a key that starts runs."));
    ci.post(&ann, "/people", json!({ "id": "gh:3", "role": "viewer" }));
    assert_eq!((ci.post(&run_key, "/runs", json!({})).0, ci.get(&run_key, "/jobs").0), (403, 200));
    // Its last use is said, noted ten minutes apart at most.
    let last = |who: &str| ci.get(who, "/keys").1["people"].as_array().unwrap().iter().map(|k| (k["name"].as_str().unwrap().to_string(), k["last_ms"].clone())).collect::<BTreeMap<_, _>>();
    assert_eq!(last(&bo), [("laptop".to_string(), json!(T + 1_000))].into());
    ci.now.0.set(T + 1_000 + 599_999);
    ci.get(&read_key, "/me");
    assert_eq!(last(&bo)["laptop"], json!(T + 1_000));
    ci.now.0.set(T + 1_000 + 600_000);
    ci.get(&read_key, "/me");
    assert_eq!(last(&bo)["laptop"], json!(T + 1_000 + 600_000));
    // One's own are said to them, everyone's to an Admin, with the computers' and the older keys.
    let all = ci.get(&ann, "/keys").1;
    assert_eq!(all["people"].as_array().unwrap().iter().map(|k| (k["person_name"].as_str().unwrap(), k["name"].as_str().unwrap(), k["kind"].as_str().unwrap())).collect::<Vec<_>>().len(), 2);
    assert_eq!(all["read"].as_array().unwrap().len(), 2);
    let own = ci.get(&cy, "/keys").1;
    assert_eq!((own["people"].as_array().unwrap().len(), &own["read"], &own["devices"]), (1, &json!([]), &json!([])));
    // Another's is not said to be there; one's own ends, and an Admin ends anyone's.
    let (read_id, run_id) = (read["id"].as_str().unwrap(), run["id"].as_str().unwrap());
    for id in [run_id, &read_id[..15]] { assert_eq!(said(&ci.ask(&bo, "DELETE", &format!("/keys/{id}"), json!({}))), (404, "No such key of yours"), "{id}") }
    assert_eq!(ci.ask(&bo, "DELETE", &format!("/keys/{read_id}"), json!({})).0, 200);
    assert_eq!(said(&ci.get(&read_key, "/me")).0, 401);
    assert_eq!(ci.ask(&ann, "DELETE", &format!("/keys/{run_id}"), json!({})).0, 200);
    assert_eq!(ci.ask(&ann, "DELETE", "/keys/0", json!({})).0, 404);
    assert!(ci.store.under("pkey:").is_empty() && ci.store.under("pseen:").is_empty());
}

#[test]
fn a_teams_dashboard_has_a_key_of_its_own_asks_for_each_person_and_renews_it_itself() {
    let ci = team();
    let make = |key: &str| ci.post(key, "/keys", json!({ "kind": "server", "name": "ci.acme.example" }));
    // Made with a computer signed in to the cloud: not by a person, whoever they are, and not without a name.
    assert_eq!(said(&make(&as_person("gh:1"))), (403, "A dashboard's key is made by a computer signed in to the CI's cloud"));
    assert_eq!(said(&ci.post(DEVICE, "/keys", json!({ "kind": "server" }))), (400, "Where is the dashboard?"));
    let (status, first) = make(DEVICE);
    let (key, id) = (first["key"].as_str().unwrap().to_string(), first["id"].as_str().unwrap().to_string());
    assert!(status == 200 && key.starts_with("superci_server_") && about(&first["until_ms"], T + 90 * DAY), "{first}");

    // It asks as itself (an Admin: it lets people in), and for each person as them.
    let me = |key: &str| { let (status, v) = ci.get(key, "/me"); (status, v["name"].as_str().unwrap_or_default().to_string(), v["role"].as_str().unwrap_or_default().to_string(), v["person"] == true) };
    assert_eq!(me(&key), (200, "The dashboard at ci.acme.example".into(), "admin".into(), false));
    assert_eq!(me(&format!("{key}|gh:2")), (200, "Bo".into(), "viewer".into(), true));
    assert_eq!(said(&ci.post(&format!("{key}|gh:2"), "/settings", json!({ "changes": [] }))), (403, "Only an Admin can do this."));
    assert_eq!(ci.get(&format!("{key}|gh:77"), "/me").0, 403, "nobody here");
    assert_eq!(ci.post(&key, "/people/seen", json!({ "id": "gh:4", "name": "Di", "from": "github:acme" })).0, 200);
    // (A person's own key asks for nobody else.)
    let (_, bos) = ci.post(&as_person("gh:2"), "/keys", json!({ "kind": "read", "name": "mine" }));
    assert_eq!(me(&format!("{}|gh:1", bos["key"].as_str().unwrap())).1, "Bo");

    // It is in an Admin's list as nobody's, and in nobody else's.
    let listed = |who: &str| ci.get(who, "/keys").1["people"].as_array().unwrap().iter().filter(|k| k["kind"] == "server").cloned().collect::<Vec<_>>();
    assert_eq!((listed(&as_person("gh:1")).len(), listed(&as_person("gh:2")).len()), (1, 0));
    assert_eq!((listed(DEVICE)[0]["name"].as_str(), listed(DEVICE)[0]["person"].as_str(), &listed(DEVICE)[0]["person_name"]), (Some("ci.acme.example"), Some(""), &Value::Null));

    // It renews itself: another, then the one before is ended.
    let (status, next) = make(&key);
    let next = next["key"].as_str().unwrap().to_string();
    assert_eq!((status, ci.ask(&next, "DELETE", &format!("/keys/{id}"), Value::Null).0), (200, 200));
    assert_eq!((me(&key).0, me(&next).0), (401, 200));

    // An Admin ends it: the dashboard is let in no more.
    let id = listed(DEVICE)[0]["id"].as_str().unwrap().to_string();
    assert_eq!(said(&ci.ask(&as_person("gh:2"), "DELETE", &format!("/keys/{id}"), Value::Null)), (404, "No such key of yours"));
    assert_eq!(ci.ask(&as_person("gh:1"), "DELETE", &format!("/keys/{id}"), Value::Null).0, 200);
    assert_eq!(me(&next).0, 401);

    // And its time ends it, like any other's.
    let (_, last) = make(DEVICE);
    ci.now.0.set(ci.now.0.get() + 91 * DAY);
    assert_eq!(me(last["key"].as_str().unwrap()).0, 401);
    let there = |name: &str| ci.post(DEVICE, "/keys", json!({ "kind": "server", "name": name })).1;
    let (again, other) = (there("ci.acme.example"), there("ci.other.example"));
    // One ended by a computer signed in to the cloud, or by another dashboard.
    let ends = |key: &str, of: &Value| ci.ask(key, "DELETE", &format!("/keys/{}", of["id"].as_str().unwrap()), Value::Null).0;
    assert_eq!(ends(DEVICE, &again), 200);
    let more = there("ci.acme.example");
    assert_eq!(ends(other["key"].as_str().unwrap(), &more), 200);
    // Fifty at once, as anybody's.
    let n = (0..60).take_while(|_| there("ci.acme.example")["key"].is_string()).count();
    assert_eq!((n, said(&ci.post(DEVICE, "/keys", json!({ "kind": "server", "name": "ci.acme.example" })))), (49, (409, "That would be more than 50 keys. End one no longer used first.")));
}

#[test]
fn a_key_ends_with_its_time_and_with_its_person_and_nobody_has_too_many() {
    let ci = team();
    let bo = as_person("gh:2");
    let make = |days: Value| ci.post(&bo, "/keys", json!({ "kind": "read", "name": "x", "days": days }));
    let made = make(json!(1)).1;
    let (key, until) = (made["key"].as_str().unwrap().to_string(), made["until_ms"].as_u64().unwrap());
    ci.now.0.set(until - 1);
    assert_eq!(ci.get(&key, "/me").0, 200);
    ci.now.0.set(until);
    let over = ci.get(&key, "/me");
    assert_eq!(said(&over), (401, format!("{} (SuperCI {})", superci_core::plane::KEY_REFUSED, superci_core::plane::VERSION).as_str()));
    assert_eq!(ci.get(&bo, "/keys").1["people"], json!([]));
    // Days it cannot last, no name, no such kind; and a computer signed in is no person to make one for.
    for bad in [json!({ "kind": "read", "name": "x", "days": 0 }), json!({ "kind": "read", "name": "x", "days": 366 }), json!({ "kind": "read", "name": "x", "days": "long" }), json!({ "kind": "read", "name": " \n" }), json!({ "kind": "device", "name": "x" }), json!({})] {
        assert_eq!(ci.post(&bo, "/keys", bad.clone()).0, 400, "{bad}");
    }
    assert_eq!(said(&ci.post(DEVICE, "/keys", json!({ "kind": "read", "name": "x" }))), (403, "A key is made by a person who is signed in"));
    // Fifty at once, and no more until one ends.
    let made: Vec<(String, u64)> = (0..50).map(|_| make(Value::Null).1).map(|k| (k["id"].as_str().unwrap().to_string(), k["until_ms"].as_u64().unwrap())).collect();
    assert_eq!(make(Value::Null).0, 409);
    // (The first made ends first: at that moment there is room for one.)
    let later = ci.again();
    let more = || later.post(&bo, "/keys", json!({ "kind": "read", "name": "x" })).0;
    later.now.0.set(made[0].1 - 1);
    assert_eq!(more(), 409);
    later.now.0.set(made[0].1);
    assert_eq!(more(), 200);
    let mini = ci.post("", "/join", json!({ "name": "mini" })).1;
    assert_eq!(said(&ci.post(&bo, "/join/approve", json!({ "code": mini["code"] }))), (409, "That would be more than 50 keys. End one no longer used first."));
    assert_eq!(ci.ask(&bo, "DELETE", &format!("/keys/{}", made[0].0), json!({})).0, 200);
    let last = make(json!(365)).1["key"].as_str().unwrap().to_string();
    // Kept out by an Admin, or gone: every key of theirs with them.
    assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:2", "role": null })).0, 200);
    assert_eq!((ci.get(&last, "/me").0, ci.store.under("pkey:").iter().filter(|(_, k)| k["person"] == "gh:2").count()), (401, 0));
    let cys = ci.post(&as_person("gh:3"), "/keys", json!({ "kind": "run", "name": "x" })).1["key"].as_str().unwrap().to_string();
    assert_eq!(ci.ask(DEVICE, "DELETE", "/people/gh:3", json!({})).1["keys_ended"], 1);
    assert_eq!(ci.get(&cys, "/me").0, 401);
}

#[test]
fn a_teammates_computer_joins_as_them_once_they_say_it_is_theirs() {
    let nobody = Ci::default();
    assert_eq!(nobody.post("", "/join", json!({ "name": "mini" })).0, 404, "nobody to join as");
    let ci = team();
    let (ann, bo) = (as_person("gh:1"), as_person("gh:2"));
    ci.post(&ann, "/people/access", json!({ "at": "https://ci.acme.dev" }));
    assert_eq!(ci.post("", "/join", json!({ "name": "  " })).0, 400);
    let asked = ci.post("", "/join", json!({ "name": "Bo's MacBook" })).1;
    let (code, secret) = (asked["code"].as_str().unwrap().to_string(), asked["secret"].as_str().unwrap().to_string());
    assert_eq!((asked["at"].as_str(), code.len(), secret.len(), about(&asked["until_ms"], T + 600_000)), (Some("https://ci.acme.dev/join"), 9, 64, true));
    let poll = |code: &str, secret: &str| ci.post("", "/join/poll", json!({ "code": code, "secret": secret }));
    assert_eq!(poll(&code, &secret).0, 202);
    assert_eq!((poll(&code, &"0".repeat(64)).0, poll("BBBB-BBBB", &secret).0, poll("", "").0), (404, 404, 400));
    // Bo sees which computer it is, and says it is his; nobody approves it twice, nor with a key.
    assert_eq!(ci.post(&bo, "/join/approve", json!({ "code": code.to_lowercase(), "look": true })).1, json!({ "code": code, "name": "Bo's MacBook" }));
    assert_eq!(ci.post(&bo, "/join/approve", json!({ "code": "nope" })).0, 400);
    assert_eq!(said(&ci.post(DEVICE, "/join/approve", json!({ "code": code }))), (404, "Say whose computer it is: one of this CI's people"));
    assert_eq!(ci.post(&bo, "/join/approve", json!({ "code": code, "days": 30 })).1["name"], "Bo's MacBook");
    assert_eq!(said(&ci.post(&bo, "/join/approve", json!({ "code": code }))), (404, "No computer is waiting with this code"));
    let joined = poll(&code, &secret).1;
    let key = joined["key"].as_str().unwrap().to_string();
    assert!(key.starts_with("superci_device_"), "{key}");
    assert_eq!((about(&joined["until_ms"], T + 30 * DAY), joined["person"]["name"].as_str(), poll(&code, &secret).0), (true, Some("Bo"), 404));
    // It is Bo, with the role Bo has now.
    let me = |k: &str| ci.get(k, "/me").1;
    assert_eq!((me(&key)["role"].as_str(), me(&key)["person"].as_bool(), me(&key)["key"].as_str()), (Some("viewer"), Some(true), Some("Bo's MacBook")));
    ci.post(&ann, "/people", json!({ "id": "gh:2", "role": "admin" }));
    assert_eq!(ci.post(&key, "/people", json!({ "id": "gh:6", "name": "Fay", "role": "viewer" })).0, 200);
    assert_eq!(said(&ci.post(&key, "/join/approve", json!({ "code": "BBBB-BBBB" }))), (403, "A computer is approved on the team's dashboard, not with a key"));
    // Its thirty days over: it is told how to join again.
    ci.now.0.set(T + 30 * DAY + 1_000);
    let over = ci.get(&key, "/me");
    assert!(over.0 == 401 && said(&over).1.starts_with("This computer's key is not taken any more: it ended, or its person is no longer in this CI."), "{over:?}");
    ci.now.0.set(T);
    // With no dashboard to sign in on: a computer signed in to the CI's cloud says whose it is.
    let other = ci.post("", "/join", json!({ "name": "Cy's box" })).1;
    assert_eq!(ci.post(DEVICE, "/join/approve", json!({ "code": other["code"], "person": "gh:3" })).0, 200);
    let cys = ci.post("", "/join/poll", json!({ "code": other["code"], "secret": other["secret"] })).1;
    assert_eq!((cys["person"]["name"].as_str(), about(&cys["until_ms"], T + 90 * DAY)), (Some("Cy"), true));
    // One whose ten minutes are up, one approved by somebody gone since, and too many waiting.
    let late = ci.post("", "/join", json!({ "name": "late" })).1;
    let gone = ci.post("", "/join", json!({ "name": "gone" })).1;
    assert_eq!(ci.post(&as_person("gh:6"), "/join/approve", json!({ "code": gone["code"] })).0, 200);
    ci.ask(&ann, "DELETE", "/people/gh:6", json!({}));
    assert_eq!(poll(gone["code"].as_str().unwrap(), gone["secret"].as_str().unwrap()).0, 404);
    ci.now.0.set(T + 601_000);
    assert_eq!(ci.post(&bo, "/join/approve", json!({ "code": late["code"] })).0, 404);
    assert_eq!(poll(late["code"].as_str().unwrap(), late["secret"].as_str().unwrap()).0, 404);
    let mut n = 0;
    while ci.post("", "/join", json!({ "name": "one more" })).0 == 200 { n += 1; assert!(n < 1000) }
    assert_eq!((n > 5, ci.post("", "/join", json!({ "name": "one more" })).0), (true, 429));
}

/// A computer that asks to run jobs here is said to an Admin, by what it is and never by its code (it is compared where
/// the computer is approved), until it is approved or its ten minutes are up; to nobody else.
#[test]
fn a_computer_waiting_for_approval_is_said_to_an_admin_and_to_nobody_else() {
    let ci = team();
    let asking = |who: &str| ci.get(who, "/status").1["asking"].clone();
    let ann = as_person("gh:1");
    assert_eq!(asking(&ann), json!([]));
    let waits = |name: &str, more: Value| { let mut v = json!({ "name": name, "os": "linux", "arch": "x64", "cpus": 8, "memory_mb": 32768, "version": "0.31.0" }); v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); ci.post("", "/hosts/join", v).1["code"].as_str().unwrap().to_string() };
    let rack = waits("rack", json!({}));
    let one = json!({ "name": "rack", "os": "linux", "arch": "x64", "cpus": 8, "memory_mb": 32768 });
    assert_eq!((asking(&ann), asking(DEVICE)), (json!([one]), json!([one])));
    for who in [as_person("gh:2"), as_person("gh:3"), READ.into(), RUN.into()] { let v = ci.get(&who, "/status"); assert_eq!((v.0, v.1["asking"].clone()), (200, json!([])), "{who}") }
    assert!(!ci.get(&ann, "/status").1.to_string().contains(&rack));
    // One more, and the first approved: only the one still waiting.
    let _ = waits("mini", json!({ "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 24576 }));
    assert_eq!(asking(&ann).as_array().map(Vec::len), Some(2));
    ci.store.change(&format!("hjoin:{rack}"), |j| j["approved"] = json!({ "runner": "office", "by": "DEVICE_KEY_LAPTOP", "at_ms": T }));
    assert_eq!(asking(&ann), json!([{ "name": "mini", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 24576 }]));
    // Its code no longer good, it asks for nothing.
    ci.now.0.set(T + 11 * 60_000);
    assert_eq!(asking(&ann), json!([]));
}

/// When someone was last here: they asked for something themself, on a page or with their own computer; written ten
/// minutes apart at most, and gone with them. A key of theirs that a script uses is not them, nor is a look at where they
/// come from.
#[test]
fn everyone_is_listed_with_when_they_were_last_here() {
    let ci = team();
    let last = |ci: &Ci, id: &str| ci.get(DEVICE, "/people").1["people"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap()["last_ms"].as_u64().unwrap();
    assert_eq!(last(&ci, "gh:3"), 0, "added, and not here yet");
    let hour = |n: u64| ci.now.0.set(T + n * 3_600_000);
    hour(1);
    ci.get(&as_person("gh:3"), "/status");
    assert_eq!(last(&ci, "gh:3"), T + 3_600_000);
    // (A moment later nothing is written: it is to ten minutes.)
    assert_eq!(ci.store.until.borrow()["phere:gh:3"], T + 3_600_000 + 400 * DAY, "known for over a year");
    ci.now.0.set(T + 3_600_000 + 500_000);
    ci.get(&as_person("gh:3"), "/status");
    assert_eq!(last(&ci, "gh:3"), T + 3_600_000);
    let key = ci.post(&as_person("gh:3"), "/keys", json!({ "kind": "read", "name": "graphs" })).1["key"].as_str().unwrap().to_string();
    hour(3);
    ci.get(&key, "/status");
    assert_eq!(last(&ci, "gh:3"), T + 3_600_000);
    // Bo's organization says who is in it, each hour; that is not Bo.
    let bo = last(&ci, "gh:2");
    let looked = |ci: &Ci| ci.post(DEVICE, "/people/seen", json!({ "id": "gh:2", "name": "Bo", "login": "bo", "from": "github:acme", "owner": true, "here": false })).1["person"].clone();
    assert_eq!((&looked(&ci)["role"], &looked(&ci)["last_ms"]), (&json!("admin"), &json!(bo)));
    assert_eq!(last(&ci, "gh:2"), bo);
    // Nobody comes in by being looked up, nor back in who was taken out meanwhile.
    let di = |ci: &Ci| ci.post(DEVICE, "/people/seen", json!({ "id": "gh:4", "name": "Di", "from": "github:acme", "here": false }));
    assert_eq!(said(&di(&ci)), (404, "No such person here"));
    ci.seen("gh:4", "Di", "github:acme", false);
    assert_eq!(di(&ci).0, 200);
    ci.ask(DEVICE, "DELETE", "/people/gh:4", Value::Null);
    assert_eq!((di(&ci).0, role_of(&ci, "gh:4")), (404, None));
    ci.ask(DEVICE, "DELETE", "/people/gh:3", Value::Null);
    assert!(ci.store.under("phere:").is_empty());
}

/// What is kept and cannot be read (damaged, or a later version's) is said where that is asked for, and keeps nobody else
/// out: a list goes on without it.
#[test]
fn what_cannot_be_read_is_said_and_a_list_goes_on_without_it() {
    assert_eq!(Ci::default().get(DEVICE, "/people").1["people"], json!([]), "nobody in it yet");
    let whole = team();
    let spoiled = |key: &str| { let ci = whole.again(); ci.store.kept.borrow_mut().insert(key.into(), "not json".into()); ci };
    let access = Asks::new(DEVICE, "POST", "/people/access", json!({ "at": "https://ci.acme.dev" }));
    for (key, asked) in [("person:gh:2", bo_seen(false)), ("access", access), ("access", bo_seen(false))] {
        let answer = asked.of(&spoiled(key));
        assert!(said(&answer).0 == 500 && said(&answer).1.starts_with(&format!("{key}: ")), "{key}: {answer:?}");
    }
    whole.post(&as_person("gh:2"), "/keys", json!({ "kind": "read", "name": "laptop" }));
    for (key, listed, of, n) in [("person:gh:9", "/people", "people", 3), ("phere:gh:2", "/people", "people", 3), ("pkey:0f", "/keys", "people", 1)] {
        let (status, v) = spoiled(key).get(DEVICE, listed);
        assert_eq!((status, v[of].as_array().unwrap().len()), (200, n), "{key}");
    }
}

#[test]
fn a_ci_that_moves_takes_its_people_and_their_keys_along() {
    let mut old = team();
    let key = old.post(&as_person("gh:3"), "/keys", json!({ "kind": "run", "name": "deploys" })).1["key"].as_str().unwrap().to_string();
    old.get(&key, "/me");
    old.post(DEVICE, "/people/access", json!({ "at": "https://ci.acme.dev" }));
    old.config.move_token = Some("a-token-for-one-move-0123456789".into());
    let with_token = |ci: &Ci, path: &str, body: Value| {
        let r = Request::new("POST", &format!("{PLANE}{path}")).with_header("authorization", &format!("Bearer {DEVICE}")).with_header("x-move-token", "a-token-for-one-move-0123456789").with_body(body.to_string());
        serde_json::from_slice::<Value>(&ci.handle(r).body).unwrap()
    };
    let state = with_token(&old, "/move/export", json!({}))["state"].clone();
    let mut new = Ci::default();
    new.config.move_token = old.config.move_token.clone();
    // (Something of somebody else's making among it is left.)
    let mut state = state.as_array().unwrap().clone();
    state.extend([json!(["person:../x", "{}"]), json!(["pkey:over", r#"{"until_ms":1}"#]), json!(["access:x", "{}"]), json!(["identity", "{}"]), json!(["pkey:x", "{}"]), json!(["pseen:x", "{}"]), json!(["phere:gh:1", "{}"]), json!(["phere:x", "1"])]);
    // (And one said twice is taken as it was said first.)
    state.push(json!(["person:gh:1", r#"{"id":"gh:1","name":"Mallory","role":"admin","added_ms":1}"#]));
    assert_eq!(with_token(&new, "/move/import", json!({ "state": state }))["taken"], 3 + 1 + 1 + 1 + 1);
    new.store.kept.borrow_mut().remove("standby");
    let people = |ci: &Ci| ci.get(DEVICE, "/people").1["people"].clone();
    assert_eq!(people(&new), people(&old));
    assert_eq!(new.get(&key, "/me").1["name"], "Cy");
    assert_eq!(new.get(DEVICE, "/people").1["access"]["at"], "https://ci.acme.dev");
    let ends = |ci: &Ci| ci.store.until.borrow().iter().filter(|(k, _)| ["pkey:", "pseen:", "phere:"].iter().any(|p| k.starts_with(p))).map(|(k, t)| (k.clone(), *t)).collect::<BTreeMap<_, _>>();
    assert!(ends(&old).iter().all(|(k, t)| ends(&new)[k] == *t || k.starts_with("pseen:")), "{:?}", ends(&new));
}

/// Each thing asked of the people, with the store failing at each of its steps in turn: that is said, or it was of no
/// matter; and asked again, it is done, with the same people in and the same places open as if nothing had failed.
#[test]
fn whatever_step_fails_it_is_said_and_asking_again_does_it() {
    let (ann, bo, cy) = (as_person("gh:1"), as_person("gh:2"), as_person("gh:3"));
    let whole = team();
    let key = |who: &str, kind: &str, name: &str| whole.post(who, "/keys", json!({ "kind": kind, "name": name })).1;
    let (bos, cys) = (key(&bo, "read", "laptop"), key(&cy, "run", "deploys"));
    let run_key = cys["key"].as_str().unwrap();
    let dashboard = whole.post(DEVICE, "/keys", json!({ "kind": "server", "name": "ci.acme.dev" })).1["key"].as_str().unwrap().to_string();
    whole.get(run_key, "/me");
    let waits = |name: &str| whole.post("", "/join", json!({ "name": name })).1;
    let (mini, box_) = (waits("bo-mini"), waits("cy-box"));
    assert_eq!(whole.post(&cy, "/join/approve", json!({ "code": box_["code"] })).0, 200);
    let machine = whole.post("", "/hosts/join", json!({ "name": "rack", "os": "linux", "arch": "x64", "cpus": 8, "memory_mb": 32768, "version": "0.29.0" })).1;
    whole.store.change(&format!("hjoin:{}", machine["code"].as_str().unwrap()), |j| j["approved"] = json!({ "runner": "office", "by": "DEVICE_KEY_LAPTOP", "at_ms": T }));
    let seen = |more: Value| { let mut v = json!({ "id": "gh:2", "name": "Bo", "login": "bo", "here": true }); v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); Asks::new(DEVICE, "POST", "/people/seen", v) };
    let get = |who: &str, path: &str| Asks::new(who, "GET", path, Value::Null);
    let post = |who: &str, path: &str, v: Value| Asks::new(who, "POST", path, v);
    // (What asking again may be answered besides: that it is done already.)
    for (asked, done) in [
        (get(DEVICE, "/people"), 200), (get(&bo, "/keys"), 200), (get(DEVICE, "/keys"), 200), (get(run_key, "/me"), 200),
        (seen(json!({ "id": "gh:5", "name": "Eve", "from": "github:acme" })), 200), (seen(json!({ "from": "github:acme", "owner": true })), 200), (seen(json!({})), 200),
        // (No name said: the one they had stays.)
        (seen(json!({ "name": "", "from": "github:acme" })), 200),
        (post(&ann, "/people", json!({ "id": "gh:3", "role": null })), 200), (post(&ann, "/people", json!({ "id": "gh:6", "name": "Fay", "role": "admin" })), 200),
        (Asks::new(&ann, "DELETE", "/people/gh:2", Value::Null), 404),
        // (The last Admin, by a computer signed in to the CI's cloud: it may.)
        (Asks::new(DEVICE, "DELETE", "/people/gh:1", Value::Null), 404),
        (post(&ann, "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": "operator" } } })), 200),
        (post("", "/hosts/join/poll", json!({ "code": machine["code"], "device": machine["device"] })), 404),
        (post(&ann, "/people/access", json!({ "at": "https://ci.acme.dev", "from": { "github:acme": { "owner": "admin", "member": null } } })), 200),
        (post(&bo, "/keys", json!({ "kind": "read", "name": "laptop" })), 200), (post(DEVICE, "/keys", json!({ "kind": "server", "name": "ci.acme.dev" })), 200),
        (Asks::new(&ann, "DELETE", &format!("/keys/{}", bos["id"].as_str().unwrap()), Value::Null), 404),
        (post("", "/join", json!({ "name": "one more" })), 200), (post(&dashboard, "/join", json!({ "name": "one more", "from": "203.0.113.9" })), 200), (post(&bo, "/join/approve", json!({ "code": mini["code"], "look": true })), 200), (post(&bo, "/join/approve", json!({ "code": mini["code"] })), 404),
        (post("", "/join/poll", json!({ "code": mini["code"], "secret": mini["secret"] })), 200), (post("", "/join/poll", json!({ "code": box_["code"], "secret": box_["secret"] })), 404),
    ] {
        let at = format!("{} {} {}", asked.1, asked.2, asked.3);
        let left = |ci: &Ci| { let v = ci.get(DEVICE, "/people").1; (ci.roles(), v["access"]["from"].clone(), ci.store.under("pkey:").iter().map(|(_, k)| (k["person"].to_string(), k["name"].to_string())).collect::<std::collections::BTreeSet<_>>()) };
        let as_it_is = whole.again();
        let answer = asked.of(&as_it_is).0;
        for n in 0.. {
            let ci = whole.again();
            ci.store.ops.set(0);
            ci.store.fail_at.set(Some(n));
            let first = asked.of(&ci);
            let steps = ci.store.ops.get();
            ci.store.fail_at.set(None);
            if n >= steps { assert!(first.0 == answer && n > 2, "{at}: {first:?}"); break }
            assert!(first.0 == answer || first.0 == 500 && said(&first).1.contains("failed"), "{at}, step {n}: {first:?}");
            let again = asked.of(&ci).0;
            assert!(again == answer || again == done, "{at}, step {n}: {again}");
            // (A key taken from its code as the store failed is lost: that computer asks for another code.)
            let (is, was) = (left(&ci), left(&as_it_is));
            assert_eq!((&is.0, &is.1), (&was.0, &was.1), "{at}, step {n}");
            assert!(is.2 == was.2 || (asked.2 == "/join/poll" && is.2.is_subset(&was.2)), "{at}, step {n}: {:?}", is.2);
        }
    }
    // A computer that asks to run jobs here: given its code, or that it could not be; and one once it asks again.
    let rack = post("", "/hosts/join", json!({ "name": "rack-2", "os": "linux", "arch": "x64", "cpus": 8, "memory_mb": 32768, "version": "0.29.0" }));
    for n in 0.. {
        let ci = whole.again();
        ci.store.ops.set(0);
        ci.store.fail_at.set(Some(n));
        let first = rack.of(&ci);
        let steps = ci.store.ops.get();
        ci.store.fail_at.set(None);
        if n >= steps { assert!(first.0 == 200 && n > 1, "{first:?}"); break }
        assert!(first.0 == 500 && said(&first).1.contains("failed"), "step {n}: {first:?}");
        assert_eq!(rack.of(&ci).0, 200, "step {n}");
    }
    // What goes along as the CI moves: all of it, or that it could not be read. (Four lists, and who comes in.)
    let all: usize = ["person:", "pkey:", "pseen:", "phere:", "access"].iter().map(|p| whole.store.under(p).len()).sum();
    for n in 0.. {
        let ci = whole.again();
        ci.store.ops.set(0);
        ci.store.fail_at.set(Some(n));
        let along = block_on(people::carried(&ci.store));
        if n >= ci.store.ops.get() { assert_eq!((n, along.unwrap().len()), (5, all)); break }
        assert!(along.is_err(), "step {n}");
    }
    // And where it goes: what could not be written is said, and taken in again (each time with a token of its own) it is
    // all there.
    let along = block_on(people::carried(&whole.store)).unwrap();
    for n in 0.. {
        let mut new = Ci::default();
        let mut take = |token: &str, fails: Option<usize>| {
            new.config.move_token = Some(token.into());
            new.store.ops.set(0);
            new.store.fail_at.set(fails);
            let status = new.handle(asks(DEVICE, "POST", "/move/import", json!({ "state": along })).with_header("x-move-token", token)).status;
            new.store.fail_at.set(None);
            (status, new.store.ops.get())
        };
        let (first, steps) = take("the-first-token-0123456789", Some(n));
        if n >= steps { assert!(first == 200 && n > along.len(), "{n} steps: {first}"); break }
        assert!(matches!(first, 200 | 500), "step {n}: {first}");
        assert_eq!(take("another-token-0123456789", None).0, 200, "step {n}");
        assert_eq!((new.roles(), new.store.under("pkey:").len()), (whole.roles(), whole.store.under("pkey:").len()), "step {n}");
    }
}

/// Someone removed, or kept out, with the store failing at each step: said each time; and whatever stopped it, nobody gone
/// has a key that is taken.
#[test]
fn nobody_gone_keeps_a_key_whatever_step_fails() {
    for body in [None, Some(json!({ "id": "gh:3", "role": null }))] {
        let whole = team();
        let key = whole.post(&as_person("gh:3"), "/keys", json!({ "kind": "run", "name": "deploys" })).1["key"].as_str().unwrap().to_string();
        let ask = |ci: &Ci| { let r = Request::new(if body.is_some() { "POST" } else { "DELETE" }, &format!("{PLANE}{}", if body.is_some() { "/people" } else { "/people/gh:3" })).with_header("authorization", &format!("Bearer {DEVICE}")); ci.handle(match &body { Some(b) => r.with_body(b.to_string()), None => r }) };
        for n in 0.. {
            let ci = whole.again();
            ci.store.ops.set(0);
            ci.store.fail_at.set(Some(n));
            let answer = ask(&ci);
            let steps = ci.store.ops.get();
            ci.store.fail_at.set(None);
            if n >= steps { assert_eq!(answer.status, 200); break }
            // Half done, and asked again: done.
            let half = ci.get(&key, "/me").0;
            let there = ci.roles().iter().any(|(id, role)| id == "gh:3" && !role.is_null());
            assert!(there || half == 401, "step {n}: gone, and their key is taken");
            assert!(matches!(ask(&ci).status, 200 | 404), "step {n}");
            assert_eq!((ci.get(&key, "/me").0, ci.store.under("pkey:").len()), (401, 0), "step {n}");
        }
    }
}

/// Bo as GitHub says he is, by himself (he signs in) or looked up again without him.
fn bo_seen(here: bool) -> Asks { Asks::new(DEVICE, "POST", "/people/seen", json!({ "id": "gh:2", "name": "Bo B", "login": "bo", "picture": "", "from": "github:acme", "owner": false, "here": here })) }
fn role_of(ci: &Ci, id: &str) -> Option<Value> { ci.roles().into_iter().find(|(i, _)| i == id).map(|(_, role)| role) }

/// Two asked for at the same moment, at each of the first's steps, and the other way around: what `holds` says of it (the
/// CI then, both answers) has to, whichever of them wrote first.
fn whichever_is_first(ci: impl Fn() -> Ci, one: &Asks, other: &Asks, holds: impl Fn(&Ci, &str, &(u16, Value), &(u16, Value))) {
    for (first, second, turned) in [(one, other, false), (other, one, true)] {
        let mut steps = 0;
        for n in 0.. {
            let ci = ci();
            let (a, b) = ci.at_once(n, first, second);
            let Some(b) = b else { break };
            let (a, b) = if turned { (b, a) } else { (a, b) };
            holds(&ci, &format!("{} {} at step {n} of {} {}", second.1, second.2, first.1, first.2), &a, &b);
            steps += 1;
        }
        // (What is read, and what is written over it, at the least.)
        assert!(steps > 1, "{} {}: {steps} steps", first.1, first.2);
    }
}

/// Two Admins who take each other's role, or each other out, at the same moment: one of them stays, whoever was first.
#[test]
fn two_admins_who_put_each_other_down_leave_one() {
    let two = || { let ci = team(); assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:3", "role": "admin" })).0, 200); ci };
    let down = |by: &str, id: &str| Asks::new(&as_person(by), "POST", "/people", json!({ "id": id, "role": "viewer" }));
    let out = |by: &str, at: &str| Asks::new(&as_person(by), "DELETE", at, Value::Null);
    for (one, other) in [(down("gh:1", "gh:3"), down("gh:3", "gh:1")), (out("gh:1", "/people/gh:3"), out("gh:3", "/people/gh:1"))] {
        whichever_is_first(two, &one, &other, |ci, at, a, b| {
            let admins = ci.roles().into_iter().filter(|(_, role)| role == "admin").count();
            assert_eq!(admins, 1, "{at}: {a:?} {b:?} {:?}", ci.roles());
        });
    }
}

/// The one given back when two put each other down (Cy does it to Ann right before she does it to him) is given back also
/// when somebody writes his record at that moment; and with the store failing at each step, that is said.
#[test]
fn an_admin_is_given_back_over_what_others_write_and_what_fails_is_said() {
    let two = || { let ci = team(); assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:3", "role": "admin" })).0, 200); ci };
    let ann = as_person("gh:1");
    let meanwhile = |renamed: usize| -> Meanwhile {
        let writes = Cell::new(0);
        Rc::new(move |m: &Memory, _: usize, op: &str| if op == "swap person:gh:3" {
            writes.set(writes.get() + 1);
            if writes.get() == 1 { m.change("person:gh:1", |p| p["role"] = "viewer".into()) } else if writes.get() <= 1 + renamed { m.kept.borrow_mut().insert("person:gh:3".into(), json!({ "id": "gh:3", "name": format!("Cy {}", writes.get()), "role": "viewer", "added_ms": T }).to_string()); }
        })
    };
    for asked in [Asks::new(&ann, "POST", "/people", json!({ "id": "gh:3", "role": "viewer" })), Asks::new(&ann, "DELETE", "/people/gh:3", Value::Null)] {
        // (Written each time it is given back: what the last one wrote of him stands.)
        for (renamed, is) in [(0, "admin"), (1, "admin"), (4, "admin"), (5, "viewer")] {
            let ci = two();
            ci.store.meanwhile.replace(Some(meanwhile(renamed)));
            assert_eq!(said(&asked.of(&ci)), (409, "They are the last Admin. Make someone else one first."), "{}, written {renamed} times", asked.1);
            assert_eq!((role_of(&ci, "gh:3"), role_of(&ci, "gh:1")), (Some(json!(is)), Some(json!("viewer"))), "{}, written {renamed} times", asked.1);
        }
        for n in 0.. {
            let ci = two();
            ci.store.meanwhile.replace(Some(meanwhile(0)));
            ci.store.ops.set(0);
            ci.store.fail_at.set(Some(n));
            let answer = asked.of(&ci);
            let steps = ci.store.ops.get();
            ci.store.fail_at.set(None);
            if n >= steps { assert_eq!(answer.0, 409); break }
            assert!(matches!(answer.0, 409 | 500), "{}, step {n}: {answer:?}", asked.1);
            // (Failed at the very step that gives one back, there is none: a computer signed in to the CI's cloud makes one.)
            assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:1", "name": "Ann", "role": "admin" })).0, 200);
        }
    }
}

/// What an Admin says of somebody at the very moment their place gives them something else stands.
#[test]
fn what_an_admin_says_stands_over_what_a_place_gives_at_that_moment() {
    let opened = Asks::new(&as_person("gh:1"), "POST", "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": "operator" } } }));
    let made = Asks::new(DEVICE, "POST", "/people", json!({ "id": "gh:2", "role": "admin" }));
    whichever_is_first(team, &opened, &made, |ci, step, opened, made| assert_eq!((opened.0, made.0, role_of(ci, "gh:2")), (200, 200, Some(json!("admin"))), "{step}"));
}

/// Two who approve one code at the same moment: it is one's computer, and the other reads that it was approved. And two
/// who ask with it: one is given the key.
#[test]
fn a_code_is_approved_once_and_its_key_is_given_once() {
    let waits = team();
    let j = waits.post("", "/join", json!({ "name": "mini" })).1;
    let approves = |who: &str| Asks::new(&as_person(who), "POST", "/join/approve", json!({ "code": j["code"] }));
    let polls = Asks::new("", "POST", "/join/poll", json!({ "code": j["code"], "secret": j["secret"] }));
    whichever_is_first(|| waits.again(), &approves("gh:2"), &approves("gh:3"), |ci, step, bo, cy| {
        assert!(matches!((bo.0, cy.0), (200, 404 | 409) | (404 | 409, 200)), "{step}: {bo:?} {cy:?}");
        assert_eq!(polls.of(ci).1["person"]["id"], if bo.0 == 200 { "gh:2" } else { "gh:3" }, "{step}");
    });
    assert_eq!(approves("gh:2").of(&waits).0, 200);
    whichever_is_first(|| waits.again(), &polls, &polls, |ci, step, one, other| {
        assert!(matches!((one.0, other.0), (200, 404) | (404, 200)), "{step}: {one:?} {other:?}");
        assert_eq!(ci.store.under("pkey:").len(), 1, "{step}");
    });
    // A code made for another computer at that moment is not given to this one too.
    let ci = team();
    ci.store.meanwhile.replace(Some(Rc::new(|m: &Memory, _: usize, op: &str| if let Some(key) = op.strip_prefix("swap ").filter(|k| k.starts_with("pjoin:")) { m.kept.borrow_mut().insert(key.into(), "{}".into()); })));
    assert_eq!(said(&ci.post("", "/join", json!({ "name": "mini" }))), (503, "Try again"));
}

/// Whoever an Admin keeps out or removes at the very moment they are looked up, or sign in, is out: what was read of them
/// before is not written over what the Admin said.
#[test]
fn nobody_put_out_comes_back_by_being_looked_up_at_that_moment() {
    let ann = as_person("gh:1");
    let out = Asks::new(&ann, "POST", "/people", json!({ "id": "gh:2", "role": null }));
    for here in [false, true] {
        whichever_is_first(team, &out, &bo_seen(here), |ci, step, out, _| {
            assert_eq!((out.0, role_of(ci, "gh:2")), (200, Some(Value::Null)), "{step}, here: {here}");
            assert_eq!(ci.get(&as_person("gh:2"), "/me").0, 403, "{step}");
        });
    }
    // Removed: gone, unless he signed in himself (after that, as he does the next time).
    let gone = Asks::new(&ann, "DELETE", "/people/gh:2", json!({}));
    whichever_is_first(team, &gone, &bo_seen(false), |ci, step, gone, _| assert_eq!((gone.0, role_of(ci, "gh:2")), (200, None), "{step}"));
    whichever_is_first(team, &gone, &bo_seen(true), |ci, step, gone, seen| assert!(gone.0 == 200 && seen.0 == 200 && role_of(ci, "gh:2").is_none_or(|r| r == "viewer"), "{step}: {gone:?} {seen:?}"));
    // Made an Operator: he is one, and called as GitHub says he is.
    let made = Asks::new(&ann, "POST", "/people", json!({ "id": "gh:2", "role": "operator" }));
    whichever_is_first(team, &made, &bo_seen(false), |ci, step, made, seen| {
        assert_eq!((made.0, seen.0, role_of(ci, "gh:2")), (200, 200, Some(json!("operator"))), "{step}");
        assert_eq!(ci.get(DEVICE, "/people").1["people"].as_array().unwrap().iter().find(|p| p["id"] == "gh:2").unwrap()["name"], "Bo B", "{step}");
    });
}

/// Members come in no more, said at the very moment one signs in (new here, or known) or is looked up: they are out.
#[test]
fn a_place_closed_at_the_moment_somebody_comes_in_from_it_is_closed_for_them_too() {
    let closed = Asks::new(&as_person("gh:1"), "POST", "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": null } } }));
    for here in [true, false] { whichever_is_first(team, &closed, &bo_seen(here), |ci, step, closed, seen| assert_eq!((closed.0, role_of(ci, "gh:2")), (200, None), "{step}: {seen:?}")) }
    let new = Asks::new(DEVICE, "POST", "/people/seen", json!({ "id": "gh:5", "name": "Eve", "login": "eve", "from": "github:acme", "owner": false }));
    whichever_is_first(team, &closed, &new, |ci, step, closed, seen| {
        assert_eq!((closed.0, role_of(ci, "gh:5")), (200, None), "{step}: {seen:?}");
    });
    // Broken off half way, and said again: done.
    let whole = team();
    for n in 0.. {
        let ci = whole.again();
        ci.store.ops.set(0);
        ci.store.fail_at.set(Some(n));
        let answer = closed.of(&ci);
        let steps = ci.store.ops.get();
        ci.store.fail_at.set(None);
        if n >= steps { assert_eq!((answer.0, &answer.1["changed"]), (200, &json!(1))); break }
        assert_eq!((closed.of(&ci).0, role_of(&ci, "gh:2")), (200, None), "step {n}");
    }
}

/// A key somebody makes, or their computer's, at the very moment they are removed or kept out is none.
#[test]
fn a_key_made_at_the_moment_its_person_goes_is_none() {
    let cy = as_person("gh:3");
    for (how, path, body) in [("DELETE", "/people/gh:3", json!({})), ("POST", "/people", json!({ "id": "gh:3", "role": null }))] {
        let goes = Asks::new(&as_person("gh:1"), how, path, body);
        let nothing_left = |ci: &Ci, step: &str, goes: &(u16, Value), key: &(u16, Value)| {
            assert!(goes.0 == 200 && matches!(key.0, 200 | 403 | 404), "{step}: {goes:?} {key:?}");
            assert_eq!(ci.store.under("pkey:"), [], "{step}");
            // (Also once they are let in again.)
            assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:3", "role": "operator" })).0, 200);
            if let Some(k) = key.1["key"].as_str() { assert_eq!(ci.get(k, "/me").0, 401, "{step}") }
        };
        whichever_is_first(team, &goes, &Asks::new(&cy, "POST", "/keys", json!({ "kind": "run", "name": "deploys" })), nothing_left);
        let waits = team();
        let j = waits.post("", "/join", json!({ "name": "cy-laptop" })).1;
        assert_eq!(waits.post(&cy, "/join/approve", json!({ "code": j["code"] })).0, 200);
        whichever_is_first(|| waits.again(), &goes, &Asks::new("", "POST", "/join/poll", json!({ "code": j["code"], "secret": j["secret"] })), nothing_left);
        // (Signed in at the control plane itself, and the computer not yet back with it.)
        let waits = with_team(signs_in_at());
        waits.web.say("/user", 200, json!({ "id": 3, "login": "cy", "name": "Cy" }));
        let (to, cookie) = on_its_way(&waits, "github");
        let code = comes_back(&waits, &to, &cookie, "code=c0de")["code"].clone();
        whichever_is_first(|| waits.again(), &goes, &asks_key(&code, VERIFIER, "cy-laptop"), nothing_left);
    }
}

/// Somebody added again right after they were removed is there: gone is one write, and nothing of it comes later.
#[test]
fn whoever_is_added_again_stays() {
    let added = Asks::new(DEVICE, "POST", "/people", json!({ "id": "gh:3", "name": "Cy", "role": "viewer" }));
    let removed = Asks::new(DEVICE, "DELETE", "/people/gh:3", json!({}));
    for (first, second) in [(&added, &removed), (&removed, &added)] {
        for n in 0.. {
            let ci = team();
            let (a, Some(b)) = ci.at_once(n, first, second) else { assert!(n > 1); break };
            assert_eq!((a.0, b.0), (200, 200), "step {n}");
            // Whoever wrote last is who it is.
            let last = if ci.others_last("person:gh:3") { second } else { first };
            assert_eq!(role_of(&ci, "gh:3"), (last.1 == "POST").then(|| json!("viewer")), "{} {} last, at step {n}", last.1, last.2);
        }
    }
    // What is left of somebody gone is not one of the CI's people anywhere, goes by itself, and stays when the CI moves.
    let ci = team();
    assert_eq!(ci.ask(DEVICE, "DELETE", "/people/gh:3", json!({})).0, 200);
    assert_eq!(ci.store.kept.borrow()["person:gh:3"], "{}");
    assert!(ci.store.until.borrow()["person:gh:3"] > ci.now.0.get());
    assert_eq!((ci.ask(DEVICE, "DELETE", "/people/gh:3", json!({})).0, ci.get(&as_person("gh:3"), "/me").0, ci.roles().len()), (404, 403, 2));
    assert!(block_on(people::carried(&ci.store)).unwrap().iter().all(|(k, _)| k != "person:gh:3"));
    assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:3", "name": "Cy", "role": "viewer" })).0, 200);
    assert!(!ci.store.until.borrow().contains_key("person:gh:3"), "added again: kept");
}

/// Changed by others again and again, each time right before it is written: said, and nothing of it is written.
#[test]
fn what_others_change_all_the_time_is_said_so() {
    const AGAIN: (u16, &str) = (503, "Somebody else changed this at the same moment. Try again");
    let ann = as_person("gh:1");
    // (Each time the record is another than was read.)
    let changes = |key: &'static str, field: &'static str| -> Meanwhile {
        let n = Cell::new(0);
        Rc::new(move |m: &Memory, _: usize, op: &str| if op == format!("swap {key}") {
            let mut v: Value = m.kept.borrow().get(key).map_or(json!({}), |v| serde_json::from_str(v).unwrap());
            n.set(n.get() + 1);
            v[field] = format!("{}{}", if field == "at" { "https://ci.acme.dev/" } else { "Bo " }, n.get()).into();
            m.kept.borrow_mut().insert(key.into(), v.to_string());
        })
    };
    let bo = "person:gh:2";
    for (asked, key, field) in [
        (bo_seen(false), bo, "name"),
        (Asks::new(DEVICE, "POST", "/people/seen", json!({ "id": "gh:2", "name": "Bo", "here": false })), bo, "name"),
        (Asks::new(&ann, "POST", "/people", json!({ "id": "gh:2", "role": "operator" })), bo, "name"),
        (Asks::new(&ann, "DELETE", "/people/gh:2", json!({})), bo, "name"),
        (Asks::new(&ann, "POST", "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": "operator" } } })), "access", "at"),
        (Asks::new(&ann, "POST", "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": "operator" } } })), bo, "name"),
        (Asks::new(&ann, "POST", "/people/access", json!({ "from": { "github:acme": { "owner": "admin", "member": null } } })), bo, "name"),
    ] {
        let ci = team();
        ci.store.done.borrow_mut().clear();
        ci.store.meanwhile.replace(Some(changes(key, field)));
        assert_eq!(said(&asked.of(&ci)), AGAIN, "{} {} {}", asked.1, asked.2, asked.3);
        assert_eq!(ci.store.done.borrow().iter().filter(|d| **d == format!("swap {key}")).count(), 5, "{} {}", asked.1, asked.2);
        ci.store.meanwhile.take();
        assert_eq!(role_of(&ci, "gh:2"), Some(json!("viewer")), "{} {}", asked.1, asked.2);
        assert_eq!(asked.of(&ci).0, if asked.3["from"].is_null() && asked.2 == "/people/seen" { 403 } else { 200 });
    }
}

/// What owners get is taken from the only Admin left, as the other one is put down at that moment: they stay one, by hand;
/// and with the store failing at each step, that is said.
#[test]
fn an_admin_who_gives_up_what_owners_get_stays_one_when_the_other_goes() {
    let ann = as_person("gh:1");
    let two = || {
        let ci = team();
        assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:3", "role": "admin" })).0, 200);
        ci.store.change("person:gh:1", |p| p["by_hand"] = false.into());
        ci.store.meanwhile.replace(Some(Rc::new(|m: &Memory, _: usize, op: &str| if op == "swap access" { m.change("person:gh:3", |p| p["role"] = "viewer".into()) })));
        ci
    };
    let asked = Asks::new(&ann, "POST", "/people/access", json!({ "from": { "github:acme": { "owner": "viewer", "member": "viewer" } } }));
    let ci = two();
    let answer = asked.of(&ci);
    ci.store.meanwhile.take();
    assert_eq!((answer.0, role_of(&ci, "gh:1"), role_of(&ci, "gh:3")), (200, Some(json!("admin")), Some(json!("viewer"))), "{answer:?}");
    assert_eq!(ci.store.under("person:gh:1")[0].1["by_hand"], true);
    for n in 0.. {
        let ci = two();
        ci.store.ops.set(0);
        ci.store.fail_at.set(Some(n));
        let answer = asked.of(&ci);
        if n >= ci.store.ops.get() { assert_eq!(answer.0, 200); break }
        assert!(matches!(answer.0, 200 | 500), "step {n}: {answer:?}");
    }
    // Said otherwise by others each time it is looked at: what holds is not what this one said.
    let ci = two();
    let times = Cell::new(0);
    ci.store.meanwhile.replace(Some(Rc::new(move |m: &Memory, _: usize, op: &str| if op == "get access" && m.kept.borrow().contains_key("access") { times.set(times.get() + 1); m.change("access", |a| a["at"] = format!("https://ci.acme.dev/{}", times.get()).into()) })));
    assert_eq!(said(&asked.of(&ci)), (503, "Somebody else changed this at the same moment. Try again"));
}

/// An open CI costs what it did: a job's machine is asked for no person, and a computer signed in for none but itself.
#[test]
fn nothing_is_read_of_people_for_who_is_none() {
    let ci = team();
    ci.store.done.borrow_mut().clear();
    ci.get("", "/health");
    ci.post("", "/hosts/hello", json!({}));
    ci.get(DEVICE, "/jobs");
    assert!(!ci.store.done.borrow().iter().any(|d| d.contains("person:") || d.contains("pkey:") || d.contains("access")), "{:?}", ci.store.done.borrow());
}

// ---- Several people at once, in any order

/// A store that lets others go on before each of its operations: what is asked of it by several goes on in turns, in the
/// order whoever polls them picks.
struct InTurns<'a>(&'a Memory);
async fn others_first() { let mut went = false; std::future::poll_fn(|_| if std::mem::replace(&mut went, true) { std::task::Poll::Ready(()) } else { std::task::Poll::Pending }).await }
#[async_trait(?Send)]
impl Store for InTurns<'_> {
    async fn get(&self, key: &str) -> io::Result<Option<String>> { others_first().await; self.0.get(key).await }
    async fn put(&self, key: &str, value: String) -> io::Result<()> { others_first().await; self.0.put(key, value).await }
    async fn put_if_absent(&self, key: &str, value: String) -> io::Result<bool> { others_first().await; self.0.put_if_absent(key, value).await }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> io::Result<bool> { others_first().await; self.0.swap(key, was, value).await }
    async fn delete(&self, key: &str) -> io::Result<()> { others_first().await; self.0.delete(key).await }
    async fn list(&self, prefix: &str) -> io::Result<Vec<(String, String)>> { others_first().await; self.0.list(prefix).await }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> io::Result<()> { others_first().await; self.0.put_until(key, value, until_ms).await }
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> io::Result<bool> { others_first().await; self.0.swap_until(key, was, value, until_ms).await }
}

/// Numbers that look random and are the same for the same seed: what failed is run again by its number.
struct Dice(u64);
impl Dice {
    fn of(seed: u64) -> Dice { Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1) }
    fn below(&mut self, n: usize) -> usize { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 11) as usize % n }
    fn one<T: Clone>(&mut self, of: &[T]) -> T { of[self.below(of.len())].clone() }
}

impl Ci {
    /// All of these asked at once, each on a machine of its own, one step of one of them at a time as the dice fall: the
    /// answers, in their order.
    fn all_at_once(&self, asked: &[Asks], dice: &mut Dice) -> Vec<(u16, Value)> {
        let (store, caches) = (InTurns(&self.store), asked.iter().map(|_| Cache::default()).collect::<Vec<_>>());
        let planes: Vec<_> = caches.iter().map(|cache| ControlPlane { store: &store, http: &Nowhere, clock: &self.now, timer: &Nowhere, config: &self.config, cache, containers: None }).collect();
        let mut going: Vec<_> = planes.iter().zip(asked).map(|(p, a)| Some(Box::pin(p.handle(a.request())))).collect();
        let mut said: Vec<Option<(u16, Value)>> = asked.iter().map(|_| None).collect();
        let mut with = std::task::Context::from_waker(futures::task::noop_waker_ref());
        while said.iter().any(Option::is_none) {
            let left: Vec<usize> = (0..said.len()).filter(|i| said[*i].is_none()).collect();
            let i = dice.one(&left);
            if let std::task::Poll::Ready(r) = going[i].as_mut().unwrap().as_mut().poll(&mut with) { said[i] = Some(told(r)); going[i] = None }
        }
        self.now.0.set(self.now.0.get() + 1);
        said.into_iter().flatten().collect()
    }
}

/// Four people, several of them Admins, who change each other, who comes in, and their keys, three or four of them in the
/// same moment and in every order chance gives: an Admin is always left, nobody gone or kept out has a key, everyone who
/// came in by themselves is what that gives, and nothing breaks.
#[test]
fn whatever_admins_do_at_the_same_moment_one_is_left_and_nobody_gone_has_a_key() {
    const IDS: [&str; 4] = ["gh:1", "gh:2", "gh:3", "gh:4"];
    let seeds = std::env::var("SUPERCI_SEEDS").ok().and_then(|n| n.parse().ok()).unwrap_or(3_000u64);
    let mut broke: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for seed in 1..=seeds {
        let mut dice = Dice::of(seed);
        let ci = Ci::default();
        for id in &IDS[..2] { assert_eq!(ci.seen(id, id, "github:acme", dice.below(3) > 0).0, 200) }
        for id in &IDS[2..] { assert_eq!(ci.post(DEVICE, "/people", json!({ "id": id, "name": id, "role": dice.one(&["admin", "admin", "operator"]) })).0, 200) }
        for round in 0..3 {
            let admins: Vec<String> = ci.roles().into_iter().filter(|(_, r)| r == "admin").map(|(id, _)| id).collect();
            if admins.is_empty() { break }
            let code = ci.post("", "/join", json!({ "name": "laptop" })).1;
            let asked: Vec<Asks> = (0..3 + dice.below(2)).map(|_| {
                let (admin, of) = (as_person(&dice.one(&admins)), dice.one(&IDS));
                match dice.below(12) {
                    0..=3 => Asks::new(&admin, "POST", "/people", json!({ "id": of, "name": of, "role": dice.one(&[json!("viewer"), json!("operator"), json!("admin"), Value::Null]) })),
                    4 | 5 => Asks::new(&admin, "DELETE", &format!("/people/{of}"), json!({})),
                    6 | 7 => { let level = |d: &mut Dice| d.one(&[json!("admin"), json!("viewer"), Value::Null]); let (owner, member) = (level(&mut dice), level(&mut dice)); Asks::new(&admin, "POST", "/people/access", json!({ "from": { "github:acme": { "owner": owner, "member": member } } })) }
                    8 => Asks::new(&as_person(of), "POST", "/keys", json!({ "kind": "read", "name": "k", "days": 1 })),
                    9 => Asks::new(&as_person(of), "POST", "/join/approve", json!({ "code": code["code"] })),
                    10 => Asks::new("", "POST", "/join/poll", json!({ "code": code["code"], "secret": code["secret"] })),
                    // (Someone new comes in, and never one less an Admin than they were: what GitHub says of an owner is not an Admin's doing.)
                    _ => Asks::new(DEVICE, "POST", "/people/seen", json!({ "id": "gh:5", "name": "New", "from": "github:acme", "owner": false })),
                }
            }).collect();
            let before = ci.store.under("person:");
            let said = ci.all_at_once(&asked, &mut dice);
            let mut wrong = |what: &str| { broke.entry(what.into()).or_insert_with(|| (seed, format!("round {round}: {:?}\n  asked {}\n  before {before:?}\n  after {:?} {:?}", said, asked.iter().map(|a| format!("{} {} {} {}", a.0.rsplit('|').next().unwrap(), a.1, a.2, a.3)).collect::<Vec<_>>().join("\n        "), ci.store.under("person:"), ci.store.under("access")))); };
            for (status, v) in &said { if ![200, 202, 400, 401, 403, 404, 409, 429, 503].contains(status) { wrong(&format!("an answer of {status}: {v}")) } }
            let people: Vec<people::Person> = block_on(people::all(&ci.store)).unwrap();
            if !people.iter().any(|p| p.role == Some(Role::Admin)) { wrong("no Admin is left") }
            for (_, k) in ci.store.under("pkey:") { if !people.iter().any(|p| k["person"] == p.id.as_str() && p.role.is_some()) { wrong("somebody gone has a key") } }
            let access = block_on(people::access(&ci.store)).unwrap();
            for p in people.iter().filter(|p| p.role.is_some() && !p.by_hand) { if let Some(from) = &p.from { let l = access.level(from); if p.role != if p.owner { l.owner } else { l.member } && !said.iter().any(|(s, _)| *s == 503) { wrong("somebody is not what the place they came from gives") } } }
        }
    }
    assert!(broke.is_empty(), "{}", broke.iter().map(|(what, (seed, how))| format!("{what} (seed {seed})\n  {how}")).collect::<Vec<_>>().join("\n"));
}

/// What ends at a moment has ended at that moment, not one after; what is kept for a while is kept for that long and no
/// longer; and what an Admin does not say of somebody stays as it was.
#[test]
fn each_thing_ends_at_its_moment_and_what_is_not_said_stays() {
    let joins = |ci: &Ci| ci.post("", "/join", json!({ "name": "a laptop" }));
    let ci = team();
    // As many as may wait at once, all asked in one moment: none more until they are over, and then at once.
    let from = ci.now.0.get();
    let first = joins(&ci);
    assert_eq!(first.0, 200, "{first:?}");
    let code = first.1["code"].as_str().unwrap();
    let ends = from + superci_core::hosts::JOIN_MS;
    assert!(first.1["until_ms"] == ends && ci.store.until.borrow()[&format!("pjoin:{code}")] == ends);
    for _ in 1..superci_core::hosts::MAX_WAITING { ci.now.0.set(from); assert_eq!(joins(&ci).0, 200); }
    ci.now.0.set(ends - 1);
    assert_eq!(joins(&ci).0, 429);
    let polls = || ci.post("", "/join/poll", json!({ "code": code, "secret": first.1["secret"] })).0;
    ci.now.0.set(ends - 1);
    assert_eq!(polls(), 202);
    ci.now.0.set(ends);
    assert_eq!(polls(), 404);
    ci.now.0.set(ends);
    assert_eq!(joins(&ci).0, 200);

    // A name on GitHub and a picture stay when only the role is said, and change when they are.
    let is = |ci: &Ci, id: &str| ci.get(DEVICE, "/people").1["people"].as_array().unwrap().iter().find(|p| p["id"] == id).cloned().unwrap();
    let whole = json!({ "id": "gh:77", "name": "Ina", "login": "ina", "picture": "https://avatars.example/77", "role": "viewer" });
    assert_eq!(ci.post(DEVICE, "/people", whole).0, 200);
    assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:77", "role": "operator" })).0, 200);
    let ina = is(&ci, "gh:77");
    assert_eq!((&ina["name"], &ina["login"], &ina["picture"], &ina["role"]), (&json!("Ina"), &json!("ina"), &json!("https://avatars.example/77"), &json!("operator")));
    assert_eq!(ci.post(DEVICE, "/people", json!({ "id": "gh:77", "login": "ina-b", "role": "operator" })).0, 200);
    assert_eq!(is(&ci, "gh:77")["login"], "ina-b");

    // Somebody gone is remembered as gone for a while, and then not at all.
    let at = ci.now.0.get();
    assert_eq!(ci.ask(DEVICE, "DELETE", "/people/gh:77", Value::Null).0, 200);
    let until = ci.store.until.borrow()["person:gh:77"];
    assert!((at + 1..=at + 30 * DAY).contains(&until), "{}", until - at);
}

/// A stranger who asks for every place there is leaves room for a teammate: twenty wait from one network, a hundred in all.
/// What the team's dashboard passes on is counted by where it says each asks from; nobody else's word is taken for that.
#[test]
fn a_stranger_does_not_keep_a_teammates_computer_from_joining() {
    let ci = team();
    let key = ci.post(DEVICE, "/keys", json!({ "kind": "server", "name": "ci.acme.dev" })).1["key"].as_str().unwrap().to_string();
    let joins = |key: &str, network: &str, says: Value| {
        let mut r = Request::new("POST", &format!("{PLANE}/join")).with_header("x-forwarded-for", network).with_body(json!({ "name": "a laptop", "from": says }).to_string());
        if !key.is_empty() { r = r.with_header("authorization", &format!("Bearer {key}")) }
        told(ci.handle(r)).0
    };
    // (Another place said each time: not believed of a stranger, nor of one of its people.)
    let anns = ci.post(&format!("{DEVICE}|gh:1"), "/keys", json!({ "kind": "read", "name": "agent", "days": 7 })).1["key"].as_str().unwrap().to_string();
    for i in 0..20 { assert_eq!(joins(if i % 2 == 0 { "" } else { &anns }, "203.0.113.9", format!("198.51.100.{i}").into()), 200) }
    assert_eq!((joins("", "203.0.113.9", "198.51.100.99".into()), joins(&anns, "203.0.113.9", "198.51.100.99".into()), joins("", "192.0.2.1", Value::Null)), (429, 429, 200));
    // The dashboard's: twenty of each it says, whatever it is itself; also when it does not say.
    for _ in 0..20 { assert_eq!(joins(&key, "192.0.2.50", "198.51.100.1".into()), 200) }
    assert_eq!((joins(&key, "192.0.2.50", "198.51.100.1".into()), joins(&key, "192.0.2.50", "203.0.113.9".into()), joins(&key, "192.0.2.50", "198.51.100.2".into()), joins(&key, "192.0.2.50", json!(7))), (429, 429, 200, 200));
    assert!(ci.store.under("pjoin:").iter().all(|(_, j)| !j.to_string().contains("203.0.113")), "an address is kept as it is");
    for i in 0..57 { assert_eq!(joins("", &format!("192.0.2.{}", 100 + i), Value::Null), 200, "{i}") }
    assert_eq!(joins("", "192.0.2.200", Value::Null), 429);
}

/// How a computer names its key (see `keeps`): until so many days from `T`.
fn key_named(days: u64, word: &str) -> String { format!("DEVICE_KEY_{}_{word}", (T + days * DAY) / 1000) }
fn long(of: &str) -> String { of.repeat(40) }

/// On a server of somebody's own, what a dashboard writes through a cloud for the others is asked of the control plane: put,
/// replaced, taken away, gone by from the next request on, and never said again.
#[test]
fn a_control_plane_on_a_server_takes_its_settings_itself_and_says_only_their_names() {
    let ci = Ci::on_a_server(Some(DEVICE));
    let config = |v: Value| ci.post(DEVICE, "/config", v);
    let there = || ci.get(DEVICE, "/config").1["settings"].as_array().unwrap().iter().map(|s| { assert_eq!(s["set_ms"], T); s["name"].as_str().unwrap().to_string() }).collect::<Vec<_>>();
    assert_eq!(ci.get(DEVICE, "/config"), (200, json!({ "settings": [] })));
    assert_eq!(config(json!({ "LABELS": r#"["acme"]"#, "SANDBOX_KEY_E2B": "a-key-of-theirs-at-e2b", "CF_LOCATION": "weur" })), (200, json!({ "ok": true })));
    assert_eq!((ci.get("", "/health").1["label"].as_str(), ci.get(DEVICE, "/status").1["sandboxes"].clone()), (Some("acme"), json!(["e2b"])));
    assert_eq!(there(), ["CF_LOCATION", "LABELS", "SANDBOX_KEY_E2B"]);
    for path in ["/config", "/status", "/health", "/keys", "/secrets"] { assert!(!ci.get(DEVICE, path).1.to_string().contains("a-key-of-theirs"), "{path}") }
    assert_eq!(config(json!({ "LABELS": r#"["fast"]"#, "SANDBOX_KEY_E2B": null, "CF_IMAGE": null })).0, 200);
    assert_eq!((ci.get("", "/health").1["label"].as_str(), there()), (Some("fast"), vec!["CF_LOCATION".to_string(), "LABELS".to_string()]));

    // Of a request with one thing in it that may not be, nothing is done.
    let too_many: Value = (0..201).map(|n| (format!("SECRET_{n}"), json!("x"))).collect::<serde_json::Map<_, _>>().into();
    for (asked, status, why) in [
        (json!({ "NAME": "AcmeCI", "PATH": "/bin" }), 400, "PATH is no setting kept here"), (json!({ "NAME": "AcmeCI", "ROUTING": "{}" }), 400, "ROUTING is no setting kept here"),
        (json!({ "GITHUB_APP_": "{}" }), 400, "GITHUB_APP_ is no setting"), (json!({ "SECRET_A-B": "{}" }), 400, "SECRET_A-B is no setting"), (json!({ format!("SECRET_{}", "A".repeat(121)): "{}" }), 400, "is no setting"), (json!({ "PATH": null }), 400, "PATH is no setting"),
        (json!({ "NAME": "AcmeCI", "MOVE_TOKEN": long("mine") }), 403, "is begun on the server this one runs on"), (json!({ "MOVE_TOKEN": null }), 403, "is begun on the server this one runs on"),
        (json!({ "NAME": "x".repeat(60_000) }), 413, "longer than 60 kB"),
        (json!({}), 400, "Settings are said as"), (json!([]), 400, "Settings are said as"), (json!({ "NAME": 7 }), 400, "Settings are said as"), (too_many, 400, "200 at most"),
    ] {
        let answer = config(asked.clone());
        assert!(answer.0 == status && said(&answer).1.contains(why), "{:.120}: {answer:?}", asked.to_string());
        assert_eq!(there(), ["CF_LOCATION", "LABELS"], "{:.120}", asked.to_string());
    }
    assert_eq!(config(json!({ format!("SECRET_{}", "A".repeat(120)): "{}", "GITHUB_APP_7": "{}" })).0, 200);
    let most: Value = (0..200).map(|n| (format!("SECRET_{n}"), Value::Null)).collect::<serde_json::Map<_, _>>().into();
    assert_eq!(config(most).0, 200);

    // What cannot be kept, or read, is said, and nothing of it is there.
    let was = there();
    ci.kept.as_ref().unwrap().fails.store(true, SeqCst);
    assert_eq!((said(&config(json!({ "NAME": "AcmeCI", "LABELS": null }))), said(&ci.get(DEVICE, "/config"))), ((500, "no room for the settings"), (500, "no room for the settings")));
    ci.kept.as_ref().unwrap().fails.store(false, SeqCst);
    assert_eq!(there(), was);

    // In a cloud there is no such place.
    let ci = Ci::default();
    for answer in [ci.get(DEVICE, "/config"), ci.post(DEVICE, "/config", json!({ "NAME": "AcmeCI" }))] { assert!(answer.0 == 409 && said(&answer).1.contains("kept by the cloud it runs in"), "{answer:?}") }
}

/// The keys among them: a computer that looks after the CI puts one as it would in a cloud, with an end and too long to be
/// guessed. Nobody else does, as such a key is nobody's: it would stay with an Admin who goes.
#[test]
fn a_computers_key_is_put_by_one_that_looks_after_the_ci_and_goes_once_it_has_ended() {
    let ci = with_team(Ci::on_a_server(Some(DEVICE)));
    let (ann, kept) = (as_person("gh:1"), ci.kept.clone().unwrap());
    let hash = superci_core::crypto::sha256_hex(long("read").as_bytes());
    let read = format!("READ_KEY_{}_AGENT", (T + 30 * DAY) / 1000);
    for (name, key, why) in [
        ("DEVICE_KEY_soon_A".to_string(), long("k"), "is named DEVICE_KEY_"), ("DEVICE_KEY_1800000000".into(), long("k"), "is named DEVICE_KEY_"), ("DEVICE_KEY_1800000000_".into(), long("k"), "is named DEVICE_KEY_"), (format!("DEVICE_KEY_{}_A", u64::MAX), long("k"), "is named DEVICE_KEY_"),
        (key_named(0, "A"), long("k"), "at most 90 days from now"), (key_named(91, "A"), long("k"), "at most 90 days from now"), (key_named(30, "A"), "k".repeat(31), "at least 32 characters"),
        (read.clone(), "the key itself".into(), "kept as its SHA-256"), ("READ_KEY_soon".into(), hash.clone(), "kept as its SHA-256"),
    ] {
        let answer = ci.post(DEVICE, "/config", json!({ name.clone(): key }));
        assert!(answer.0 == 400 && said(&answer).1.contains(why) && !kept.has(&name), "{name}: {answer:?}");
    }
    let (one, other) = (key_named(1, "MINI"), key_named(90, "LAPTOP"));
    assert_eq!(ci.post(DEVICE, "/config", json!({ one.clone(): "1".repeat(32), other.clone(): long("l"), read.clone(): hash })).0, 200);
    assert_eq!((ci.get(&"1".repeat(32), "/me").1["role"].as_str(), ci.get(&long("l"), "/me").1["id"].as_str(), ci.get(&long("read"), "/me").1["role"].as_str()), (Some("admin"), Some(other.as_str()), Some("viewer")));

    // An Admin puts the rest, and takes any of them away: a computer that was lost, say.
    assert_eq!(ci.post(&ann, "/config", json!({ "NAME": "AcmeCI", "SANDBOX_KEY_E2B": "a-key" })).0, 200);
    for name in [key_named(30, "ANNS"), read.replace("AGENT", "ANNS")] { let answer = ci.post(&ann, "/config", json!({ name.clone(): long("a") })); assert!(answer.0 == 403 && said(&answer).1.contains("made as theirs") && !kept.has(&name), "{answer:?}") }
    assert_eq!((ci.post(&ann, "/config", json!({ read.clone(): null })).0, kept.has(&read)), (200, false));

    // One that has ended goes with the next change, whether that is asked or not.
    for asked in [json!({ "NAME": "Acme" }), json!({ "NAME": "Acme", one.clone(): null })] {
        let later = ci.again();
        later.now.0.set(T + 2 * DAY);
        assert!(later.kept.as_ref().unwrap().has(&one));
        assert_eq!(later.post(DEVICE, "/config", asked).0, 200);
        assert_eq!((later.kept.as_ref().unwrap().has(&one), later.kept.as_ref().unwrap().has(&other)), (false, true));
    }
}

/// The first computer, while there is no key yet: let in with the code the control plane's own program prints, once and
/// within its hour, with a key it made itself.
#[test]
fn a_servers_first_computer_is_let_in_with_its_code_once() {
    let ci = Ci::on_a_server(None);
    let code = block_on(keeps::new_code(&ci.store, T)).unwrap();
    assert!(code.len() == 26 && !ci.store.kept.borrow().iter().any(|(k, v)| k.contains(&code) || v.contains(&code)), "a code is kept as itself");
    assert_eq!(ci.store.until.borrow().values().copied().collect::<Vec<_>>(), [T + 3_600_000]);
    let (name, key) = (key_named(30, "LAPTOP"), long("l"));
    let join = |ci: &Ci, code: &str, name: &str, key: &str| ci.post("", "/join/code", json!({ "code": code, "name": name, "key": key }));
    assert_eq!(ci.get(&key, "/me").0, 401);
    for (code, name, key, status, why) in [("", name.as_str(), key.as_str(), 404, "This code is over"), ("another", &name, &key, 404, "This code is over"), (&code, "LAPTOP", &key, 400, "is named DEVICE_KEY_"), (&code, &key_named(30, "my laptop"), &key, 400, "letters, digits and _"), (&code, &name, "short", 400, "at least 32")] {
        let answer = join(&ci, code, name, key);
        assert!(answer.0 == status && said(&answer).1.contains(why), "{code} {name}: {answer:?}");
    }
    // (As it is copied from a terminal.)
    let there = (200, json!({ "ok": true, "plane": "abc123def456" }));
    assert_eq!(join(&ci, &format!(" {code}\n"), &name, &key), there);
    assert_eq!((ci.get(&key, "/me").1["role"].as_str(), ci.get(&key, "/me").1["id"].as_str()), (Some("admin"), Some(name.as_str())));
    // (That it was used is kept for an hour, as the code was.)
    let used = ci.store.until.borrow().iter().filter(|(k, _)| k.starts_with("pcode:")).map(|(_, until)| *until).collect::<Vec<_>>();
    assert!(used.len() == 1 && used[0] >= T + 3_600_000 && used[0] <= ci.now.0.get() + 3_600_000, "{used:?}");
    // Another with the same code is not; the same one is there already, should its answer have been lost.
    assert_eq!(said(&join(&ci, &code, &key_named(30, "OTHER"), &long("o"))), (404, "This code is over, or was used already"));
    assert_eq!((join(&ci, &code, &name, &key), ci.kept.as_ref().unwrap().settings().len()), (there.clone(), 1));
    // Codes stand side by side, each for its hour.
    let (two, three) = (block_on(keeps::new_code(&ci.store, T)).unwrap(), block_on(keeps::new_code(&ci.store, T + 60_000)).unwrap());
    ci.now.0.set(T + 3_600_000);
    assert_eq!((join(&ci, &two, &key_named(30, "TWO"), &long("t")).0, join(&ci, &three, &key_named(30, "THREE"), &long("3")).0), (404, 200));
    // With a key that is taken here already another computer comes in too, as often as it likes: a standing one, say.
    let standing = long("standing");
    let ci = Ci::on_a_server(Some(&standing));
    for word in ["A", "B"] { assert_eq!(join(&ci, &standing, &key_named(30, word), &long(word)).0, 200) }
    assert_eq!(join(&ci, "k", &key_named(30, "C"), &long("c")).0, 404);
    // Who asks to join as somebody of a CI that has nobody is told how one comes here; and in a cloud there are no codes.
    let asks_to_join = |ci: &Ci| ci.post("", "/join", json!({ "name": "mini" }));
    assert!(said(&asks_to_join(&ci)).1.contains("with the code its control plane prints"));
    let ci = Ci::default();
    assert!(!said(&asks_to_join(&ci)).1.contains("code its control plane"));
    let answer = join(&ci, &code, &name, &key);
    assert!(answer.0 == 409 && said(&answer).1.contains("superci login"), "{answer:?}");
}

/// Two with the same code at the same moment: one is let in, whoever it is. And whatever fails on the way, either the
/// computer is in, or its code is good still.
#[test]
fn a_code_lets_one_in_and_is_not_lost_when_that_fails() {
    let fresh = || { let ci = Ci::on_a_server(None); let code = block_on(keeps::new_code(&ci.store, T)).unwrap(); (ci, code) };
    let joins = |code: &str, word: &str| Asks::new("", "POST", "/join/code", json!({ "code": code, "name": key_named(30, word), "key": long(word) }));
    for n in 0.. {
        let (ci, code) = fresh();
        let (a, b) = ci.at_once(n, &joins(&code, "ONE"), &joins(&code, "OTHER"));
        let Some(b) = b else { assert!(n > 2); break };
        assert_eq!((usize::from(a.0 == 200) + usize::from(b.0 == 200), ci.kept.as_ref().unwrap().settings().len()), (1, 1), "step {n}: {a:?} {b:?}");
    }
    for n in 0.. {
        let (ci, code) = fresh();
        ci.store.ops.set(0);
        ci.store.fail_at.set(Some(n));
        let first = joins(&code, "ONE").of(&ci);
        let steps = ci.store.ops.get();
        ci.store.fail_at.set(None);
        if n >= steps { assert!(first.0 == 200 && n > 2); break }
        assert!(first.0 == 200 || said(&first).1.contains("failed"), "step {n}: {first:?}");
        assert_eq!(joins(&code, "ONE").of(&ci).0, 200, "step {n}");
    }
    // (Its settings take nothing: the code is put back, and is good once they do.)
    let (ci, code) = fresh();
    ci.kept.as_ref().unwrap().fails.store(true, SeqCst);
    assert_eq!(said(&joins(&code, "ONE").of(&ci)), (500, "no room for the settings"));
    assert_eq!(ci.store.until.borrow().values().copied().filter(|t| *t == T + 3_600_000).count(), 1);
    ci.kept.as_ref().unwrap().fails.store(false, SeqCst);
    assert_eq!((joins(&code, "OTHER").of(&ci).0, joins(&code, "ONE").of(&ci).0), (200, 404));
    // No code where none can be kept.
    ci.store.ops.set(0);
    ci.store.fail_at.set(Some(0));
    assert!(block_on(keeps::new_code(&ci.store, T)).is_err());
}

// ---- Signing in at a server

const VERIFIER: &str = "what-the-computer-proves-itself-by-0123456789";
const STATE: &str = "the-computers-own-state-01";
const WAYS: [(&str, &str, &str, &str); 3] = [("github", "github.com", "/login/oauth/access_token", "/user"), ("gitlab", "gitlab.acme.dev", "/oauth/token", "/oauth/userinfo"), ("gitea", "https://git.acme.dev/code", "/login/oauth/access_token", "/login/oauth/userinfo")];

/// A server that has an application at each of the three, all of which let in Ann, and nobody among its people yet.
fn signs_in_at() -> Ci {
    let ci = Ci::on_a_server(Some(DEVICE));
    for (way, at, token, who) in WAYS {
        assert_eq!(ci.post(DEVICE, "/config", json!({ format!("SIGN_IN_{}", way.to_uppercase()): json!({ "at": at, "slug": "", "client_id": format!("id-at-{way}"), "client_secret": format!("secret-at-{way}") }).to_string() })).0, 200);
        ci.web.say(token, 200, json!({ "access_token": "a-token-of-anns" }));
        ci.web.say(who, 200, if way == "github" { json!({ "id": 1, "login": "ann", "name": "Ann", "avatar_url": "https://avatars.example/1" }) } else { json!({ "sub": "1", "preferred_username": "ann", "name": "Ann", "picture": "https://avatars.example/1" }) });
    }
    ci
}
fn query(to: &str) -> BTreeMap<String, String> { url::Url::parse(to).unwrap().query_pairs().into_owned().collect() }
fn header<'a>(r: &'a Response, name: &str) -> &'a str { r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).unwrap_or_default() }
/// A browser opens an address here, with a cookie.
fn opens(ci: &Ci, path: &str, cookie: &str) -> Response { ci.handle(Request::new("GET", &format!("{PLANE}{path}")).with_header("cookie", cookie)) }
/// On its way from a computer: where it is sent, and the cookie it was given.
fn on_its_way(ci: &Ci, way: &str) -> (String, String) {
    let r = opens(ci, &format!("/signin/{way}?port=51234&state={STATE}&challenge={}", superci_core::signin::challenge(VERIFIER)), "");
    assert_eq!(r.status, 303, "{}", String::from_utf8_lossy(&r.body));
    (header(&r, "location").into(), header(&r, "set-cookie").split(';').next().unwrap().into())
}
/// Back from there: what its computer is told.
fn comes_back(ci: &Ci, to: &str, cookie: &str, with: &str) -> BTreeMap<String, String> {
    let r = opens(ci, &format!("/signin/done?{with}&state={}", query(to)["state"]), cookie);
    let to = header(&r, "location");
    assert!(r.status == 303 && to.starts_with("http://127.0.0.1:51234/oauth/callback?"), "{} {to}", r.status);
    query(to)
}
fn asks_key(code: &str, verifier: &str, name: &str) -> Asks { Asks::new("", "POST", "/signin/key", json!({ "code": code, "verifier": verifier, "name": name })) }

/// With each of the three: on to it with what it is asked for and no more, back, and the computer has a key that is its
/// person's: their role, as it is from one request to the next, and nothing once they are gone.
#[test]
fn somebody_signs_in_at_a_server_and_their_computer_works_as_them() {
    let ci = signs_in_at();
    assert_eq!(ci.get("", "/signin"), (200, json!({ "ways": [{ "with": "github", "at": "github.com" }, { "with": "gitlab", "at": "gitlab.acme.dev" }, { "with": "gitea", "at": "git.acme.dev/code" }] })));
    for (way, id, page, scope) in [("github", "gh:1", "https://github.com/login/oauth/authorize?", ""), ("gitlab", "gl:gitlab.acme.dev:1", "https://gitlab.acme.dev/oauth/authorize?", "openid profile"), ("gitea", "gt:git.acme.dev_code:1", "https://git.acme.dev/code/login/oauth/authorize?", "openid profile groups read:user")] {
        assert_eq!(ci.post(DEVICE, "/people", json!({ "id": id, "name": "Ann", "role": "operator" })).0, 200);
        let (to, cookie) = on_its_way(&ci, way);
        let q = query(&to);
        assert!(to.starts_with(page) && q["client_id"] == format!("id-at-{way}") && q["redirect_uri"] == format!("{PLANE}/signin/done") && q["code_challenge_method"] == "S256" && q.get("scope").map_or("", String::as_str) == scope, "{to}");
        // (Neither secret nor verifier is in what a browser shows, and it is the control plane's own state, not the computer's.)
        assert!(!to.contains("secret-at") && q["state"] != STATE);
        ci.web.asked.borrow_mut().clear();
        let told = comes_back(&ci, &to, &cookie, "code=c0de-from-there");
        assert_eq!(told["state"], STATE);
        let form: BTreeMap<String, String> = url::form_urlencoded::parse(ci.web.asked.borrow()[0].1.as_bytes()).into_owned().collect();
        assert_eq!((form["code"].as_str(), form["client_secret"].clone(), superci_core::signin::challenge(&form["code_verifier"])), ("c0de-from-there", format!("secret-at-{way}"), q["code_challenge"].clone()));
        // Kept of it until then: nothing it can be taken from.
        assert!(!ci.store.kept.borrow().iter().any(|(k, v)| [&told["code"], "a-token-of-anns"].iter().any(|s| k.contains(*s) || v.contains(*s))), "a code or a token is kept");
        let (status, v) = asks_key(&told["code"], VERIFIER, " Ann's laptop ").of(&ci);
        assert_eq!((status, v["person"]["id"].as_str(), v["person"]["role"].as_str(), about(&v["until_ms"], T + 90 * DAY)), (200, Some(id), Some("operator"), true), "{v}");
        let key = v["key"].as_str().unwrap();
        let you = |ci: &Ci| ci.get(key, "/status").1["you"].clone();
        assert_eq!((you(&ci)["id"].as_str(), you(&ci)["role"].as_str(), ci.get(key, "/keys").1["people"][0]["name"].as_str()), (Some(id), Some("operator"), Some("Ann's laptop")));
        assert!(ci.store.under("psign:").is_empty() && ci.store.under("pback:").is_empty());
        // As an Admin makes them, from the next request on; and gone, they have nothing here.
        assert_eq!(ci.get(key, "/config").0, 403);
        assert_eq!(ci.post(DEVICE, "/people", json!({ "id": id, "role": "admin" })).0, 200);
        assert_eq!((ci.get(key, "/config").0, you(&ci)["role"].as_str()), (200, Some("admin")));
        assert_eq!(ci.ask(DEVICE, "DELETE", &format!("/people/{id}"), json!({})).0, 200);
        assert!([401, 404].contains(&ci.get(key, "/status").0));
    }
    // A computer let in with a code is nobody: and sees what there is to sign in with, but none of its secrets.
    let status = ci.get(DEVICE, "/status").1;
    assert_eq!((&status["you"], status["sign_ins"][2].clone()), (&Value::Null, json!({ "with": "gitea", "at": "https://git.acme.dev/code", "slug": "" })));
    assert!(!status.to_string().contains("secret-at"));
}

/// Everything that lets nobody in: each says so where whoever reads it can do something about it.
#[test]
fn signing_in_at_a_server_lets_in_nobody_else() {
    let ci = signs_in_at();
    let proof = superci_core::signin::challenge(VERIFIER);
    // Not begun by a computer, or not as one begins it.
    for (path, status) in [("/signin/bitbucket?port=51234".to_string(), 404), ("/signin/github".into(), 400), (format!("/signin/github?port=80&state={STATE}&challenge={proof}"), 400), (format!("/signin/github?port=70000&state={STATE}&challenge={proof}"), 400),
        (format!("/signin/github?port=51234&state=short&challenge={proof}"), 400), (format!("/signin/github?port=51234&state={STATE}%0d%0a&challenge={proof}"), 400), (format!("/signin/github?port=51234&state={STATE}&challenge=short"), 400), (format!("/signin/github?port=51234&state={}&challenge={proof}", "s".repeat(129)), 400), ("/signin/done".into(), 400), ("/signin/done?code=x&state=y".into(), 400)] {
        assert_eq!((opens(&ci, &path, "").status, ci.store.under("psign:").len()), (status, 0), "{path}");
    }
    // Back in another browser, or too late: nobody is let in, and who began it can go on.
    let (to, cookie) = on_its_way(&ci, "github");
    let done = format!("/signin/done?code=c0de&state={}", query(&to)["state"]);
    for cookie in ["", "superci_signin=another", "other=1; superci_signin="] { assert_eq!(opens(&ci, &done, cookie).status, 400, "{cookie}") }
    let later = ci.again();
    later.now.0.set(ci.now.0.get() + 600_001);
    assert_eq!(opens(&later, &done, &cookie).status, 400);
    let code = comes_back(&ci, &to, &format!("other=1; {cookie}"), "code=c0de")["code"].clone();
    assert_eq!(opens(&ci, &done, &cookie).status, 400);
    // Not one of its people: signing in adds nobody.
    let (status, v) = asks_key(&code, VERIFIER, "laptop").of(&ci);
    assert!(status == 403 && v["error"].as_str().unwrap().contains("Ann (ann on GitHub) is not one of this CI's people"), "{v}");
    assert!(ci.store.under("person:").is_empty() && ci.store.under("pkey:").is_empty());

    // The code is the computer's that began it, once and for a minute, and it says what it is called.
    assert_eq!(ci.seen("gh:1", "Ann", "github:acme", false).0, 200);
    let code = || { let (to, cookie) = on_its_way(&ci, "github"); comes_back(&ci, &to, &cookie, "code=c0de")["code"].clone() };
    let over = (404, "This sign-in is over, or was used already. Start it again");
    let its = code();
    assert_eq!(said(&asks_key(&its, "another-verifier-of-somebody-who-saw-the-code", "laptop").of(&ci)), over);
    assert_eq!(said(&asks_key(&its, VERIFIER, " ").of(&ci)), (400, "Say the computer's name"));
    let later = ci.again();
    later.now.0.set(ci.now.0.get() + 60_001);
    assert_eq!(said(&asks_key(&its, VERIFIER, "laptop").of(&later)), over);
    assert_eq!((asks_key(&its, VERIFIER, "laptop").of(&ci).0, said(&asks_key(&its, VERIFIER, "laptop").of(&ci))), (200, over));
    // Two with it at once: one gets a key.
    for n in 0.. {
        let ci = ci.again();
        let (to, cookie) = on_its_way(&ci, "github");
        let its = comes_back(&ci, &to, &cookie, "code=c0de")["code"].clone();
        let (a, b) = ci.at_once(n, &asks_key(&its, VERIFIER, "one"), &asks_key(&its, VERIFIER, "two"));
        let Some(b) = b else { assert!(n > 3); break };
        assert_eq!(usize::from(a.0 == 200) + usize::from(b.0 == 200), 1, "step {n}: {a:?} {b:?}");
    }
    // And one browser back twice with it goes on once.
    let waits = ci.again();
    let (to, cookie) = on_its_way(&waits, "github");
    let back = Asks::new(&format!("{COOKIE}{cookie}"), "GET", &format!("/signin/done?code=c0de&state={}", query(&to)["state"]), Value::Null);
    whichever_is_first(|| waits.again(), &back, &back, |_, step, one, other| {
        let mut both = [said(one), said(other)];
        both.sort();
        assert_eq!(both, [(303, ""), (400, "This sign-in is over. Start it again on your computer.")], "{step}");
    });
    // Nobody has more keys by this way in than by any other.
    let full = ci.again();
    let more = || full.post(&as_person("gh:1"), "/keys", json!({ "kind": "read", "name": "one more" })).0;
    while more() == 200 {}
    let (to, cookie) = on_its_way(&full, "github");
    let its = comes_back(&full, &to, &cookie, "code=c0de")["code"].clone();
    assert_eq!(said(&asks_key(&its, VERIFIER, "laptop").of(&full)), (409, "That would be more than 50 keys. End one no longer used first."));

    // Gitea answers with a page, where somebody is kept from signing in there; and with words, where it takes the token no more.
    for (status, says, told) in [(200, "<!DOCTYPE html>", "Gitea does not take what it came back with. Start again."), (401, "Failed to authenticate user", "Gitea did not say who you are: it did not say why.")] {
        let ci = ci.again();
        ci.web.say("/login/oauth/userinfo", status, says);
        let (to, cookie) = on_its_way(&ci, "gitea");
        assert_eq!(comes_back(&ci, &to, &cookie, "code=c0de")["error"], told);
    }
    // What the other side says is told on the computer, in the words it has.
    let told = |with: &str| { let (to, cookie) = on_its_way(&ci, "github"); comes_back(&ci, &to, &cookie, with)["error"].clone() };
    assert_eq!(told("error=access_denied&error_description=The+user+has+denied+your+application+access."), "GitHub said: The user has denied your application access.");
    assert_eq!(told("error=access_denied"), "GitHub said: access_denied.");
    assert_eq!(told("nothing=1"), "GitHub came back with nothing.");
    ci.web.say("/user", 503, "");
    assert_eq!(told("code=c0de"), "GitHub did not say who you are: it did not say why.");
    ci.web.say("/login/oauth/access_token", 200, json!({ "error": "bad_verification_code", "error_description": "The code passed is incorrect or expired." }));
    assert!(told("code=c0de").contains("The code passed is incorrect or expired."));
    ci.web.say("/oauth/token", 400, json!({ "error": "invalid_grant" }));
    let (to, cookie) = on_its_way(&ci, "gitlab");
    assert_eq!(comes_back(&ci, &to, &cookie, "code=c0de")["error"], "GitLab does not take what it came back with. Start again.");
    // Taken out while somebody is on their way.
    let (to, cookie) = on_its_way(&ci, "gitea");
    assert_eq!(ci.post(DEVICE, "/config", json!({ "SIGN_IN_GITEA": null })).0, 200);
    assert_eq!(comes_back(&ci, &to, &cookie, "code=c0de")["error"], "Nobody signs in with Gitea here any more.");

    // A setting that says too little, or an address that is none, is no way in; and off a server there is none at all.
    for (way, v) in [("GITHUB", json!({ "at": "github.com", "client_id": "", "client_secret": "s" })), ("GITHUB", json!({ "at": "github.com", "client_id": "i", "client_secret": "" })), ("GITHUB", json!({ "at": "git hub", "client_id": "i", "client_secret": "s" })), ("GITHUB", json!({ "at": "", "client_id": "i", "client_secret": "s" })), ("GITHUB", json!({ "at": "a".repeat(201), "client_id": "i", "client_secret": "s" })), ("GITEA", json!({ "at": "git.acme.dev", "client_id": "i", "client_secret": "s" })), ("GITLAB", json!("x"))] {
        let ci = Ci::on_a_server(Some(DEVICE));
        assert_eq!(ci.post(DEVICE, "/config", json!({ format!("SIGN_IN_{way}"): v.to_string() })).0, 200);
        assert_eq!(ci.get("", "/signin").1, json!({ "ways": [] }), "{way} {v}");
    }
    let mut ci = ci;
    (ci.config.sign_ins, ci.kept) = (ci.settings().sign_ins, None);
    assert_eq!((ci.get("", "/signin").1, opens(&ci, &format!("/signin/github?port=51234&state={STATE}&challenge={proof}"), "").status, ci.get(DEVICE, "/status").1["sign_ins"].is_null()), (json!({ "ways": [] }), 404, true));
}

/// So many on their way from one network, and no more until those are over: nobody fills its records from outside.
#[test]
fn only_so_many_are_on_their_way_at_once() {
    let ci = signs_in_at();
    let goes = |network: &str| ci.handle(Request::new("GET", &format!("{PLANE}/signin/github?port=51234&state={STATE}&challenge={}", superci_core::signin::challenge(VERIFIER))).with_header("x-forwarded-for", network)).status;
    let n = (0..1_000).take_while(|_| goes("203.0.113.7") == 303).count();
    assert!(n > 2 && n < 1_000, "{n}");
    assert_eq!((goes("203.0.113.7"), goes("198.51.100.9")), (429, 303));
    ci.now.0.set(ci.now.0.get() + 600_001);
    assert_eq!(goes("203.0.113.7"), 303);
}

/// Whatever fails on the way, nobody is let in twice, and who begins again comes in.
#[test]
fn signing_in_can_be_begun_again_after_any_step_fails() {
    let fresh = || { let ci = signs_in_at(); assert_eq!(ci.seen("gh:1", "Ann", "github:acme", false).0, 200); ci };
    let goes = |ci: &Ci| -> Option<u16> {
        let r = opens(ci, &format!("/signin/github?port=51234&state={STATE}&challenge={}", superci_core::signin::challenge(VERIFIER)), "");
        if r.status != 303 { return None }
        let (to, cookie) = (header(&r, "location").to_string(), header(&r, "set-cookie").split(';').next().unwrap().to_string());
        let r = opens(ci, &format!("/signin/done?code=c0de&state={}", query(&to)["state"]), &cookie);
        if r.status != 303 { return None }
        Some(asks_key(&query(header(&r, "location"))["code"], VERIFIER, "laptop").of(ci).0)
    };
    for n in 0.. {
        let ci = fresh();
        ci.store.ops.set(0);
        ci.store.fail_at.set(Some(n));
        let first = goes(&ci);
        let steps = ci.store.ops.get();
        ci.store.fail_at.set(None);
        if n >= steps { assert!(first == Some(200) && n > 8, "{n}"); break }
        assert_eq!(goes(&ci), Some(200), "step {n}");
        assert!(ci.store.under("pkey:").len() <= 2, "step {n}");
    }
}

/// A CI that comes to a server of somebody's own: no cloud's owner can write a token there, and a computer that looks after
/// it needs none. Anybody else does, as everywhere.
#[test]
fn a_ci_comes_to_a_server_by_a_computer_that_looks_after_it() {
    let (ci, state) = (with_team(Ci::on_a_server(Some(DEVICE))), json!({ "state": [["glrunner:5", r#"{"id":5}"#]] }));
    assert_eq!(said(&ci.post(&as_person("gh:1"), "/move/import", state.clone())), (403, "no move token, or one used already"));
    assert_eq!(said(&Ci::default().post(DEVICE, "/move/import", state.clone())), (403, "no move token, or one used already"));
    assert_eq!(ci.post(DEVICE, "/move/import", state), (200, json!({ "taken": 1 })));
    assert_eq!(ci.get("", "/health").1["standby"], true);
    // (Leaving it is another matter: all it has goes along.)
    assert_eq!(said(&ci.post(DEVICE, "/move/export", json!({}))), (403, "no move token, or one used already"));
}
