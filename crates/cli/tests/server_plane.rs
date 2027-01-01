//! A control plane in the server that serves a team's dashboard (`superci server`), with no cloud account: set up in the
//! browser or beside it from the command line, sent its jobs by GitHub, and kept through restarts, crashes, updates and a
//! change of address. The test plays GitHub, a provider, the browsers and the terminals.
#![cfg(unix)]
mod common;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::{words, Team, Visitor};
use superci::plane_here;
use superci_testkit::{serve, Served};

const AT: &str = "https://ci.acme.dev";
/// The control plane read anew for each page, and an hour of the server's upkeep over in 0.6 s.
const FRESH: (&str, &str) = ("SUPERCI_VIEWS_S", "0");
const HOUR: (&str, &str) = ("SUPERCI_HOUR_MS", "600");
const KEY: &str = superci_testkit::sandboxes::KEY;

/// The outside (GitHub, the providers), and a folder nothing is in yet.
fn outside() -> (Served, PathBuf) {
    let served = serve(|_| {});
    served.github.somebody(11, "ann", "Ann Smith", Some("admin"));
    let home = common::temp("server");
    std::fs::write(home.join("aws-at"), &served.aws.url).unwrap();
    (served, home)
}
fn folder(home: &Path) -> PathBuf { home.join("workspaces/default") }
fn comes_to(mut holds: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(30);
    loop { if holds() { return true } if Instant::now() > until { return false } std::thread::sleep(Duration::from_millis(40)) }
}
/// A command beside the server: how it ended, and what it said.
fn says(home: &Path, line: &str) -> (i32, String) {
    let o = common::command(home).args(line.split(' ')).env("SUPERCI_DAYTONA_KEY", KEY).output().unwrap();
    (o.status.code().unwrap_or(-1), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)))
}
fn does(home: &Path, line: &str) -> String { let (ended, said) = says(home, line); assert_eq!(ended, 0, "{line}: {said}"); said }
fn refused(home: &Path, line: &str) -> String { let (ended, said) = says(home, line); assert_ne!(ended, 0, "{line}: {said}"); said }
/// The control plane's own answer, by the server's address.
fn plane(t: &Team, path: &str) -> common::Answered { Visitor::of(t).asks("GET", &format!("/control-plane{path}"), &[], b"") }
fn its_id(t: &Team) -> String { plane(t, "/health").json()["plane"].as_str().unwrap_or_else(|| panic!("no control plane answers: {:?}", t.heard())).to_string() }
/// Its settings, as they are in the folder.
fn setting(home: &Path, at: &str, name: &str, value: Option<&str>) { plane_here::reaches(at, at, &folder(home)); plane_here::put(at, name, value).unwrap() }
fn settings(home: &Path, at: &str) -> Vec<String> { plane_here::reaches(at, at, &folder(home)); plane_here::names(at) }
fn page(v: &Visitor, at: &str) -> String {
    let at = format!("{at}{}fragment=1", if at.contains('?') { '&' } else { '?' });
    for _ in 0..150 {
        let r = v.get(&at);
        if r.status == 200 && !r.body.contains("Reading your control plane…") && !r.body.contains("data-loading=") { return r.body }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("{at} is not there after fifteen seconds: {}", v.get(&at).words())
}
/// An event of GitHub's, sent where its App says.
fn sent(t: &Team, (body, signature): (Vec<u8>, String)) -> u16 {
    Visitor::of(t).asks("POST", "/control-plane/webhook", &[("sec-fetch-site", ""), ("x-github-event", "workflow_job"), ("x-hub-signature-256", &signature), ("x-forwarded-for", "192.0.2.7")], &body).status
}
fn ends(t: &mut Team) { t.child.kill().unwrap() }

/// Set up from the link the server printed: a name, this server, GitHub to sign in with.
fn set_up(served: &Served, t: &mut Team) -> Visitor {
    let (v, link) = (Visitor::of(t), t.link());
    // (Who has another link than the one it printed sets nothing up, and uses that one up for nobody.)
    assert!(v.get("/setup?k=another").words().contains("This link is over"));
    assert_eq!(v.post("/setup/open", &[("k", "another"), ("name", "Acme CI")]).status, 410);
    assert_eq!(v.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap()), ("name", "Acme CI")]).to(), "/setup");
    assert_eq!(v.get("/setup").to(), "/");
    let asked = words(&page(&v, "/"));
    assert!(asked.contains("Where should your control plane run?") && asked.contains("This server") && asked.contains("No cloud account needed") && asked.contains("With a provider, you sign in there first."), "{asked}");
    assert_eq!(v.post("/plane/server", &[]).to(), "/?p=plane");
    // (A second press, while it is made or once it is, makes no other.)
    let again = v.post("/plane/server", &[]);
    assert!(again.status == 303 || (again.status == 409 && again.words().contains("on this server already")), "{} {}", again.status, again.words());
    assert!(comes_to(|| { let r = v.get("/setup"); r.status == 200 && r.words().contains("How does your team sign in?") }), "{:?}", t.heard());
    let steps = v.get("/setup").words();
    assert!(steps.contains("Acme CI is running · This server · ci.acme.dev"), "{steps}");
    let form = v.post("/setup/github", &[("org", "acme")]);
    let install = v.get(&served.github.makes(&form.body)).to().to_string();
    assert_eq!(v.get(&served.github.installs(&install, "ann")).to(), "/");
    v
}

