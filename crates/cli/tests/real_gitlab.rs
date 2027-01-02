//! People signing in with a GitLab that is one: to a team's dashboard, by its group, and to a control plane on a server.
//! It is the version `SUPERCI_REAL_GITLAB` names, in Docker on this computer. Everybody in it is made up as it starts, with
//! what its own pages and API make. Run by .github/workflows/gitlab.yml.
#[allow(dead_code)]
mod common;

use common::Visitor;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use superci_testkit::serve;

const LISTENS: &str = "127.0.0.1:8929";
const AT: &str = "http://127.0.0.1:8929";
const NAME: &str = "superci-real-gitlab";
const PASSWORD: &str = "Kx9-wander-plume-204";
const TOKEN: &str = "glpat-made-up-for-this-test";

fn said(c: &mut Command) -> String {
    let o = c.stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{c:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn until<T>(what: &str, seconds: u64, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(seconds);
    loop { if let Some(t) = f() { return t } assert!(Instant::now() < end, "waited {seconds} seconds for {what}"); std::thread::sleep(Duration::from_millis(300)) }
}

struct Lab;
impl Drop for Lab { fn drop(&mut self) { let _ = Command::new("docker").args(["rm", "-f", "-v", NAME]).output(); } }
impl Lab {
    /// Ann owns the group Acme, Ben and Dan are developers in it, and Cyd is in no group.
    fn start(version: &str) -> Lab {
        let _ = Command::new("docker").args(["rm", "-f", "-v", NAME]).output();
        let sets = format!("external_url '{AT}'; gitlab_rails['initial_root_password'] = '{PASSWORD}'; prometheus_monitoring['enable'] = false; puma['worker_processes'] = 2; sidekiq['concurrency'] = 5; gitlab_kas['enable'] = false; registry['enable'] = false;");
        said(Command::new("docker").args(["run", "-d", "--name", NAME, "-p", &format!("{LISTENS}:8929"), "--shm-size", "256m", "-e", &format!("GITLAB_OMNIBUS_CONFIG={sets}"), &format!("docker.io/gitlab/gitlab-ce:{version}-ce.0")]));
        let lab = Lab;
        until("GitLab", 900, || Command::new("curl").args(["-q", "-sf", "-m", "20", "-o", "/dev/null", &format!("{AT}/users/sign_in")]).status().ok().filter(|s| s.success()));
        said(Command::new("docker").args(["exec", NAME, "gitlab-rails", "runner", &format!("t = User.find_by_username('root').personal_access_tokens.build(scopes: ['api'], name: 'this test', expires_at: 5.days.from_now); t.set_token('{TOKEN}'); t.save!")]));
        let acme = lab.ask("POST", "/groups", json!({ "name": "Acme", "path": "acme", "visibility": "private" }));
        for (login, name, level) in [("ann", "Ann Vale", 50), ("ben", "Ben Ortiz", 30), ("dan", "Dan Weiss", 30), ("cyd", "Cyd Mori", 0)] {
            let who = lab.ask("POST", "/users", json!({ "username": login, "name": name, "email": format!("{login}@acme.test"), "password": PASSWORD, "skip_confirmation": true }));
            if level > 0 { lab.ask("POST", &format!("/groups/{}/members", acme["id"]), json!({ "user_id": who["id"], "access_level": level })); }
        }
        lab
    }
    /// Its API, as the one who looks after it.
    fn ask(&self, method: &str, path: &str, body: Value) -> Value {
        let mut c = Command::new("curl");
        c.args(["-q", "-s", "--fail-with-body", "-m", "60", "-X", method, "-H", &format!("private-token: {TOKEN}"), "-H", "content-type: application/json", &format!("{AT}/api/v4{path}")]);
        if !body.is_null() { c.args(["-d", &body.to_string()]); }
        serde_json::from_str(&said(&mut c)).unwrap_or_default()
    }
    fn id(&self, login: &str) -> Value { self.ask("GET", &format!("/users?username={login}"), Value::Null)[0]["id"].clone() }
    /// An application made there, as whoever looks after it does on its page: what it is known by, and its secret.
    fn application(&self, back: &str) -> (String, String) {
        let a = self.ask("POST", "/applications", json!({ "name": "SuperCI", "redirect_uri": back, "scopes": "openid profile", "confidential": true }));
        (a["application_id"].as_str().unwrap().into(), a["secret"].as_str().unwrap().into())
    }
}

/// What is asked of the outside: of gitlab.com, the one in Docker answers; of anywhere else, the test kit (at `kit`).
fn outside(kit: &str) -> String {
    let (listener, kit) = (TcpListener::bind("127.0.0.1:0").unwrap(), kit.trim_start_matches("http://").to_string());
    let at = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || for s in listener.incoming().flatten() { let kit = kit.clone(); std::thread::spawn(move || passes(s, &kit)); });
    at
}
fn passes(mut from: TcpStream, kit: &str) -> std::io::Result<u64> {
    let mut asks = BufReader::new(from.try_clone()?);
    let (mut first, mut head, mut length) = (String::new(), String::new(), 0);
    asks.read_line(&mut first)?;
    loop {
        let mut line = String::new();
        asks.read_line(&mut line)?;
        let (name, value) = line.split_once(':').unwrap_or_default();
        match name.to_ascii_lowercase().as_str() { "" => break, "host" | "connection" => {} n => { if n == "content-length" { length = value.trim().parse().unwrap_or(0) } head += &line } }
    }
    let mut body = vec![0; length];
    asks.read_exact(&mut body)?;
    let (to, first) = first.split_once(" /gitlab.com/").map_or((kit, first.clone()), |(method, rest)| (LISTENS, format!("{method} /{rest}")));
    let mut on = TcpStream::connect(to)?;
    on.write_all(format!("{first}host: {to}\r\n{head}connection: close\r\n\r\n").as_bytes())?;
    on.write_all(&body)?;
    std::io::copy(&mut on, &mut from)
}

/// A browser signed in to GitLab as somebody, whose cookies are kept in a file.
struct Browser { jar: PathBuf }
impl Browser {
    fn of(home: &Path, login: &str) -> Browser {
        let b = Browser { jar: home.join(format!("{login}.jar")) };
        // (Signed in there before, they still are.)
        if b.jar.exists() { return b }
        let page = b.goes(&format!("{AT}/users/sign_in"), None).1;
        let form = [("authenticity_token", token(&page)), ("user[login]", login.into()), ("user[password]", PASSWORD.into())];
        let (to, page) = b.goes(&format!("{AT}/users/sign_in"), Some(&form));
        assert!(to.starts_with(AT) && !to.contains("/users/"), "{login} is not signed in to GitLab: {to} {}", common::words(&page));
        b
    }
    /// Opens an address, or sends a form there: where it sends the browser on to, and its page.
    fn goes(&self, url: &str, form: Option<&[(&str, String)]>) -> (String, String) {
        let mut c = Command::new("curl");
        c.args(["-q", "-s", "-m", "60", "-b"]).arg(&self.jar).arg("-c").arg(&self.jar).args(["-w", "\n-> %{redirect_url}", url]);
        for (k, v) in form.into_iter().flatten() { c.args(["--data-urlencode", &format!("{k}={v}")]); }
        let all = said(&mut c);
        let (page, to) = all.rsplit_once("->").unwrap();
        (to.trim().to_string(), page.to_string())
    }
    /// Says yes to what an application asks, where GitLab asks: where it sends the browser back to, and what it said.
    fn agrees(&self, link: &str) -> (String, String) {
        let here = link.replacen("https://gitlab.com", AT, 1);
        let (to, page) = self.goes(&here, None);
        if !to.is_empty() { return (to, String::new()) }
        // (Who said yes before is not asked again: that is a page which goes on by itself.)
        if let Some(to) = page.split("href=\"").skip(1).filter_map(|l| l.split('"').next()).find(|l| l.contains("code=")) { return (to.replace("&amp;", "&"), String::new()) }
        let asks: Vec<(String, String)> = url::Url::parse(&here).unwrap().query_pairs().into_owned().collect();
        let form: Vec<(&str, String)> = asks.iter().map(|(k, v)| (k.as_str(), v.clone())).chain([("authenticity_token", token(&page))]).collect();
        (self.goes(&format!("{AT}/oauth/authorize"), Some(&form)).0, common::words(&page))
    }
}
/// What each of its pages has for the forms on it.
fn token(page: &str) -> String {
    let of = page.split_once(r#"name="csrf-token" content=""#).and_then(|(_, t)| t.split_once('"')).map(|(t, _)| t.to_string());
    of.unwrap_or_else(|| panic!("no form here: {}", common::words(page)))
}

#[test]
#[ignore = "needs Docker, and a GitLab in it"]
fn people_sign_in_with_a_gitlab_that_is_one() {
    let version = std::env::var("SUPERCI_REAL_GITLAB").unwrap_or_else(|_| "19.7.0".into());
    let (lab, served) = (Lab::start(&version), serve(|_| {}));
    served.connect_github();
    let (home, outside) = (common::signed_in(&served), outside(&served.aws.url));
    std::fs::write(home.join("aws-at"), &outside).unwrap();
    let mut t = common::team(&home, "https://ci.acme.dev", &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_HOUR_MS", "600")]);
    let (ann, link) = (Visitor::of(&t), t.link());
    assert_eq!(ann.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap())]).to(), "/setup");

    let (id, secret) = lab.application("https://ci.acme.dev/signin/gitlab/done");
    let puts = |id: &str, secret: &str| ann.post("/setup/gitlab", &[("host", "gitlab.com"), ("group", "acme"), ("client_id", id), ("client_secret", secret)]);
    for (id, secret) in [(id.as_str(), "another"), ("0000000000000000000000000000000000000000000000000000000000000000", secret.as_str())] {
        let r = puts(id, secret);
        assert!(r.status == 400 && r.words().contains("does not know this application with this secret"), "{}", r.words());
    }
    assert_eq!(puts(&id, &secret).to(), "/setup");

    let signs_in = |v: &Visitor, login: &str| {
        let (back, asked) = Browser::of(&home, login).agrees(v.get("/signin/gitlab").to());
        // (What it is given is who they are, and no more: nothing of GitLab's API.)
        assert!(!asked.to_lowercase().contains("api"), "{asked}");
        v.get(back.strip_prefix("https://ci.acme.dev").unwrap_or_else(|| panic!("{login} is sent to {back:?}, asked: {asked}")))
    };
    assert_eq!(signs_in(&ann, "ann").to(), "/");
    let role = |login: &str| superci::cloudflare::plane_send("GET", &served.url, &served.key, "/people", &Value::Null).1["people"].as_array().into_iter().flatten().find(|p| p["login"] == login).map(|p| (p["role"].as_str().unwrap_or_default().to_string(), p["from"].as_str().unwrap_or_default().to_string()));
    let (ben, dan, cyd) = (Visitor::of(&t), Visitor::of(&t), Visitor::of(&t));
    for (v, login) in [(&ben, "ben"), (&dan, "dan")] { assert_eq!(signs_in(v, login).to(), "/") }
    assert_eq!((role("ann"), role("ben")), (Some(("admin".into(), "gitlab:gitlab.com/acme".into())), Some(("viewer".into(), "gitlab:gitlab.com/acme".into()))));
    assert_eq!(signs_in(&cyd, "cyd").status, 403);
    assert_eq!(ann.post("/people/add", &[("with", "gitlab"), ("login", "cyd"), ("role", "operator")]).status, 303);
    assert_eq!((signs_in(&cyd, "cyd").to(), role("cyd").unwrap().0.as_str()), ("/", "operator"));

    // Hours go by, each asked with what the last one gave: all of them stay. Blocked there, one is signed out here, and the
    // round over the others does not break off at them; out of the group, one is out.
    std::thread::sleep(Duration::from_secs(6));
    for v in [&ann, &ben, &dan, &cyd] { assert_eq!(v.get("/").status, 200, "{:?}", t.heard()) }
    lab.ask("POST", &format!("/users/{}/block", lab.id("dan")), Value::Null);
    until("Dan to be signed out", 60, || (dan.get("/").header("location") == "/signin").then_some(()));
    assert!(!t.heard().iter().any(|l| l.contains("it answered 500")), "{:?}", t.heard());
    lab.ask("DELETE", &format!("/groups/acme/members/{}", lab.id("ben")), Value::Null);
    until("Ben to be out", 60, || (ben.get("/").header("location") == "/signin" && role("ben").is_none()).then_some(()));
    for v in [&ann, &cyd] { assert_eq!(v.get("/").status, 200, "{:?}", t.heard()) }
    at_a_server(&lab, &outside, &home);
    let _ = std::fs::remove_dir_all(home);
}

