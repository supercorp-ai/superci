//! A control plane on somebody's own server, as they use it: its program started as it is there
//! (`superci-control-plane`), and the CLI and the dashboard let in with the code it prints. The test plays the server's
//! terminal, GitHub and the providers.
#![cfg(unix)]
mod common;
use common::{command, dashboard, get, post, superci, words};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use superci_testkit::{free_port, front_refusing, people::{APPLICATION, AT_GITEA}, github::GitHub, json_error, sandboxes, serve, serve_as, Aws, Served, PLANE};

const DAY: u64 = 86_400;
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() }

/// A server with a control plane on it: its address, its folder, and the program while it runs.
struct Server { at: String, listens: u16, dir: PathBuf, outside: String, runs: Option<Child>,
    /// Its program where it is not the one built beside this, and what it is started with besides.
    program: Option<PathBuf>, with: Vec<(&'static str, String)> }
impl Server {
    fn new(served: &Served) -> Server { let port = free_port(); Server { at: format!("http://127.0.0.1:{port}"), listens: port, dir: common::temp("server"), outside: served.aws.url.clone(), runs: None, program: None, with: vec![] } }
    fn started(served: &Served) -> Server { let mut s = Server::new(served); s.starts(); s }
    fn program(&self, said: &[&str]) -> Command {
        // (Another package's program: beside this one's, where the whole workspace is built.)
        let program = Path::new(env!("CARGO_BIN_EXE_superci")).with_file_name("superci-control-plane");
        assert!(program.exists(), "{} is not built: cargo build -p superci-plane-server", program.display());
        let mut c = Command::new(self.program.as_ref().unwrap_or(&program));
        c.env_remove("SUPERCI_UPDATES").envs(self.with.iter().cloned());
        c.args(said).env("SUPERCI_ADDRESS", &self.at).env("SUPERCI_DATA", &self.dir).env("SUPERCI_LISTEN", format!("127.0.0.1:{}", self.listens)).env("SUPERCI_STAND_IN", &self.outside).env_remove("SUPERCI_ADMIN_KEY_FILE").env_remove("SUPERCI_ENCRYPTION_KEY_FILE");
        c
    }
    fn starts(&mut self) {
        let mut child = self.program(&[]).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok);
        assert!(lines.any(|l| l.contains("it listens at ")), "it did not start");
        std::thread::spawn(move || lines.for_each(drop));
        self.runs = Some(child);
    }
    /// One with something in front of it that lets no setting through while `refuses` says so.
    fn behind(served: &Served, refuses: &std::sync::Arc<std::sync::atomic::AtomicBool>) -> Server {
        let (mut s, refuses) = (Server::new(served), refuses.clone());
        s.at = front_refusing(&s.at, move |method, path| (method == "POST" && path == "/config" && refuses.load(std::sync::atomic::Ordering::SeqCst)).then(|| (503, b"{}".to_vec())));
        s.starts();
        s
    }
    fn stops(&mut self) { if let Some(mut c) = self.runs.take() { let _ = c.kill(); let _ = c.wait(); } }
    fn says(&self, said: &str) -> String { let o = self.program(&[said]).output().unwrap(); assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr)); String::from_utf8(o.stdout).unwrap() }
    fn code(&self) -> String { self.says("code").split_once("--code=").unwrap().1.split_whitespace().next().unwrap().to_string() }
    fn token(&self) -> String { self.says("leave").lines().rev().find(|l| !l.trim().is_empty()).unwrap().trim().to_string() }
    /// Asked with a computer's key (of its folder), or with none.
    fn asks(&self, folder: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let key = superci_core::crypto::sha256_hex(format!("{folder}\n{}", self.at).as_bytes());
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.listens)).unwrap();
        let body = body.to_string();
        s.write_all(format!("{method} {path} HTTP/1.1\r\nhost: 127.0.0.1\r\nauthorization: Bearer {key}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
        let mut got = String::new();
        s.read_to_string(&mut got).unwrap();
        (got[9..12].parse().unwrap(), got.split_once("\r\n\r\n").and_then(|(_, b)| serde_json::from_str(b).ok()).unwrap_or_default())
    }
    fn health(&self) -> Value { self.asks("", "GET", "/health", json!({})).1 }
    fn id(&self) -> String { self.health()["plane"].as_str().unwrap().to_string() }
    fn names(&self, home: &Path, workspace: &str) -> Vec<String> { self.asks(&folder(home, workspace), "GET", "/config", json!({})).1["settings"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()).collect() }
}
impl Drop for Server { fn drop(&mut self) { self.stops(); let _ = std::fs::remove_dir_all(&self.dir); } }

/// A computer SuperCI was never used on.
fn computer(served: &Served) -> PathBuf { let home = common::temp("computer"); std::fs::write(home.join("aws-at"), &served.aws.url).unwrap(); home }
fn kept(home: &Path, workspace: &str) -> Value { serde_json::from_str(&std::fs::read_to_string(home.join(format!("workspaces/{workspace}/sign-ins.json"))).unwrap()).unwrap() }
fn keeps(home: &Path, workspace: &str, kept: &Value) { std::fs::write(home.join(format!("workspaces/{workspace}/sign-ins.json")), kept.to_string()).unwrap() }
fn folder(home: &Path, workspace: &str) -> String { kept(home, workspace)["key"]["value"].as_str().unwrap().to_string() }
/// When the key it has there ends.
fn until(name: &Value) -> u64 { name.as_str().unwrap().split('_').nth(2).unwrap().parse().unwrap() }
/// Whether a command did what it was told, and what it said.
fn said(home: &Path, args: &[&str]) -> (bool, String) { let o = superci(home, args); (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) }
#[track_caller]
fn did(home: &Path, args: &[&str]) -> String { let (did, said) = said(home, args); assert!(did, "{args:?}: {said}"); said }
#[track_caller]
fn refused(home: &Path, args: &[&str]) -> String { let (did, said) = said(home, args); assert!(!did, "{args:?}: {said}"); said }

/// Let in once by its code, a computer looks after it as it would after one in a cloud; signed out, it is out there too,
/// and another code is the way back.
#[test]
fn a_server_is_looked_after_from_the_terminal() {
    let served = serve(|_| {});
    let (server, home) = (Server::started(&served), computer(&served));
    let join = |code: &str, more: &[&str]| said(&home, &[&["join", server.at.as_str(), &format!("--code={code}"), "--no-browser"], more].concat());
    let code = server.code();
    // What does not let it in leaves nothing behind, and says what would.
    for (args, why) in [
        (vec!["join", "--code=x", "--no-browser"], "Say where your team's dashboard is"),
        (vec!["join", "http://ci.acme.dev", "--code=x", "--no-browser"], "is not HTTPS, and keys are sent to it"),
        (vec!["join", "ci acme", "--code=x", "--no-browser"], "is not an address"),
        (vec!["join", "http://127.0.0.1:9", "--code=x", "--no-browser"], "No control plane answers at http://127.0.0.1:9"),
        (vec!["join", "https://127.0.0.1:9", "--code=x", "--no-browser"], "No control plane answers at https://127.0.0.1:9"),
        (vec!["join", &server.at, "--code=x", "--workspace=Not one!", "--no-browser"], "A workspace's id is"),
        (vec!["join", &server.at, "--code=", "--no-browser"], "Its code is missing"),
        (vec!["join", &server.at, "--code=another", "--no-browser"], "superci-control-plane code` prints another"),
    ] { let said = refused(&home, &args); assert!(said.contains(why), "{args:?}: {said}") }
    assert!(join(&code, &["--dry-run"]).1.contains("in a new workspace. Nothing was changed"));
    assert!(!home.join("workspaces").exists(), "a refusal left a workspace");

    // In: it is in use, and every command works there. No sign-in to any cloud is asked for.
    let (ok, words) = join(&code, &[]);
    assert!(ok && words.contains(&format!("This computer looks after the control plane at {}", server.at)) && words.contains("`superci dashboard` opens its dashboard"), "{words}");
    let (_, v) = common::json(&home, &["planes", "list"]);
    assert_eq!((&v["control_planes"][0]["cloud"], &v["control_planes"][0]["in_use"], &v["control_planes"][0]["id"]), (&json!("server"), &json!(true), &json!(server.id())), "{v}");
    assert!(did(&home, &["status"]).contains("Your server · 127.0.0.1:"));
    let mut c = command(&home);
    assert!(c.args(["secrets", "create", "NPM_TOKEN", "--value-env=V"]).env("V", "a-secret-of-theirs").output().unwrap().status.success());
    assert!(did(&home, &["secrets", "list"]).contains("NPM_TOKEN"));
    let ws = std::fs::read_dir(home.join("workspaces")).unwrap().next().unwrap().unwrap().file_name().into_string().unwrap();
    assert!(server.names(&home, &ws).iter().any(|n| n.starts_with("SECRET_NPM_TOKEN")));
    did(&home, &["secrets", "delete", "NPM_TOKEN", "--confirm"]);
    assert!(!server.names(&home, &ws).iter().any(|n| n.starts_with("SECRET_")));
    // (Nothing is read back from it: a setting's value is in nothing it answers.)
    assert!(!server.asks(&folder(&home, &ws), "GET", "/config", json!({})).1.to_string().contains("a-secret-of-theirs"));
    // A provider with a key, as in a cloud.
    let mut c = command(&home);
    let o = c.args(["runners", "create", "daytona"]).env("SUPERCI_DAYTONA_KEY", sandboxes::KEY).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(server.names(&home, &ws).contains(&"SANDBOX_KEY_DAYTONA".to_string()) && did(&home, &["runners", "list"]).to_lowercase().contains("daytona"));
    // Its key lasts as long as one does there.
    let k = kept(&home, &ws);
    assert!((88 * DAY..=89 * DAY).contains(&(until(&k["key"]["name"]) - now())), "{}", k["key"]["name"]);
    // It is at this version already: what it has with providers is brought along, and it goes on.
    assert!(did(&home, &["planes", "update", "--confirm"]).contains("Updated to"));
    assert!(refused(&home, &["planes", "delete", &server.id(), "--confirm"]).contains("in use"));

    // The same code again is none for another computer; and this one is in again with another, in the same workspace.
    assert!(refused(&computer(&served), &["join", &server.at, &format!("--code={code}"), "--no-browser"]).contains("was used already"));
    assert!(join(&server.code(), &[]).0);
    assert_eq!(std::fs::read_dir(home.join("workspaces")).unwrap().count(), 1);

    // Signed out, its key is taken there no more, and the way back is said.
    let was = folder(&home, &ws);
    let words = did(&home, &["logout"]);
    assert!(words.contains("no longer takes this machine's key") && words.contains("superci-control-plane code` on its server prints a code"), "{words}");
    assert_eq!(server.asks(&was, "GET", "/config", json!({})).0, 401);
    assert!(refused(&home, &["status"]).contains("not signed in"));
}

