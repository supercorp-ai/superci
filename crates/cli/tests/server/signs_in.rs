//! Signing in to a control plane on a server with GitHub, GitLab or Gitea, each person from a computer of their own: from a
//! terminal, on a dashboard, and whatever comes between.
use super::*;
use common::{dashboard_with, numbers_as_n, Visitor};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use superci_testkit::front;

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
fn with_people(served: &Served) -> (Server, PathBuf) { let server = Server::started(served); let home = gets_people(served, &server); (server, home) }
fn gets_people(served: &Served, server: &Server) -> PathBuf {
    for (id, login, name, role) in [(11, "ann", "Ann Smith", "admin"), (12, "ben", "Ben Okafor", "member"), (13, "cyd", "Cyd Reyes", "member")] { served.github.somebody(id, login, name, Some(role)) }
    let home = computer(served);
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--no-browser"]);
    let (ok, said, page) = with_a_browser(&home, &["sign_ins", "create", "github", "acme"], &[], |link| opens(&served.github.makes(&opens(link).body)).words());
    assert!(ok && said.contains("People sign in with GitHub now") && said.contains(&format!("superci join {}", server.at)) && page.contains("The App is made"), "{said} {page}");
    did(&home, &["people", "create", "github", "ann", "--role=admin"]);
    did(&home, &["people", "create", "github", "ben", "--role=viewer"]);
    home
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
    assert!(ok && to_a_program(&said)["role"] == "admin" && said.contains("Sign in with GitHub in your browser. If it did not open: "), "{said}");
    let takes = |key: &str| superci::cloudflare::plane_send("GET", &server.at, key, "/status", &Value::Null).0;
    assert!(takes(&was) != 200 && takes(kept(&bens, &ws)["person"]["key"].as_str().unwrap()) == 200);

    // Signed out, it is taken there no more. Taken out of the CI's people, Cyd's computer has nothing either.
    let key = kept(&bens, &ws)["person"]["key"].as_str().unwrap().to_string();
    assert!(did(&bens, &["logout"]).contains("no longer takes this computer's key"));
    assert!(takes(&key) != 200 && !bens.join(format!("workspaces/{ws}/sign-ins.json")).exists());
    assert!(joins(&served, &server, &cyds, "cyd", &[]).0);
    did(&home, &["people", "delete", "gh:13", "--confirm"]);
    assert!(refused(&cyds, &["status"]).contains(&format!("The sign-in at {} has ended", server.at)));

    // With nothing to sign in with any more, a computer comes in with a code again.
    did(&home, &["sign_ins", "delete", "github", "--confirm"]);
    assert!(did(&home, &["sign_ins", "list"]).contains("Nobody signs in to this control plane"));
    assert!(did(&home, &["status"]).contains("Your server"));
    assert!(did(&computer(&served), &["join", &server.at, "--dry-run"]).contains(&format!("Would ask to join the CI at {}, in a new workspace", server.at)));
}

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
    assert!(words(&access()).contains("People sign in with") && words(&access()).contains("Change"), "{}", words(&access()));
    // (One way in there is: an address alone goes straight to it.)
    let (_another, its) = dashboard(&computer(&served));
    let (status, to, body) = post(&its, "/plane/server", &[("at", &server.at), ("code", "")]);
    assert!(status == 303 && to.starts_with(&format!("{}/signin/github?port={}&", server.at, port_of(its.split("/?k=").next().unwrap()))), "{status} {to} {}", words(&body));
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