/// From nothing to a job that ran, and on through a crash in the middle of it.
#[test]
fn a_ci_lives_on_the_server_alone() {
    let (served, home) = outside();
    let mut t = common::team(&home, AT, &[FRESH]);
    assert_eq!(plane(&t, "/health").to(), "/signin?next=%2Fcontrol-plane%2Fhealth");
    // (A computer given a page's address here: told where to look, and once there is a control plane here, which it is.)
    let joins = |t: &Team| { let r = Visitor::of(t).asks("POST", "/?p=planes/hosts/join", &[("content-type", "application/json"), ("sec-fetch-site", "")], b"{}"); (r.status, r.json()) };
    assert_eq!(joins(&t), (409, serde_json::json!({ "error": "That is your team's dashboard. Open it there, then Providers, Your computers, Add a computer" })));
    let mut ann = set_up(&served, &mut t);
    let id = its_id(&t);
    assert_eq!(Visitor::of(&t).get("/ready").json()["ok"], true);
    assert_eq!(joins(&t), (409, serde_json::json!({ "error": "That is your team's dashboard. Its control plane is at https://ci.acme.dev/control-plane", "plane": "https://ci.acme.dev/control-plane" })));

    // GitHub is told to send its jobs there.
    let form = ann.post("/github/start", &[("login", "acme")]).body.replace("&quot;", "\"").replace("&amp;", "&");
    assert!(form.contains(r#""url":"https://ci.acme.dev/control-plane/webhook""#), "{form}");
    setting(&home, AT, "GITHUB_APP", Some(&superci_testkit::github::GitHub::app().to_string()));
    let r = ann.post("/runners/key", &[("provider", "daytona"), ("token", KEY), ("address", "https://app.daytona.io/api")]);
    assert_eq!(r.status, 303, "{}", r.words());

    // A job: a machine is started for it at the provider, in answer to GitHub's word.
    let boxes = || served.github.sandboxes.machines("daytona");
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let (job, queued) = served.github.queue("build", "superci/provider=daytona", now());
    assert_eq!(sent(&t, (queued.0.clone(), format!("sha256={}", "0".repeat(64)))), 401);
    assert!(boxes().is_empty());
    assert_eq!(sent(&t, queued.clone()), 202, "{:?}", t.heard());
    assert!(comes_to(|| boxes().len() == 1), "{:?}", t.heard());

    // (Ended before the machine's id is kept, it is deleted by the sweep, every ten minutes: not waited for here.)
    let kept = || rusqlite::Connection::open(folder(&home).join("plane.db")).and_then(|c| c.query_row("SELECT count(*) FROM records WHERE key = ?1 AND value LIKE '%\"machine_id\":\"%'", [format!("job:{job}")], |r| r.get::<_, i64>(0)));
    assert!(comes_to(|| kept() == Ok(1)), "{:?}", t.heard());

    // The server ends without a word, and is started again: nothing was lost, and nothing is done twice.
    ends(&mut t);
    let t = common::team(&home, AT, &[FRESH]);
    ann.at(&t);
    assert_eq!((its_id(&t), sent(&t, queued)), (id, 202));
    let runner = served.github.runner_names().pop().unwrap();
    assert_eq!(sent(&t, served.github.start_on(job, &runner)), 202);
    assert_eq!(sent(&t, served.github.finish(job, "success", "hello", now())), 202);
    assert!(comes_to(|| page(&ann, "/?p=runs").contains("Build and Test")), "{}", words(&page(&ann, "/?p=runs")));
    assert!(comes_to(|| boxes().is_empty()), "its machine is still there: {:?}", t.heard());
    assert_eq!(served.github.runner_names().len(), 1);

    // Its page says where it is, and how it is deleted: with everything.
    let its = page(&ann, "/?p=planes");
    for says in ["This server · ci.acme.dev", "Operational", "ci.acme.dev/control-plane"] { assert!(words(&its).contains(says), "{says}: {}", words(&its)) }
    assert!(!its.contains(KEY));
    // (No key of its is in what the server said.)
    assert!(!t.heard().iter().any(|l| l.contains(KEY)), "{:?}", t.heard());
}

/// Beside the server, as `docker exec` runs a command: made, looked at, copied, changed and deleted from there.
#[test]
fn a_command_beside_the_server_sets_it_up_and_deletes_it() {
    let (_served, home) = outside();
    // No server there: none is made, and it is said what to start.
    assert!(refused(&home, "planes create server").contains("superci server --url="));
    let mut t = common::team(&home, "http://ci.acme.test", &[FRESH]);
    assert!(refused(&home, "planes backup").contains("Say which file to make"));
    assert!(does(&home, "planes create server --dry-run").contains("Nothing was changed") && !folder(&home).join("plane.db").exists());
    let said = does(&home, "planes create server");
    assert!(said.contains("The control plane is running: http://ci.acme.test/control-plane"), "{said}");
    let id = its_id(&t);
    assert!(refused(&home, "planes create server").contains("on this server already"));
    assert!(does(&home, "planes list").contains("This server · ci.acme.test") && does(&home, "status").contains(&format!("Control plane This server · ci.acme.test · {}", env!("CARGO_PKG_VERSION"))));
    does(&home, "limits update --monthly-usd=50");

    // What it keeps is its owner's alone, and a copy of it too; a copy takes no other file's place.
    let copy = home.join("copy.db");
    let line = format!("planes backup {}", copy.display());
    assert!(does(&home, &format!("{line} --dry-run")).contains("Nothing was changed") && !copy.exists());
    assert!(does(&home, &line).contains("its keys included"));
    for file in [&copy, &folder(&home).join("plane.db")] { assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(file).unwrap().permissions()) & 0o777, 0o600, "{}", file.display()) }
    assert!(refused(&home, &line).contains("could not be written"));

    // Updated, as one elsewhere is: what it has with providers.
    does(&home, "planes update --confirm");

    // (The one in use goes with all it made, by the command that says so.)
    assert!(refused(&home, &format!("planes delete {id} --confirm")).contains("This control plane is in use"));
    does(&home, "leave --confirm");
    assert!(comes_to(|| plane(&t, "/health").status == 303), "{:?}", t.heard());
    assert!(!folder(&home).join("plane.db").exists() && refused(&home, &line.replace("copy", "other")).contains("There is no control plane on this server"));
    // Another, with nothing of the one before; and the copy put back in its place is that one again.
    does(&home, "planes create server");
    // (At once after another, before the server looked in between: that one is found as soon.)
    does(&home, "leave --confirm");
    let began = Instant::now();
    does(&home, "planes create server");
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    assert!(its_id(&t) != id && !does(&home, "limits retrieve").contains("$50"));
    ends(&mut t);
    for f in ["plane.db-wal", "plane.db-shm"] { let _ = std::fs::remove_file(folder(&home).join(f)); }
    std::fs::copy(&copy, folder(&home).join("plane.db")).unwrap();
    let t = common::team(&home, "http://ci.acme.test", &[FRESH]);
    assert!(its_id(&t) == id && does(&home, "limits retrieve").contains("$50"), "{:?}", t.heard());
}