/// A CI moves between two servers with its GitHub, its providers and their keys: let go of by the one it leaves.
#[test]
fn a_ci_moves_from_one_server_to_another() {
    let served = serve(|_| {});
    let (one, mut two, home) = (Server::started(&served), Server::started(&served), computer(&served));
    did(&home, &["join", &one.at, &format!("--code={}", one.code()), "--workspace=acme", "--no-browser"]);
    let r = one.asks(&folder(&home, "acme"), "POST", "/config", json!({ "GITHUB_APP": GitHub::app().to_string(), "SANDBOX_KEY_DAYTONA": sandboxes::KEY }));
    assert_eq!(r.0, 200, "{}", r.1);
    // Beside the one in use, it waits to be moved to. (One whose GitHub sends it jobs is another CI's.)
    let code = two.code();
    let words = did(&home, &["join", &two.at, &format!("--code={code}"), "--workspace=acme", "--no-browser"]);
    let (from, to) = (one.id(), two.id());
    assert!(words.contains(&format!("superci planes move {to}")), "{words}");
    let third = Server::started(&served);
    let other = computer(&served);
    did(&other, &["join", &third.at, &format!("--code={}", third.code()), "--workspace=other", "--no-browser"]);
    assert_eq!(third.asks(&folder(&other, "other"), "POST", "/config", json!({ "GITHUB_APP": GitHub::app().to_string() })).0, 200);
    let theirs = third.code();
    assert!(refused(&home, &["join", &third.at, &format!("--code={theirs}"), "--workspace=acme", "--no-browser"]).contains("is another CI's"));
    assert!(did(&home, &["join", &third.at, &format!("--code={theirs}"), "--workspace=third", "--no-browser"]).contains("in the workspace third"), "the refusal used its code");
    std::fs::remove_dir_all(home.join("workspaces/third")).unwrap();

    // Without its server's word nothing moves.
    let words = refused(&home, &["planes", "move", &to]);
    assert!(words.contains("Its server lets it go") && words.contains("superci-control-plane leave"), "{words}");
    assert!(refused(&home, &["planes", "move", &to, "--token=another"]).contains("did not take that token"));
    assert!(two.health()["github"] == false && one.health()["moved_to"].is_null());

    // A new one that does not answer changes nothing either.
    let token = one.token();
    two.stops();
    refused(&home, &["planes", "move", &to, &format!("--token={token}")]);
    assert!(one.health()["moved_to"].is_null());
    two.starts();
    let words = did(&home, &["planes", "move", &to, &format!("--token={}", one.token())]);
    assert!(words.contains("Moved"), "{words}");
    assert_eq!((two.health()["github"].clone(), one.health()["moved_to"].clone()), (json!(true), json!(two.at)));
    assert!(two.names(&home, "acme").contains(&"SANDBOX_KEY_DAYTONA".to_string()));
    let (_, v) = common::json(&home, &["planes", "list"]);
    assert_eq!(v["control_planes"][0]["id"], to, "{v}");

    // The one left is ended on its server: here it is forgotten, and its key there given back.
    let words = did(&home, &["planes", "delete", &from, "--confirm"]);
    assert!(words.contains("docker compose down --volumes"), "{words}");
    assert_eq!(one.asks(&folder(&home, "acme"), "GET", "/config", json!({})).0, 401);
    assert!(!did(&home, &["planes", "list"]).contains(&from));
}

/// There is no cloud's sign-in to make a key with again: it is renewed with itself, long before it ends, at every server
/// of the workspace or at none.
#[test]
fn a_computers_key_there_is_renewed_before_it_ends() {
    let served = serve(|_| {});
    let (one, mut two, home) = (Server::started(&served), Server::started(&served), computer(&served));
    for s in [&one, &two] { did(&home, &["join", &s.at, &format!("--code={}", s.code()), "--workspace=acme", "--no-browser"]); }
    // As if it had been made so long ago that this many days are left.
    let left = |days: u64, at: &[&Server]| {
        let mut k = kept(&home, "acme");
        let (was, value) = (k["key"]["name"].as_str().unwrap().to_string(), folder(&home, "acme"));
        let name = format!("DEVICE_KEY_{}_OLDER", now() + days * DAY);
        for s in at {
            let key = superci_core::crypto::sha256_hex(format!("{value}\n{}", s.at).as_bytes());
            assert_eq!(s.asks(&value, "POST", "/config", json!({ &name: key, &was: null })).0, 200);
        }
        k["key"]["name"] = json!(name);
        keeps(&home, "acme", &k);
        name
    };
    let keys = |s: &Server| s.names(&home, "acme").into_iter().filter(|n| n.starts_with("DEVICE_KEY_")).collect::<Vec<_>>();

    // (The first it joined is the one in use; the second is beside it.)
    assert_eq!(kept(&home, "acme")["plane"]["Server"]["url"], one.at);
    // Enough is left: it stays.
    let name = left(85, &[&one, &two]);
    did(&home, &["status"]);
    assert_eq!(kept(&home, "acme")["key"]["name"], name);

    // Less than that, and one of them does not answer now: the one they both take goes on, and however often it is tried
    // meanwhile, nothing is left behind at the other.
    let name = left(40, &[&one, &two]);
    two.stops();
    for _ in 0..3 { did(&home, &["status"]); }
    assert_eq!((kept(&home, "acme")["key"]["name"].as_str(), keys(&one)), (Some(name.as_str()), vec![name.clone()]));

    // Another SuperCI on this computer renews it in the same moment: this one waits for that, takes what it made, and makes none.
    two.starts();
    let renewing = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(home.join("workspaces/acme/.renewing")).unwrap();
    renewing.lock().unwrap();
    let mut beside = command(&home).arg("status").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1_500));
    let name = left(85, &[&one, &two]);
    renewing.unlock().unwrap();
    assert!(beside.wait().unwrap().success());
    assert_eq!(kept(&home, "acme")["key"]["name"], name);
    left(40, &[&one, &two]);

    // Both answer: each has the new one, also the one that was away. (The old one ends by itself: a command that runs
    // with it goes on.)
    let was = folder(&home, "acme");
    did(&home, &["status"]);
    let k = kept(&home, "acme");
    assert!(k["key"]["name"] != name && until(&k["key"]["name"]) > now() + 88 * DAY && folder(&home, "acme") != was, "{}", k["key"]);
    for s in [&one, &two] { assert_eq!(s.asks(&folder(&home, "acme"), "GET", "/config", json!({})).0, 200); assert!(keys(s).contains(&k["key"]["name"].as_str().unwrap().to_string())); }

    // One taken away there: how this computer comes back is said, and a code does it.
    assert_eq!(one.asks(&folder(&home, "acme"), "POST", "/config", Value::Object(keys(&one).into_iter().map(|n| (n, Value::Null)).collect())).0, 200);
    for args in [&["secrets", "list"][..], &["public_repos", "create", "acme/site"]] {
        let words = refused(&home, args);
        assert!(words.contains("does not take this computer's key") && words.contains(&format!("superci join {} --code=CODE", one.at)), "{args:?}: {words}");
    }
    did(&home, &["join", &one.at, &format!("--code={}", one.code()), "--workspace=acme", "--no-browser"]);
    did(&home, &["secrets", "list"]);

    // Taken away there as it was to be renewed: nothing is made anew, and this computer's own stays for the code to renew.
    let name = left(40, &[&one, &two]);
    for s in [&one, &two] { assert_eq!(s.asks(&folder(&home, "acme"), "POST", "/config", Value::Object(keys(s).into_iter().map(|n| (n, Value::Null)).collect())).0, 200); }
    refused(&home, &["secrets", "list"]);
    said(&home, &["status"]);
    assert_eq!(kept(&home, "acme")["key"]["name"].as_str(), Some(name.as_str()));
    for s in [&one, &two] { did(&home, &["join", &s.at, &format!("--code={}", s.code()), "--workspace=acme", "--no-browser"]); }

    // One that is gone for good keeps nobody out of the other: with the key about to end, that one goes on with a new one.
    left(3, &[&one]);
    two.stops();
    did(&home, &["status"]);
    let k = kept(&home, "acme");
    assert!(until(&k["key"]["name"]) > now() + 88 * DAY, "{}", k["key"]);
    assert_eq!(one.asks(&folder(&home, "acme"), "GET", "/config", json!({})).0, 200);
}