/// Whoever is there says no at what the link goes to: the address their browser comes back to this computer at.
fn says_no(server: &Server, link: &str) -> String {
    let browser = Visitor::to(server.listens, &server.at);
    let state = query(browser.get(link).to(), "state");
    browser.get(&format!("{}/signin/done?error=access_denied&error_description=The+user+has+denied+your+application+access.&state={state}", server.at)).to().to_string()
}
/// What an address has in its query under that name.
fn query(url: &str, k: &str) -> String { url::Url::parse(url).unwrap().query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned()).unwrap_or_default() }
/// A command that says its link for a person to open by themselves, and the person who does: see `with_a_browser`.
fn with_a_link(home: &Path, args: &[&str], plays: impl FnOnce(&str) -> String) -> (bool, String, String) {
    let mut child = command(home).args(args).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    let (mut said, mut page, mut plays) = (String::new(), String::new(), Some(plays));
    for l in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        said += &format!("{l}\n");
        if let Some(link) = l.split_whitespace().find(|w| w.starts_with("http://127.0.0.1:")) { if let Some(plays) = plays.take() { page = plays(link) } }
    }
    (child.wait().unwrap().success(), said, page)
}
/// What a program is told by a command (its JSON, before whatever was said to its person meanwhile).
fn to_a_program(said: &str) -> Value { serde_json::Deserializer::from_str(said).into_iter::<Value>().next().and_then(Result::ok).unwrap_or_else(|| panic!("no JSON: {said}")) }
/// Whether it comes to hold, within twenty seconds (a page is there before what it is about was asked).
fn comes_to(holds: impl Fn() -> bool) -> bool {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop { if holds() { return true } if std::time::Instant::now() > until { return false } std::thread::sleep(std::time::Duration::from_millis(100)) }
}
/// The keys a CI's people have there, by their ids, as the computer that looks after it is told.
fn their_keys(server: &Server, home: &Path) -> Vec<String> { server.asks(&folder(home, &only_workspace(home)), "GET", "/keys", json!({})).1["people"].as_array().unwrap().iter().map(|k| k["id"].as_str().unwrap().to_string()).collect() }

/// While a command waits for the browser, whatever else comes to this computer brings it nothing. And whoever says no at
/// GitHub is told so on both sides, and nothing of it is kept.
#[test]
fn a_command_takes_from_a_browser_only_what_it_waits_for() {
    let served = serve(|_| {});
    let (server, home) = with_people(&served);
    let bens = computer(&served);
    let (ok, said, page) = with_a_browser(&bens, &["join", &server.at], &[], |link| {
        let (at, state) = (format!("http://127.0.0.1:{}", query(link, "port")), query(link, "state"));
        for other in ["/", "/favicon.ico", "/oauth/callback", "/oauth/callback?code=c0de&state=another", &format!("/elsewhere?code=c0de&state={state}")] {
            let r = opens(&format!("{at}{other}"));
            assert_eq!((r.status, r.body.as_str()), (404, "Nothing is here."), "{other}");
        }
        opens(&says_no(&server, link)).words()
    });
    assert!(!ok && said.contains("GitHub said: The user has denied your application access.") && page.contains("You are not signed in") && page.contains("has denied"), "{said} {page}");
    assert!(!bens.join("workspaces").exists() && their_keys(&server, &home).is_empty());

    // The same of an App being made: its page is at an address only that browser was given, and it comes back with what it
    // was begun with.
    let (ok, said, page) = with_a_browser(&home, &["sign_ins", "create", "github", "acme", "--json"], &[], |link| {
        let (at, back) = (&link[..link.rfind('/').unwrap()], served.github.makes(&opens(link).body));
        for other in [format!("{at}/"), format!("{at}/github/callback"), back.replace(&query(&back, "state"), "another"), back.replace("/github/callback", "/elsewhere")] {
            let r = opens(&other);
            assert_eq!((r.status, r.body.as_str()), (404, "Nothing is here."), "{other}");
        }
        opens(&back).words()
    });
    assert!(ok && page.contains("The App is made") && to_a_program(&said)["with"] == "github" && said.contains("Create the App on GitHub, in your browser. http://127.0.0.1:"), "{said} {page}");
}

/// The server is gone once somebody said yes there, or does not give their key: told on both sides, and nothing is kept.
#[test]
fn where_the_server_gives_no_key_nobody_is_signed_in() {
    let served = serve(|_| {});
    let no_key = Server::fronted(&served, |method, path| (method == "POST" && path == "/signin/key").then(|| (500, b"{}".to_vec())));
    gets_people(&served, &no_key);
    let bens = computer(&served);
    let (ok, said, page) = joins(&served, &no_key, &bens, "ben", &[]);
    let why = format!("The control plane at {} answered 500.", no_key.at);
    assert!(!ok && said.contains(&why) && page.contains("You are not signed in") && page.contains(&why), "{said} {page}");
    let (mut server, _home) = with_people(&served);
    let at = server.at.clone();
    let (ok, said, page) = with_a_browser(&bens, &["join", &at], &[], |link| { let back = says_yes(&served, &server, link, "ben"); server.stops(); opens(&back).words() });
    assert!(!ok && said.contains(&format!("{at} did not answer")) && page.contains("You are not signed in"), "{said} {page}");
    assert!(!bens.join("workspaces").exists(), "what came of nothing left a workspace");
}