/// What it cannot start with is said, nothing of it is touched, and the server does not go on as if there were none.
#[test]
fn it_does_not_start_with_what_it_cannot_read() {
    let (_served, home) = outside();
    let mut t = common::team(&home, AT, &[FRESH]);
    does(&home, "planes create server");
    let serve = || says(&home, "server --url=https://ci.acme.dev --listen=127.0.0.1:0");
    // Two would each do every job.
    let (ended, said) = serve();
    assert!(ended != 0 && said.contains("Another server runs the control plane in") && said.contains("Stop that one first."), "{ended} {said}");
    assert_eq!(its_id(&t).len(), 12);
    assert_eq!(t.child.stops(), Some(0));

    let db = folder(&home).join("plane.db");
    let was = std::fs::read(&db).unwrap();
    // (From a newer SuperCI: what is at byte 60 is the layout's number.)
    let mut newer = was.clone();
    newer[60..64].copy_from_slice(&99u32.to_be_bytes());
    let mut damaged = was.clone();
    damaged[4096..].fill(7);
    for (bytes, why) in [(newer, "is from a newer SuperCI than this one"), (damaged, "plane.db is damaged: "), (b"not a database, and longer than its first hundred bytes would be, so that it is read as one: no".to_vec(), "plane.db cannot be opened: ")] {
        std::fs::write(&db, &bytes).unwrap();
        let (ended, said) = serve();
        assert!(ended != 0 && said.contains(why) && std::fs::read(&db).unwrap() == bytes, "{why}: {ended} {said}");
    }
    std::fs::write(&db, was).unwrap();
    let t = common::team(&home, AT, &[FRESH]);
    assert_eq!(its_id(&t).len(), 12);
}