/// What stands before a server here, and has its control plane say it is of this version.
fn of_version(server: &mut Server, version: &str) {
    let (port, behind, version) = (server.listens, free_port(), version.to_string());
    server.listens = behind;
    let listener = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    std::thread::spawn(move || for client in listener.incoming().map_while(Result::ok) {
        let version = version.clone();
        std::thread::spawn(move || -> std::io::Result<()> {
            let (mut asks, mut client) = (client.try_clone()?, client);
            let mut server = std::net::TcpStream::connect(("127.0.0.1", behind))?;
            let mut to = server.try_clone()?;
            std::thread::spawn(move || std::io::copy(&mut asks, &mut to));
            let mut got = vec![];
            server.read_to_end(&mut got)?;
            // (As long as the real one: the answer says how long it is.)
            client.write_all(String::from_utf8_lossy(&got).replace(env!("CARGO_PKG_VERSION"), &version).as_bytes())?;
            client.shutdown(std::net::Shutdown::Both)
        });
    });
}

/// From nothing to a dashboard of one's own server, and the pages about it: where it is connected, how it is moved, how
/// it is updated, and what is said once it takes this computer no more.
#[test]
fn a_servers_pages_say_how_it_is_connected_moved_and_updated() {
    let served = serve(|_| {});
    let (server, home) = (Server::started(&served), computer(&served));
    let (_open, link) = dashboard(&home);
    let page = |path: &str| { let (status, _, body) = get(&link, path); assert_eq!(status, 200, "{path}"); words(&body) };
    for new in ["0", "1"] { assert!(get(&link, &format!("/?p=overview&new={new}&fragment=1")).2.contains(r#"href="/?p=server"#), "{new}") }
    let it = page("/?p=server&fragment=1");
    assert!(it.contains("docker compose logs control-plane") && it.contains("superci-control-plane code"), "{it}");
    let (status, _, said) = post(&link, "/plane/server", &[("at", &server.at), ("code", "another")]);
    assert!(status == 400 && words(&said).contains("is over, or was used already"), "{status} {}", words(&said));
    assert_eq!(post(&link, "/plane/server", &[("at", &server.at), ("code", &server.code())]).0, 303);
    assert!(page("/?p=planes&fragment=1").contains("Your server · 127.0.0.1:"));
    assert!(page("/?p=update&fragment=1").contains("Up to date"));
    let it = page("/?p=planes&inspect=deployments&fragment=1");
    assert!(it.contains("This computer is let in at") || it.contains("In use"), "{it}");

    // Beside it, one to move to: its server lets go of it first.
    let next = Server::started(&served);
    // (Joined on the page of the one in use, which says so with its id: that one stays in use.)
    assert_eq!(post(&link, "/plane/server", &[("at", &next.at), ("code", &next.code()), ("c", &server.id())]).1, "/?p=planes&inspect=deployments");
    assert_eq!(kept(&home, "default")["plane"]["Server"]["url"], server.at);
    let move_it = format!("/?p=move&to={}&fragment=1", next.id());
    let body = get(&link, &move_it).2;
    assert!(body.contains(r#"<input name="token" form="move" required"#) && words(&body).contains("Move to your own server") && words(&body).contains("superci-control-plane leave"), "{}", words(&body));
    let (status, _, said) = post(&link, "/plane/move", &[("plane", &next.id())]);
    assert!(status == 409 && words(&said).contains("Its server lets it go"), "{status}");
    // (Beside them too, one that is older, and not in use, and updated on its server alone: that is said, and nothing here to update it with.)
    let mut third = Server::new(&served);
    third.with = vec![("SUPERCI_UPDATES", "image".into())];
    of_version(&mut third, &format!("0.1{}.0", "0".repeat(env!("CARGO_PKG_VERSION").len() - 5)));
    third.starts();
    assert_eq!(post(&link, "/plane/server", &[("at", &third.at), ("code", &third.code())]).0, 303);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let body = loop { let body = get(&link, "/?p=planes&inspect=deployments&fragment=1").2; if words(&body).contains("Older than this dashboard") || std::time::Instant::now() > until { break body } std::thread::sleep(std::time::Duration::from_millis(300)) };
    assert!(words(&body).contains("Older than this dashboard") && !body.contains(r#"action="/plane/update""#), "{}", words(&body));
    assert!(body.contains(&format!(r#"href="/?p=move&to={}""#, next.id())) && words(&body).contains("This takes it out of this workspace. Its program goes on until it is ended on its server: docker compose down --volumes"), "{}", words(&body));

    // Taken away there, this computer is told the way back, its address filled in.
    let mine = folder(&home, "default");
    let keys: serde_json::Map<String, Value> = server.names(&home, "default").into_iter().filter(|n| n.starts_with("DEVICE_KEY_")).map(|n| (n, Value::Null)).collect();
    assert_eq!(server.asks(&mine, "POST", "/config", Value::Object(keys)).0, 200);
    let (_again, link) = dashboard(&home);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(40);
    let it = loop { let it = words(&get(&link, "/?p=overview&fragment=1").2); if it.contains("does not take this computer's key") || std::time::Instant::now() > until { break it } std::thread::sleep(std::time::Duration::from_millis(300)) };
    assert!(it.contains("does not take this computer's key"), "{it}");
    assert!(get(&link, "/?p=server&fragment=1").2.contains(&format!(r#"value="{}""#, server.at)));
}

/// SuperCI is stopped from here; the program on its server is not, and how that is ended is said.
#[test]
fn stopping_superci_leaves_its_servers_program_to_be_ended_there() {
    let served = serve(|_| {});
    let (server, home) = (Server::started(&served), computer(&served));
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    let mine = folder(&home, "default");
    let (_open, link) = dashboard(&home);
    let (status, _, said) = post(&link, "/plane/leave", &[("confirm", "superci")]);
    let said = words(&said);
    assert!(status == 200 && said.contains("SuperCI is stopped") && said.contains("docker compose down --volumes") && !said.contains("from your clouds"), "{status} {said}");
    assert_eq!(server.asks(&mine, "GET", "/config", json!({})).0, 401);
}

/// Two CIs in one workspace, each on a server (GitHub was connected to both since): one is stopped, and the other goes on.
#[test]
fn stopping_one_of_two_cis_on_servers_leaves_the_other() {
    let served = serve(|_| {});
    let (one, two, home) = (Server::started(&served), Server::started(&served), computer(&served));
    for s in [&one, &two] { did(&home, &["join", &s.at, &format!("--code={}", s.code()), "--workspace=default", "--no-browser"]); }
    let mine = folder(&home, "default");
    for s in [&one, &two] { assert_eq!(s.asks(&mine, "POST", "/config", json!({ "GITHUB_APP": GitHub::app().to_string() })).0, 200); }
    let (_open, link) = dashboard(&home);
    let (status, _, said) = post(&link, "/plane/leave", &[("confirm", "superci"), ("c", &two.id())]);
    let said = words(&said);
    assert!(status == 200 && said.contains("That control plane takes no more jobs") && said.contains("in the workflows of the repositories it served") && said.contains("docker compose down --volumes"), "{status} {said}");
    assert_eq!((two.asks(&mine, "GET", "/config", json!({})).0, one.asks(&mine, "GET", "/config", json!({})).0, one.health()["github"].clone()), (401, 200, json!(true)));
}

/// An older one that does not bring itself to another version is updated where it runs: nothing here pretends to do it.
#[test]
fn an_older_server_says_how_it_is_updated() {
    let served = serve(|_| {});
    let (mut server, home) = (Server::new(&served), computer(&served));
    let older = format!("0.1{}.0", "0".repeat(env!("CARGO_PKG_VERSION").len() - 5));
    of_version(&mut server, &older);
    server.with = vec![("SUPERCI_UPDATES", "image".into())];
    server.starts();
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    let words_said = refused(&home, &["planes", "update", "--confirm"]);
    assert!(words_said.contains("Update it on its server first") && words_said.contains("docker compose pull"), "{words_said}");
    let (_open, link) = dashboard(&home);
    for (page, leads) in [("planes", true), ("changes", true), ("overview", false)] {
        let body = get(&link, &format!("/?p={page}&fragment=1")).2;
        assert!(!leads || body.contains(r#"href="/?p=update""#), "{page}: {}", words(&body));
        assert!(!body.contains(r#"action="/plane/update""#), "{page} offers to update it from here");
    }
    let it = words(&get(&link, "/?p=update&fragment=1").2);
    assert!(it.contains(&format!("It runs {older}")) && it.contains("docker compose pull && docker compose up -d"), "{it}");
}

/// An older one that brings itself to another version does so from here: from a terminal, and by the button; where the new
/// one does not work, that is said, and it goes on as it was.
#[test]
fn an_older_server_is_updated_from_here() {
    // (A release has a program for a server on Linux alone.)
    if cfg!(not(target_os = "linux")) { return }
    let served = serve(|_| {});
    let (mut server, home, out) = (Server::new(&served), computer(&served), superci_testkit::Releases::new());
    let (built, own) = (Path::new(env!("CARGO_BIN_EXE_superci")).with_file_name("superci-control-plane"), common::temp("early"));
    let (program, now) = (own.join("superci-control-plane"), env!("CARGO_PKG_VERSION"));
    std::fs::write(&program, superci_testkit::Releases::of_version(&built, "0.35.9")).unwrap();
    std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    (server.program, server.with) = (Some(program), out.envs().into());
    server.starts();
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    let version = |s: &Server| s.health()["version"].as_str().unwrap_or_default().to_string();
    // One that is not out yet.
    let no = refused(&home, &["planes", "update", "--confirm"]);
    assert!(no.contains("could not be downloaded") && no.contains("It goes on with the version it had") && version(&server) == "0.35.9", "{no}");
    let (_open, link) = dashboard(&home);
    let page = || get(&link, "/?p=update&fragment=1").2;
    let it = page();
    assert!(it.contains(r#"action="/plane/update""#) && words(&it).contains(&format!("{now} did not work")) && words(&it).contains("Try again") && words(&it).contains("docker compose pull"), "{}", words(&it));
    assert!(get(&link, "/?p=planes&fragment=1").2.contains(r#"action="/plane/update""#));
    // One that does not start: said where it was asked for.
    out.has(now, &superci_testkit::Releases::that_does(now, "echo 'It cannot read what is kept.' >&2; exit 3"));
    let id = server.id();
    assert_eq!(post(&link, "/plane/update", &[("plane", &id), ("next", "?p=update")]).0, 303);
    let comes = |what: &str| { for _ in 0..600 { let it = page(); if words(&it).contains(what) { return it } std::thread::sleep(std::time::Duration::from_millis(100)) } panic!("{what}: {}", words(&page())) };
    let it = words(&comes("The update stopped"));
    assert!(it.contains("It cannot read what is kept") && it.contains("It runs 0.35.9") && version(&server) == "0.35.9", "{it}");
    // And one that does.
    {
        out.has(now, &superci_testkit::Releases::of_version(&built, now));
        let _held = out.held();
        assert_eq!(post(&link, "/plane/update", &[("plane", &id), ("next", "?p=update")]).0, 303);
        assert!(words(&comes("Updating to")).contains("No job is lost"));
    }
    comes("Up to date");
    assert!(version(&server) == now && server.id() == id, "{}", version(&server));
    // One beside it, not in use, from its row.
    let mut beside = Server::new(&served);
    (beside.program, beside.with) = (server.program.clone(), server.with.clone());
    beside.starts();
    assert_eq!(post(&link, "/plane/server", &[("at", &beside.at), ("code", &beside.code()), ("c", &id)]).0, 303);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let of_it = format!(r#"<input type="hidden" name="plane" value="{}"><input type="hidden" name="next"><button class="button secondary sm">Update to"#, beside.id());
    while !get(&link, "/?p=planes&inspect=deployments&fragment=1").2.contains(&of_it) { assert!(std::time::Instant::now() < until, "no button to update the one beside it"); std::thread::sleep(std::time::Duration::from_millis(200)) }
    assert_eq!((version(&beside).as_str(), post(&link, "/plane/update", &[("plane", &beside.id())]).0), ("0.35.9", 303));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(40);
    // (Away for a moment as it starts again: asked only whether it is there.)
    let is = || std::process::Command::new("curl").args(["-q", "-s", "-m", "5", &format!("{}/health", beside.at)]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(&format!(r#""version":"{now}""#)));
    while !is() { assert!(std::time::Instant::now() < until, "the one beside it is not {now}"); std::thread::sleep(std::time::Duration::from_millis(200)) }
    assert_eq!(kept(&home, "default")["plane"]["Server"]["url"], server.at);
    let _ = std::fs::remove_dir_all(own);
}

/// A team's dashboard is another program, which may be anywhere: put up with nothing, its Admin lets it in at the server,
/// and it has a key of its own there.
#[test]
fn a_teams_dashboard_is_let_in_at_a_server() {
    let served = serve(|_| {});
    for (id, login, name, role) in [(11, "ann", "Ann Smith", "admin"), (12, "ben", "Ben Okafor", "member")] { served.github.somebody(id, login, name, Some(role)) }
    let (server, home) = (Server::started(&served), computer(&served));
    let mut team = common::team(&home, "https://team.acme.dev", &[("SUPERCI_VIEWS_S", "0")]);
    let ann = common::Visitor::of(&team);
    let link = team.link();
    assert_eq!(ann.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap())]).to(), "/setup");
    // (With no CI yet, where it runs is asked first: whoever has the link connects it, and then is its first Admin.)
    assert_eq!(ann.get("/setup").to(), "/");
    let it = ann.get("/?p=server&fragment=1");
    assert!(it.status == 200 && it.words().contains("superci-control-plane code"), "{} {}", it.status, it.words());
    let r = ann.post("/plane/server", &[("at", &server.at), ("code", &server.code())]);
    assert_eq!(r.status, 303, "{}", r.words());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let its = || server.asks(&folder(&home, "default"), "GET", "/keys", json!({})).1["people"].as_array().is_some_and(|k| k.iter().any(|k| k["kind"] == "server"));
    while !its() { assert!(std::time::Instant::now() < until, "it made no key of its own: {:?}", team.heard()); std::thread::sleep(std::time::Duration::from_millis(100)) }
    let form = ann.post("/setup/github", &[("org", "acme")]);
    assert_eq!(form.status, 200, "{}", form.words());
    let install = ann.get(&served.github.makes(&form.body)).to().to_string();
    assert_eq!(ann.get(&served.github.installs(&install, "ann")).to(), "/");
    let it = ann.get("/?p=planes&fragment=1");
    assert!(it.words().contains("Your server · 127.0.0.1:"), "{}", it.words());
    let r = ann.post("/secrets/add", &[("name", "NPM_TOKEN"), ("value", "theirs")]);
    assert!(r.status == 303 && server.names(&home, "default").iter().any(|n| n.starts_with("SECRET_NPM_TOKEN")), "{} {}", r.status, r.words());
}

/// Which workspace one goes into where none is named: one of its own beside another CI's, the only one where that is empty;
/// never a team's. And let in from a terminal that has a browser, its dashboard is what comes next.
#[test]
fn joining_a_server_goes_into_a_workspace_of_its_own_and_opens_its_dashboard() {
    let served = serve(|_| {});
    let (one, two, home) = (Server::started(&served), Server::started(&served), computer(&served));
    let workspaces = || { let mut all: Vec<_> = std::fs::read_dir(home.join("workspaces")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect(); all.sort(); all };
    std::fs::create_dir_all(home.join("workspaces/acme")).unwrap();
    // (A program reads what it is told, and a look beforehand changes nothing: neither opens anything.)
    assert!(did(&home, &["join", &one.at, "--code=x", "--dry-run"]).contains("in the workspace acme. Nothing was changed"));
    let (code, v) = common::json(&home, &["join", &one.at, &format!("--code={}", one.code())]);
    assert_eq!((code, &v["workspace"], &v["plane"], &v["in_use"]), (0, &json!("acme"), &json!(one.id()), &json!(true)), "{v}");
    did(&home, &["join", &two.at, &format!("--code={}", two.code()), "--no-browser"]);
    assert!(workspaces().len() == 2 && workspaces()[0] == "acme", "{:?}", workspaces());

    // A team's CI is looked after where it is, not from a workspace that joined it.
    std::fs::create_dir_all(home.join("workspaces/team")).unwrap();
    std::fs::write(home.join("workspaces/team/sign-ins.json"), json!({ "joined": { "at": "https://team.acme.dev", "id": "gh:1", "name": "Ann", "key": "k", "until_ms": 4102444800000u64 } }).to_string()).unwrap();
    let code = one.code();
    let words = refused(&home, &["join", &one.at, &format!("--code={code}"), "--workspace=team", "--no-browser"]);
    assert!(words.contains("This is done where the CI's clouds are signed in to"), "{words}");

    // (The refusal used no code up.)
    let other = computer(&served);
    let mut c = command(&other).args(["join", &one.at, &format!("--code={code}")]).env("SUPERCI_PORT", "0").stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let (mut said, mut link) = (String::new(), None);
    let mut lines = BufReader::new(c.stdout.take().unwrap()).lines().map_while(Result::ok);
    while link.is_none() { let Some(l) = lines.next() else { break }; link = l.split_whitespace().find(|w| w.starts_with("http://localhost")).map(str::to_string); said += &(l + "\n"); }
    std::thread::spawn(move || lines.for_each(drop));
    let page = link.map(|link| words_of(&link, "/?p=planes&fragment=1"));
    let _ = (c.kill(), c.wait());
    assert!(said.contains(&format!("This computer looks after the control plane at {}", one.at)) && page.as_ref().is_some_and(|p| p.contains("Your server · 127.0.0.1:")), "{said} {page:?}");
    // One that is not let in says why, and opens nothing.
    assert!(refused(&computer(&served), &["join", &one.at, "--code=another"]).contains("is over, or was used already"));
}
fn words_of(link: &str, path: &str) -> String { words(&get(link, path).2) }

// ---- Signing in at a server

/// A command that opens a browser, and the person at it: `plays` is told the link, and returns once the browser is where it
/// ends. What the command said in the end, and what the last page did.
fn with_a_browser(home: &Path, args: &[&str], envs: &[(&str, &str)], plays: impl FnOnce(&str) -> String) -> (bool, String, String) {
    use std::os::unix::fs::PermissionsExt;
    let (browser, opened) = (home.join("browser.sh"), home.join("opened"));
    let _ = std::fs::remove_file(&opened);
    std::fs::write(&browser, format!("#!/bin/sh\nprintf %s \"$1\" > '{0}.new' && mv '{0}.new' '{0}'\n", opened.display())).unwrap();
    std::fs::set_permissions(&browser, std::fs::Permissions::from_mode(0o755)).unwrap();
    let child = command(home).args(args).envs(envs.iter().copied()).env("SUPERCI_BROWSER", &browser).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let ends = std::thread::spawn(move || child.wait_with_output().unwrap());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let link = loop {
        if let Ok(l) = std::fs::read_to_string(&opened) { break Some(l) }
        if ends.is_finished() || std::time::Instant::now() > until { break None }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let page = link.map(|l| plays(&l)).unwrap_or_default();
    let o = ends.join().unwrap();
    (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), page)
}
fn port_of(url: &str) -> u16 { url::Url::parse(url).unwrap().port().unwrap() }
/// What a browser with nothing of that place's gets there.
fn opens(url: &str) -> common::Answered { common::Visitor::to(port_of(url), &format!("http://127.0.0.1:{}", port_of(url))).get(&url[url.find("://").unwrap() + 3..].split_once('/').map(|(_, p)| format!("/{p}")).unwrap()) }
/// Whoever is `login` at what the link goes to says yes there: the address their browser comes back to this computer at.
fn says_yes(served: &Served, server: &Server, link: &str, login: &str) -> String {
    let browser = common::Visitor::to(server.listens, &server.at);
    let to = browser.get(link).to().to_string();
    let back = if to.starts_with("https://github.com/") { served.github.signs_in(&to, login) } else if to.starts_with("https://gitlab.com/") { served.gitlab.signs_in(&to, login) } else { served.gitea.signs_in(&to, login) };
    browser.get(&back).to().to_string()
}
/// `superci join URL`, by whoever is `login` there.
fn joins(served: &Served, server: &Server, home: &Path, login: &str, more: &[&str]) -> (bool, String, String) {
    with_a_browser(home, &[&["join", server.at.as_str()], more].concat(), &[], |link| opens(&says_yes(served, server, link, login)).words())
}
/// A server whose people sign in with GitHub, and the computer let in with its code: Ann is its Admin, Ben a Viewer.
fn with_people(served: &Served) -> (Server, PathBuf) {
    for (id, login, name, role) in [(11, "ann", "Ann Smith", "admin"), (12, "ben", "Ben Okafor", "member"), (13, "cyd", "Cyd Reyes", "member")] { served.github.somebody(id, login, name, Some(role)) }
    let (server, home) = (Server::started(served), computer(served));
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--no-browser"]);
    let (ok, said, page) = with_a_browser(&home, &["sign_ins", "create", "github", "acme"], &[], |link| opens(&served.github.makes(&opens(link).body)).words());
    assert!(ok && said.contains("People sign in with GitHub now") && said.contains(&format!("superci join {}", server.at)) && page.contains("The App is made"), "{said} {page}");
    did(&home, &["people", "create", "github", "ann", "--role=admin"]);
    did(&home, &["people", "create", "github", "ben", "--role=viewer"]);
    (server, home)
}
fn only_workspace(home: &Path) -> String { let all: Vec<_> = std::fs::read_dir(home.join("workspaces")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect(); assert_eq!(all.len(), 1, "{all:?}"); all[0].clone() }

/// From a terminal: what people sign in with is set up once, and from then on each comes in from their own computer with
/// their browser, and works with what their role lets them do.
#[test]
fn people_sign_in_to_a_server_from_their_own_computers() {
    let served = serve(|_| {});
    let (server, home) = with_people(&served);
    let (_, v) = common::json(&home, &["sign_ins", "list"]);
    assert!(v["sign_ins"][0]["with"] == "github" && v["sign_ins"][0]["at"] == "github.com" && v["sign_ins"][0]["app"].as_str().is_some_and(|a| a.contains("sign-in")), "{v}");
    // (Its secret is in the control plane alone.)
    assert!(server.names(&home, &only_workspace(&home)).contains(&"SIGN_IN_GITHUB".to_string()) && !kept(&home, &only_workspace(&home)).to_string().contains("secret-of-"));

    // Ben, who looks: and Cyd, whom nobody added.
    let (bens, cyds) = (computer(&served), computer(&served));
    assert!(did(&bens, &["join", &server.at, "--dry-run"]).contains("with GitHub, in a new workspace. Nothing was changed"));
    let (ok, said, page) = joins(&served, &server, &cyds, "cyd", &[]);
    assert!(!ok && said.contains("Cyd Reyes (cyd on GitHub) is not one of this CI's people. An Admin adds them first") && page.contains("You are not signed in"), "{said} {page}");
    assert!(!cyds.join("workspaces").exists(), "a refusal left a workspace");
    let (ok, said, page) = joins(&served, &server, &bens, "ben", &[]);
    assert!(ok && said.contains("as Ben Okafor (Viewer), until ") && said.contains("`superci dashboard` opens its dashboard") && page.contains("Signed in as Ben Okafor"), "{said} {page}");
    let ws = only_workspace(&bens);
    let its = kept(&bens, &ws);
    assert_eq!((&its["person"]["id"], &its["person"]["role"], &its["plane"]["Server"]["url"]), (&json!("gh:12"), &json!("viewer"), &json!(server.at)));
    assert!(did(&bens, &["status"]).contains("Your server · 127.0.0.1:"));
    did(&bens, &["jobs", "list"]);
    for args in [&["secrets", "create", "NPM_TOKEN", "--value-env=SUPERCI_HOME"][..], &["sign_ins", "delete", "github", "--confirm"], &["people", "create", "github", "cyd", "--role=viewer"]] { let said = refused(&bens, args); assert!(said.contains("Only an Admin"), "{args:?}: {said}") }

    // Made an Admin, what an Admin does is done from there at once; but what is for a computer let in with a code.
    did(&home, &["people", "update", "gh:12", "--role=admin"]);
    did(&bens, &["people", "create", "github", "cyd", "--role=operator"]);
    for args in [&["server"][..], &["server", "--url=https://ci.acme.dev"]] { let said = refused(&bens, args); assert!(said.contains("is served from a computer let in with a code, not as Ben Okafor"), "{said}") }

    // In again: its key until now is over, and there is one of this computer's still.
    let was = its["person"]["key"].as_str().unwrap().to_string();
    let (ok, said, _) = joins(&served, &server, &bens, "ben", &["--json"]);
    assert!(ok && said.contains(r#""role": "admin""#) || said.contains(r#""role":"admin""#), "{said}");
    let takes = |key: &str| superci::cloudflare::plane_send("GET", &server.at, key, "/status", &Value::Null).0;
    assert!(takes(&was) != 200 && takes(kept(&bens, &ws)["person"]["key"].as_str().unwrap()) == 200);

    // Another server has a workspace of its own: in this one, somebody is signed in already.
    let other = Server::started(&served);
    let words = refused(&bens, &["join", &other.at, "--code=x", &format!("--workspace={ws}"), "--no-browser"]);
    assert!(words.contains("is over, or was used already") || words.contains("workspace of its own"), "{words}");

    // Signed out, it is taken there no more. Taken out of the CI's people, Cyd's computer has nothing either.
    let key = kept(&bens, &ws)["person"]["key"].as_str().unwrap().to_string();
    assert!(did(&bens, &["logout"]).contains("no longer takes this computer's key"));
    assert!(takes(&key) != 200 && kept(&bens, &ws)["person"].is_null());
    assert!(joins(&served, &server, &cyds, "cyd", &[]).0);
    did(&home, &["people", "delete", "gh:13", "--confirm"]);
    assert!(!said_of(&cyds, &["status"]).0);

    // With nothing to sign in with any more, a computer comes in with a code again.
    did(&home, &["sign_ins", "delete", "github", "--confirm"]);
    assert!(did(&home, &["sign_ins", "list"]).contains("Nobody signs in to this control plane"));
    assert!(did(&home, &["status"]).contains("Your server"));
    let words = refused(&computer(&served), &["join", &server.at]);
    assert!(!words.contains("browser to sign in"), "{words}");
}
fn said_of(home: &Path, args: &[&str]) -> (bool, String) { said(home, args) }

/// GitLab and Gitea, with an application made there by hand: known there before it is kept. With several to sign in with, a
/// person says which.
#[test]
fn people_sign_in_to_a_server_with_gitlab_or_gitea() {
    let served = serve(|_| {});
    let (server, home) = with_people(&served);
    served.gitlab.somebody(21, "gil", "Gil Costa", None);
    served.gitea.somebody(31, "ivy", "Ivy Cole", None);
    let create = |args: &[&str], secret: &str| { let o = command(&home).args([&["sign_ins", "create"], args].concat()).env("SUPERCI_CLIENT_SECRET", secret).output().unwrap(); (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) };
    let (gitlab, gitea) = (format!("--client-id={}", APPLICATION.0), format!("--client-id={}", AT_GITEA.0));
    for (args, secret, why) in [
        (vec!["gitlab"], "s", "Say the application you added on GitLab"), (vec!["gitea", &gitea], "s", "Say the application you added on Gitea"), (vec!["gitlab", &gitlab], " ", "SUPERCI_CLIENT_SECRET"),
        (vec!["gitlab", &gitlab], "another", "does not know this application with this secret"), (vec!["gitea", "--url=https://gitea.com", &gitea], "another", "does not know this application with this secret"),
        (vec!["gitlab", "--url=not a host", &gitlab], "s", "Say where your GitLab is"), (vec!["gitea", "--url=nowhere", &gitea], "s", "Say where your Gitea is"),
        (vec!["github"], "s", "Say whose"), (vec!["github", "not one"], "s", "as GitHub's addresses have it"), (vec!["bitbucket"], "s", "Say which"),
    ] { let (ok, said) = create(&args, secret); assert!(!ok && said.contains(why), "{args:?}: {said}") }
    assert!(!server.names(&home, &only_workspace(&home)).iter().any(|n| n == "SIGN_IN_GITLAB" || n == "SIGN_IN_GITEA"));
    let (ok, said) = create(&["gitlab", &gitlab, "--dry-run"], APPLICATION.1);
    assert!(ok && said.contains("Nothing was changed") && !said.contains(APPLICATION.1), "{said}");
    assert!(create(&["gitlab", &gitlab], APPLICATION.1).0 && create(&["gitea", "--url=https://gitea.com/", &gitea], AT_GITEA.1).0);
    did(&home, &["people", "create", "gitlab", "gil", "--role=operator"]);
    did(&home, &["people", "create", "gitea", "ivy", "--role=admin"]);

    let one = computer(&served);
    assert!(refused(&one, &["join", &server.at]).contains("--with=github|gitlab|gitea"));
    assert!(refused(&one, &["join", &server.at, "--with=bitbucket"]).contains("--with=github|gitlab|gitea"));
    assert!(refused(&one, &["join", &server.at, "--with=github", "--no-browser"]).contains("say one of them"));
    for (with, login, name, id) in [("gitlab", "gil", "Gil Costa (Operator)", "gl:gitlab.com:21"), ("gitea", "ivy", "Ivy Cole (Admin)", "gt:gitea.com:31")] {
        let theirs = computer(&served);
        let (ok, said, page) = joins(&served, &server, &theirs, login, &[&format!("--with={with}")]);
        assert!(ok && said.contains(name), "{said} {page}");
        assert_eq!(kept(&theirs, &only_workspace(&theirs))["person"]["id"], id);
    }
    // (Where nobody signs in, there is nothing to sign in with.)
    assert!(refused(&one, &["join", &Server::started(&served).at, "--with=github"]).contains("Nobody signs in to"));
}

/// The same from the dashboard: set up on a page of its own, and on another computer a button that goes there and comes
/// back; what a person's role does not let them do is not there to press, and is refused.
#[test]
fn people_sign_in_to_a_server_on_their_dashboard() {
    let served = serve(|_| {});
    for (id, login, name, role) in [(11, "ann", "Ann Smith", "admin"), (12, "ben", "Ben Okafor", "member")] { served.github.somebody(id, login, name, Some(role)) }
    served.gitea.somebody(31, "ivy", "Ivy Cole", None);
    let (server, home) = (Server::started(&served), computer(&served));
    let (_first, link) = dashboard(&home);
    // (Nobody signs in yet: an address alone says how the first computer comes in.)
    let (status, _, body) = post(&link, "/plane/server", &[("at", &server.at), ("code", "")]);
    assert!(status == 400 && words(&body).contains("Nobody signs in there yet"), "{}", words(&body));
    assert_eq!(post(&link, "/plane/server", &[("at", &server.at), ("code", &server.code())]).0, 303);
    let access = || get(&link, "/?p=settings&tab=access&fragment=1").2;
    assert!(words(&access()).contains("Signing in from other computers") && access().contains(r#"href="/?p=signin""#), "{}", words(&access()));
    let page = || words_of(&link, "/?p=signin&fragment=1");
    assert!(page().contains("An App of its own, which only reads who signs in") && page().contains(&format!("{}/signin/done", server.at)), "{}", page());
    let (status, _, form) = post(&link, "/signins/github", &[("login", "acme"), ("host", "")]);
    assert_eq!(status, 200, "{}", words(&form));
    let back = served.github.makes(&form);
    let (status, _, body) = get(&link, &back[back.find("/github/callback").unwrap()..]);
    assert!(status == 200 && words(&body).contains("The App is made") && body.contains("?p=signin"), "{}", words(&body));
    assert!(page().contains("through the App") && page().contains("Nobody can sign in yet: add yourself as an Admin"), "{}", page());
    for (with, at, id, secret, why) in [("github", "github.com", "i", "s", "gitlab or gitea"), ("gitea", "https://gitea.com", "", "s", "are both on its page"), ("gitea", "https://gitea.com", AT_GITEA.0, "another", "does not know this application")] {
        let (status, _, body) = post(&link, "/signins/put", &[("with", with), ("at", at), ("client_id", id), ("client_secret", secret)]);
        assert!(status == 400 && words(&body).contains(why), "{with}: {}", words(&body));
    }
    assert_eq!(post(&link, "/signins/put", &[("with", "gitea"), ("at", "https://gitea.com"), ("client_id", AT_GITEA.0), ("client_secret", AT_GITEA.1)]).0, 303);
    for (with, login, role) in [("github", "ann", "admin"), ("github", "ben", "viewer"), ("gitea", "ivy", "operator")] { let (status, _, body) = post(&link, "/people/add", &[("with", with), ("login", login), ("role", role)]); assert_eq!(status, 303, "{}", words(&body)) }
    assert!(!page().contains("Nobody can sign in yet"));

    // Ben's computer: two ways in, one of them pressed.
    let bens = computer(&served);
    let (_theirs, its) = dashboard(&bens);
    let (status, _, body) = post(&its, "/plane/server", &[("at", &server.at), ("code", "")]);
    assert!(status == 200 && words(&body).contains("GitHub") && words(&body).contains("Gitea (gitea.com)"), "{status} {}", words(&body));
    let signs_in = |login: &str| {
        let (status, to, body) = post(&its, "/plane/signin", &[("at", &server.at), ("with", "github")]);
        assert_eq!(status, 303, "{}", words(&body));
        let back = says_yes(&served, &server, &to, login);
        // (A browser comes back to 127.0.0.1, where it holds nothing of the dashboard's.)
        assert_eq!(port_of(&back), port_of(its.split("/?k=").next().unwrap()));
        (back.clone(), opens(&back))
    };
    let (back, came) = signs_in("ben");
    assert!([200, 303].contains(&came.status), "{} {}", came.status, came.words());
    assert!(opens(&back).status != 303, "an address is good twice");
    let it = words_of(&its, "/?p=settings&tab=access&fragment=1");
    assert!(it.contains("Ben Okafor") && !it.contains("Signing in from other computers"), "{it}");
    assert!(words_of(&its, "/?p=planes&fragment=1").contains("Your server · 127.0.0.1:"));
    for path in ["/secrets/add", "/signins/remove", "/people/add", "/plane/update"] { let (status, _, body) = post(&its, path, &[("name", "X"), ("value", "y"), ("with", "github"), ("login", "ben")]); assert!(status == 403 && words(&body).contains("Only an Admin"), "{path}: {status} {}", words(&body)) }
    // Made an Admin, the next press does it.
    did(&home, &["people", "update", "gh:12", "--role=admin"]);
    let (status, _, body) = post(&its, "/secrets/add", &[("name", "NPM_TOKEN"), ("value", "theirs")]);
    assert_eq!(status, 303, "{}", words(&body));
    assert!(server.names(&home, "default").iter().any(|n| n.starts_with("SECRET_NPM_TOKEN")));
    // A CI is not moved by a person's key, nor is another server signed in to beside it.
    let other = Server::started(&served);
    let (status, _, body) = post(&its, "/plane/signin", &[("at", &other.at), ("with", "github")]);
    assert!(status == 400 && words(&body).contains("goes in a workspace of its own"), "{}", words(&body));

    // Let in with a code after all, it looks after it from then on, and nobody is signed in there.
    let key = kept(&bens, "default")["person"]["key"].as_str().unwrap().to_string();
    assert_eq!(post(&its, "/plane/server", &[("at", &server.at), ("code", &server.code())]).0, 303);
    assert!(kept(&bens, "default")["person"].is_null() && superci::cloudflare::plane_send("GET", &server.at, &key, "/status", &Value::Null).0 != 200);
    assert!(words_of(&its, "/?p=settings&tab=access&fragment=1").contains("Signing in from other computers"));
    // And then there is nothing to sign in for.
    assert!(words(&post(&its, "/plane/signin", &[("at", &server.at), ("with", "github")]).2).contains("looks after the control plane at"));
    for with in ["github", "gitea"] { assert_eq!(post(&link, "/signins/remove", &[("with", with)]).0, 303) }
    assert!(page().contains("What its people sign in with. It says who they are"), "{}", page());
}

/// Beside a control plane in AWS, to move to: both are asked with one key, which each takes as its own, and it is renewed
/// at both or at neither.
#[test]
fn a_key_is_renewed_at_a_server_and_in_a_cloud_or_at_neither() {
    let served = serve(|_| {});
    let refuses = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let refusing = |on: bool| refuses.store(on, std::sync::atomic::Ordering::SeqCst);
    let (server, home) = (Server::behind(&served, &refuses), common::signed_in(&served));
    let words = did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    assert!(words.contains(&format!("superci planes move {}", server.id())), "{words}");
    // (The one in AWS is still the one in use.)
    assert!(kept(&home, "default")["plane"]["Server"].is_null(), "{}", kept(&home, "default")["plane"]);
    // (The key it had was one of before each had its own.)
    assert!(folder(&home, "default").starts_with("superci-folder-"));
    let (_open, link) = dashboard(&home);
    let it = get(&link, "/?p=update&fragment=1");
    assert!(it.0 == 200 && !it.2.contains("docker compose pull"), "{}", common::words(&it.2));
    drop(_open);
    did(&home, &["status"]);

    let in_aws = || { let mut all: Vec<String> = served.aws.settings(PLANE).into_iter().map(|(n, _)| n).filter(|n| n.starts_with("DEVICE_KEY_")).collect(); all.sort(); all };
    let there = || server.names(&home, "default").into_iter().filter(|n| n.starts_with("DEVICE_KEY_")).collect::<Vec<_>>();
    let left = |days: u64, of: &str| {
        let mut k = kept(&home, "default");
        let (value, name) = (folder(&home, "default"), format!("DEVICE_KEY_{}_{of}", now() + days * DAY));
        let key = |at: &str| superci_core::crypto::sha256_hex(format!("{value}\n{at}").as_bytes());
        assert_eq!(server.asks(&value, "POST", "/config", json!({ &name: key(&server.at) })).0, 200);
        served.aws.put(&format!("/superci/{PLANE}/{name}"), &key(&served.url));
        k["key"]["name"] = json!(name);
        k["key"]["planes"] = json!([PLANE, server.id()]);
        keeps(&home, "default", &k);
        name
    };
    // Nothing of a new one is left at either where the other did not take it, or cannot be given one.
    let neither = |why: &str, of: &str| {
        let name = left(40, of);
        let was = (in_aws(), there());
        let (did, status) = said(&home, &["status"]);
        assert!(did, "{why}: {status}{}, in AWS {:?}, there {:?}", kept(&home, "default")["key"]["name"], in_aws(), there());
        assert_eq!(kept(&home, "default")["key"]["name"], name, "{why}");
        assert_eq!((in_aws(), there()), was, "{why}");
    };
    served.aws.fail("AmazonSSM.PutParameter|DEVICE_KEY", 400, &json_error("AccessDeniedException", "not authorized to perform: ssm:PutParameter"), None);
    neither("AWS refuses it", "A");
    refusing(true);
    neither("neither takes it", "N");
    served.aws.fail_none();
    neither("the server refuses it", "B");
    refusing(false);
    let signed_in = kept(&home, "default");
    let mut out = signed_in.clone();
    out.as_object_mut().unwrap().remove("aws");
    keeps(&home, "default", &out);
    neither("AWS is not signed in to", "C");
    let mut k = kept(&home, "default");
    k["aws"] = signed_in["aws"].clone();
    keeps(&home, "default", &k);

    // Both: each has the new one.
    left(40, "D");
    did(&home, &["status"]);
    let k = kept(&home, "default");
    let name = k["key"]["name"].as_str().unwrap().to_string();
    assert!(until(&k["key"]["name"]) > now() + 88 * DAY && in_aws().contains(&name) && there().contains(&name), "{name}: {:?} {:?}", in_aws(), there());
    did(&home, &["status"]);

    // One in AWS that takes the old one no more keeps nobody from a new one, and is handed it too.
    let (before, gone, name) = (folder(&home, "default"), format!("superci-folder-{}", "e".repeat(48)), format!("DEVICE_KEY_{}_GONE", now() + 40 * DAY));
    assert_eq!(server.asks(&before, "POST", "/config", json!({ &name: superci_core::crypto::sha256_hex(format!("{gone}\n{}", server.at).as_bytes()) })).0, 200);
    let mut k = kept(&home, "default");
    k["key"] = json!({ "name": name, "value": gone, "planes": [server.id()] });
    keeps(&home, "default", &k);
    did(&home, &["status"]);
    let name = kept(&home, "default")["key"]["name"].as_str().unwrap().to_string();
    assert!(!name.ends_with("_GONE") && in_aws().contains(&name) && there().contains(&name), "{name}: {:?} {:?}", in_aws(), there());

    // About to end, the one that takes it goes on with it, and the other is let in to again with a code.
    left(3, "E");
    refusing(true);
    did(&home, &["status"]);
    let k = kept(&home, "default");
    assert!(until(&k["key"]["name"]) > now() + 88 * DAY && k["key"]["planes"] == json!([PLANE]), "{}", k["key"]);
    refusing(false);
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    assert_eq!(server.asks(&folder(&home, "default"), "GET", "/config", json!({})).0, 200);

    // About to end, with AWS not signed in to: the server's is renewed all the same.
    let signed_in = kept(&home, "default");
    let mut out = signed_in.clone();
    out.as_object_mut().unwrap().remove("aws");
    keeps(&home, "default", &out);
    let name = left(3, "F");
    said(&home, &["status"]);
    let mut k = kept(&home, "default");
    assert!(k["key"]["name"] != name && until(&k["key"]["name"]) > now() + 88 * DAY && k["key"]["planes"] == json!([server.id()]), "{}", k["key"]);

    // A server that takes this computer no more (a code lets it in again) is no reason to make a key for the cloud alone.
    k["aws"] = signed_in["aws"].clone();
    keeps(&home, "default", &k);
    let name = left(40, "G");
    let gone = Value::Object(there().into_iter().map(|n| (n, Value::Null)).collect());
    assert_eq!(server.asks(&folder(&home, "default"), "POST", "/config", gone).0, 200);
    said(&home, &["status"]);
    assert_eq!(kept(&home, "default")["key"]["name"], name);

    // (The only one there is, and it takes none now: as it was.)
    let alone = computer(&served);
    did(&alone, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    let (mut k, value) = (kept(&alone, "default"), folder(&alone, "default"));
    let name = format!("DEVICE_KEY_{}_ALONE", now() + 40 * DAY);
    assert_eq!(server.asks(&value, "POST", "/config", json!({ &name: superci_core::crypto::sha256_hex(format!("{value}\n{}", server.at).as_bytes()) })).0, 200);
    k["key"]["name"] = json!(name);
    keeps(&alone, "default", &k);
    refusing(true);
    did(&alone, &["status"]);
    assert_eq!((kept(&alone, "default")["key"]["name"].as_str(), folder(&alone, "default")), (Some(name.as_str()), value));
}

/// A CI moves from AWS to a server of one's own, with its GitHub, a provider's key and all it ran, however much that is; and
/// back, once its server lets it go.
#[test]
fn a_ci_moves_from_aws_to_a_server_and_back() {
    let served = serve(|_| {});
    served.connect_github();
    let has = |name: &str, value: &str| served.aws.put(&format!("/superci/{PLANE}/{name}"), value);
    has("CONTAINERS", "on");
    let (job, queued) = served.github.queue("tests", "superci", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    has("CONTAINERS", "off");
    has("SANDBOX_KEY_E2B", sandboxes::KEY);
    assert_eq!(served.webhook(served.github.start(job)), 202);
    assert_eq!(served.webhook(served.github.finish(job, "success", "ok", served.now_ms())), 202);
    // (More than one request would carry, in a field a job's record has.)
    let mut one = served.store.under(&format!("job:{job}")).into_iter().next().unwrap().1;
    one["computer_note"] = "x".repeat(1_600_000).into();
    for n in 1..=3 { one["job_id"] = (9000 + n).into(); served.store.0.lock().unwrap().insert(format!("job:900{n}"), one.to_string()); }

    let (server, home) = (Server::started(&served), common::signed_in(&served));
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    let words = did(&home, &["planes", "move", &server.id(), &format!("--plane={PLANE}")]);
    assert!(words.contains("Moved"), "{words}");
    let moved_to = |at: &str| superci::cloudflare::health(at).unwrap()["moved_to"].clone();
    assert_eq!((server.health()["github"].clone(), server.health()["moved_to"].is_null(), moved_to(&served.url)), (json!(true), true, json!(server.at)));
    assert!(server.names(&home, "default").contains(&"SANDBOX_KEY_E2B".to_string()));
    let (status, v) = server.asks(&folder(&home, "default"), "GET", "/status", json!({}));
    assert!(status == 200 && v["jobs"].as_array().is_some_and(|j| j.iter().any(|j| j["name"] == "tests")), "{status} {}", v["jobs"]);
    let size: u64 = ["plane.db", "plane.db-wal"].iter().filter_map(|f| std::fs::metadata(server.dir.join(f)).ok()).map(|m| m.len()).sum();
    assert!(size > 4_800_000, "its history did not come along: {size}");

    assert!(refused(&home, &["planes", "move", PLANE]).contains("Its server lets it go"));
    let words = did(&home, &["planes", "move", PLANE, &format!("--token={}", server.token())]);
    assert!(words.contains("Moved"), "{words}");
    assert_eq!((moved_to(&served.url).is_null(), server.health()["moved_to"].clone()), (true, json!(served.url)));
    assert_eq!(superci::cloudflare::health(&served.url).unwrap()["github"], true);
}

/// A team's dashboard its server takes no more says what lets it in again, and goes on by itself once that is done.
#[test]
fn a_teams_dashboard_says_how_it_is_let_in_again() {
    let served = serve(|_| {});
    let (server, home) = (Server::started(&served), computer(&served));
    let join = || did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    join();
    let keys: serde_json::Map<String, Value> = server.names(&home, "default").into_iter().filter(|n| n.starts_with("DEVICE_KEY_")).map(|n| (n, Value::Null)).collect();
    assert_eq!(server.asks(&folder(&home, "default"), "POST", "/config", Value::Object(keys)).0, 200);
    let mut team = common::team(&home, "https://team.acme.dev", &[("SUPERCI_VIEWS_S", "0")]);
    let said = team.says("does not take this dashboard's key");
    assert!(said.contains("superci-control-plane code` there prints a code") && said.contains(&format!("superci join {} --code=CODE", server.at)) && said.ends_with("lets it in again."), "{said}");
    join();
    let ann = common::Visitor::of(&team);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !server.asks(&folder(&home, "default"), "GET", "/keys", json!({})).1["people"].as_array().is_some_and(|k| k.iter().any(|k| k["kind"] == "server")) {
        assert!(std::time::Instant::now() < until, "it is not in again: {:?}", team.heard());
        ann.get("/health");
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Whoever hosts the dashboard for others keeps a hosted workspace's settings (see `hosting.rs`): here, in its own AWS.
struct Hosting(Aws);
impl superci::place::Place for Hosting {
    fn put_setting(&self, plane: &superci::plane::Plane, name: &str, value: Option<&str>) -> superci::Result<()> {
        let at = format!("/superci/{}/{name}", plane.plane_id());
        match value { Some(v) => self.0.put(&at, v), None => { self.0.params.lock().unwrap().remove(&at); } }
        Ok(())
    }
}

/// From a server of one's own to where it is hosted, and back: it leaves with its server's word only.
#[test]
fn a_ci_moves_from_a_server_to_where_it_is_hosted_and_back() {
    use superci::dashboard::{between, Came, Given};
    const THEIRS: &str = "testplane0002";
    let (served, theirs) = (serve(|_| {}), serve_as("testplane0002", |_| {}));
    for (k, v) in [("DEVICE_KEY_4102444800_THEIRS", "a-key-of-whoever-hosts-it"), ("CONTAINERS", "off")] { theirs.aws.put(&format!("/superci/{THEIRS}/{k}"), v) }
    let (server, home) = (Server::started(&served), computer(&served));
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    assert_eq!(server.asks(&folder(&home, "default"), "POST", "/config", json!({ "GITHUB_APP": GitHub::app().to_string(), "SANDBOX_KEY_E2B": sandboxes::KEY })).0, 200);
    // (This program does what the CLI of that computer does: it asks where that one asks.)
    for (k, v) in [("SUPERCI_STAND_IN", served.aws.url.as_str()), ("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_MOVE_PAUSE_MS", "1")] { std::env::set_var(k, v) }
    let place: &'static Hosting = Box::leak(Box::new(Hosting(theirs.aws.clone())));
    superci::place::at(place);
    let moves = |comes: bool, leave: &str, go: Option<&dyn Fn(usize)>| {
        let plane = superci::plane::Plane::Given { url: theirs.url.clone(), plane_id: THEIRS.into(), label: "ci.acme.dev".into() };
        let given = Given { key: "a-key-of-whoever-hosts-it".into(), plane: Some(plane), leave: leave.into(), ..Given::default() };
        match between(serde_json::from_value(kept(&home, "default")).unwrap(), given, comes, go).0 { Ok(Came::Can { place, .. }) => format!("can: {place}"), Ok(Came::Not(why)) | Err(why) => why, Ok(Came::Needs(p)) => format!("needs {p}"), Ok(Came::Moved(_)) => "moved".into() }
    };
    let health = |at: &str| superci::cloudflare::health(at).unwrap();
    assert!(moves(true, "", None).starts_with("can: Your server · 127.0.0.1:"), "{}", moves(true, "", None));
    let why = moves(true, "", Some(&|_| panic!("begun")));
    assert!(why.contains("Its server lets it go") && why.contains("superci-control-plane leave"), "{why}");
    assert!(moves(true, "another", Some(&|_| {})).contains("did not take that token"));
    assert!(health(&server.at)["moved_to"].is_null() && health(&theirs.url)["github"] == false);
    assert_eq!(moves(true, &server.token(), Some(&|_| {})), "moved");
    assert_eq!((health(&server.at)["moved_to"].clone(), health(&theirs.url)["github"].clone()), (json!(theirs.url), json!(true)));
    assert!(theirs.aws.settings(THEIRS).iter().any(|(k, _)| k == "SANDBOX_KEY_E2B"));
    // Back: there is no word of a server to wait for.
    assert_eq!(moves(false, "", Some(&|_| {})), "moved");
    assert_eq!((health(&server.at)["moved_to"].is_null(), health(&server.at)["github"].clone(), health(&theirs.url)["moved_to"].clone()), (true, json!(true), json!(server.at)));
}