/// Let in with a code while its browser was away, a computer looks after the control plane: whoever signed in meanwhile is
/// nobody there. And from then on nobody signs in over it, until that key is taken no more.
#[test]
fn a_computer_let_in_with_a_code_is_not_signed_in_on() {
    let served = serve(|_| {});
    let (server, home) = with_people(&served);
    let already = format!("This computer looks after the control plane at {} already, let in with a code.", server.at);
    let anns = computer(&served);
    let (ok, said, _) = with_a_browser(&anns, &["join", &server.at, "--workspace=acme"], &[], |link| {
        did(&anns, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=acme", "--no-browser"]);
        opens(&says_yes(&served, &server, link, "ann")).words()
    });
    assert!(!ok && said.contains(&already), "{said}");
    assert!(kept(&anns, "acme")["person"].is_null() && their_keys(&server, &home).is_empty());
    let (ok, said, page) = joins(&served, &server, &anns, "ann", &[]);
    assert!(!ok && page.is_empty() && said.contains(&already), "{said}");
    let name = kept(&anns, "acme")["key"]["name"].as_str().unwrap().to_string();
    assert_eq!(server.asks(&folder(&home, &only_workspace(&home)), "POST", "/config", json!({ name: null })).0, 200);
    let (ok, said, _) = joins(&served, &server, &anns, "ann", &[]);
    assert!(ok && said.contains("as Ann Smith (Admin), until ") && kept(&anns, "acme")["person"]["id"] == "gh:11", "{said}");

    // The same on a dashboard: said on the page its browser comes back to.
    let bens = computer(&served);
    let (_open, link) = dashboard(&bens);
    let (status, _, body) = post(&link, "/plane/signin", &[("at", &format!("http://127.0.0.1:{}", free_port())), ("with", "github")]);
    assert!(status == 400 && words(&body).contains("You are not signed in") && words(&body).contains("No control plane answers at"), "{status} {}", words(&body));
    let (status, to, _) = post(&link, "/plane/signin", &[("at", &server.at), ("with", "github")]);
    let back = says_yes(&served, &server, &to, "ben");
    assert_eq!((status, post(&link, "/plane/server", &[("at", &server.at), ("code", &server.code())]).0), (303, 303));
    let r = opens(&back);
    assert!(r.status == 400 && r.words().contains("You are not signed in") && r.words().contains(&already) && r.words().contains("Back to your dashboard"), "{} {}", r.status, r.words());
    assert!(kept(&bens, "default")["person"].is_null() && their_keys(&server, &home).len() == 1);
}

/// A sign-in about to end says so beside whatever is asked; one that is over there says how to sign in again; and signed out
/// while the server is away, it is said that it ends by itself.
#[test]
fn a_sign_in_that_ends_says_how_to_sign_in_again() {
    let served = serve(|_| {});
    let (mut server, home) = with_people(&served);
    let bens = computer(&served);
    assert!(joins(&served, &server, &bens, "ben", &["--workspace=default"]).0);
    let mut its = kept(&bens, "default");
    its["person"]["until_ms"] = json!((now() + 3 * DAY) * 1000);
    keeps(&bens, "default", &its);
    let (_, v) = common::json(&bens, &["status"]);
    assert!(v["ended"].as_array().is_some_and(|e| e.len() == 1 && e[0].as_str().is_some_and(|e| e.starts_with("This computer's access ends on ") && e.ends_with(&format!(": sign in again, `superci join {}`.", server.at)))), "{}", v["ended"]);

    // An Admin ends it.
    let admin = folder(&home, &only_workspace(&home));
    let keys = their_keys(&server, &home);
    assert_eq!((keys.len(), server.asks(&admin, "DELETE", &format!("/keys/{}", keys[0]), json!({})).0), (1, 200));
    let over = format!("The sign-in at {0} has ended (its time was over, or someone ended it). Sign in again: `superci join {0}`.", server.at);
    for args in [&["status"][..], &["jobs", "list"]] { let said = refused(&bens, args); assert!(said.contains(&over), "{args:?}: {said}") }
    let (_open, link) = dashboard(&bens);
    let page = || get(&link, "/?p=overview&fragment=1").2;
    let ended = || page().contains(&format!("The sign-in at {} has ended", server.at));
    assert!(comes_to(ended), "{}", words(&page()));
    // Signed in again there, with one press.
    let it = page();
    assert!(words(&it).contains("Sign in with GitHub") && it.contains(r#"action="/plane/signin""#) && it.contains(&format!(r#"name="at" value="{}""#, server.at)) && it.contains(r#"name="with" value="github""#), "{it}");
    let (status, to, _) = post(&link, "/plane/signin", &[("at", &server.at), ("with", "github")]);
    assert_eq!((status, opens(&says_yes(&served, &server, &to, "ben")).status), (303, 200));
    assert!(comes_to(|| !ended()) && did(&bens, &["status"]).contains(&server.at), "{}", words(&page()));

    assert!(joins(&served, &server, &bens, "ben", &[]).0);
    did(&bens, &["status"]);
    server.stops();
    let said = did(&bens, &["logout"]);
    assert!(said.contains("still takes this computer's key; it ends by itself by ") && !bens.join("workspaces/default/sign-ins.json").exists(), "{said}");
}

/// Somebody signed in has keys made that do what they may; what a CI keeps goes nowhere with theirs, nor does a team's
/// dashboard come from there. And an Admin among them stops it, as from any computer that looks after it.
#[test]
fn what_an_admin_who_signed_in_does_from_their_computer() {
    let served = serve(|_| {});
    let (server, home) = with_people(&served);
    let anns = computer(&served);
    assert!(joins(&served, &server, &anns, "ann", &["--workspace=default"]).0);
    for (args, kind) in [(&["keys", "create", "agent"][..], "superci_read_"), (&["keys", "create", "starts", "--runs"], "superci_run_")] {
        let said = did(&anns, args);
        let key = said.split("SUPERCI_KEY=").nth(1).unwrap_or_default().split_whitespace().next().unwrap_or_default().to_string();
        assert!(key.starts_with(kind) && superci::cloudflare::plane_send("GET", &server.at, &key, "/status", &Value::Null).0 == 200, "{said}");
    }
    let moved = "A CI is moved from a computer let in with a code, not as somebody who signed in";
    let said = refused(&anns, &["planes", "move", &server.id()]);
    assert!(said.contains(moved) && said.contains(&format!("superci join {} --code=CODE", server.at)), "{said}");
    let (_open, link) = dashboard(&anns);
    let (status, _, body) = post(&link, "/plane/move", &[("plane", &server.id())]);
    assert!(status == 409 && words(&body).contains(moved), "{status} {}", words(&body));

    let (status, _, body) = post(&link, "/plane/leave", &[("confirm", "superci")]);
    assert!(status == 200 && words(&body).contains("SuperCI is stopped") && words(&body).contains("docker compose down --volumes"), "{status} {}", words(&body));
    // (Their own key is over there, and nobody else's: the computer let in with a code is asked about by itself.)
    let left = server.asks(&folder(&home, &only_workspace(&home)), "GET", "/keys", json!({}));
    assert!(left.0 == 200 && !left.1["people"].as_array().unwrap().iter().any(|k| k["kind"] == "device"), "{left:?}");
}

/// A server somebody signs in to goes into a workspace of its own beside another's, called as its CI is; into the one named,
/// where nobody is signed in elsewhere; and never into one joined in a team's CI.
#[test]
fn a_server_signed_in_to_goes_into_a_workspace_of_its_own() {
    let served = serve(|_| {});
    let ((one, home), (two, others)) = (with_people(&served), with_people(&served));
    assert_eq!(two.asks(&folder(&others, &only_workspace(&others)), "POST", "/config", json!({ "NAME": "Acme" })).0, 200);
    let bens = computer(&served);
    assert!(did(&bens, &["join", &one.at, "--dry-run", "--workspace=first"]).contains("with GitHub, in the workspace first. Nothing was changed"));
    assert!(refused(&bens, &["join", &one.at, "--workspace=Not one!"]).contains("A workspace's id is 2 to 24"));
    assert!(joins(&served, &one, &bens, "ben", &["--workspace=first"]).0);
    let (ok, said, page) = joins(&served, &two, &bens, "ben", &["--workspace=first"]);
    assert!(!ok && page.is_empty() && said.contains(&format!("Ben Okafor is signed in at {} in this workspace. The one at {} goes in a workspace of its own", one.at, two.at)), "{said}");
    let (ok, said, _) = joins(&served, &two, &bens, "ben", &[]);
    assert!(ok && said.contains("This computer works in Acme as Ben Okafor (Viewer), until ") && said.contains(", in the workspace acme.") && said.contains("`superci dashboard --workspace=acme` opens its dashboard."), "{said}");
    let (ok, said, _) = joins(&served, &two, &bens, "ben", &["--json"]);
    let v = to_a_program(&said);
    assert_eq!((ok, &v["workspace"], &v["name"], &v["plane"], &v["at"]), (true, &json!("acme"), &json!("Acme"), &json!(two.id()), &json!(two.at)));
    assert_eq!((&kept(&bens, "first")["person"]["at"], &kept(&bens, "acme")["person"]["at"]), (&json!(one.at), &json!(two.at)));

    std::fs::create_dir_all(bens.join("workspaces/team")).unwrap();
    std::fs::write(bens.join("workspaces/team/sign-ins.json"), json!({ "joined": { "at": "https://team.acme.dev", "id": "gh:1", "name": "Ann", "key": "k", "until_ms": 4102444800000u64 } }).to_string()).unwrap();
    let (ok, said, page) = joins(&served, &one, &bens, "ben", &["--workspace=team"]);
    assert!(!ok && page.is_empty() && said.contains("This is done where the CI's clouds are signed in to"), "{said}");

    // A server with a code to come in by goes beside the one somebody is signed in to, with this computer's own key; and that
    // one is never handed it.
    let three = Server::started(&served);
    let said = did(&bens, &["join", &three.at, &format!("--code={}", three.code()), "--workspace=first", "--no-browser"]);
    assert!(said.contains("The one in use stays so until you move"), "{said}");
    let its = |s: &Server| s.asks(&folder(&bens, "first"), "GET", "/config", json!({})).0;
    assert_eq!((its(&three), its(&one), their_keys(&one, &home).len()), (200, 401, 1));
    // And a code for that one has this computer look after it too: whoever was signed in is so no more.
    did(&bens, &["join", &one.at, &format!("--code={}", one.code()), "--workspace=first", "--no-browser"]);
    assert_eq!((its(&three), its(&one), their_keys(&one, &home).len(), &kept(&bens, "first")["person"]), (200, 200, 0, &Value::Null));
}

/// What people sign in with is listed, made and taken away from a terminal; each command says what it still needs, and where
/// there is no control plane it says that.
#[test]
fn what_people_sign_in_with_is_looked_after_from_a_terminal() {
    let served = serve(|_| {});
    let (server, home) = (Server::started(&served), computer(&served));
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--no-browser"]);
    let asks = |home: &Path, args: &[&str]| { let o = command(home).args(args).env("SUPERCI_CLIENT_SECRET", APPLICATION.1).output().unwrap(); (o.status.success(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) };
    let gitlab = format!("--client-id={}", APPLICATION.0);
    assert!(did(&home, &["sign_ins", "list"]).contains("Nobody signs in to this control plane: a computer comes in with a code."));
    assert!(asks(&home, &["sign_ins", "create", "gitlab", &gitlab]).0);
    // (GitLab's is no App with a name of its own.)
    let said = did(&home, &["sign_ins", "list"]);
    assert!(said.contains("gitlab   gitlab.com") && !said.contains("the App"), "{said}");
    assert_eq!(common::json(&home, &["sign_ins", "list"]).1["sign_ins"], json!([{ "with": "gitlab", "at": "gitlab.com", "app": null }]));

    assert!(did(&home, &["sign_ins", "create", "github", "acme", "--dry-run"]).contains("Would have GitHub make an App for acme that people sign in with. Nothing was changed"));
    let (ok, said, page) = with_a_link(&home, &["sign_ins", "create", "github", "acme", "--no-browser"], |link| opens(&served.github.makes(&opens(link).body)).words());
    assert!(ok && page.contains("The App is made") && said.contains("People sign in with GitHub now") && did(&home, &["sign_ins", "list"]).contains("the App "), "{said} {page}");

    let said = refused(&home, &["sign_ins", "delete", "github"]);
    assert!(said.contains("This would have nobody sign in with GitHub any more (who did stays in). Add --confirm"), "{said}");
    assert!(did(&home, &["sign_ins", "delete", "github", "--confirm"]).contains("Nobody signs in with GitHub any more."));
    for (args, why) in [(&["sign_ins"][..], "`superci sign_ins` takes an operation"), (&["sign_ins", "create"], "`superci sign_ins create github|gitlab|gitea`"), (&["sign_ins", "delete", "bitbucket", "--confirm"], "`superci sign_ins delete github|gitlab|gitea`"), (&["sign_ins", "polish"], "`polish` is not an operation of `superci sign_ins`")] {
        let said = refused(&home, args);
        assert!(said.contains(why), "{args:?}: {said}");
    }

    let account = Aws::serve();
    let (nowhere, none_yet) = (computer(&served), common::aws_only(&account));
    for (home, why) in [(&nowhere, "SuperCI is not signed in on this computer"), (&none_yet, "There is no control plane yet")] {
        for args in [&["sign_ins", "list"][..], &["sign_ins", "create", "github", "acme"], &["sign_ins", "create", "gitlab", &gitlab], &["sign_ins", "delete", "github", "--confirm"]] {
            let (ok, said) = asks(home, args);
            assert!(!ok && said.contains(why), "{args:?}: {said}");
        }
    }
}

/// On the page it is set up on: whatever does not do is said there, and nothing of it is kept; with all three there, nothing
/// more is offered.
#[test]
fn what_cannot_be_signed_in_with_is_said_where_it_is_set_up() {
    let served = serve(|_| {});
    let refuses = std::sync::Arc::new(AtomicBool::new(false));
    let (mut server, home) = (Server::behind(&served, &refuses), computer(&served));
    did(&home, &["join", &server.at, &format!("--code={}", server.code()), "--workspace=default", "--no-browser"]);
    // (And one that does not answer now is not shown as it was for a minute more.)
    let (_open, link) = dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_VIEWS_S", "0"), ("SUPERCI_LAST_GOOD_S", "0")]);
    let sends = |path: &str, fields: &[(&str, &str)]| { let (status, _, body) = post(&link, path, fields); (status, words(&body)) };
    let put = |with: &str, at: &str, its: (&str, &str)| sends("/signins/put", &[("with", with), ("at", at), ("client_id", its.0), ("client_secret", its.1)]);
    let no = |(status, said): (u16, String), why: &str| assert!(status == 400 && said.contains("Nothing has changed") && said.contains(why), "{why}: {status} {said}");
    let page = || get(&link, "/?p=signin&fragment=1").2;
    let access = || words_of(&link, "/?p=settings&tab=access&fragment=1");
    let others = "Signing in from other computers";

    for its in [(APPLICATION.0, ""), ("", APPLICATION.1)] { no(put("gitlab", "gitlab.com", its), "The application's ID and its secret are both on its page on GitLab.") }
    for (login, host, why) in [("not one", "", "as GitHub's addresses have it"), ("acme", "nowhere", "is not a host name"), ("nobody-has-it", "", "There is no GitHub organization or user named nobody-has-it.")] { no(sends("/signins/github", &[("login", login), ("host", host)]), why) }
    no(sends("/signins/remove", &[("with", "bitbucket")]), "Say which: github, gitlab or gitea");
    // GitHub comes back with an App it does not give, and then with one it does.
    let begun = || { let (status, _, form) = post(&link, "/signins/github", &[("login", "acme"), ("host", "")]); assert_eq!(status, 200, "{}", words(&form)); served.github.makes(&form) };
    let comes = |back: &str| get(&link, &back[back.find("/github/callback").unwrap()..]);
    let back = begun();
    served.github.fail("POST", "/no-app-of-this-code/conversions", 404, "Not Found");
    let (status, _, body) = comes(&back.replace(&query(&back, "code"), "no-app-of-this-code"));
    served.github.fail_none();
    assert!(status == 502 && words(&body).contains("Nobody can sign in with it yet") && words(&body).contains("GitHub did not give the App it made"), "{status} {}", words(&body));
    // Its server takes no setting just now.
    refuses.store(true, SeqCst);
    no(put("gitlab", "gitlab.com", APPLICATION), &format!("The control plane at {} answered 503.", server.at));
    refuses.store(false, SeqCst);
    assert!(page().contains("set-ways") && !page().contains(r#"action="/signins/remove""#));

    assert_eq!(comes(&begun()).0, 200);
    for (with, at, its) in [("gitlab", "https://gitlab.com/", APPLICATION), ("gitea", "https://gitea.com", AT_GITEA)] { let (status, said) = put(with, at, its); assert_eq!(status, 303, "{said}") }
    assert!(!page().contains("set-ways") && page().matches(r#"action="/signins/remove""#).count() == 3, "{}", words(&page()));
    assert!(access().contains(others) && access().contains("GitHub, GitLab, Gitea (gitea.com)"), "{}", access());
    refuses.store(true, SeqCst);
    no(sends("/signins/remove", &[("with", "gitea")]), "answered 503.");

    // And with the server away, nothing is offered that could not be done.
    server.stops();
    for said in [put("gitea", "https://gitea.com", AT_GITEA), sends("/signins/remove", &[("with", "gitea")]), sends("/signins/github", &[("login", "acme"), ("host", "")])] { no(said, "The control plane did not answer: try again in a few seconds.") }
    assert!(!access().contains(others), "{}", access());
}

/// People sign in so to a control plane on a server of one's own, of a version that has it: for any other, nothing leads
/// there, and what is asked all the same says why not.
#[test]
fn where_nobody_signs_in_to_the_control_plane_nothing_leads_there() {
    let served = serve(|_| {});
    let put = |link: &str| { let (status, _, body) = post(link, "/signins/put", &[("with", "gitlab"), ("at", "gitlab.com"), ("client_id", APPLICATION.0), ("client_secret", APPLICATION.1)]); assert_eq!(status, 400); words(&body) };
    let access = |link: &str| words_of(link, "/?p=settings&tab=access&fragment=1");
    // From before there was any.
    let mut older = Server::new(&served);
    older.at = front(&older.at, |_, path, status, body| {
        let Some(mut v) = path.starts_with("/status").then(|| serde_json::from_slice::<Value>(&body).ok()).flatten() else { return (status, body) };
        if let Some(said) = v.as_object_mut() { said.remove("sign_ins"); }
        (status, v.to_string().into_bytes())
    });
    older.starts();
    let home = computer(&served);
    did(&home, &["join", &older.at, &format!("--code={}", older.code()), "--workspace=default", "--no-browser"]);
    let (_open, link) = dashboard(&home);
    assert!(put(&link).contains("The control plane is from before people signed in to it. Update it first."), "{}", put(&link));
    assert!(comes_to(|| access(&link).contains("Keys")) && !access(&link).contains("Signing in from other computers"), "{}", access(&link));
    // In AWS: those pages are the control plane's own.
    let (_open, link) = dashboard(&common::signed_in(&served));
    assert!(put(&link).contains("People sign in so to a control plane on a server of your own. For one in a cloud, `superci server` gives your team a dashboard they sign in to."));
    let is = |p: &str| numbers_as_n(&words_of(&link, &format!("/?p={p}&fragment=1")));
    for p in ["signin", "update"] { assert!(comes_to(|| is(p) == is("planes")), "{p}: {}", is(p)) }
    assert!(comes_to(|| access(&link).contains("Keys")) && !access(&link).contains("Signing in from other computers"), "{}", access(&link));
    // And with no control plane at all.
    let (_open, link) = dashboard(&computer(&served));
    assert!(put(&link).contains("no control plane yet"), "{}", put(&link));
}

/// Beside a control plane in AWS, a server somebody signs in to is one more of the workspace's: the one in use stays in use,
/// each is asked with its own key, and the folder's goes to none of them it is not for.
#[test]
fn a_server_signed_in_to_beside_a_ci_in_aws_leaves_it_in_use() {
    let served = serve(|_| {});
    let (server, admins) = with_people(&served);
    let of_servers = |home: &Path| { let k = kept(home, "default"); (k["plane"]["Aws"]["url"].clone(), k["planes_more"][0]["Server"]["url"].clone(), k["person"]["id"].clone()) };
    let handed = || server.names(&admins, &only_workspace(&admins)).iter().filter(|n| n.starts_with("DEVICE_KEY_")).count();
    // (As a dashboard is first looked at, the key this folder had from before is made anew.)
    let renewed = |home: &Path| comes_to(|| folder(home, "default").starts_with(superci::cloudflare::FOLDER_KEY));
    let it_is = (json!(served.url), json!(server.at), json!("gh:11"));
    let deployments = "/?p=planes&inspect=deployments&fragment=1";

    // On a dashboard: back where the workspace's control planes are.
    let home = common::signed_in(&served);
    let (_open, link) = dashboard(&home);
    let (status, to, body) = post(&link, "/plane/signin", &[("at", &server.at), ("with", "github")]);
    assert_eq!(status, 303, "{}", words(&body));
    let r = opens(&says_yes(&served, &server, &to, "ann"));
    assert!(r.status == 200 && r.words().contains("Signed in with GitHub") && r.body.contains("inspect=deployments"), "{} {}", r.status, r.body);
    assert_eq!(of_servers(&home), it_is);

    // In a terminal, while a dashboard is open: it goes on with what is kept then, and with each key that came after.
    let home = common::signed_in(&served);
    let (_open, link) = dashboard(&home);
    words_of(&link, deployments);
    assert!(renewed(&home) && !words_of(&link, deployments).contains("Your server"), "{}", words_of(&link, deployments));
    let add = |name: &str| { let (status, _, body) = post(&link, "/secrets/add", &[("name", name), ("value", "v"), ("c", &server.id())]); assert_eq!(status, 303, "{name}: {}", words(&body)) };
    for name in ["ONE", "TWO"] {
        let (ok, said, _) = joins(&served, &server, &home, "ann", &["--workspace=default"]);
        assert!(ok, "{said}");
        assert!(comes_to(|| words_of(&link, deployments).contains("Your server · 127.0.0.1:")), "{}", words_of(&link, deployments));
        add(name);
    }
    assert_eq!((of_servers(&home), ["ONE", "TWO"].map(|n| server.names(&admins, &only_workspace(&admins)).iter().any(|s| s.starts_with(&format!("SECRET_{n}"))))), (it_is.clone(), [true, true]));
    // Signed out there, each is told so with the key it had.
    let keys = || their_keys(&server, &admins).len();
    assert_eq!(keys(), 2);
    let said = did(&home, &["logout"]);
    assert!(said.contains(&format!("The control plane (Your server · {}) no longer takes this computer's key.", server.at.trim_start_matches("http://"))) && said.contains("no longer takes this machine's key."), "{said}");
    assert_eq!(keys(), 1);

    // Before any dashboard was opened: with the server there too, that key is made anew for the one in AWS alone.
    let home = common::signed_in(&served);
    assert!(!folder(&home, "default").starts_with(superci::cloudflare::FOLDER_KEY));
    assert!(joins(&served, &server, &home, "ann", &["--workspace=default"]).0);
    assert!(renewed(&home), "its folder's key is the old one still");
    assert_eq!((of_servers(&home), handed()), (it_is.clone(), 1));
    let (_open, link) = dashboard(&home);
    assert!(comes_to(|| words_of(&link, deployments).contains("Your server · 127.0.0.1:")), "{}", words_of(&link, deployments));
    assert_eq!((of_servers(&home), handed()), (it_is, 1));
    drop((_open, link));
    // And the one in use there is what a team's dashboard is served of.
    let team = common::team(&home, "https://ci.acme.dev", &[]);
    assert!(team.heard().iter().any(|l| l.contains("https://ci.acme.dev")), "{:?}", team.heard());
}