/// Another version in its place: what was kept is copied first, once; and what it has with providers is updated, by itself.
#[test]
fn another_version_keeps_a_copy_of_what_was() {
    let (_served, home) = outside();
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    does(&home, "planes create server");
    let id = its_id(&t);
    assert_eq!(t.child.stops(), Some(0));
    let before = || std::fs::read_dir(folder(&home)).unwrap().flatten().map(|f| f.file_name().into_string().unwrap()).filter(|n| n.starts_with("plane-before-")).collect::<Vec<_>>();
    assert!(before().is_empty());
    superci::plane_here::was_version(&folder(&home), "0.0.1").unwrap();
    std::fs::write(folder(&home).join("plane-before-0.0.1.db"), "older").unwrap();
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    t.says(&format!("SuperCI was 0.0.1 here and is {} now.", env!("CARGO_PKG_VERSION")));
    assert_eq!((its_id(&t), before()), (id, vec![format!("plane-before-{}.db", env!("CARGO_PKG_VERSION"))]));
    t.says("POST /plane/update → 303");
    assert_eq!(t.child.stops(), Some(0));
    let t = common::team(&home, AT, &[FRESH, HOUR]);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!t.heard().iter().any(|l| l.contains("SuperCI was") || l.contains("/plane/update")), "{:?}", t.heard());
}

