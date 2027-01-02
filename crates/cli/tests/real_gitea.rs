//! People signing in to a team's dashboard with a Gitea that is one: the version `SUPERCI_REAL_GITEA` names, in Docker on
//! this computer. Everybody in it is made up as it starts, with what its own pages and API make. Run by
//! .github/workflows/gitea.yml.
#[allow(dead_code)]
mod common;

use common::Visitor;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use superci_testkit::serve;

const AT: &str = "http://127.0.0.1:3000";
const NAME: &str = "superci-real-gitea-people";
const PASSWORD: &str = "made-up-for-this-test-1";

fn said(c: &mut Command) -> String {
    let o = c.stderr(Stdio::piped()).output().unwrap();
    assert!(o.status.success(), "{c:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}
fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(60);
    loop { if let Some(t) = f() { return t } assert!(Instant::now() < end, "waited a minute for {what}"); std::thread::sleep(Duration::from_millis(300)) }
}

struct Lab;
impl Drop for Lab { fn drop(&mut self) { let _ = Command::new("docker").args(["rm", "-f", "-v", NAME]).output(); } }
impl Lab {
    fn start(version: &str) -> Lab {
        let _ = Command::new("docker").args(["rm", "-f", "-v", NAME]).output();
        let mut c = Command::new("docker");
        c.args(["run", "-d", "--name", NAME, "--network", "host", "-e", "SSH_LISTEN_PORT=2223"]);
        for set in ["security__INSTALL_LOCK=true", "database__DB_TYPE=sqlite3", "server__HTTP_ADDR=127.0.0.1", "server__HTTP_PORT=3000", "server__ROOT_URL=http://127.0.0.1:3000/", "server__SSH_LISTEN_PORT=2223", "server__START_SSH_SERVER=false"] { c.args(["-e", &format!("GITEA__{set}")]); }
        said(c.arg(format!("docker.io/gitea/gitea:{version}")));
        let lab = Lab;
        until("Gitea", || Command::new("curl").args(["-q", "-sf", "-m", "5", &format!("{AT}/api/v1/version")]).output().ok().filter(|o| o.status.success()));
        for (login, more) in [("ann", "--admin"), ("ben", "--restricted=false"), ("dan", "--restricted=false"), ("eve", "--restricted=false"), ("cyd", "--restricted=false")] {
            said(Command::new("docker").args(["exec", "-u", "git", NAME, "gitea", "admin", "user", "create", "--username", login, "--password", PASSWORD, "--email", &format!("{login}@acme.test"), "--must-change-password=false", more]));
        }
        lab.ask("POST", "/orgs", json!({ "username": "Acme" }));
        let team = lab.ask("POST", "/orgs/Acme/teams", json!({ "name": "Builders", "permission": "read", "units": ["repo.code"] }));
        for login in ["ben", "dan", "eve"] { lab.ask("PUT", &format!("/teams/{}/members/{login}", team["id"]), Value::Null); }
        lab
    }
    /// Its API, as Ann, who owns the organization and looks after the server.
    fn ask(&self, method: &str, path: &str, body: Value) -> Value {
        let mut c = Command::new("curl");
        c.args(["-q", "-sf", "-m", "30", "-X", method, "-u", &format!("ann:{PASSWORD}"), "-H", "content-type: application/json", &format!("{AT}/api/v1{path}")]);
        if !body.is_null() { c.args(["-d", &body.to_string()]); }
        serde_json::from_str(&said(&mut c)).unwrap_or_default()
    }
}

/// A browser signed in to Gitea as somebody, whose cookies are kept in a file.
struct Browser { jar: PathBuf }
impl Browser {
    fn of(home: &Path, login: &str) -> Browser {
        let b = Browser { jar: home.join(format!("{login}.jar")) };
        let page = b.goes(&format!("{AT}/user/login"), None).1;
        let mut form = hidden(&page);
        form.extend([("user_name".into(), login.into()), ("password".into(), PASSWORD.into())]);
        assert!(b.goes(&format!("{AT}/user/login"), Some(&form)).0.contains(AT) , "{login} is not signed in to Gitea");
        b
    }
    /// Opens an address, or sends a form there: where it sends the browser on to, and its page.
    fn goes(&self, url: &str, form: Option<&[(String, String)]>) -> (String, String) {
        let mut c = Command::new("curl");
        c.args(["-q", "-s", "-m", "30", "-b"]).arg(&self.jar).arg("-c").arg(&self.jar).args(["-H", &format!("origin: {AT}"), "-e", &format!("{AT}/"), "-w", "\n-> %{redirect_url}", url]);
        for (k, v) in form.into_iter().flatten() { c.args(["--data-urlencode", &format!("{k}={v}")]); }
        let all = said(&mut c);
        let (page, to) = all.rsplit_once("->").unwrap();
        (to.trim().to_string(), page.to_string())
    }
    /// Says yes to what an application asks, where Gitea asks: where it sends the browser back to, and what it said.
    fn agrees(&self, link: &str) -> (String, String) {
        let (to, page) = self.goes(link, None);
        if !to.is_empty() { return (to, String::new()) }
        let mut form = hidden(&page);
        form.push(("granted".into(), "true".into()));
        (self.goes(&format!("{AT}/login/oauth/grant"), Some(&form)).0, common::words(&page))
    }
}
/// A form's fields nobody types into.
fn hidden(page: &str) -> Vec<(String, String)> {
    page.split("<input").skip(1).filter_map(|i| i.split_once('>').map(|(i, _)| i)).filter(|i| i.contains(r#"type="hidden""#)).filter_map(|i| {
        let of = |k: &str| i.split_once(&format!(r#"{k}=""#)).and_then(|(_, v)| v.split_once('"')).map(|(v, _)| v.replace("&amp;", "&").replace("&#43;", "+").replace("&#34;", "\""));
        Some((of("name")?, of("value").unwrap_or_default()))
    }).collect()
}

#[test]
#[ignore = "needs Docker, and a Gitea in it"]
fn people_sign_in_with_a_gitea_that_is_one() {
    let version = std::env::var("SUPERCI_REAL_GITEA").unwrap_or_else(|_| "29.0.0".into());
    let (lab, served) = (Lab::start(&version), serve(|_| {}));
    served.connect_github();
    let home = common::signed_in(&served);
    let mut t = common::team(&home, "https://ci.acme.dev", &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_HOUR_MS", "600")]);
    let (ann, link) = (Visitor::of(&t), t.link());
    assert_eq!(ann.post("/setup/open", &[("k", link.split("k=").nth(1).unwrap())]).to(), "/setup");

    let app = lab.ask("POST", "/user/applications/oauth2", json!({ "name": "SuperCI", "redirect_uris": ["https://ci.acme.dev/signin/gitea/done"], "confidential_client": true }));
    let (id, secret) = (app["client_id"].as_str().unwrap(), app["client_secret"].as_str().unwrap());
    for (id, secret) in [(id, "another"), ("8a61f9b3-a7ab-4766-9c1e-000000000000", secret)] {
        let r = ann.post("/setup/gitea", &[("url", AT), ("group", "acme"), ("client_id", id), ("client_secret", secret)]);
        assert!(r.status == 400 && r.words().contains("does not know this application with this secret"), "{}", r.words());
    }
    assert_eq!(ann.post("/setup/gitea", &[("url", AT), ("group", "acme"), ("client_id", id), ("client_secret", secret)]).to(), "/setup");

    let signs_in = |v: &Visitor, login: &str| {
        let (back, asked) = Browser::of(&home, login).agrees(v.get("/signin/gitea").to());
        // (What it is given is who they are, and no more: else Gitea says here that it may write to everything of theirs.)
        assert!(!asked.contains("write to all your account"), "{asked}");
        v.get(back.strip_prefix("https://ci.acme.dev").unwrap_or(&back))
    };
    assert_eq!(signs_in(&ann, "ann").to(), "/");
    let role = |login: &str| superci::cloudflare::plane_send("GET", &served.url, &served.key, "/people", &Value::Null).1["people"].as_array().into_iter().flatten().find(|p| p["login"] == login).map(|p| (p["role"].as_str().unwrap_or_default().to_string(), p["from"].as_str().unwrap_or_default().to_string()));
    let (ben, dan, eve, cyd) = (Visitor::of(&t), Visitor::of(&t), Visitor::of(&t), Visitor::of(&t));
    for (v, login) in [(&ben, "ben"), (&dan, "dan"), (&eve, "eve")] { assert_eq!(signs_in(v, login).to(), "/") }
    assert_eq!((role("ann"), role("ben")), (Some(("admin".into(), "gitea:127.0.0.1:3000/acme".into())), Some(("viewer".into(), "gitea:127.0.0.1:3000/acme".into()))));
    assert_eq!(signs_in(&cyd, "cyd").status, 403);
    assert_eq!(ann.post("/people/add", &[("with", "gitea"), ("login", "cyd"), ("role", "operator")]).status, 303);
    assert_eq!((signs_in(&cyd, "cyd").to(), role("cyd").unwrap().0.as_str()), ("/", "operator"));

    // Hours go by: all of them stay. Kept from signing in there, or deleted, somebody is signed out here, and the round over the
    // others does not break off at them; out of the organization, one is out.
    std::thread::sleep(Duration::from_secs(3));
    for v in [&ann, &ben, &dan, &eve, &cyd] { assert_eq!(v.get("/").status, 200, "{:?}", t.heard()) }
    lab.ask("PATCH", "/admin/users/dan", json!({ "login_name": "dan", "source_id": 0, "prohibit_login": true }));
    lab.ask("DELETE", "/admin/users/eve?purge=true", Value::Null);
    until("Dan and Eve to be signed out", || [&dan, &eve].iter().all(|v| v.get("/").header("location") == "/signin").then_some(()));
    lab.ask("DELETE", "/orgs/Acme/members/ben", Value::Null);
    until("Ben to be out", || (ben.get("/").header("location") == "/signin" && role("ben").is_none()).then_some(()));
    for v in [&ann, &cyd] { assert_eq!(v.get("/").status, 200, "{:?}", t.heard()) }
    assert!(!t.heard().iter().any(|l| l.contains("does not say who")), "{:?}", t.heard());
    at_a_server(&lab, &served.aws.url, &home);
    let _ = std::fs::remove_dir_all(home);
}

/// And at a control plane on a server: from their own computers, each as the person they were added as, and nobody else.
fn at_a_server(lab: &Lab, outside: &str, browsers: &Path) {
    let (dir, port) = (common::temp("server"), std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port());
    let at = format!("http://127.0.0.1:{port}");
    let program = Path::new(env!("CARGO_BIN_EXE_superci")).with_file_name("superci-control-plane");
    let server = |args: &[&str]| { let mut c = Command::new(&program); c.args(args).env("SUPERCI_ADDRESS", &at).env("SUPERCI_DATA", &dir).env("SUPERCI_LISTEN", format!("127.0.0.1:{port}")).env("SUPERCI_STAND_IN", outside); c };
    struct Runs(std::process::Child);
    impl Drop for Runs { fn drop(&mut self) { let _ = (self.0.kill(), self.0.wait()); } }
    let _runs = Runs(server(&[]).stdout(Stdio::null()).spawn().unwrap());
    until("the control plane", || Command::new("curl").args(["-q", "-sf", "-m", "5", &format!("{at}/ready")]).output().ok().filter(|o| o.status.success()));
    let code = said(server(&["code"]).stdout(Stdio::piped())).split_once("--code=").unwrap().1.split_whitespace().next().unwrap().to_string();
    let computer = || { let home = common::temp("computer"); std::fs::write(home.join("aws-at"), outside).unwrap(); home };
    let does = |home: &Path, args: &[&str], secret: &str| { let o = common::command(home).args(args).env("SUPERCI_CLIENT_SECRET", secret).output().unwrap(); (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) };
    let first = computer();
    let (ok, words) = does(&first, &["join", &at, &format!("--code={code}"), "--no-browser"], "");
    assert!(ok, "{words}");
    let app = lab.ask("POST", "/user/applications/oauth2", json!({ "name": "SuperCI server", "redirect_uris": [format!("{at}/signin/done")], "confidential_client": true }));
    let (id, secret) = (format!("--client-id={}", app["client_id"].as_str().unwrap()), app["client_secret"].as_str().unwrap());
    let create = ["sign_ins", "create", "gitea", &format!("--url={AT}"), &id];
    let (ok, words) = does(&first, &create, "another");
    assert!(!ok && words.contains("does not know this application with this secret"), "{words}");
    let (ok, words) = does(&first, &create, secret);
    assert!(ok, "{words}");
    let (ok, words) = does(&first, &["people", "create", "gitea", "ben", "--role=operator"], "");
    assert!(ok, "{words}");

    let joins = |login: &str| {
        let home = computer();
        let (browser, opened) = (home.join("browser.sh"), home.join("opened"));
        std::fs::write(&browser, format!("#!/bin/sh\nprintf %s \"$1\" > '{0}.new' && mv '{0}.new' '{0}'\n", opened.display())).unwrap();
        std::fs::set_permissions(&browser, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let child = common::command(&home).args(["join", &at]).env("SUPERCI_BROWSER", &browser).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
        let link = until("the browser to open", || std::fs::read_to_string(&opened).ok());
        let person = Browser::of(browsers, login);
        let (back, asked) = person.agrees(&person.goes(&link, None).0);
        assert!(!asked.contains("write to all your account"), "{asked}");
        let (to, page) = person.goes(&back, None);
        assert!(to.starts_with("http://127.0.0.1:"), "{login}: {back} {to} {}", common::words(&page));
        person.goes(&to, None);
        let o = child.wait_with_output().unwrap();
        (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)), home)
    };
    let (ok, words, ben) = joins("ben");
    assert!(ok && words.contains("Operator"), "{words}");
    assert!(does(&ben, &["status"], "").0);
    let (ok, words, ann) = joins("ann");
    assert!(!ok && words.contains("is not one of this CI's people"), "{words}");
    for d in [dir, first, ben, ann] { let _ = std::fs::remove_dir_all(d); }
}
