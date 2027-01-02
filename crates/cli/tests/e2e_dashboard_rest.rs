//! The dashboard's rarer ways, end to end: a sign-in its cloud does not renew, a cloud that refuses one call, a
//! control plane that does not answer as asked, and moves and updates whose every step can stop. Whatever stops, the
//! dashboard says why and nothing is left half done that it says is done.
mod common;
use superci_testkit::{serve, Served};

fn sign_ins(home: &std::path::Path) -> std::path::PathBuf { home.join("workspaces/default/sign-ins.json") }

/// The workspace's sign-ins changed as `change` says.
fn kept_as(home: &std::path::Path, change: impl Fn(&mut serde_json::Value)) {
    let file = sign_ins(home);
    let mut k: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    change(&mut k);
    std::fs::write(&file, k.to_string()).unwrap();
}

/// Other control planes kept in the workspace beside the one in use (listed at once, before any cloud is asked).
fn beside(home: &std::path::Path, planes: serde_json::Value) { kept_as(home, |k| k["planes_more"] = planes.clone()) }

/// The workspace's AWS sign-in with its credentials over, and AWS's sign-in failing as it renews them (not ending
/// it: AWS did not answer).
fn aws_renewal_fails(served: &Served, home: &std::path::Path) {
    kept_as(home, |k| {
        k["aws"]["creds"]["expires_at_ms"] = 0.into();
        k["aws"]["refresh_token"] = "superci-refresh".into();
        k["aws"]["dpop"] = serde_json::to_value(superci_core::crypto::SigningKeyStore::generate()).unwrap();
    });
    served.aws.fail("signin.aws.amazon.com/v1/token", 500, r#"{"error":"server_error","message":"We encountered an internal error."}"#, None);
}

/// A form the dashboard's pages send, and its answer: status and words.
fn sent(link: &str, path: &str, fields: &[(&str, &str)]) -> (u16, String) {
    let (status, _, body) = common::post(link, path, fields);
    (status, common::words(&body))
}

/// Every change that needs AWS's sign-in, while AWS does not renew it: each says so, and none goes on without it.
#[test]
fn every_change_that_needs_aws_says_so_while_aws_does_not_renew_its_sign_in() {
    let served = serve(move |c| (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(own_role())));
    served.connect_github();
    let home = common::signed_in(&served);
    beside(&home, serde_json::json!([{ "Aws": { "account_id": "111111111111", "region": "us-east-1", "url": "http://127.0.0.1:9", "plane_id": "otherplane01", "label": "superci" } }]));
    aws_renewal_fails(&served, &home);
    // (Signed in to Cloudflare too: the control plane's launcher there comes along with a move.)
    kept_as(&home, |k| k["cloudflare"] = cloudflare_signed_in());
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let networks = "us-east-1 subnet-0123456789abcdef0 sg-0123456789abcdef0";
    for (path, fields) in [
        ("/runners/aws-own", &[][..]),
        ("/name", &[("name", "Acme CI")]),
        ("/runners/remove", &[("cloud", "aws"), ("stop", "on")]),
        ("/plane/aws", &[("region", "us-east-1")]),
        ("/aws/image", &[("region", "us-east-1")]),
        ("/plane/update", &[("plane", superci_testkit::PLANE)]),
        ("/permissions/aws", &[("plane", superci_testkit::PLANE)]),
        ("/routing", &[("action", "account_usd"), ("account", "aws"), ("usd", "100"), ("budget", "emails")]),
        ("/routing", &[("action", "account"), ("cloud", "aws"), ("networks", networks)]),
        ("/routing", &[("action", "pool"), ("cloud", "aws"), ("region_0", "eu-north-1")]),
        ("/aws/connect", &[("region", "us-east-1")]),
        ("/plane/move", &[("plane", "otherplane01")]),
        ("/plane/delete", &[("plane", "otherplane01")]),
    ] {
        let (status, said) = sent(&link, path, fields);
        assert!(status >= 400 && said.contains("AWS"), "{path} {fields:?}: {status} {said}");
    }
    // The commands that read the account say so too.
    for args in [&["accounts", "retrieve", "aws"][..], &["planes", "allow", superci_testkit::PLANE, "--dry-run"]] {
        let (ok, said) = common::superci_in_time(&home, args, &[("SUPERCI_PAUSE_MS", "1")], 60);
        assert!(!ok && said.contains("AWS"), "{args:?}: {said}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// A Cloudflare sign-in that takes, good for years.
fn cloudflare_signed_in() -> serde_json::Value { serde_json::json!({ "access": "cloudflare-access-for-tests", "expires_at_ms": 4102444800000u64, "refresh": "cloudflare-refresh-for-tests" }) }

/// The served control plane kept as a Cloudflare one: what is written for it goes to its Worker's secrets, which it
/// does not read (a change written there shows nowhere).
fn as_cloudflare(home: &std::path::Path, served: &Served) {
    let url = served.url.clone();
    kept_as(home, |k| k["plane"] = serde_json::json!({ "Cloudflare": { "account_id": "1111111111111111111111111111111a", "account_name": "Acme", "script": "superci", "url": url, "plane_id": superci_testkit::PLANE, "label": "superci" } }));
}

/// Cloudflare's answer of an internal error.
const CF_FAILED: &str = r#"{"success":false,"errors":[{"code":10000,"message":"Internal server error"}],"messages":[],"result":null}"#;

/// Waits up to 15 seconds for `holds`, else fails saying `what`.
fn until(what: &str, mut holds: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !holds() { assert!(std::time::Instant::now() < end, "waited for {what}"); std::thread::sleep(std::time::Duration::from_millis(100)) }
}

/// Every change that needs Cloudflare's sign-in, while Cloudflare does not renew it (not ending it: Cloudflare did not
/// answer): each says so; an update started says so where it shows.
#[test]
fn every_change_that_needs_cloudflare_says_so_while_cloudflare_does_not_renew_its_sign_in() {
    let served = serve(|_| {});
    served.connect_github();
    // (Its runners a launcher's in Cloudflare, not containers of its own.)
    served.aws.params.lock().unwrap().remove(&format!("/superci/{}/CONTAINERS", superci_testkit::PLANE));
    let home = common::signed_in(&served);
    as_cloudflare(&home, &served);
    beside(&home, serde_json::json!([{ "Cloudflare": { "account_id": "1111111111111111111111111111111a", "account_name": "Acme", "script": "superci-other", "url": "http://127.0.0.1:9", "plane_id": "cfplane00009", "label": "superci" } }]));
    kept_as(&home, |k| k["cloudflare"] = serde_json::json!({ "access": "cloudflare-access-for-tests", "expires_at_ms": 0, "refresh": "cloudflare-refresh-for-tests" }));
    served.aws.fail("dash.cloudflare.com/oauth2/token", 500, r#"{"error":"server_error"}"#, None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    for (path, fields) in [
        ("/name", &[("name", "Acme CI")][..]),
        ("/keys/remove", &[("name", "DEVICE_KEY_4102444800_OTHER")]),
        ("/runners/remove", &[("cloud", "cloudflare"), ("stop", "on")]),
        ("/plane/delete", &[("plane", "cfplane00009")]),
    ] {
        let (status, said) = sent(&link, path, fields);
        assert!(status >= 400 && (said.contains("Cloudflare") || said.contains("500")), "{path} {fields:?}: {status} {said}");
    }
    let (status, said) = sent(&link, "/plane/update", &[("plane", superci_testkit::PLANE)]);
    assert!(status == 303, "{status} {said}");
    until("the update said to stop", || common::words(&common::part(&link, "/?p=planes&inspect=deployments&fragment=1").1).contains("The update stopped: Sign in with Cloudflare first."));
    let _ = std::fs::remove_dir_all(&home);
}

/// Setting a control plane up in Cloudflare while its accounts are not read, and in an account the sign-in does not
/// reach: each said, nothing deployed.
#[test]
fn a_cloudflare_control_plane_is_set_up_only_in_an_account_the_sign_in_reaches() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    kept_as(&home, |k| k["cloudflare"] = cloudflare_signed_in());
    served.aws.fail("/client/v4/accounts?per_page", 500, CF_FAILED, None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/plane/cloudflare", &[("account", "1111111111111111111111111111111a")]);
    assert!(status >= 400 && said.contains("Internal server error"), "{status} {said}");
    served.aws.fail_none();
    served.aws.fail("/client/v4/accounts?per_page", 200, r#"{"success":true,"errors":[],"messages":[],"result":[{"id":"2222222222222222222222222222222b","name":"Globex"}]}"#, None);
    let (status, said) = sent(&link, "/plane/cloudflare", &[("account", "1111111111111111111111111111111a")]);
    assert!(status >= 400 && said.contains("the sign-in cannot reach that account"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Runners added to a control plane that does not answer: nothing is deployed, and the page says to try again.
#[test]
fn runners_are_not_added_to_a_control_plane_that_does_not_answer() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    common::kept_at(&home, "http://127.0.0.1:9");
    kept_as(&home, |k| {
        k["cloudflare"] = cloudflare_signed_in();
        k["modal"] = serde_json::json!({ "token_id": "ak-modal-for-tests", "token_secret": "as-modal-for-tests", "workspace": "acmeorg" });
    });
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    for (path, fields) in [("/runners/modal", &[][..]), ("/runners/cloudflare", &[]), ("/queue", &[("action", "create"), ("name", "release")]), ("/queues", &[("action", "delete"), ("name", "release")])] {
        let (status, said) = sent(&link, path, fields);
        assert!(status == 503 && said.contains("The control plane did not answer yet"), "{path}: {status} {said}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// Signed in to an AWS account with no control plane in it: a job's log and a run's artifact are of none; and with AWS
/// not answering at all, `status` says so.
#[test]
fn a_job_or_an_artifact_asked_for_where_no_control_plane_is_found_is_of_none() {
    let served = serve(|_| {});
    let home = common::aws_only(&served.aws);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    for path in ["/job/view?id=1", "/run/artifact?run=1&name=coverage"] {
        let (status, _, said) = common::get(&link, path);
        assert!(status == 404 && common::words(&said).contains("No control plane"), "{path}: {status} {}", common::words(&said));
    }
    served.arm(superci_testkit::Fault::Outage(1));
    let (ok, said) = common::superci_in_time(&home, &["status"], &[("SUPERCI_PAUSE_MS", "1")], 60);
    assert!(!ok && said.contains("AWS"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A sign-in with Modal that Modal does not start, and one with Cloudflare whose last step Cloudflare refuses: each said.
#[test]
fn sign_ins_that_modal_does_not_start_or_cloudflare_does_not_finish_say_why() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    // (On Cloudflare's own port: its sign-in comes back to no other.)
    let port = superci_testkit::free_port().to_string();
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_OAUTH_PORT", port.as_str()), ("SUPERCI_PORT", port.as_str())]);
    // (Its key's cookie on that port is the usual one.)
    let key = link.split_once("/?k=").unwrap().1.to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();
    let ask = |method: &str, path: &str| {
        let url = format!("http://127.0.0.1:{port}{path}");
        let mut r = if method == "POST" { agent.post(&url).header("cookie", &format!("superci_local={key}")).header("sec-fetch-site", "same-origin").header("content-type", "application/x-www-form-urlencoded").send("next=").unwrap() }
            else { agent.get(&url).header("cookie", &format!("superci_local={key}")).header("sec-fetch-site", "same-origin").call().unwrap() };
        let to = r.headers().get("location").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        (r.status().as_u16(), to, r.body_mut().read_to_string().unwrap_or_default())
    };
    served.arm(superci_testkit::Fault::Outage(1));
    for (method, path) in [("GET", "/connect/modal"), ("POST", "/modal/signin")] {
        let (status, _, said) = ask(method, path);
        assert!(status >= 400, "{path}: {status} {}", common::words(&said));
    }
    served.faults().calm();
    let (_, to, page) = ask("GET", "/connect/cloudflare");
    let at = if to.is_empty() { page } else { to };
    let state = at.split("state=").nth(1).and_then(|r| r.split(['&', '"', '\'']).next()).expect("a state").to_string();
    served.aws.fail("dash.cloudflare.com/oauth2/token", 500, r#"{"error":"server_error"}"#, None);
    let (status, _, said) = ask("GET", &format!("/oauth/callback?code=a-code-from-cloudflare&state={state}"));
    assert!(status >= 400 && common::words(&said).contains("server_error"), "{status} {}", common::words(&said));
    let _ = std::fs::remove_dir_all(&home);
}

/// A server that answers every request with these bytes and closes: a site that answers as it should not.
fn answering_with(bytes: &'static [u8]) -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || for mut s in listener.incoming().flatten() {
        use std::io::{Read, Write};
        let mut buf = [0u8; 4096];
        let _ = s.read(&mut buf);
        let _ = s.write_all(bytes);
    });
    url
}

/// A workspace whose control plane is the served one kept as Cloudflare's, signed in to Cloudflare only (what it
/// writes goes to the Worker's secrets, which that control plane does not read).
fn cloudflare_only(served: &Served) -> std::path::PathBuf {
    let home = common::signed_in(served);
    as_cloudflare(&home, served);
    kept_as(&home, |k| { k.as_object_mut().unwrap().remove("aws"); k["cloudflare"] = cloudflare_signed_in(); });
    home
}

/// A change written to the Worker's secrets of a control plane that reads its settings elsewhere: never shown, so
/// said as not taken (its own network, its regions, Cloudflare's location and image); and its containers that cannot
/// be switched off say so, its settings for runs going nowhere.
#[test]
fn a_change_the_control_plane_does_not_show_is_said_as_not_taken() {
    let served = serve(|_| {});
    served.connect_github();
    let home = cloudflare_only(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    for fields in [
        &[("action", "account"), ("cloud", "aws"), ("networks", "us-east-1 subnet-0123456789abcdef0 sg-0123456789abcdef0")][..],
        &[("action", "pool"), ("cloud", "aws"), ("region_0", "eu-north-1")],
        &[("action", "pool"), ("cloud", "cloudflare"), ("location", "weur")],
        &[("action", "account"), ("cloud", "cloudflare"), ("image", "https://images.example.com/full")],
    ] {
        let (status, said) = sent(&link, "/routing", fields);
        assert!(status >= 400 && said.contains("did not show it within twenty seconds"), "{fields:?}: {status} {said}");
    }
    // GitLab connected, but not shown by the control plane: said as not taken, never as connected.
    let (status, said) = sent(&link, "/gitlab/connect", &[("url", "https://gitlab.com"), ("token", superci_testkit::gitlab::TOKEN)]);
    assert!(status >= 400 && said.contains("did not show it within twenty seconds") && !said.contains("GitLab connected"), "{status} {said}");
    // A queue's change not shown: standard's machine alone (the Worker's MACHINE); a queue made, while the control plane
    // does not say queues are kept; and the control plane's machine for a new default that the Worker does not take.
    let (status, said) = sent(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "machine"), ("cpu", "8")]);
    assert!(status >= 400 && said.contains("did not show it within twenty seconds"), "{status} {said}");
    served.answer_as("", &["queues_kept"]);
    let (status, said) = sent(&link, "/queue", &[("action", "create"), ("name", "big")]);
    assert!(status >= 400 && said.contains("did not show it within twenty seconds"), "{status} {said}");
    served.answer_as("", &[]);
    assert_eq!(sent(&link, "/queue", &[("action", "update"), ("name", "big"), ("part", "machine"), ("cpu", "2")]).0, 303);
    served.aws.fail("/secrets|\"MACHINE\"", 500, CF_FAILED, None);
    let (status, said) = sent(&link, "/queue", &[("action", "default"), ("name", "big")]);
    assert!(status >= 400 && !said.contains("did not show it"), "{status} {said}");
    // (One from before settings were written through it, the same of a setting of where jobs run.)
    served.answer_as("0.19.21", &["settings", "settings_version"]);
    let (status, said) = sent(&link, "/routing", &[("action", "max_cpu"), ("max_cpu", "16")]);
    assert!(status >= 400 && said.contains("did not show it within twenty seconds"), "{status} {said}");
    served.answer_as("", &[]);
    served.aws.fail("/secrets|\"CONTAINERS\"", 500, CF_FAILED, None);
    let (status, said) = sent(&link, "/runners/remove", &[("cloud", "cloudflare"), ("stop", "on")]);
    assert!(status >= 400 && said.contains("Internal server error"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Stopping SuperCI beside another CI and a control plane that serves nothing: the other CI goes on, and so does the
/// one that serves nothing (it may be that CI's to move to). Beside one alone that cannot be deleted: said.
#[test]
fn leaving_beside_another_ci_leaves_it_and_says_what_could_not_go() {
    for beside_a_ci in [true, false] {
        let served = serve(|_| {});
        served.connect_github();
        // (Another CI: GitHub's App connected, as its settings say.)
        served.aws.put("/superci/testplane0002/GITHUB_APP", &superci_testkit::GitHub::app().to_string());
        let aws = served.aws.clone();
        let ci = superci_testkit::serve_as("testplane0002", move |c| c.read_settings(&aws.settings("testplane0002")));
        let spare = superci_testkit::serve_as("testplane0003", |_| {});
        let home = common::signed_in(&served);
        let at = |url: &str, id: &str| serde_json::json!({ "Aws": { "account_id": "111111111111", "region": "us-east-1", "url": url, "plane_id": id, "label": "superci" } });
        let mut more = vec![at(&spare.url, "testplane0003")];
        if beside_a_ci { more.push(at(&ci.url, "testplane0002")) }
        beside(&home, serde_json::Value::Array(more));
        // (From its page, as kept: a command looks in the account first, where the test kit lists none of these.)
        let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
        let (_, said) = sent(&link, "/plane/leave?c=testplane0001", &[("confirm", "superci")]);
        if beside_a_ci { assert!(said.contains("That control plane is stopped") && said.contains("serves a code host of its own"), "{said}") }
        // (Neither could be deleted here: the test kit's AWS does not answer for their schedules.)
        else { assert!(said.contains("SuperCI is stopped") && said.matches("has no answer").count() == 2, "{said}") }
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// GitHub's App made again for the organization connected already, while the control plane's cloud will not keep
/// it; one made for another organization; and one whose control plane is gone when GitHub comes back.
#[test]
fn an_app_made_on_github_that_cannot_be_kept_says_so() {
    let served = serve(|_| {});
    served.connect_github();
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let made = || {
        let (status, _, form) = common::post(&link, "/github/start", &[("gh-where", "public"), ("host", ""), ("login", "acme")]);
        assert_eq!(status, 200, "{}", common::words(&form));
        let state = form.split("state=").nth(1).unwrap().split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_').next().unwrap().to_string();
        state
    };
    let back = |state: &str| { let (status, _, said) = common::get(&link, &format!("/github/callback?code=a1b2c3d4e5f6&state={state}")); (status, common::words(&said)) };
    served.aws.fail("AmazonSSM.PutParameter|GITHUB_APP", 500, &superci_testkit::json_error("InternalServerError", "An internal error occurred. Try again."), None);
    let (status, said) = back(&made());
    assert!(status >= 400 && said.contains("internal error"), "the first one's place: {status} {said}");
    // Another organization's, beside it.
    let app = superci_testkit::GitHub::app();
    served.github.answer_with("POST", "api.github.com/app-manifests/", 201, &[], &serde_json::json!({ "id": 3003, "slug": "superci-globex", "owner": { "login": "globex", "id": 9920, "type": "Organization" },
        "name": "SuperCI globex", "html_url": "https://github.com/apps/superci-globex", "events": ["workflow_job"], "webhook_secret": app["webhook_secret"], "pem": app["pem"] }).to_string());
    let (status, said) = back(&made());
    assert!(status >= 400 && said.contains("internal error"), "beside it: {status} {said}");
    served.aws.fail_none();
    // Signed out meanwhile: no control plane to keep it in.
    let state = made();
    assert_eq!(common::post(&link, "/signout", &[]).0, 303);
    let (status, said) = back(&state);
    assert!(status >= 400 && said.contains("no control plane yet"), "{status} {said}");
    // (Nor one to keep in what GitHub asks for that was put off.)
    let (status, said) = sent(&link, "/permissions/later", &[("installation", "42"), ("what", "organization_administration")]);
    assert!(status >= 400 && said.contains("no control plane yet"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// The workspace's picture, which GitHub does not give (no answer, or one cut short): left out, the page as it was.
#[test]
fn a_picture_github_does_not_give_is_left_out() {
    for pictures in ["http://127.0.0.1:9".to_string(), answering_with(b"HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 1000\r\nconnection: close\r\n\r\nshort")] {
        let served = serve(|_| {});
        served.connect_github();
        let home = common::signed_in(&served);
        let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PICTURES_AT", pictures.as_str())]);
        for _ in 0..3 { assert_eq!(common::part(&link, "/?p=overview&fragment=1").0, 200); std::thread::sleep(std::time::Duration::from_millis(300)) }
        let about: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(home.join("workspaces/default/workspace.json")).unwrap_or_default()).unwrap_or_default();
        assert!(about["picture"].as_str().is_none_or(str::is_empty), "{about}");
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// `superci dashboard` opens its page in the browser, and so does a task; asked for a port that is Cloudflare's own
/// and taken, it says so.
#[test]
fn the_dashboard_opens_in_the_browser_and_a_port_asked_for_and_taken_is_said() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    // A browser that notes what it is handed (SUPERCI_BROWSER: a debug build opens nothing else).
    let bin = common::temp("browser");
    let opened = bin.join("opened");
    for name in ["open", "xdg-open"] {
        std::fs::write(bin.join(name), format!("#!/bin/sh\necho \"$1\" >> {}\n", opened.display())).unwrap();
        std::fs::set_permissions(bin.join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    let port = superci_testkit::free_port().to_string();
    let mut c = common::command(&home).args(["dashboard", "--workspace=default"]).env("SUPERCI_PORT", &port).env("SUPERCI_BROWSER", bin.join("open")).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut out = std::io::BufReader::new(c.stdout.take().unwrap());
    let mut said = String::new();
    while !said.contains("It is opening in your browser") { let mut l = String::new(); if std::io::BufRead::read_line(&mut out, &mut l).unwrap_or(0) == 0 { break } said.push_str(&l) }
    std::thread::sleep(std::time::Duration::from_millis(500));
    let _ = c.kill();
    let _ = c.wait();
    assert!(said.contains("It is opening in your browser"), "{said}");
    // A task (connecting GitHub) opens its page too.
    let mut c = common::command(&home).args(["connections", "create", "github", "acme", "--workspace=default"]).env("SUPERCI_PORT", superci_testkit::free_port().to_string()).env("SUPERCI_BROWSER", bin.join("open")).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().unwrap();
    let mut out = std::io::BufReader::new(c.stdout.take().unwrap());
    let mut said = String::new();
    while !said.contains("Create the GitHub App") { let mut l = String::new(); if std::io::BufRead::read_line(&mut out, &mut l).unwrap_or(0) == 0 { break } said.push_str(&l) }
    std::thread::sleep(std::time::Duration::from_millis(500));
    let _ = c.kill();
    let _ = c.wait();
    assert!(said.contains("Create the GitHub App"), "{said}");
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port().to_string();
    let o = common::command(&home).args(["dashboard", "--no-browser", "--workspace=default"]).env("SUPERCI_PORT", &port).env("SUPERCI_OAUTH_PORT", &port).output().unwrap();
    assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains(&format!("port {port} is in use")), "{}", String::from_utf8_lossy(&o.stderr));
    let _ = std::fs::remove_dir_all(&home);
    let _ = std::fs::remove_dir_all(&bin);
}

/// A read key made while the control plane answers to anyone and not with its status: said as not answering.
#[test]
fn a_key_is_not_made_while_the_control_plane_does_not_give_its_status() {
    let served = serve(|_| {});
    let plane = superci_testkit::front(&served.url, |method, target, status, body| {
        if method == "GET" && target.starts_with("/status") { return (500, br#"{"error":"busy"}"#.to_vec()) }
        (status, body)
    });
    *served.aws.plane_url.lock().unwrap() = plane.clone();
    let home = common::signed_in(&served);
    common::kept_at(&home, &plane);
    let (ok, said) = common::superci_in_time(&home, &["keys", "create", "agent"], &[("SUPERCI_PAUSE_MS", "1")], 60);
    assert!(!ok && said.contains("The control plane did not answer"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Two control planes in one AWS account: the one in use with everything a move carries (a further organization's
/// App, a further GitLab and Gitea, a secret for runs, its own network, Cloudflare's image and location, a label and a name),
/// and one standing by from a move begun before, with what the one in use no longer has (an organization's App, a
/// GitLab, a Gitea, a secret). The new one at `front(new)`'s address, when one is given. A dashboard on the workspace.
struct Moving { served: Served, new: Served, home: std::path::PathBuf, _child: common::Dashboard, link: String }

impl Drop for Moving { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.home); } }

fn moving(front: Option<fn(&str, &str, u16, Vec<u8>) -> (u16, Vec<u8>)>) -> Moving { moving_with(front, |_, _| {}) }

/// The same, with `before` done to the control plane in use and the workspace before the dashboard starts.
fn moving_with(front: Option<fn(&str, &str, u16, Vec<u8>) -> (u16, Vec<u8>)>, before: impl Fn(&Served, &std::path::Path)) -> Moving {
    let served = serve(|_| {});
    served.connect_github();
    served.connect_gitlab();
    let mut app = superci_testkit::GitHub::app();
    let secret = |name: &str| (superci_core::secrets::setting(name, &Default::default()), serde_json::json!({ "name": name, "value": "x", "updated_ms": 1 }).to_string());
    let at = |id: &str, k: &str| format!("/superci/{id}/{k}");
    app["id"] = 2002.into();
    app["owner"] = "globex".into();
    let mut gitlab = superci_testkit::GitLab::connection();
    gitlab["id"] = "gnew01".into();
    let gitea = |id: &str| { let mut g = superci_testkit::gitea::Gitea::connection(); g["id"] = id.into(); g.to_string() };
    let (npm, npm_kept) = secret("NPM_TOKEN");
    for (k, v) in [("CONTAINERS", "off".to_string()), ("GITHUB_APP_2002", app.to_string()), ("GITLAB_gnew01", gitlab.to_string()), ("GITEA_gnew02", gitea("gnew02")), (npm.as_str(), npm_kept), ("LABELS", r#"["big","superci"]"#.into()), ("NAME", "Acme CI".into()),
        ("AWS_NETWORKS", r#"{"us-east-1":{"subnets":["subnet-0123456789abcdef0"],"security_groups":["sg-0123456789abcdef0"],"private":false}}"#.into()), ("CF_IMAGE", "https://images.example.com/full".into()), ("CF_LOCATION", "weur".into()),
        ("SANDBOX_KEY_E2B", superci_testkit::sandboxes::KEY.into())] {
        served.aws.put(&at(superci_testkit::PLANE, k), &v);
    }
    // The new one, standing by, with what the one in use no longer has.
    let mut stale = superci_testkit::GitHub::app();
    stale["id"] = 9.into();
    let mut old_gitlab = superci_testkit::GitLab::connection();
    old_gitlab["id"] = "gold".into();
    let (old, old_kept) = secret("OLD_TOKEN");
    for (k, v) in [("GITHUB_APP", superci_testkit::GitHub::app().to_string()), ("GITHUB_APP_9", stale.to_string()), ("GITLAB_gold", old_gitlab.to_string()), ("GITEA_gpast", gitea("gpast")), (old.as_str(), old_kept)] { served.aws.put(&at("testplane0002", k), &v) }
    let aws = served.aws.clone();
    let new = superci_testkit::serve_as("testplane0002", move |c| c.read_settings(&aws.settings("testplane0002")));
    new.store.0.lock().unwrap().insert("standby".into(), "1".into());
    for (k, v) in new.aws.settings("testplane0002") { served.aws.put(&at("testplane0002", &k), &v) }
    let url = match front { Some(f) => superci_testkit::front(&new.url, f), None => new.url.clone() };
    *new.aws.plane_url.lock().unwrap() = url.clone();
    // (The account lists both, as AWS answered for two.)
    served.aws.replaying(include_str!("../fixtures/aws/planes/delete.jsonl"), &[("http://new-plane.test", &url)]);
    let home = common::signed_in(&served);
    kept_as(&home, |k| {
        k["planes_more"] = serde_json::json!([{ "Aws": { "account_id": "111111111111", "region": "us-east-1", "url": url, "plane_id": "testplane0002", "label": "superci" } }]);
        k["key"]["planes"] = serde_json::json!(["testplane0001", "testplane0002"]);
    });
    before(&served, &home);
    let (child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_MOVE_PAUSE_MS", "1")]);
    Moving { served, new, home, _child: child, link }
}

impl Moving {
    /// The move started, and how it ended as its row says it (what it stopped with, or that it moved).
    fn moved(&self) -> String {
        let (status, to, said) = common::post(&self.link, "/plane/move?c=testplane0001", &[("plane", "testplane0002")]);
        assert!(status == 303 && to == "/?p=planes&inspect=deployments", "{status} {to} {}", common::words(&said));
        let mut page = String::new();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !(page.contains("Try again") || page.contains("Moved to")) {
            assert!(std::time::Instant::now() < end, "the move not over: {page}");
            std::thread::sleep(std::time::Duration::from_millis(100));
            page = common::words(&common::part(&self.link, "/?p=planes&inspect=deployments&fragment=1&c=testplane0001").1);
        }
        page
    }
}

/// A move whose every write to the new control plane's settings can fail: each stops it there, said, and the old one
/// stays in use (its own network, Cloudflare's image and location, its labels and name, each further App, GitLab, Gitea and
/// secret, and what the new one had from before that goes).
#[test]
fn a_move_stops_where_a_write_to_the_new_control_plane_fails_and_says_so() {
    for (action, setting) in [("PutParameter", "GITHUB_APP_2002"), ("DeleteParameter", "GITHUB_APP_9"), ("PutParameter", "GITLAB_gnew01"), ("DeleteParameter", "GITLAB_gold"),
        ("PutParameter", "GITEA_gnew02"), ("DeleteParameter", "GITEA_gpast"), ("PutParameter", "SECRET_NPM_TOKEN"), ("DeleteParameter", "SECRET_OLD_TOKEN"), ("PutParameter", "AWS_NETWORKS"), ("PutParameter", "CF_IMAGE"), ("PutParameter", "LABELS"),
        ("PutParameter", "NAME"), ("PutParameter", "CF_LOCATION"), ("PutParameter", "SANDBOX_KEY_E2B")] {
        let m = moving(None);
        m.served.aws.fail(&format!("AmazonSSM.{action}|/superci/testplane0002/{setting}"), 500, &superci_testkit::json_error("InternalServerError", "An internal error occurred. Try again."), None);
        let page = m.moved();
        assert!(page.contains("An internal error occurred") && page.contains("Try again"), "{setting}: {page}");
        assert!(m.new.store.under("standby").len() == 1, "{setting}: still standing by");
    }
}

/// A new control plane that refuses its part of a move outright, one that never takes its move token, and one that
/// takes GitHub over but for an organization whose App would not move: each said.
#[test]
fn a_move_says_a_new_control_plane_that_refuses_it_never_takes_it_or_could_not_move_an_app() {
    let refusing: fn(&str, &str, u16, Vec<u8>) -> (u16, Vec<u8>) = |method, target, status, body| if method == "POST" && target.starts_with("/move/import") { (400, br#"{"error":"no"}"#.to_vec()) } else { (status, body) };
    let page = moving(Some(refusing)).moved();
    assert!(page.contains("answered 400"), "{page}");
    let never: fn(&str, &str, u16, Vec<u8>) -> (u16, Vec<u8>) = |method, target, status, body| if method == "POST" && target.starts_with("/move/import") { (403, b"no move token, or one used already".to_vec()) } else { (status, body) };
    let page = moving(Some(never)).moved();
    assert!(page.contains("did not take its move token"), "{page}");
    let partly: fn(&str, &str, u16, Vec<u8>) -> (u16, Vec<u8>) = |method, target, status, body| {
        if method != "POST" || !target.starts_with("/move/claim") || status != 200 { return (status, body) }
        let mut v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        v["github_failed"] = serde_json::json!(["globex: Not Found"]);
        (200, v.to_string().into_bytes())
    };
    let page = moving(Some(partly)).moved();
    assert!(page.contains("GitHub would not point an App here (globex: Not Found)"), "{page}");
}

/// What a new control plane answers when another computer took out a field meanwhile.
const TAKEN_OUT: fn(&str, &str, u16, Vec<u8>) -> (u16, Vec<u8>) = |_, target, status, body| {
    if target.starts_with("/settings") { (409, br#"{"error":"changed meanwhile","conflicts":[{"path":["launchers","modal"],"now":null}]}"#.to_vec()) } else { (status, body) }
};

/// A move whose settings the new control plane refuses, as changed there meanwhile, stops and says so; one to a control
/// plane from before settings were written through it writes them into its cloud, and stops where that fails.
#[test]
fn a_move_stops_where_the_new_control_plane_does_not_take_its_settings() {
    let page = moving(Some(TAKEN_OUT)).moved();
    assert!(page.contains("Changed on another computer meanwhile") && page.contains("Modal's place is nothing now") && page.contains("Try again"), "{page}");
    let m = moving(None);
    m.new.answer_as("0.19.21", &["settings", "settings_version"]);
    m.served.aws.fail("AmazonSSM.PutParameter|/superci/testplane0002/ROUTING", 500, &superci_testkit::json_error("InternalServerError", "An internal error occurred. Try again."), None);
    let page = m.moved();
    assert!(page.contains("An internal error occurred") && page.contains("Try again"), "{page}");
}

/// A change meant as said (no page's, a provider taken out here) whose field another computer took out meanwhile: said,
/// nothing more done.
#[test]
fn a_provider_taken_out_while_another_computer_changed_it_says_so() {
    let m = moving_with(Some(TAKEN_OUT), |_, home| kept_as(home, |k| { k["modal"] = serde_json::json!({ "token_id": "ak-modal-for-tests", "token_secret": "as-modal-for-tests", "workspace": "acmeorg" }) }));
    let teammate = serde_json::json!({ "changes": [{ "op": "set", "path": ["routing", "order", "modal"], "value": { "cloud": "modal" } }] });
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let r = agent.post(&format!("{}/settings", m.new.url)).header("authorization", &format!("Bearer {}", m.new.key)).send(teammate.to_string()).unwrap();
    assert_eq!(r.status(), 200);
    let (status, _, said) = common::post(&m.link, "/runners/remove?c=testplane0002", &[("cloud", "modal")]);
    let said = common::words(&said);
    assert!(status >= 400 && said.contains("Changed on another computer meanwhile") && said.contains("Modal's place is nothing now"), "{status} {said}");
}

/// A control plane from before settings were written through it: a change of where jobs run goes into its cloud, its
/// launchers left alone, and a field the page showed that it no longer holds is refused there too.
#[test]
fn a_control_plane_from_before_keeps_a_change_in_its_cloud_and_refuses_what_changed_meanwhile() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    served.answer_as("0.19.21", &["settings", "settings_version"]);
    let kept = |name: &str| served.aws.settings(superci_testkit::PLANE).into_iter().find(|(k, _)| k == name).map(|(_, v)| v);
    let launchers = kept("LAUNCHERS");
    let (status, said) = sent(&link, "/routing", &[("action", "max_hours"), ("max_hours", "3"), ("seen", r#"{"max_cpu":4}"#), ("seen_plane", superci_testkit::PLANE)]);
    assert_eq!(status, 303, "{said}");
    assert!(kept("ROUTING").is_some_and(|r| r.contains(r#""max_minutes":180"#)), "{:?}", kept("ROUTING"));
    assert_eq!(kept("LAUNCHERS"), launchers);
    let (status, said) = sent(&link, "/routing", &[("action", "max_cpu"), ("max_cpu", "16"), ("seen", r#"{"max_cpu":4}"#), ("seen_plane", superci_testkit::PLANE)]);
    assert_eq!(status, 409, "{said}");
    assert!(said.contains("the largest machine is nothing now") && said.contains("Set it anyway"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A move that brings a launcher in Cloudflare while the sign-in reaches no account it can tell it is in (said before
/// anything moves), and one that brings a launcher in Modal to a new control plane that does not give its keys: each
/// said.
#[test]
fn a_move_bringing_a_launcher_says_where_it_cannot_go() {
    let launchers = |cloud: &'static str| move |served: &Served, home: &std::path::Path| {
        served.aws.put(&format!("/superci/{}/LAUNCHERS", superci_testkit::PLANE), &serde_json::json!([{ "cloud": cloud, "url": format!("https://superci-runners-testplane0001.{cloud}.example") }]).to_string());
        kept_as(home, |k| { k["cloudflare"] = cloudflare_signed_in(); k["modal"] = serde_json::json!({ "token_id": "ak-modal-for-tests", "token_secret": "as-modal-for-tests", "workspace": "acmeorg" }); });
    };
    let m = moving_with(None, launchers("cloudflare"));
    let (status, _, said) = common::post(&m.link, "/plane/move?c=testplane0001", &[("plane", "testplane0002")]);
    let said = common::words(&said);
    assert!(status == 409 && said.contains("Its Cloudflare runners' account is not one this sign-in reaches") && said.contains("Nothing has changed"), "{status} {said}");
    let touched = |id: &str| m.served.aws.settings(id).iter().any(|(k, _)| k == "MOVE_TOKEN");
    assert!(!touched(superci_testkit::PLANE) && !touched("testplane0002"), "nothing moved");
    drop(m);
    let keyless: fn(&str, &str, u16, Vec<u8>) -> (u16, Vec<u8>) = |_, target, status, body| if target.starts_with("/.well-known/jwks.json") { (500, b"{}".to_vec()) } else { (status, body) };
    let page = moving_with(Some(keyless), launchers("modal")).moved();
    assert!(page.contains("500"), "{page}");
    // Two accounts reached, neither's workers.dev the launcher's: neither taken in its place.
    let m = moving_with(None, |served: &Served, home: &std::path::Path| {
        let cf_ok = |result: &str| format!(r#"{{"result":{result},"success":true,"errors":[],"messages":[]}}"#);
        served.aws.put(&format!("/superci/{}/LAUNCHERS", superci_testkit::PLANE), r#"[{"cloud":"cloudflare","url":"https://superci-runners-testplane0001.acme.workers.dev"}]"#);
        kept_as(home, |k| k["cloudflare"] = cloudflare_signed_in());
        served.aws.fail("/client/v4/accounts?", 200, &cf_ok(r#"[{"id":"1111111111111111111111111111111a","name":"Initech"},{"id":"2222222222222222222222222222222b","name":"Globex"}]"#), None);
        served.aws.fail("/workers/subdomain", 200, &cf_ok(r#"{"subdomain":"globex"}"#), None);
        // (No control plane among their Workers.)
        served.aws.fail("/workers/scripts", 200, &cf_ok("[]"), None);
    });
    let asked = |path: &str| m.served.aws.asked.lock().unwrap().iter().filter(|a| a["url"].as_str().is_some_and(|u| u.contains(path))).count();
    until("its accounts listed", || { common::part(&m.link, "/?p=planes&fragment=1&c=testplane0001"); asked("/client/v4/accounts?") > 0 });
    // (The accounts are taken in a moment after Cloudflare lists them: asked again until they are.)
    let mut last = (0, String::new());
    until("each account's workers.dev asked", || {
        let before = asked("/workers/subdomain");
        let (status, _, said) = common::post(&m.link, "/plane/move?c=testplane0001", &[("plane", "testplane0002")]);
        last = (status, common::words(&said));
        asked("/workers/subdomain") - before == 2
    });
    assert!(last.0 == 409 && last.1.contains("Its Cloudflare runners' account is not one this sign-in reaches"), "{last:?}");
    assert!(!m.served.aws.settings(superci_testkit::PLANE).iter().any(|(k, _)| k == "MOVE_TOKEN"), "nothing moved");
}

/// A workspace whose control plane is the served one, its key not kept (the dashboard hands it a new one), and an
/// expired key of another device's in its settings: taken out once the new one is handed. In AWS, and in Cloudflare
/// (the served one kept as Cloudflare's).
#[test]
fn a_device_key_that_has_expired_is_taken_out_once_a_new_one_is_handed() {
    let served = serve(|_| {});
    served.aws.put(&format!("/superci/{}/DEVICE_KEY_1000_OLD", superci_testkit::PLANE), "x");
    let home = common::signed_in(&served);
    kept_as(&home, |k| { k.as_object_mut().unwrap().remove("key"); });
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    until("the expired key taken out", || { common::part(&link, "/?p=overview&fragment=1"); !served.aws.settings(superci_testkit::PLANE).iter().any(|(k, _)| k == "DEVICE_KEY_1000_OLD") });
    let _ = std::fs::remove_dir_all(&home);
    let served = serve(|_| {});
    let home = cloudflare_only(&served);
    kept_as(&home, |k| { k.as_object_mut().unwrap().remove("key"); });
    served.aws.fail("/workers/scripts/superci/secrets", 200, r#"{"success":true,"errors":[],"messages":[],"result":[{"name":"DEVICE_KEY_1000_OLD","type":"secret_text"}]}"#, None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let gone = || served.aws.asked.lock().unwrap().iter().any(|a| a["method"] == "DELETE" && a["url"].as_str().is_some_and(|u| u.ends_with("/secrets/DEVICE_KEY_1000_OLD")));
    until("the expired key taken out", || { common::part(&link, "/?p=overview&fragment=1"); gone() });
    let _ = std::fs::remove_dir_all(&home);
}

/// Signing out of a workspace whose control plane is in Cloudflare: its key taken out there. A device key taken out of
/// one in Modal: through Modal, which says what it says.
#[test]
fn a_key_is_taken_out_of_a_control_plane_in_cloudflare_or_modal_with_its_sign_in() {
    let served = serve(|_| {});
    let home = cloudflare_only(&served);
    let (ok, said) = common::superci_in_time(&home, &["logout"], &[("SUPERCI_PAUSE_MS", "1")], 60);
    assert!(ok && said.contains("no longer takes this machine's key"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let url = served.url.clone();
    kept_as(&home, |k| {
        k["plane"] = serde_json::json!({ "Modal": { "workspace": "acmeorg", "url": url, "plane_id": superci_testkit::PLANE, "label": "superci" } });
        k["modal"] = serde_json::json!({ "token_id": "ak-modal-for-tests", "token_secret": "as-modal-for-tests", "workspace": "acmeorg" });
    });
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/keys/remove", &[("name", "DEVICE_KEY_4102444800_OTHER")]);
    assert!(status == 303 || said.contains("That key was not taken out"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A control plane in Cloudflare from before the new names, its launchers said as agents: its update (with a Modal
/// launcher, once approved) writes them as LAUNCHERS first, and stops there when Cloudflare will not keep that: nothing
/// is deployed.
#[test]
fn an_update_that_cannot_move_a_control_planes_old_names_stops_before_deploying() {
    let served = serve(|_| {});
    let plane = superci_testkit::front(&served.url, |_, target, status, body| {
        let mut v: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
        if target.starts_with("/health") { v["version"] = "0.19.12".into() }
        else if target.starts_with("/status") { v["agents"] = serde_json::json!([{ "cloud": "modal", "url": "https://acme--superci-runners.modal.run" }]) }
        else { return (status, body) }
        (status, v.to_string().into_bytes())
    });
    *served.aws.plane_url.lock().unwrap() = plane.clone();
    let home = cloudflare_only(&served);
    kept_as(&home, |k| k["plane"]["Cloudflare"]["url"] = plane.clone().into());
    served.aws.fail("/secrets|LAUNCHERS", 500, CF_FAILED, None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    // (Its jobs on Modal get more cores from 0.26.0: asked first, in the dashboard and in a terminal; nothing written.)
    let (status, said) = sent(&link, "/plane/update", &[("plane", superci_testkit::PLANE)]);
    assert!(status == 409 && said.contains("Approve Modal") && said.contains("superci/cpu=1/ram=8") && said.contains("Approve and update"), "{status} {said}");
    assert!(said.contains("superci planes update --confirm"), "{said}");
    assert!(!served.aws.asked.lock().unwrap().iter().any(|a| a["method"] == "PUT" && a["asked"].as_str().is_some_and(|s| s.contains("LAUNCHERS"))), "nothing written");
    // Approved: updated.
    let (status, said) = sent(&link, "/plane/update", &[("plane", superci_testkit::PLANE), ("approve", "modal-cores")]);
    assert!(status == 303, "{status} {said}");
    // (Its launchers written first, refused: nothing deployed after.)
    until("its launchers refused", || served.aws.asked.lock().unwrap().iter().any(|a| a["method"] == "PUT" && a["status"] == 500 && a["asked"].as_str().is_some_and(|s| s.contains("LAUNCHERS"))));
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(!served.aws.asked.lock().unwrap().iter().any(|a| a["url"].as_str().is_some_and(|u| u.ends_with("/workers/scripts/superci"))), "nothing deployed");
    let _ = std::fs::remove_dir_all(&home);
}

/// An Update sent from a page loaded before a newer SuperCI updated the control plane: refused, saying to update
/// SuperCI, nothing deployed.
#[test]
fn an_update_to_a_control_plane_newer_than_this_superci_is_refused() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    served.answer_as("99.0.0", &[]);
    let (status, said) = sent(&link, "/plane/update", &[("plane", superci_testkit::PLANE)]);
    assert!(status == 409 && said.contains("The control plane is newer than this SuperCI") && said.contains("Update SuperCI first"), "{status} {said}");
    assert!(!served.aws.asked.lock().unwrap().iter().any(|a| a["method"] == "PUT" && a["url"].as_str().is_some_and(|u| u.contains("/functions/"))), "nothing deployed");
    let _ = std::fs::remove_dir_all(&home);
}

/// A control plane in Cloudflare whose machines start in the AWS account signed in to: its update gives its role
/// there what this version asks for, which needs AWS's sign-in, not renewed now: said, nothing deployed.
#[test]
fn an_update_that_gives_an_aws_role_needs_aws_s_sign_in() {
    let creds = superci_core::aws::Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: Some("tok".into()), expires_at_ms: u64::MAX };
    let served = serve(move |c| (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(creds.clone())));
    let home = common::signed_in(&served);
    as_cloudflare(&home, &served);
    kept_as(&home, |k| k["cloudflare"] = cloudflare_signed_in());
    aws_renewal_fails(&served, &home);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/plane/update", &[("plane", superci_testkit::PLANE)]);
    assert!(status >= 400 && said.contains("AWS"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// What an AWS role lacks, asked of a control plane that does not answer (read with what is kept of its regions) and
/// of one whose machines are in no AWS account: each said.
#[test]
fn what_an_aws_role_lacks_is_read_of_control_planes_that_do_not_answer_or_have_none() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    beside(&home, serde_json::json!([{ "Aws": { "account_id": "111111111111", "region": "us-east-1", "url": "http://127.0.0.1:9", "plane_id": "otherplane01", "label": "superci" } },
        { "Modal": { "workspace": "acmeorg", "url": "http://127.0.0.1:9", "plane_id": "mdplane00009", "label": "superci" } }]));
    let (_, said) = common::superci_in_time(&home, &["planes", "allow", "otherplane01", "--dry-run"], &[("SUPERCI_PAUSE_MS", "1")], 60);
    assert!(said.contains("otherplane01"), "{said}");
    let (ok, said) = common::superci_in_time(&home, &["planes", "allow", "mdplane00009", "--dry-run"], &[("SUPERCI_PAUSE_MS", "1")], 60);
    assert!(!ok && said.contains("Its machines do not run in an AWS account"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A control plane in Cloudflare deleted from beside the one in use, its machines in the AWS account signed in to:
/// once deleted in Cloudflare, its part in AWS needs AWS's sign-in, not renewed now: said.
#[test]
fn a_control_plane_deleted_with_a_part_in_aws_needs_aws_s_sign_in_for_that_part() {
    let served = serve(|_| {});
    let creds = superci_core::aws::Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: Some("tok".into()), expires_at_ms: u64::MAX };
    let other = superci_testkit::serve_as("testplane0002", move |c| (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(creds.clone())));
    let home = common::signed_in(&served);
    let url = other.url.clone();
    kept_as(&home, |k| {
        k["planes_more"] = serde_json::json!([{ "Cloudflare": { "account_id": "1111111111111111111111111111111a", "account_name": "Acme", "script": "superci-other", "url": url, "plane_id": "testplane0002", "label": "superci" } }]);
        k["key"]["planes"] = serde_json::json!(["testplane0001", "testplane0002"]);
        k["cloudflare"] = cloudflare_signed_in();
    });
    aws_renewal_fails(&served, &home);
    served.aws.fail("/containers/applications", 200, r#"{"success":true,"errors":[],"messages":[],"result":[]}"#, None);
    served.aws.fail("/workers/scripts/superci-other", 200, r#"{"success":true,"errors":[],"messages":[],"result":null}"#, None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/plane/delete", &[("plane", "testplane0002")]);
    assert!(status >= 400 && said.contains("AWS"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Modal's runners for a control plane that does not give its keys: said, nothing deployed.
#[test]
fn modal_runners_are_not_added_to_a_control_plane_that_does_not_give_its_keys() {
    let served = serve(|_| {});
    let plane = superci_testkit::front(&served.url, |_, target, status, body| if target.starts_with("/.well-known/jwks.json") { (500, b"{}".to_vec()) } else { (status, body) });
    *served.aws.plane_url.lock().unwrap() = plane.clone();
    let home = common::signed_in(&served);
    common::kept_at(&home, &plane);
    kept_as(&home, |k| k["modal"] = serde_json::json!({ "token_id": "ak-modal-for-tests", "token_secret": "as-modal-for-tests", "workspace": "acmeorg" }));
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/runners/modal", &[]);
    assert!(status >= 400 && said.contains("500"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// An AWS control plane updated while AWS will not make its machines' network: said where it stopped.
#[test]
fn an_update_that_cannot_make_the_machines_network_says_so() {
    let creds = superci_core::aws::Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: Some("tok".into()), expires_at_ms: u64::MAX };
    let served = serve(move |c| (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(creds.clone())));
    let home = common::signed_in(&served);
    served.aws.replaying(include_str!("../fixtures/aws/planes/update.jsonl"), &[("testplane0002", superci_testkit::PLANE), ("http://new-plane.test", &served.url)]);
    // (Once its new code is up: what makes the network fails from then on.)
    let aws = served.aws.clone();
    served.aws.during(&format!("functions/superci-plane-{}/code", superci_testkit::PLANE), move || aws.fail("DescribeVpcs", 500, &superci_testkit::ec2_error("InternalError", "An internal error has occurred"), None));
    let (ok, said) = common::superci_in_time(&home, &["planes", "update"], &[("SUPERCI_PAUSE_MS", "1")], 120);
    assert!(!ok && said.contains("internal error"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Credentials the served control plane's own AWS role gives it: its machines start in the account.
fn own_role() -> superci_core::aws::Credentials { superci_core::aws::Credentials { access_key_id: "ASIAX".into(), secret_access_key: "secret".into(), session_token: Some("tok".into()), expires_at_ms: u64::MAX } }

/// AWS's budget for the account, asked for from Limits: made with the sign-in of whoever asks (here AWS's Budgets
/// not answering as asked: said).
#[test]
fn an_aws_budget_is_made_with_the_sign_in_of_whoever_asks() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/routing", &[("action", "account_usd"), ("account", "aws"), ("usd", "100"), ("budget", "emails")]);
    assert!(status == 303 || said.contains("AWS did not take the budget"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// The account's own copy of the image jobs run on, while the list of builds its maker publishes cannot be read: what
/// the account allows is still said.
#[test]
fn an_accounts_copy_is_looked_at_while_the_build_to_copy_cannot_be_read() {
    let served = serve(|_| {});
    let home = common::aws_only(&served.aws);
    served.aws.replaying(include_str!("../fixtures/aws/images/01-create.jsonl"), &[("ca-central-1", "us-east-1")]);
    served.aws.replaying(include_str!("../fixtures/aws/images/05-update-newest.jsonl"), &[("20261006080844", "20250101000000"), ("ca-central-1", "us-east-1")]);
    served.github.answer_with("GET", "runner-images-for-aws/releases", 500, &[], r#"{"message":"Server Error"}"#);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    // (A new one is what is wanted, not the CI found in the account: Providers is its own page then.)
    let _ = common::part(&link, "/?p=overview&new=1&fragment=1");
    until("the account looked at", || common::words(&common::part(&link, "/?p=providers&fragment=1").1).contains("AWS account"));
    let _ = std::fs::remove_dir_all(&home);
}

/// A kind of image other than the one jobs run on unless they ask, copied in from the dashboard, into a region that
/// holds a copy of another kind on its way and copies AWS failed to make: none of them is that kind's copy, nor the
/// image jobs run on on its way. A kind there is none of is refused.
#[test]
fn an_image_of_a_kind_named_is_copied_in_beside_copies_of_other_kinds() {
    let served = serve(|_| {});
    let home = common::aws_only(&served.aws);
    served.aws.replaying(include_str!("../fixtures/aws/images/01-create.jsonl"), &[]);
    let image = |id: &str, name: &str, state: &str| format!("<item><imageId>{id}</imageId><imageState>{state}</imageState><name>runs-on-v2.2-{name}-20261006080844</name></item>");
    let listed = |more: &str| format!("<DescribeImagesResponse xmlns=\"http://ec2.amazonaws.com/doc/2016-11-15/\"><imagesSet>{}{}{}{more}</imagesSet></DescribeImagesResponse>",
        image("ami-0c000000000000001", "ubuntu26-full-arm64", "failed"), image("ami-0c000000000000002", "ubuntu24-full-x64", "pending"), image("ami-0c000000000000003", "ubuntu26-full-x64", "failed"));
    served.aws.fail("DescribeImages|tag%3Asuperci|ec2.ca-central-1.", 200, &listed(""), None);
    // (Once asked for, the copy is listed, as EC2 lists it.)
    let (aws, with_copy) = (served.aws.clone(), listed(&image("ami-0b06a7f20e2ef116d", "ubuntu26-full-arm64", "pending")));
    served.aws.during("CopyImage", move || { aws.fail_none(); aws.fail("DescribeImages|tag%3Asuperci|ec2.ca-central-1.", 200, &with_copy, None) });
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    // (A new one is what is wanted, not the CI found in the account: Providers is its own page then.)
    let _ = common::part(&link, "/?p=overview&new=1&fragment=1");
    until("the account looked at", || common::words(&common::part(&link, "/?p=providers&fragment=1").1).contains("AWS account"));
    assert!(!common::words(&common::part(&link, "/?p=providers&fragment=1").1).contains("It is being copied in"), "a copy of another kind is not the image jobs run on");
    let (status, said) = sent(&link, "/aws/image", &[("region", "ca-central-1"), ("kind", "ubuntu12")]);
    assert!(status == 400 && said.contains("Choose a kind of image from the list"), "{status} {said}");
    let (status, said) = sent(&link, "/aws/image", &[("region", "ca-central-1"), ("kind", "ubuntu26-full-arm64")]);
    assert!(status < 400, "{status} {said}");
    let copied: Vec<String> = served.aws.asked.lock().unwrap().iter().filter_map(|a| a["asked"].as_str().filter(|s| s.starts_with("Action=CopyImage")).map(str::to_string)).collect();
    assert!(copied.len() == 1 && copied[0].contains("&Name=runs-on-v2.2-ubuntu26-full-arm64-20261006080844&") && copied[0].contains("&TagSpecification.2.ResourceType=snapshot&"), "{copied:?}");
    // Asked for again: the one on its way is that copy, and nothing more is copied.
    let (status, _) = sent(&link, "/aws/image", &[("region", "ca-central-1"), ("kind", "ubuntu26-full-arm64")]);
    assert!(status < 400 && served.aws.asked.lock().unwrap().iter().filter(|a| a["asked"].as_str().is_some_and(|s| s.starts_with("Action=CopyImage"))).count() == 1);
    let _ = std::fs::remove_dir_all(&home);
}

/// The image copied into a region, AWS refusing the copy: what AWS said, with the region it was asked for in; the
/// maker's list of images not read: said.
#[test]
fn an_image_copy_aws_refuses_is_said_with_its_region() {
    let served = serve(|_| {});
    let home = common::aws_only(&served.aws);
    served.aws.replaying(include_str!("../fixtures/aws/images/01-create.jsonl"), &[]);
    served.aws.fail("CopyImage", 400, &superci_testkit::ec2_error("InvalidAMIID.NotFound", "The image id '[ami-0123456789abcdef0]' does not exist"), None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/aws/image", &[("region", "ca-central-1")]);
    assert!(status >= 400 && said.contains("ca-central-1") && said.contains("does not exist"), "{status} {said}");
    // The maker's list of images not read: nothing to copy from, said.
    served.github.fail("GET", "runner-images-for-aws/releases", 503, "unavailable");
    let (status, said) = sent(&link, "/aws/image", &[("region", "ca-central-1")]);
    assert!(status >= 400 && said.contains("list of runner images could not be read"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A name checked against the other CIs in the account: a control plane there that is not a Lambda function (one
/// elsewhere, whose machines start there) has no name to clash with.
#[test]
fn a_name_is_checked_only_against_the_accounts_own_control_planes() {
    let served = serve(|_| {});
    let role = |name: &str, description: &str| format!("<member><Path>/</Path><RoleName>{name}</RoleName><RoleId>AROAEXAMPLE000000001</RoleId><Arn>arn:aws:iam::111111111111:role/{name}</Arn><CreateDate>2026-10-18T10:00:00Z</CreateDate><Description>{description}</Description><MaxSessionDuration>3600</MaxSessionDuration></member>");
    let roles = [role(&format!("superci-plane-{}", superci_testkit::PLANE), &format!("Runs the SuperCI control plane {} (Lambda, us-east-1, runs-on superci).", served.url)),
        role("superci-plane-cfplane00001", "Lets the SuperCI control plane https://superci.acme.workers.dev start machines in this account.")].concat();
    served.aws.fail("ListRoles", 200, &format!("<ListRolesResponse xmlns=\"https://iam.amazonaws.com/doc/2010-05-08/\"><ListRolesResult><IsTruncated>false</IsTruncated><Roles>{roles}</Roles></ListRolesResult><ResponseMetadata><RequestId>00000000-0000-4000-8000-000000000001</RequestId></ResponseMetadata></ListRolesResponse>"), None);
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/name", &[("name", "Acme CI")]);
    assert!(status == 303, "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Cloudflare's runners for a control plane in AWS go into the account named when the sign-in reaches it; and an
/// update of that control plane whose Cloudflare launcher Cloudflare will not take says so.
#[test]
fn cloudflare_runners_go_into_the_account_named_and_an_update_says_a_launcher_cloudflare_did_not_take() {
    let served = serve(move |c| (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(own_role())));
    served.aws.put(&format!("/superci/{}/LAUNCHERS", superci_testkit::PLANE), r#"[{"cloud":"cloudflare","url":"https://superci-runners-testplane0001.acme.workers.dev"}]"#);
    served.aws.put(&format!("/superci/{}/CONTAINERS", superci_testkit::PLANE), "off");
    let home = common::signed_in(&served);
    kept_as(&home, |k| k["cloudflare"] = cloudflare_signed_in());
    served.aws.replaying(include_str!("../fixtures/aws/planes/update.jsonl"), &[("testplane0002", superci_testkit::PLANE), ("http://new-plane.test", &served.url)]);
    served.aws.fail("/client/v4/accounts?per_page", 200, r#"{"success":true,"errors":[],"messages":[],"result":[{"id":"1111111111111111111111111111111a","name":"Acme"},{"id":"2222222222222222222222222222222b","name":"Globex"}]}"#, None);
    served.aws.fail("/workers/subdomain", 200, r#"{"success":true,"errors":[],"messages":[],"result":{"subdomain":"acme"}}"#, None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    // (The accounts the sign-in reaches, read as one is set up in an account it does not.)
    let (status, said) = sent(&link, "/plane/cloudflare", &[("account", "3333333333333333333333333333333c")]);
    assert!(status >= 400 && said.contains("the sign-in cannot reach that account"), "{status} {said}");
    let (status, said) = sent(&link, "/runners/cloudflare", &[("account", "1111111111111111111111111111111a")]);
    assert!(status >= 400, "deployed nowhere here: {status} {said}");
    let (status, said) = sent(&link, "/plane/update", &[("plane", superci_testkit::PLANE)]);
    assert!(status == 303, "{status} {said}");
    // (Its launcher tried a second time: by the update, after the runners added above.)
    let tried = || served.aws.asked.lock().unwrap().iter().filter(|a| a["url"].as_str().is_some_and(|u| u.ends_with("/workers/scripts/superci-runners-testplane0001/settings"))).count() >= 2;
    until("its launcher tried", tried);
    // (Its update ends saying so, a moment after.)
    std::thread::sleep(std::time::Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(&home);
}

/// AWS's runners for a control plane in Cloudflare: the role made, the control plane handed what it assumes it with,
/// and its answer awaited (connected; not yet able to use it, said; or settings Cloudflare would not keep, said).
/// A control plane in Cloudflare with two AWS accounts signed in to: which one its AWS runners go into is asked,
/// nothing made; named, they are connected there with that account's sign-in. (The command's own asking:
/// `cloudflare_api::cloudflare_then_modal`.)
#[test]
fn aws_runners_for_a_control_plane_in_cloudflare_go_into_the_account_named_and_with_two_are_asked_for() {
    let served = serve(|_| {});
    let plane = superci_testkit::front(&served.url, |method, target, status, body| if method == "POST" && target.starts_with("/aws/callback") { (200, br#"{"connected":true}"#.to_vec()) } else { (status, body) });
    *served.aws.plane_url.lock().unwrap() = plane.clone();
    let home = common::signed_in(&served);
    as_cloudflare(&home, &served);
    kept_as(&home, |k| {
        k["plane"]["Cloudflare"]["url"] = plane.clone().into();
        k["cloudflare"] = cloudflare_signed_in();
        let mut other = k["aws"].clone();
        other["account_id"] = "222222222222".into();
        other["creds"]["access_key_id"] = "ASIATWO".into();
        k["aws_more"] = serde_json::json!([other]);
    });
    served.aws.second_account("aws:ASIATWO", "222222222222");
    // (Its role and network, as AWS answered them for a control plane in Cloudflare.)
    for region in ["us-east-1", "us-east-2", "us-west-2"] { served.aws.replaying(include_str!("../fixtures/runners/08-move.jsonl"), &[("http://new-plane.test", &plane), ("us-east-1", region)]) }
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/aws/connect", &[("region", "us-east-1")]);
    assert!(status == 409 && said.contains("Which AWS account?") && said.contains("111111111111, 222222222222") && said.contains("--account=ID --region=us-east-1"), "{status} {said}");
    // (What connecting makes: its role and what it may do; looking for control planes reads IAM too, and is no change.)
    let iam = || served.aws.callers.lock().unwrap().iter().filter(|c| c["what"].as_str().is_some_and(|w| w.contains("iam.amazonaws.com") && (w.contains("Action=CreateRole") || w.contains("Action=PutRolePolicy")))).count();
    assert_eq!(iam(), 0, "nothing made in AWS");
    // Named: its own AWS runners there (the first, so not a further account), with its sign-in.
    // (In the regions said; what is no region is none.)
    let (status, said) = sent(&link, "/aws/connect", &[("region", "us-east-1"), ("account", "222222222222"), ("regions", "us-east-1,us-west-2,nowhere")]);
    assert!(status == 303, "{status} {said}");
    assert!(iam() > 0);
    // (Each change made there with its own sign-in: none with the first account's.)
    let made: Vec<String> = served.aws.callers.lock().unwrap().iter().filter(|c| c["what"].as_str().is_some_and(|w| w.contains("iam.amazonaws.com") && (w.contains("Action=CreateRole") || w.contains("Action=PutRolePolicy") || w.contains("Action=UpdateAssumeRolePolicy")))).map(|c| c["who"].as_str().unwrap_or_default().to_string()).collect();
    assert!(made.iter().all(|w| w == "aws:ASIATWO"), "{made:?}");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn aws_runners_for_a_control_plane_in_cloudflare_connect_or_say_what_stopped_them() {
    for (callback, refused) in [(Some(r#"{"connected":true}"#), None), (Some(r#"{"connected":false,"error":"AccessDenied: not yet"}"#), None), (None, Some("AWS_CONNECT")), (None, Some("AWS_REGIONS"))] {
        let served = serve(|_| {});
        let plane = match callback {
            Some(said) => { let said = said.to_string(); superci_testkit::front(&served.url, move |method, target, status, body| if method == "POST" && target.starts_with("/aws/callback") { (200, said.clone().into_bytes()) } else { (status, body) }) }
            None => served.url.clone(),
        };
        *served.aws.plane_url.lock().unwrap() = plane.clone();
        let home = common::signed_in(&served);
        as_cloudflare(&home, &served);
        kept_as(&home, |k| { k["plane"]["Cloudflare"]["url"] = plane.clone().into(); k["cloudflare"] = cloudflare_signed_in(); });
        // (Its role and network, as AWS answered them for a control plane in Cloudflare.)
        for region in ["us-east-1", "us-east-2", "us-west-2"] { served.aws.replaying(include_str!("../fixtures/runners/08-move.jsonl"), &[("http://new-plane.test", &plane), ("us-east-1", region)]) }
        if let Some(name) = refused { served.aws.fail(&format!("/secrets|{name}"), 500, CF_FAILED, None) }
        let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
        let (status, said) = sent(&link, "/aws/connect", &[("region", "us-east-1")]);
        let want = match (callback, refused) { (Some(c), _) if c.contains("true") => "", (Some(_), _) => "the control plane could not use it yet", _ => "Internal server error" };
        assert!(if want.is_empty() { status == 303 } else { status >= 400 && said.contains(want) }, "{callback:?} {refused:?}: {status} {said}");
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// A control plane in Cloudflare whose machines start in the AWS account signed in to: its update gives its role
/// there what this version asks for, and says so to the control plane.
#[test]
fn an_update_of_a_control_plane_in_cloudflare_gives_its_aws_role_what_it_asks_for() {
    let served = serve(|_| {});
    let cf = superci_testkit::serve_as("cfplane00003", move |c| {
        (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(own_role()));
        // (And a further Cloudflare runner, in an account this sign-in does not reach: left as it is, and said.)
        c.launchers = vec![superci_core::plane::Launcher { cloud: "cf-two".into(), url: "https://superci-runners-cfplane00003.two.workers.dev".into() }];
        c.records = serde_json::from_value(serde_json::json!({ "accounts": [{ "name": "cf-two", "provider": "cloudflare", "cloud_id": "2222222222222222222222222222222b" }], "runners": [{ "name": "cf-two", "account": "cf-two" }] })).unwrap();
    });
    let home = common::signed_in(&served);
    let url = cf.url.clone();
    kept_as(&home, |k| {
        k["plane"] = serde_json::json!({ "Cloudflare": { "account_id": "1111111111111111111111111111111a", "account_name": "Acme", "script": "superci", "url": url, "plane_id": "cfplane00003", "label": "superci" } });
        k["key"]["planes"] = serde_json::json!(["cfplane00003"]);
        k["cloudflare"] = cloudflare_signed_in();
    });
    // (Its role, as AWS answered for a control plane in Cloudflare.)
    served.aws.replaying(include_str!("../fixtures/runners/08-move.jsonl"), &[("http://new-plane.test", &cf.url)]);
    // The move also recorded Cloudflare settings for cfplane00004. Give this plane's recording precedence.
    served.aws.replaying(include_str!("../fixtures/update/05-update-cf.jsonl"), &[("http://new-plane.test", &cf.url)]);
    cf.store.0.lock().unwrap().insert("denied:aws:ec2:RunInstances".into(), r#"{"at":1}"#.into());
    // (Its address as Cloudflare gives it after the deploy, served here.)
    served.aws.workers.lock().unwrap().insert("superci.acme.workers.dev".into(), cf.url.clone());
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/plane/update", &[("plane", "cfplane00003")]);
    assert!(status == 303, "{status} {said}");
    let given = || served.aws.asked.lock().unwrap().iter().any(|a| a["status"] == 200 && a["asked"].as_str().is_some_and(|s| s.contains("PutRolePolicy")));
    until("its role given what it asks for", given);
    // (Then the control plane is told its role has it: what it noted AWS refusing goes.)
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !cf.store.under("denied:aws:").is_empty() {
        let last: Vec<String> = served.aws.asked.lock().unwrap().iter().rev().take(6).map(|a| format!("{} {} {}", a["status"], a["url"], a["asked"].as_str().unwrap_or_default().chars().take(80).collect::<String>())).collect();
        assert!(std::time::Instant::now() < end, "never told: {last:#?}");
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// Cloudflare's own containers for a control plane in Cloudflare that had a launcher there from before: the launcher's
/// place given up, which Cloudflare will not keep: said.
#[test]
fn containers_that_replace_a_launcher_from_before_say_when_cloudflare_will_not_keep_that() {
    let served = serve(|_| {});
    let aws = served.aws.clone();
    let cf = superci_testkit::serve_as("cfplane00002", move |c| {
        let settings = aws.worker_settings("superci");
        c.read_settings(&settings);
        c.containers = settings.iter().any(|(k, v)| k == "CONTAINERS" && v == "on");
    });
    served.aws.workers.lock().unwrap().insert("superci.acme.workers.dev".into(), cf.url.clone());
    served.aws.worker_secrets.lock().unwrap().entry("superci".into()).or_default().insert("LAUNCHERS".into(), r#"[{"cloud":"cloudflare","url":"https://superci-runners-cfplane00002.acme.workers.dev"}]"#.into());
    let home = common::signed_in(&served);
    kept_as(&home, |k| {
        k["plane"] = serde_json::json!({ "Cloudflare": { "account_id": "1111111111111111111111111111111a", "account_name": "Acme", "script": "superci", "url": "https://superci.acme.workers.dev", "plane_id": "cfplane00002", "label": "superci" } });
        k.as_object_mut().unwrap().remove("key");
        k["cloudflare"] = cloudflare_signed_in();
    });
    served.aws.replaying(include_str!("../fixtures/move/03-cf-containers.jsonl"), &[]);
    // (One from before settings were written through it: its launchers' setting refused by Cloudflare; the deploy's
    // upload, which names them too, taken.)
    cf.answer_as("0.19.21", &["settings", "settings_version"]);
    served.aws.fail("scripts/superci/secrets|LAUNCHERS", 500, CF_FAILED, None);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    // (Its key handed as a page is first read.)
    until("its key handed", || { common::part(&link, "/?p=routing&fragment=1"); served.aws.worker_settings("superci").iter().any(|(k, _)| k.starts_with("DEVICE_KEY_")) });
    let (status, said) = sent(&link, "/runners/cloudflare", &[]);
    assert!(status >= 400 && said.contains("Internal server error"), "{status} {said}");
    // (Refused at the launcher's place given up: its containers were switched on before it.)
    assert!(served.aws.worker_settings("superci").iter().any(|(k, v)| k == "CONTAINERS" && v == "on"), "{said}");
    // One that keeps its settings, its store refusing them (the launcher listed again): refused the same, the launcher
    // still listed.
    cf.answer_as("", &[]);
    served.aws.worker_secrets.lock().unwrap().entry("superci".into()).or_default().insert("LAUNCHERS".into(), r#"[{"cloud":"cloudflare","url":"https://superci-runners-cfplane00002.acme.workers.dev"}]"#.into());
    cf.store_refuses(Some(superci_core::plane::SETTINGS));
    let (status, said) = sent(&link, "/runners/cloudflare", &[("account", "1111111111111111111111111111111a")]);
    assert!(status >= 400 && said.contains("the control plane answered 500"), "{status} {said}");
    assert!(served.aws.worker_settings("superci").iter().any(|(k, v)| k == "LAUNCHERS" && v.contains("cloudflare")));
    let _ = std::fs::remove_dir_all(&home);
}

/// What a control plane's AWS role lacks, read while the control plane does not give its status: with the regions it
/// is known by. And the account looked at with credentials AWS ended early, while AWS's sign-in does not renew them:
/// said.
#[test]
fn an_aws_role_and_account_are_read_while_the_control_plane_or_aws_do_not_answer_as_asked() {
    let served = serve(move |c| (c.aws_own, c.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(own_role())));
    let plane = superci_testkit::front(&served.url, |method, target, status, body| if method == "GET" && target.starts_with("/status") { (500, br#"{"error":"busy"}"#.to_vec()) } else { (status, body) });
    *served.aws.plane_url.lock().unwrap() = plane.clone();
    let home = common::signed_in(&served);
    common::kept_at(&home, &plane);
    let (_, said) = common::superci_in_time(&home, &["planes", "allow", superci_testkit::PLANE, "--dry-run"], &[("SUPERCI_PAUSE_MS", "1")], 60);
    assert!(said.contains(superci_testkit::PLANE) || said.contains("AWS"), "{said}");
    // AWS saying the credentials are over before they said they would be, and its sign-in not answering.
    kept_as(&home, |k| {
        k["aws"]["refresh_token"] = "superci-refresh".into();
        k["aws"]["dpop"] = serde_json::to_value(superci_core::crypto::SigningKeyStore::generate()).unwrap();
    });
    served.aws.fail("ec2.", 400, &superci_testkit::ec2_error("ExpiredToken", "The security token included in the request is expired"), None);
    served.aws.fail("signin.aws.amazon.com/v1/token", 500, r#"{"error":"server_error"}"#, None);
    let (ok, said) = common::superci_in_time(&home, &["accounts", "retrieve", "aws"], &[("SUPERCI_PAUSE_MS", "1")], 60);
    assert!(!ok && said.contains("server_error"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A page drawn, then a teammate changing a setting on another computer, then the page's change: a field the page
/// showed and the teammate changed is refused, saying what it is now; another field is taken beside the teammate's;
/// a command, which showed nothing, is meant as said.
#[test]
fn a_setting_changed_on_another_computer_since_the_page_showed_it_is_refused_and_another_is_kept() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    // What the page showed, as each of its routing forms carries it.
    let page = common::part(&link, "/?p=settings&fragment=1").1;
    let form = &page[page.find(r#"action="/routing""#).expect("a routing form")..];
    let value = |name: &str| form.split(&format!(r#"name="{name}" value=""#)).nth(1).and_then(|v| v.split('"').next()).unwrap_or_default()
        .replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    let (seen, plane) = (value("seen"), value("seen_plane"));
    assert!(seen.starts_with('{') && plane == superci_testkit::PLANE, "{seen} {plane}");
    // The teammate's change, through the control plane.
    let teammate = serde_json::json!({ "changes": [{ "op": "set", "path": ["routing", "max_cpu"], "value": 4 }] });
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let r = agent.post(&format!("{}/settings", served.url)).header("authorization", &format!("Bearer {}", served.key)).send(teammate.to_string()).unwrap();
    assert_eq!(r.status(), 200);
    let routing = || served.aws.settings(superci_testkit::PLANE).into_iter().find(|(k, _)| k == "ROUTING").map(|(_, v)| serde_json::from_str::<serde_json::Value>(&v).unwrap()).unwrap();
    let (status, said) = sent(&link, "/routing", &[("action", "max_cpu"), ("max_cpu", "16"), ("seen", &seen), ("seen_plane", &plane)]);
    assert_eq!(status, 409, "{said}");
    assert!(said.contains("Changed on another computer meanwhile") && said.contains("the largest machine is 4 now"), "{said}");
    assert_eq!(routing()["max_cpu"], 4);
    let (status, said) = sent(&link, "/routing", &[("action", "max_hours"), ("max_hours", "3"), ("seen", &seen), ("seen_plane", &plane)]);
    assert_eq!(status, 303, "{said}");
    assert_eq!((&routing()["max_cpu"], &routing()["max_minutes"]), (&serde_json::json!(4), &serde_json::json!(180)));
    // What another control plane's page showed is not taken for this one's: the change is meant as said.
    let (status, said) = sent(&link, "/routing", &[("action", "max_cpu"), ("max_cpu", "16"), ("seen", &seen), ("seen_plane", "otherplane01")]);
    assert_eq!(status, 303, "{said}");
    assert_eq!(routing()["max_cpu"], 16);
    let _ = std::fs::remove_dir_all(&home);
}

/// AWS refusing to renew the workspace's sign-in, as it refuses one it has ended.
fn aws_sign_in_ends(served: &Served, home: &std::path::Path) {
    kept_as(home, |k| {
        k["aws"]["creds"]["expires_at_ms"] = 0.into();
        k["aws"]["refresh_token"] = "superci-refresh-ended".into();
        k["aws"]["dpop"] = serde_json::to_value(superci_core::crypto::SigningKeyStore::generate()).unwrap();
    });
    served.aws.fail("signin.aws.amazon.com/v1/token", 400, r#"{"error":"INVALID_REQUEST","message":"The provided authorization grant is invalid, expired, revoked, or malformed"}"#, None);
}

/// The dashboard's next page finds the AWS sign-in ended (AWS refused to renew it), as kept.
fn ended_seen(link: &str, home: &std::path::Path) {
    until("the sign-in found ended", || { common::part(link, "/?p=planes&fragment=1"); std::fs::read_to_string(sign_ins(home)).unwrap_or_default().contains("aws_ended_in") });
}

/// Updating a control plane found in a signed-in account but not kept here: that one, never the one in use. One in a
/// cloud not signed in to, or whose only sign-in there ended: said which sign-in to make, nothing updated.
#[test]
fn a_control_plane_found_beside_is_updated_and_one_whose_cloud_is_not_signed_in_says_which_sign_in() {
    let served = serve(|_| {});
    let aws = served.aws.clone();
    let other = superci_testkit::serve_as("testplane0002", move |c| c.read_settings(&aws.settings("testplane0002")));
    // (The account lists both, as AWS answered for two.)
    served.aws.replaying(include_str!("../fixtures/aws/planes/delete.jsonl"), &[("http://new-plane.test", &other.url)]);
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    until("found", || common::words(&common::part(&link, "/?p=planes&fragment=1").1).contains(&other.url));
    let (status, said) = sent(&link, "/plane/update", &[("plane", "testplane0002")]);
    assert!(status < 400 && !said.contains("not known here"), "{status} {said}");
    // One in Modal, not signed in to there.
    let md = superci_testkit::serve_as("mdplane00002", |_| {});
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    beside(&home, serde_json::json!([{ "Modal": { "workspace": "acmeorg", "url": md.url, "plane_id": "mdplane00002", "label": "" } }]));
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/plane/update?c=testplane0001", &[("plane", "mdplane00002")]);
    assert!(status == 403 && said.contains("Sign in with Modal to update it"), "{status} {said}");
    // The one in use, in AWS, whose only sign-in there AWS ended: sign in with AWS (no other account to say it beside).
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    aws_sign_in_ends(&served, &home);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    ended_seen(&link, &home);
    let (status, said) = sent(&link, "/plane/update", &[]);
    assert!(status == 403 && said.contains("Sign in with AWS to update it"), "{status} {said}");
    assert!(served.aws.asked.lock().unwrap().iter().all(|a| a["asked"].as_str().is_none_or(|b| !b.contains("UpdateFunctionCode"))), "nothing updated");
    let _ = std::fs::remove_dir_all(&home);
}

/// AWS runners asked for in an account not signed in to (by its id): refused, saying which sign-in to make; in one whose
/// sign-in AWS ended, said as that. Nothing made in AWS.
#[test]
fn aws_runners_in_an_account_not_signed_in_to_are_refused_saying_which_sign_in() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/aws/connect", &[("region", "us-east-1"), ("account", "999999999999")]);
    assert!(status == 403 && said.contains("Sign in with AWS first") && said.contains("Sign in to account 999999999999") && said.contains("superci login aws --add"), "{status} {said}");
    let made = || served.aws.callers.lock().unwrap().iter().any(|c| c["what"].as_str().is_some_and(|w| w.contains("Action=CreateRole")));
    assert!(!made(), "nothing made in AWS");
    // Its sign-in ended: said by its account.
    aws_sign_in_ends(&served, &home);
    ended_seen(&link, &home);
    let (status, said) = sent(&link, "/aws/connect", &[("region", "us-east-1"), ("account", "111111111111")]);
    assert!(status == 403 && said.contains("Sign in to AWS account 111111111111 again") && said.contains("superci login aws --add"), "{status} {said}");
    assert!(!made(), "nothing made in AWS");
    let _ = std::fs::remove_dir_all(&home);
}

/// A repository's cache entries the control plane will not take out: said, with what it answered.
#[test]
fn cache_entries_the_control_plane_will_not_take_out_are_said() {
    let served = serve(|_| {});
    let front = superci_testkit::front(&served.url, |method, target, status, body| if method == "POST" && target.starts_with("/caches/delete") { (500, br#"{"error":"the store is down"}"#.to_vec()) } else { (status, body) });
    *served.aws.plane_url.lock().unwrap() = front.clone();
    let home = common::signed_in(&served);
    kept_as(&home, |k| k["plane"]["Aws"]["url"] = front.clone().into());
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let (status, said) = sent(&link, "/caches/delete", &[("repo", "acme/app"), ("key", "npm-linux")]);
    assert!(status >= 400 && said.contains("the control plane answered 500"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Deleting a control plane with a launcher in Cloudflare, just after Cloudflare was signed in to again in a terminal
/// (the accounts it reaches not listed here yet): listed again, and its launcher taken out there. Cloudflare not
/// listing them: the launcher is said as left, never quietly kept.
#[test]
fn deleting_a_control_plane_takes_its_cloudflare_launcher_out_after_a_sign_in_made_elsewhere() {
    let cf_ok = |result: &str| format!(r#"{{"result":{result},"success":true,"errors":[],"messages":[]}}"#);
    for listed in [true, false] {
        let served = serve(|_| {});
        served.aws.put("/superci/testplane0002/LAUNCHERS", r#"[{"cloud":"cloudflare","url":"https://superci-runners-testplane0002.acme.workers.dev"}]"#);
        let aws = served.aws.clone();
        let other = superci_testkit::serve_as("testplane0002", move |c| c.read_settings(&aws.settings("testplane0002")));
        for (k, v) in other.aws.settings("testplane0002") { served.aws.put(&format!("/superci/testplane0002/{k}"), &v) }
        served.aws.replaying(include_str!("../fixtures/aws/planes/delete.jsonl"), &[("http://new-plane.test", &other.url)]);
        if listed { served.aws.fail("/client/v4/accounts?", 200, &cf_ok(r#"[{"id":"1111111111111111111111111111111a","name":"Acme"}]"#), None) }
        else { served.aws.fail("/client/v4/accounts?", 500, r#"{"success":false,"errors":[{"code":0,"message":"Internal error"}],"messages":[],"result":null}"#, None) }
        served.aws.fail("/containers/applications", 200, &cf_ok("[]"), None);
        served.aws.fail("/workers/scripts/superci-runners-testplane0002", 200, &cf_ok("null"), None);
        let home = common::signed_in(&served);
        kept_as(&home, |k| k["cloudflare"] = cloudflare_signed_in());
        let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_VIEWS_S", "0")]);
        until("found", || common::words(&common::part(&link, "/?p=planes&fragment=1").1).contains(&other.url));
        // `superci login cloudflare` again in a terminal.
        kept_as(&home, |k| k["cloudflare"]["access"] = "cloudflare-access-for-tests-2".into());
        let (status, to, said) = common::post(&link, "/plane/delete", &[("plane", "testplane0002")]);
        assert!(status == 303 && to == "/?p=planes&inspect=deployments", "{listed}: {status} {}", common::words(&said));
        let page = common::words(&common::part(&link, "/?p=planes&inspect=deployments&fragment=1").1);
        let asked = |path: &str| served.aws.asked.lock().unwrap().iter().any(|a| a["url"].as_str().is_some_and(|u| u.contains(path)));
        if listed {
            assert!(asked("/accounts/1111111111111111111111111111111a/containers/applications") && asked("/accounts/1111111111111111111111111111111a/workers/scripts/superci-runners-testplane0002"), "its launcher taken out");
            assert!(page.contains("Deleted") && !page.contains("Its Cloudflare launcher"), "{page}");
        } else {
            assert!(page.contains("Its Cloudflare launcher (Cloudflare did not list the accounts its sign-in reaches: delete it there)"), "{page}");
        }
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// A move bringing AWS runners to a Cloudflare control plane, their account's sign-in not giving credentials: stopped
/// before anything moves, saying why. AWS ended it: said by that account. AWS not answering as it renews it: what AWS
/// answered. Not signed in to that account at all: sign in with AWS first.
#[test]
fn a_move_whose_aws_runners_account_gives_no_credentials_stops_before_anything_moves() {
    for (renewal, why) in [(Some(400), "SuperCI's AWS sign-in to account 222222222222 has ended"), (Some(500), "AWS sign-in: 500"), (None, "Sign in with AWS first")] {
        let served = serve(|_| {});
        served.connect_github();
        served.aws.put(&format!("/superci/{}/CONTAINERS", superci_testkit::PLANE), "off");
        // Its AWS runners in a further account, 222222222222.
        served.store.0.lock().unwrap().insert("aws".into(), serde_json::json!({ "account_id": "222222222222", "region": "us-east-1", "role_arn": format!("arn:aws:iam::222222222222:role/superci-plane-{}", superci_testkit::PLANE), "connected": true, "error": null }).to_string());
        let cf = superci_testkit::serve_as("cfplane00003", |_| {});
        cf.store.0.lock().unwrap().insert("standby".into(), "1".into());
        let home = common::signed_in(&served);
        let url = cf.url.clone();
        kept_as(&home, |k| {
            k["cloudflare"] = cloudflare_signed_in();
            if renewal.is_some() {
                let mut other = k["aws"].clone();
                other["account_id"] = "222222222222".into();
                other["creds"]["access_key_id"] = "ASIATWO".into();
                other["creds"]["expires_at_ms"] = 0.into();
                other["refresh_token"] = "superci-refresh-222".into();
                other["dpop"] = serde_json::to_value(superci_core::crypto::SigningKeyStore::generate()).unwrap();
                k["aws_more"] = serde_json::json!([other]);
            }
            k["planes_more"] = serde_json::json!([{ "Cloudflare": { "account_id": "1111111111111111111111111111111a", "account_name": "Acme", "script": "superci", "url": url, "plane_id": "cfplane00003", "label": "superci" } }]);
            k["key"]["planes"] = serde_json::json!([superci_testkit::PLANE, "cfplane00003"]);
        });
        served.aws.second_account("aws:ASIATWO", "222222222222");
        match renewal {
            Some(400) => served.aws.fail("signin.aws.amazon.com/v1/token", 400, r#"{"error":"INVALID_REQUEST","message":"The provided authorization grant is invalid, expired, revoked, or malformed"}"#, None),
            Some(_) => served.aws.fail("signin.aws.amazon.com/v1/token", 500, r#"{"error":"server_error","message":"We encountered an internal error."}"#, None),
            None => {}
        }
        let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1"), ("SUPERCI_MOVE_PAUSE_MS", "1")]);
        let (status, said) = sent(&link, &format!("/plane/move?c={}", superci_testkit::PLANE), &[("plane", "cfplane00003")]);
        assert!(status >= 400 && said.contains(why), "{renewal:?}: {status} {said}");
        assert!(!served.aws.settings(superci_testkit::PLANE).iter().any(|(k, _)| k == "MOVE_TOKEN"), "{renewal:?}: nothing moved");
        assert!(!served.aws.worker_secrets.lock().unwrap().values().any(|m| m.contains_key("MOVE_TOKEN")), "{renewal:?}: nothing moved");
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// A move while the Cloudflare sign-in is due and Cloudflare does not renew it: stopped before anything moves, saying
/// what Cloudflare answered.
#[test]
fn a_move_whose_cloudflare_sign_in_cannot_be_renewed_stops_before_anything_moves() {
    let m = moving_with(None, |served: &Served, home: &std::path::Path| {
        kept_as(home, |k| { k["cloudflare"] = cloudflare_signed_in(); k["cloudflare"]["expires_at_ms"] = 0.into(); });
        served.aws.fail("dash.cloudflare.com/oauth2/token", 500, r#"{"error":"server_error"}"#, None);
    });
    let (status, said) = sent(&m.link, "/plane/move?c=testplane0001", &[("plane", "testplane0002")]);
    assert!(status >= 400 && said.contains("Cloudflare sign-in") && said.contains("server_error"), "{status} {said}");
    let touched = |id: &str| m.served.aws.settings(id).iter().any(|(k, _)| k == "MOVE_TOKEN");
    assert!(!touched(superci_testkit::PLANE) && !touched("testplane0002"), "nothing moved");
}

/// Queues on the dashboard: the Runners page lists them, `standard` the default; a new one is named in a dialog and
/// opens on its page, where each part (its runners, machine, limits, who may use it) is changed by itself; it is
/// renamed (its former name kept, and refused to another queue), made the default and back, then deleted. What cannot
/// be is said, and nothing changes.
#[test]
fn a_queue_is_made_changed_made_default_and_deleted_on_its_pages() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let page = |p: &str| common::words(&common::part(&link, &format!("/?p={p}&fragment=1")).1);
    let until = |what: &str, p: &str, f: &dyn Fn(&str) -> bool| { for _ in 0..80 { if f(&page(p)) { return } std::thread::sleep(std::time::Duration::from_millis(250)) } panic!("{what}: {}", page(p)) };
    let send = |fields: &[(&str, &str)]| { let (status, to, said) = common::post(&link, "/queue", fields); (status, to, common::words(&said)) };
    // One queue: the providers as ever, a new one named from the top of the page.
    until("the providers as ever", "routing", &|w| w.contains("Add a runner") && w.contains("New queue") && !w.contains("Rules and limits"));
    // The default queue's machine from its page before any queue is kept: the control plane's machine, as it always
    // was, and still no queue kept.
    let (status, to, said) = send(&[("action", "update"), ("name", "standard"), ("part", "machine"), ("cpu", "4")]);
    assert_eq!((status, to.as_str()), (303, "/?p=queue&name=standard"), "{said}");
    let machine: serde_json::Value = serde_json::from_slice(&common::superci(&home, &["machine", "retrieve", "--json"]).stdout).unwrap_or_default();
    let kept: serde_json::Value = serde_json::from_slice(&common::superci(&home, &["queues", "list", "--json"]).stdout).unwrap_or_default();
    assert_eq!((machine["machine"]["cpu"].as_u64(), kept["kept"].as_bool()), (Some(4), Some(false)), "{machine} {kept}");
    // (Left to each provider's standard again, as the rest of this test has it.)
    assert_eq!(send(&[("action", "update"), ("name", "standard"), ("part", "machine")]).0, 303);
    // Named in its dialog: on to its page.
    let (status, to, _) = send(&[("action", "create"), ("name", "release")]);
    assert_eq!((status, to.as_str()), (303, "/?p=queue&name=release"));
    // Two: a card for each, the default first.
    // (Routing shows one queue at a time: each in its picker, the default first.)
    until("each in the picker", "routing", &|w| w.find("standard Manual · 1 runner").zip(w.find("release Manual · 0 runners")).is_some_and(|(s, r)| s < r));
    until("its page", "queue&name=release", &|w| w.contains("release Make default Jobs with this label runs-on: superci/queue=release Copy") && w.contains("No runners yet: its jobs fail until one is added") && w.contains("Latest jobs All its jobs None of its jobs among the latest"));
    assert!(common::part(&link, "/?p=queue&name=release&fragment=1").1.contains(r#"href="/?p=jobs&filter=queue%3Arelease""#));
    // Its runners: added from its list at the end (one there already, not again), one taken out, and dragged; back to
    // its page, or to the Runners page from its card there.
    let html = |p: &str| common::part(&link, &format!("/?p={p}&fragment=1")).1;
    for (fields, to, order) in [
        (vec![("part", "add"), ("runner", "aws")], "/?p=queue&name=release", "aws"),
        (vec![("part", "add"), ("runner", "cloudflare"), ("to", "runners")], "/?p=routing&q=release", "aws,cloudflare"),
        (vec![("part", "add"), ("runner", "cloudflare")], "/?p=queue&name=release", "aws,cloudflare"),
        (vec![("part", "rows"), ("rows", "cloudflare,aws")], "/?p=queue&name=release", "cloudflare,aws"),
        (vec![("part", "remove"), ("runner", "aws")], "/?p=queue&name=release", "cloudflare"),
    ] {
        let mut all = vec![("action", "update"), ("name", "release")];
        all.extend(fields.iter().copied());
        let (status, back, said) = send(&all);
        assert_eq!((status, back.as_str()), (303, to), "{fields:?}: {said}");
        let want = format!(r#"data-order="{order}" data-queue="release""#);
        for _ in 0..80 { if html("queue&name=release").contains(&want) { break } std::thread::sleep(std::time::Duration::from_millis(250)) }
        assert!(html("queue&name=release").contains(&want), "{fields:?}: {}", html("queue&name=release"));
    }
    // (Its card on the Runners page alike; every runner of this control plane's order in it, none left to add.)
    let (own, runners) = (html("queue&name=release"), html("routing&q=release"));
    assert!(own.contains(">Remove from release</button>") && runners.contains(">Remove from release</button>") && runners.contains(r#"<input type="hidden" name="to" value="runners">"#), "{own}\n{runners}");
    // Its machine, limits, and who may use it, each by itself.
    for (fields, shown) in [
        (vec![("part", "machine"), ("cpu", "2"), ("ram", "8")], "2 CPU"),
        (vec![("part", "limits"), ("max_cpu", ""), ("max_minutes", "30"), ("max_jobs", "2"), ("monthly_usd", ""), ("daily_usd", "20")], "$0.00 of $20.00 today · 2 at once · up to 30 minutes a job"),
        (vec![("part", "limits"), ("max_jobs", "2"), ("spend", "free"), ("usd", ""), ("daily_usd", "20")], "$0.00 this month · free only · $0.00 of $20.00 today · 2 at once"),
        (vec![("part", "limits"), ("max_jobs", "3"), ("spend", "cap"), ("usd", "15.5"), ("daily_usd", "")], "$0.00 of $15.50 this month · $0.00 today · 3 at once"),
        (vec![("part", "limits"), ("max_jobs", "4"), ("spend", "none"), ("usd", "15.5"), ("daily_usd", "")], "$0.00 this month · $0.00 today · 4 at once"),
        (vec![("part", "placement"), ("placement", "auto"), ("minute_usd", "0.1")], "Auto: least money and minutes, a minute at $0.10"),
        (vec![("part", "placement"), ("placement", "order"), ("minute_usd", "")], "The order: the first runner with room"),
        (vec![("part", "allow"), ("repos", ""), ("branches", "main, release/*"), ("tags", "v*"), ("events", "push"), ("workflows", ""), ("pins", "acme/eu-*")], "branches main, release/* · tags v* · events push · forks' pull requests refused · pinned here: acme/eu-*"),
    ] {
        let mut all = vec![("action", "update"), ("name", "release")];
        all.extend(fields.iter().copied());
        let (status, to, said) = send(&all);
        assert_eq!((status, to.as_str()), (303, "/?p=queue&name=release"), "{fields:?}: {said}");
        until(shown, "queue&name=release", &|w| w.contains(shown));
    }
    // What cannot be: said, nothing changed.
    for (fields, said) in [
        (vec![("action", "update"), ("name", "release"), ("part", "machine"), ("cpu", "lots")], "cpu is a number of CPUs from 1 to 192"),
        (vec![("action", "update"), ("name", "release"), ("part", "machine"), ("nospot", "on"), ("os", "windows"), ("arch", "arm64")], "Windows machines are x64"),
        (vec![("action", "update"), ("name", "release"), ("part", "machine"), ("family", "m8g"), ("arch", "x64")], "That machine does not go together"),
        (vec![("action", "update"), ("name", "release"), ("part", "add"), ("runner", "nowhere")], "release: no runner called nowhere"),
        (vec![("action", "update"), ("name", "release"), ("part", "rename"), ("new_name", "Not_A_Name")], "That cannot name a queue"),
        (vec![("action", "update"), ("name", "release"), ("part", "rename"), ("new_name", "standard")], "That name is taken"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("max_jobs", "none")], "max_jobs is a whole number above 0"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("daily_usd", "-1")], "A limit is dollars above 0"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("monthly_usd", "inf")], "A limit is dollars above 0"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("daily_usd", "0")], "A limit is dollars above 0"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("spend", "cap"), ("usd", "")], "Up to a monthly amount needs the amount"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("spend", "cap"), ("usd", "-1")], "A limit is dollars above 0"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("max_cpu", "x")], "max_cpu is a whole number above 0"),
        (vec![("action", "update"), ("name", "release"), ("part", "placement"), ("placement", "auto"), ("minute_usd", "-1")], "That price is not understood"),
        (vec![("action", "update"), ("name", "release"), ("part", "placement"), ("placement", "auto"), ("minute_usd", "inf")], "That price is not understood"),
        (vec![("action", "update"), ("name", "release"), ("part", "limits"), ("max_minutes", "0")], "max_minutes is a whole number above 0"),
        (vec![("action", "update"), ("name", "release"), ("part", "rows"), ("rows", "nowhere")], "release: no runner called nowhere"),
        (vec![("action", "update"), ("name", "release"), ("part", "colour")], "Say what to change"),
        (vec![("action", "update"), ("name", "nowhere"), ("part", "rows")], "nowhere is no queue of this CI"),
        (vec![("action", "create"), ("name", "default")], "That cannot name a queue"),
        (vec![("action", "create"), ("name", "release")], "release is a queue of this CI"),
        (vec![("action", "delete"), ("name", "standard")], "That is the default queue"),
    ] {
        let (status, _, words) = send(&fields);
        assert!(status >= 400 && words.contains(said), "{fields:?}: {status} {words}");
    }
    assert!(page("queue&name=release").contains("Cloudflare"));
    // A queue sent whole to be made that is not the one named: not understood.
    let (status, _, said) = common::post(&link, "/queues", &[("action", "create"), ("name", "release"), ("queue", r#"{"name":"other"}"#)]);
    assert!(status == 400 && common::words(&said).contains("That queue is not understood"), "{status} {said}");
    // A machine left empty: each provider's standard.
    assert_eq!(send(&[("action", "update"), ("name", "release"), ("part", "machine")]).0, 303);
    until("release's standard machine", "queue&name=release", &|w| w.contains("Machine Each provider's standard machine"));
    // The machine dialog once queues are kept: one none of the default queue's runners runs, refused by the control
    // plane, saying why; one they run, the default queue's machine.
    // (Its runners listed: the order of a control plane that leaves it to the runners it has lists none to check.)
    assert_eq!(send(&[("action", "update"), ("name", "standard"), ("part", "rows"), ("rows", "cloudflare")]).0, 303);
    let (status, _, said) = common::post(&link, "/machine", &[("os", "macos")]);
    assert!(status >= 400 && common::words(&said).contains("none of its runners runs its machine"), "{status} {said}");
    // The machine dialog once queues are kept: the default queue's machine.
    let (status, _, _) = common::post(&link, "/machine", &[("cpu", "2")]);
    assert_eq!(status, 303);
    until("standard's machine", "queue&name=standard", &|w| w.contains("Machine 2 CPU"));
    // Renamed: on its page by the new name, the former one said (and its old link still its page); the former name
    // refused to a new queue; renamed back, taking its own former name.
    let (status, to, said) = send(&[("action", "update"), ("name", "release"), ("part", "rename"), ("new_name", "deploy")]);
    assert_eq!((status, to.as_str()), (303, "/?p=queue&name=deploy"), "{said}");
    until("renamed", "queue&name=deploy", &|w| w.contains("Jobs with this label · formerly release runs-on: superci/queue=deploy") && w.contains("4 at once"));
    assert!(page("queue&name=release").contains("formerly release") && common::part(&link, "/?p=queue&name=deploy&fragment=1").1.contains(r#"href="/?p=jobs&filter=queue%3Adeploy,release""#));
    let (status, _, words) = send(&[("action", "create"), ("name", "release")]);
    assert!(status == 409 && words.contains("release was what deploy was called"), "{status} {words}");
    let (status, to, _) = send(&[("action", "update"), ("name", "deploy"), ("part", "rename"), ("new_name", "release")]);
    assert_eq!((status, to.as_str()), (303, "/?p=queue&name=release"));
    until("renamed back", "queue&name=release", &|w| w.contains("formerly deploy") && !w.contains("formerly deploy, release"));
    // The default, and back; then deleted.
    assert_eq!(send(&[("action", "default"), ("name", "release")]).0, 303);
    // (The default first in Routing's picker.)
    until("release the default", "routing", &|w| w.find("release Manual").zip(w.find("standard Manual")).is_some_and(|(r, s)| r < s));
    assert!(!page("queue&name=release").contains("Make default"));
    assert_eq!(send(&[("action", "default"), ("name", "standard")]).0, 303);
    until("standard the default again", "queue&name=release", &|w| w.contains("Make default"));
    let (status, to, _) = send(&[("action", "delete"), ("name", "release")]);
    assert_eq!((status, to.as_str()), (303, "/?p=routing"));
    until("release gone", "routing", &|w| !w.contains("release Manual") && w.contains("standard Manual"));
    assert!(page("queue&name=release").contains("No such queue"));
    // (A name with what no queue's name has: none such, never a page of another.)
    assert!(page("queue&name=NO_s1-%21").contains("No such queue s1- is no queue of this CI"), "{}", page("queue&name=NO_s1-%21"));
    let _ = std::fs::remove_dir_all(&home);
}

/// A change made on a provider's page comes back to that page, its word kept to what a word can be (anything else in
/// the address is left out); one made elsewhere goes on to Routing or Settings as before.
#[test]
fn a_change_on_a_providers_page_comes_back_to_it() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0")]);
    // (A provider's page asked for by a word that is none: its letters kept, and said to be no provider.)
    let (_, page) = common::part(&link, "/?p=provider&id=Nope_9-x&fragment=1");
    assert!(common::words(&page).contains("No such provider"), "{}", common::words(&page));
    for (provider, to) in [("aws-2", "/?p=provider&id=aws-2"), ("Aws 2/../x?y", "/?p=provider&id=ws2xy"), ("", "/?p=settings&tab=general")] {
        let (status, back, said) = common::post(&link, "/routing", &[("action", "max_cpu"), ("max_cpu", "16"), ("provider", provider)]);
        assert_eq!((status, back.as_str()), (303, to), "{provider:?}: {}", common::words(&said));
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// An account's plan from the dashboard: refused for an account this CI does not have, and for a plan its provider does
/// not have (one with none to choose says so); taken for one it has, and taken back with none.
#[test]
fn an_accounts_plan_is_taken_only_for_an_account_and_plan_there_are() {
    // (A further Cloudflare account of this CI's besides.)
    let served = serve(|_| {});
    served.store.0.lock().unwrap().insert("settings".into(), serde_json::json!({ "version": 1, "routing": {}, "launchers": [], "accounts": [{ "name": "cf-two", "provider": "cloudflare", "cloud_id": "2" }], "runners": [{ "name": "cf-two", "account": "cf-two" }] }).to_string());
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_PAUSE_MS", "1")]);
    let routing = || served.aws.settings(superci_testkit::PLANE).into_iter().find(|(k, _)| k == "ROUTING").map(|(_, v)| v).unwrap_or_default();
    let (status, said) = sent(&link, "/routing", &[("action", "account_plan"), ("account", "nowhere"), ("plan", "team")]);
    assert!(status == 400 && said.contains("Which account?"), "{status} {said}");
    let (status, said) = sent(&link, "/routing", &[("action", "account_plan"), ("account", "aws"), ("plan", "team")]);
    assert!(status == 400 && said.contains("aws has no plans to choose."), "{status} {said}");
    let (status, said) = sent(&link, "/routing", &[("action", "account_plan"), ("account", "modal"), ("plan", "gold")]);
    assert!(status == 400 && said.contains("modal's plans: starter, team, enterprise."), "{status} {said}");
    assert_eq!(sent(&link, "/routing", &[("action", "account_plan"), ("account", "modal"), ("plan", "team")]).0, 303);
    assert!(routing().contains(r#""account_plan":{"modal":"team"}"#), "{}", routing());
    assert_eq!(sent(&link, "/routing", &[("action", "account_plan"), ("account", "modal"), ("plan", "none")]).0, 303);
    assert!(!routing().contains("account_plan\":{\"modal"), "{}", routing());
    // (A further account's plan, by its provider's plans.)
    let (status, said) = sent(&link, "/routing", &[("action", "account_plan"), ("account", "cf-two"), ("plan", "workers-paid")]);
    assert_eq!(status, 303, "{said}");
    assert!(routing().contains(r#""account_plan":{"cf-two":"workers-paid"}"#), "{}", routing());
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn settings_lists_each_account_signed_in_and_signs_out_of_one_alone_when_nothing_of_the_workspace_is_there() {
    let served = serve(|c| c.containers = false);
    let home = common::signed_in(&served);
    kept_as(&home, |k| {
        k["modal"] = serde_json::json!({ "token_id": "ak-modal-for-tests", "token_secret": "as-modal-for-tests", "workspace": "globex" });
    });
    let (mut child, link) = common::dashboard(&home);
    let page = || common::part(&link, "/?p=settings&tab=workspace&fragment=1").1;
    let rows = |html: &str| html.split(r#"data-sign-in=""#).skip(1).map(|r| common::words(&r[..r.find("</div>").unwrap()])).collect::<Vec<_>>();
    let mut shown = rows(&page());
    for _ in 0..50 { if shown.len() == 2 && shown[0].contains("In use") { break } std::thread::sleep(std::time::Duration::from_millis(100)); shown = rows(&page()) }
    // The control plane's account: its Sign out disabled, with why; Modal's workspace, holding nothing, to sign out of.
    assert_eq!(shown.len(), 2, "{shown:?} {}", common::words(&page()));
    assert!(shown[0].contains("AWS account 111111111111") && shown[0].contains("In use: The control plane (AWS · 111111111111 · us-east-1) runs there"), "{shown:?}");
    assert!(page().contains("move it first (<code>superci planes move</code>), or delete it."), "{shown:?}");
    assert!(shown[1].contains("Modal workspace globex") && shown[1].contains("Signing out of it alone keeps the others"), "{shown:?}");
    // Refused for the control plane's account, said at the top; Modal's signed out of alone.
    let (status, to, _) = common::post(&link, "/signout", &[("cloud", "aws"), ("account", "111111111111")]);
    assert!(status == 303 && to.contains("p=settings"), "{status} {to}");
    assert!(common::words(&page()).contains("AWS account 111111111111 is still in use here"), "refusal said");
    let (status, _, _) = common::post(&link, "/signout", &[("cloud", "modal"), ("account", "globex")]);
    assert_eq!(status, 303);
    let html = page();
    assert!(common::words(&html).contains("Signed out of Modal workspace globex here"), "said");
    assert_eq!(rows(&html).len(), 1, "AWS's row alone left");
    let k: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(sign_ins(&home)).unwrap()).unwrap();
    assert!(k["modal"].is_null() && k["aws"]["account_id"] == "111111111111", "{k}");
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&home);
}

/// What an answer's own form sends at a press of its button, as a browser does it.
fn its_form(html: &str) -> Vec<(String, String)> {
    let form = &html[html.find("<form").unwrap_or_else(|| panic!("no form: {html}"))..];
    form[..form.find("</form>").unwrap()].split("<input type=\"hidden\" name=\"").skip(1).map(|i| {
        let (name, rest) = i.split_once("\" value=\"").unwrap();
        (name.to_string(), rest.split_once('"').unwrap().0.replace("&quot;", "\"").replace("&#34;", "\"").replace("&amp;", "&"))
    }).collect()
}

/// An answer that asks before it does something is of the workspace it was asked in, where several are kept here: its
/// button does it there, and its way back leads there, not to the first one.
#[test]
fn a_question_answered_is_of_the_workspace_it_was_asked_in() {
    let served = serve(|_| {});
    served.connect_github();
    let home = common::signed_in(&served);
    let first = home.join("workspaces/acme");
    std::fs::create_dir_all(&first).unwrap();
    std::fs::copy(home.join("workspaces/default/sign-ins.json"), first.join("sign-ins.json")).unwrap();
    let o = common::command(&home).args(["labels", "create", "spare", "--workspace=default"]).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let (id, queued) = served.github.queue("build", "spare", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    served.webhook(served.github.start(id));
    served.webhook(served.github.finish(id, "success", "", served.now_ms()));
    let (_child, link) = common::dashboard_args(&home, &["--workspace=default"], &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let changed = [("action", "max_cpu"), ("max_cpu", "16"), ("seen", r#"{"max_cpu":4}"#), ("seen_plane", superci_testkit::PLANE)];
    let mut wrong = vec![];
    for (what, path, asked) in [("a label jobs name", "/labels", &[("action", "remove"), ("label", "spare")][..]), ("a change over another's", "/routing", &changed[..])] {
        let (status, _, html) = common::post(&link, &format!("{path}?w=default"), asked);
        assert_eq!(status, 409, "{what}: {html}");
        let form = its_form(&html);
        let fields: Vec<(&str, &str)> = form.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let (status, to, said) = common::post(&link, path, &fields);
        if status != 303 || !to.contains("w=default") { wrong.push(format!("{what}: {status} {to} {}", common::words(&said))) }
        let card = &html[html.find("<section class=\"msg\"").unwrap()..];
        for a in card.split("href=\"").skip(1).map(|h| h.split('"').next().unwrap()).filter(|h| h.starts_with('/')) { if !a.contains("w=default") { wrong.push(format!("{what}: back to {a}")) } }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(served.aws.settings(superci_testkit::PLANE).into_iter().find(|(k, _)| k == "LABELS").map(|(_, v)| v).as_deref(), Some(r#"["superci"]"#));
    let _ = std::fs::remove_dir_all(&home);
}