/// Started at another address, or with another one for what comes from outside: GitHub is told, and everything goes on.
#[test]
fn at_another_address_github_is_told() {
    let (served, home) = outside();
    let mut t = common::team(&home, AT, &[FRESH]);
    let mut ann = set_up(&served, &mut t);
    setting(&home, AT, "GITHUB_APP", Some(&superci_testkit::github::GitHub::app().to_string()));
    let id = its_id(&t);
    assert_eq!(t.child.stops(), Some(0));
    served.github.fail("PATCH", "/app/hook/config", 500, "An error");
    let mut t = common::team_with(&home, AT, &["--public-url=https://hooks.acme.dev/"], &[FRESH]);
    t.says("GitHub or GitLab could not be told yet");
    served.github.fail_none();
    ends(&mut t);
    let mut t = common::team_with(&home, AT, &["--public-url=https://hooks.acme.dev/"], &[FRESH]);
    t.says("The control plane was at https://ci.acme.dev/control-plane and is at https://hooks.acme.dev/control-plane now");
    assert_eq!(its_id(&t), id);
    assert!(plane(&t, "/.well-known/openid-configuration").body.contains(r#""issuer":"https://hooks.acme.dev/control-plane""#));
    // By the name for outside it answers as well, and there only it: the dashboard is not at that name.
    let outside = Visitor::to(t.port, "https://hooks.acme.dev");
    assert_eq!((outside.get("/control-plane/health").json()["plane"].as_str(), outside.get("/").status), (Some(id.as_str()), 421));
    ann.at(&t);
    assert!(words(&page(&ann, "/?p=planes")).contains("This server · hooks.acme.dev"), "{:?}", t.heard());
}

/// What comes from the internet to it: nobody's cookies go in, nothing of it is a page, and nobody takes all of it.
#[test]
fn what_is_sent_to_it_is_held_within_bounds() {
    let (_served, home) = outside();
    let t = common::team(&home, AT, &[FRESH]);
    does(&home, "planes create server");
    let v = Visitor::of(&t);
    let r = plane(&t, "/health");
    assert!(r.header("content-security-policy").contains("sandbox") && r.header("x-content-type-options") == "nosniff" && r.header("set-cookie").is_empty(), "{:?}", r.headers);
    assert_eq!((v.asks("HEAD", "/control-plane/health", &[], b"").body.as_str(), v.asks("HEAD", "/control-plane/health", &[], b"").status), ("", 200));
    // Its own things are for whoever has a key, whatever the address says.
    for path in ["/status", "/people", "/settings", "/status?x=/health", "//status", "/../status", "/nothing"] { let r = plane(&t, path); assert!([401, 403, 404].contains(&r.status), "{path}: {} {}", r.status, r.body) }
    assert_eq!(v.get("/control-planes").to(), "/signin?next=%2Fcontrol-planes");
    // A long body is taken, one longer than any event of GitHub's is not, and one in parts is put together.
    let send = |length: usize| v.asks("POST", "/control-plane/webhook", &[("sec-fetch-site", "")], &vec![b'a'; length]).status;
    assert_eq!((send(2 << 20), send((25 << 20) + 1)), (401, 413));
    let raw = |bytes: &[u8]| { let mut s = std::net::TcpStream::connect(("127.0.0.1", t.port)).unwrap(); s.write_all(bytes).unwrap(); let mut out = String::new(); let _ = s.read_to_string(&mut out); out.get(9..12).unwrap_or_default().to_string() };
    assert_eq!(raw(b"POST /control-plane/webhook HTTP/1.1\r\nhost: ci.acme.dev\r\ntransfer-encoding: chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n"), "401");

    // Of the long ones only so many are taken in at once: another waits a little, and is told to come again.
    let long: Vec<_> = (0..4).map(|_| { let mut c = std::net::TcpStream::connect(("127.0.0.1", t.port)).unwrap(); c.write_all(format!("POST /control-plane/webhook HTTP/1.1\r\nhost: ci.acme.dev\r\ncontent-length: {}\r\n\r\n{{", 2 << 20).as_bytes()).unwrap(); c }).collect();
    std::thread::sleep(Duration::from_millis(500));
    let began = Instant::now();
    assert_eq!((send(2 << 20), send(9)), (429, 401));
    assert!(began.elapsed() >= Duration::from_secs(4), "{:?}", began.elapsed());
    drop(long);
    assert!(comes_to(|| send(2 << 20) == 401), "{:?}", t.heard());

    // One network has as many connections as that, and no more; the others and the dashboard are answered meanwhile.
    let slow = b"POST /control-plane/webhook HTTP/1.1\r\nhost: ci.acme.dev\r\nx-forwarded-for: 203.0.113.9\r\ncontent-length: 9\r\n\r\n{";
    let begins = || { let mut c = std::net::TcpStream::connect(("127.0.0.1", t.port)).unwrap(); c.write_all(slow).unwrap(); c };
    let mut open: Vec<_> = (0..256).map(|_| begins()).collect();
    let from = |network: &str, path: &str| v.asks("GET", path, &[("x-forwarded-for", network)], b"").status;
    assert!(comes_to(|| { let s = from("203.0.113.9", "/control-plane/health"); if s != 429 { open.push(begins()) } s == 429 }), "{:?}", t.heard());
    assert_eq!((from("198.51.100.7", "/control-plane/health"), from("198.51.100.7", "/signin")), (200, 200));
    drop(open);
    assert!(comes_to(|| from("203.0.113.9", "/control-plane/health") == 200), "{:?}", t.heard());

    // And however many hold on to the dashboard, from wherever, jobs are still taken.
    let holds = |n: usize| { let mut c = std::net::TcpStream::connect(("127.0.0.1", t.port)).unwrap(); c.write_all(format!("POST / HTTP/1.1\r\nhost: ci.acme.dev\r\nx-forwarded-for: 198.51.100.{}\r\ncontent-length: 9\r\n\r\n{{", n % 250 + 1).as_bytes()).unwrap(); c };
    let mut open: Vec<_> = (0..256).map(holds).collect();
    assert!(comes_to(|| { let s = from("203.0.113.9", "/signin"); if s != 429 { open.push(holds(open.len())) } s == 429 }), "{:?}", t.heard());
    assert_eq!(from("203.0.113.9", "/control-plane/health"), 200);
    drop(open);
    assert!(comes_to(|| from("203.0.113.9", "/signin") == 200), "{:?}", t.heard());
}

/// Asked to stop, it ends what it is at first, and no later than some seconds on.
#[test]
fn asked_to_stop_it_ends_what_it_is_at() {
    let (served, home) = outside();
    let mut t = common::team(&home, AT, &[FRESH]);
    does(&home, "planes create server");
    setting(&home, AT, "GITHUB_APP", Some(&superci_testkit::github::GitHub::app().to_string()));
    assert!(comes_to(|| says(&home, "runners create daytona").0 == 0), "{:?}", t.heard());
    // (GitHub takes two seconds over what is asked of it for a job.)
    served.github.during("POST", "/actions/runners", || std::thread::sleep(Duration::from_secs(2)));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    let (_, queued) = served.github.queue("build", "superci/provider=daytona", now);
    let (port, url) = (t.port, t.url.clone());
    let sender = std::thread::spawn(move || Visitor::to(port, &url).asks("POST", "/control-plane/webhook", &[("sec-fetch-site", ""), ("x-github-event", "workflow_job"), ("x-hub-signature-256", &queued.1)], &queued.0).status);
    std::thread::sleep(Duration::from_millis(700));
    let began = Instant::now();
    assert_eq!(t.child.stops(), Some(0));
    assert!(began.elapsed() < Duration::from_secs(12));
    assert!([202, 0].contains(&sender.join().unwrap()));
    // Started again, its job has one machine, whether that was made before or is now.
    let t = common::team(&home, AT, &[FRESH]);
    assert!(comes_to(|| served.github.sandboxes.machines("daytona").len() == 1), "{:?}", t.heard());
}

/// What keeps it from its work is said where people and whatever watches over the server look, until it is right again.
#[test]
fn what_is_wrong_with_it_is_said_until_it_is_right() {
    let (served, home) = outside();
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    let mut ann = set_up(&served, &mut t);
    let id = its_id(&t);
    let ready = |t: &Team| Visitor::of(t).get("/ready").status;
    // (Said at once, above a page that waits for it still.)
    let warned = |ann: &Visitor, why: &str| comes_to(|| ann.get("/?p=settings&fragment=1").words().contains(why));
    assert_eq!(ready(&t), 200);

    // Another file in its place while it runs, one this version does not read: none answers there, and it is said why.
    let (db, aside) = (folder(&home).join("plane.db"), home.join("aside.db"));
    std::fs::rename(&db, &aside).unwrap();
    std::fs::write(&db, "not a database, and longer than its first hundred bytes would be, so that it is read as one: no").unwrap();
    assert!(comes_to(|| ready(&t) == 503), "{:?}", t.heard());
    assert!(warned(&ann, "The control plane on this server does not run: "), "{:?}", t.heard());
    t.says("The control plane does not run: ");
    std::fs::rename(&aside, &db).unwrap();
    assert!(comes_to(|| ready(&t) == 200 && plane(&t, "/health").status == 200), "{:?}", t.heard());
    assert_eq!(its_id(&t), id);
    assert_eq!(t.child.stops(), Some(0));

    // A disk that takes no more: it runs, and does not do its work.
    let sql = |does: &str| rusqlite::Connection::open(&db).unwrap().execute_batch(does).unwrap();
    sql("CREATE TRIGGER full BEFORE INSERT ON about WHEN NEW.name = 'swept_ms' BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;");
    let mut t = common::team(&home, AT, &[FRESH, HOUR]);
    ann.at(&t);
    assert!(comes_to(|| ready(&t) == 503), "{:?}", t.heard());
    assert!(warned(&ann, "The control plane on this server cannot do its work now: "), "{:?}", t.heard());
    // (Tried again by itself.)
    sql("DROP TRIGGER full;");
    assert!(comes_to(|| ready(&t) == 200), "{:?}", t.heard());
    assert_eq!(t.child.stops(), Some(0));
}

/// What takes longer than it waits for is left for its next start; and asked twice, it waits for nothing.
#[test]
fn it_stops_when_what_it_is_at_takes_too_long_and_at_once_when_asked_twice() {
    let (served, home) = outside();
    let mut t = common::team(&home, AT, &[FRESH]);
    does(&home, "planes create server");
    setting(&home, AT, "GITHUB_APP", Some(&superci_testkit::github::GitHub::app().to_string()));
    assert!(comes_to(|| says(&home, "runners create daytona").0 == 0), "{:?}", t.heard());
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counts = asked.clone();
    served.github.during("POST", "/actions/runners", move || { counts.fetch_add(1, std::sync::atomic::Ordering::SeqCst); std::thread::sleep(Duration::from_secs(20)) });
    let asks = || asked.load(std::sync::atomic::Ordering::SeqCst);
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    for (times, least, most) in [(1, 7, 13), (2, 0, 6)] {
        let before = asks();
        assert_eq!(sent(&t, served.github.queue("build", "superci/provider=daytona", now()).1), 202);
        assert!(comes_to(|| asks() > before), "{:?}", t.heard());
        let began = Instant::now();
        if times == 2 { unsafe { libc::kill(t.child.id() as libc::pid_t, libc::SIGTERM); } std::thread::sleep(Duration::from_millis(300)); }
        assert_eq!(t.child.stops(), Some(0));
        let took = began.elapsed().as_secs();
        assert!((least..most).contains(&took), "asked {times} times: {took} s");
        assert_eq!(comes_to(|| t.heard().iter().any(|l| l.contains("Stopped while the control plane was still at something")) || times == 2), true);
        t = common::team(&home, AT, &[FRESH]);
    }
}

/// Moved from a cloud to this server and back: its people, runs and settings go along.
#[test]
fn a_ci_moves_to_the_server_and_back() {
    let served = serve(|_| {});
    served.connect_github();
    served.github.somebody(11, "ann", "Ann Smith", Some("admin"));
    for (name, value) in [("CONTAINERS", "off"), ("LAUNCHERS", "[]")] { served.aws.put(&format!("/superci/testplane0001/{name}"), value) }
    let home = common::signed_in(&served);
    let t = common::team(&home, AT, &[FRESH]);
    does(&home, "limits update --monthly-usd=70 --plane=testplane0001");
    does(&home, "planes create server --plane=testplane0001");
    let id = its_id(&t);
    let said = does(&home, &format!("planes move {id} --plane=testplane0001 --confirm"));
    assert!(said.contains("Moved."), "{said}");
    assert!(settings(&home, AT).iter().any(|n| n == "GITHUB_APP") && does(&home, &format!("limits retrieve --plane={id}")).contains("$70"));
    does(&home, &format!("limits update --monthly-usd=80 --plane={id}"));
    let said = does(&home, &format!("planes move testplane0001 --plane={id} --confirm"));
    assert!(said.contains("Moved.") && does(&home, "limits retrieve --plane=testplane0001").contains("$80"), "{said}");
}

/// How many jobs at once one server takes (measured, not part of the suite): each event's answer, and each job's machine.
#[test]
fn measures_how_many_jobs_one_server_takes() {
    for jobs in [100usize, 400] {
        let (served, home) = outside();
        let mut t = common::team(&home, AT, &[FRESH]);
        let ann = set_up(&served, &mut t);
        setting(&home, AT, "GITHUB_APP", Some(&superci_testkit::github::GitHub::app().to_string()));
        assert_eq!(ann.post("/runners/key", &[("provider", "daytona"), ("token", KEY), ("address", "https://app.daytona.io/api")]).status, 303);
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        let events: Vec<_> = (0..jobs).map(|i| served.github.queue(&format!("build-{i}"), "superci/provider=daytona", now()).1).collect();
        let (next, began, took) = (std::sync::atomic::AtomicUsize::new(0), Instant::now(), std::sync::Mutex::new(vec![]));
        std::thread::scope(|s| for _ in 0..32 { s.spawn(|| loop {
            let Some(e) = events.get(next.fetch_add(1, std::sync::atomic::Ordering::SeqCst)) else { return };
            let t0 = Instant::now();
            let status = sent(&t, e.clone());
            took.lock().unwrap().push((t0.elapsed().as_millis(), status));
        }); });
        let answered = began.elapsed();
        let boxes = || served.github.sandboxes.machines("daytona").len();
        let (mut most, until) = (0, Instant::now() + Duration::from_secs(120));
        while most < jobs && Instant::now() < until { most = most.max(boxes()); std::thread::sleep(Duration::from_millis(100)) }
        let placed = began.elapsed();
        let mut took = took.into_inner().unwrap();
        took.sort();
        let bad = took.iter().filter(|(_, s)| *s != 202).count();
        let rss = std::fs::read_to_string(format!("/proc/{}/status", t.child.id())).unwrap_or_default().lines().find(|l| l.starts_with("VmHWM")).unwrap_or_default().to_string();
        let db = std::fs::metadata(folder(&home).join("plane.db")).unwrap().len() + std::fs::metadata(folder(&home).join("plane.db-wal")).map(|m| m.len()).unwrap_or(0);
        println!("LOAD {jobs} jobs: all answered in {answered:?}, half within {} ms, 95% within {} ms, longest {} ms, not taken {bad}; machines asked for {most} in {placed:?}; most memory {rss}; files {} KB", took[jobs / 2].0, took[jobs * 95 / 100].0, took[jobs - 1].0, db / 1024);
    }
    panic!("measured");
}