/// And at a control plane on a server: from their own computers, each as the person they were added as, and nobody else.
fn at_a_server(lab: &Lab, outside: &str, browsers: &Path) {
    let (dir, port) = (common::temp("server"), TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port());
    let at = format!("http://127.0.0.1:{port}");
    let program = Path::new(env!("CARGO_BIN_EXE_superci")).with_file_name("superci-control-plane");
    let server = |args: &[&str]| { let mut c = Command::new(&program); c.args(args).env("SUPERCI_ADDRESS", &at).env("SUPERCI_DATA", &dir).env("SUPERCI_LISTEN", format!("127.0.0.1:{port}")).env("SUPERCI_STAND_IN", outside); c };
    struct Runs(std::process::Child);
    impl Drop for Runs { fn drop(&mut self) { let _ = (self.0.kill(), self.0.wait()); } }
    let _runs = Runs(server(&[]).stdout(Stdio::null()).spawn().unwrap());
    until("the control plane", 60, || Command::new("curl").args(["-q", "-sf", "-m", "5", &format!("{at}/ready")]).output().ok().filter(|o| o.status.success()));
    let code = said(server(&["code"]).stdout(Stdio::piped())).split_once("--code=").unwrap().1.split_whitespace().next().unwrap().to_string();
    let computer = || { let home = common::temp("computer"); std::fs::write(home.join("aws-at"), outside).unwrap(); home };
    let does = |home: &Path, args: &[&str], secret: &str| { let o = common::command(home).args(args).env("SUPERCI_CLIENT_SECRET", secret).output().unwrap(); (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) };
    let first = computer();
    let (ok, words) = does(&first, &["join", &at, &format!("--code={code}"), "--no-browser"], "");
    assert!(ok, "{words}");
    let (id, secret) = lab.application(&format!("{at}/signin/done"));
    let id = format!("--client-id={id}");
    let create = ["sign_ins", "create", "gitlab", "--url=https://gitlab.com", &id];
    let (ok, words) = does(&first, &create, "another");
    assert!(!ok && words.contains("does not know this application with this secret"), "{words}");
    let (ok, words) = does(&first, &create, &secret);
    assert!(ok, "{words}");
    let (ok, words) = does(&first, &["people", "create", "gitlab", "cyd", "--role=operator"], "");
    assert!(ok, "{words}");

    let joins = |login: &str| {
        let home = computer();
        let (browser, opened) = (home.join("browser.sh"), home.join("opened"));
        std::fs::write(&browser, format!("#!/bin/sh\nprintf %s \"$1\" > '{0}.new' && mv '{0}.new' '{0}'\n", opened.display())).unwrap();
        std::fs::set_permissions(&browser, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let child = common::command(&home).args(["join", &at]).env("SUPERCI_BROWSER", &browser).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let link = until("the browser to open", 60, || std::fs::read_to_string(&opened).ok());
        let person = Browser::of(browsers, login);
        let (back, asked) = person.agrees(&person.goes(&link, None).0);
        assert!(!asked.to_lowercase().contains("api"), "{asked}");
        let (to, page) = person.goes(&back, None);
        assert!(to.starts_with("http://127.0.0.1:"), "{login}: {back} {to} {}", common::words(&page));
        person.goes(&to, None);
        let o = child.wait_with_output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), home)
    };
    let (ok, words, cyd) = joins("cyd");
    assert!(ok && words.contains("Operator"), "{words}");
    assert!(does(&cyd, &["status"], "").0);
    let (ok, words, ann) = joins("ann");
    assert!(!ok && words.contains("is not one of this CI's people"), "{words}");
    for d in [dir, first, cyd, ann] { let _ = std::fs::remove_dir_all(d); }
}
