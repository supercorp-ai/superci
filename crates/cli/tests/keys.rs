//! Providers reached with an API key of theirs (Daytona, E2B, Freestyle, Blaxel, Gaara's sandboxes), from the dashboard and the command line: the
//! key checked by the provider, kept in the control plane's secrets and shown nowhere, a job run there, and the key and
//! the machines gone when it is removed.
mod common;
use common::{part, post, words};
use superci_testkit::{json_error, sandboxes::{KEY, SANDBOXES_ONLY}, serve, Served, PLANE};

/// A control plane in AWS with GitHub connected and no runners, this computer signed in to it.
fn alone() -> (Served, std::path::PathBuf) {
    let served = serve(|_| {});
    served.aws.put(&format!("/superci/{PLANE}/CONTAINERS"), "off");
    served.connect_github();
    let home = common::signed_in(&served);
    (served, home)
}

fn kept(served: &Served, name: &str) -> Option<String> { served.aws.settings(PLANE).into_iter().find(|(k, _)| k == name).map(|(_, v)| v) }

fn superci(home: &std::path::Path, args: &[&str], key: Option<&str>) -> (bool, String) {
    let mut c = common::command(home);
    c.args(args).env("SUPERCI_PAUSE_MS", "1");
    for name in ["SUPERCI_FREESTYLE_KEY", "SUPERCI_E2B_KEY", "SUPERCI_DAYTONA_KEY", "SUPERCI_BLAXEL_KEY", "SUPERCI_GAARA_KEY"] { match key { Some(k) => c.env(name, k), None => c.env_remove(name) }; }
    let o = c.output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
}

#[test]
fn a_provider_is_connected_by_its_key_runs_a_job_and_is_removed_with_its_machines() {
    let (served, home) = alone();
    let boxes = &served.github.sandboxes;
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let page = |at: &str| part(&link, &format!("{at}&fragment=1")).1;
    // (Set up: GitHub is connected, runners are what is left, and the page has nothing to wait for.)
    let set_up = page("/?p=overview");
    assert!(words(&set_up).contains("Repositories GitHub · acme") && words(&set_up).contains("Add runners"), "{}", words(&set_up));
    // (Seven providers by their logos, and how many more there are: three clouds, those with a key, the services, computers.)
    let more = superci_core::sandboxes::KEYED.len() + superci_core::vendors::VENDORS.len() - 3;
    assert!(set_up.matches("class=\"logos\"").count() == 1 && words(&set_up).contains(&format!("+{more} more")), "{more}: {}", words(&set_up));
    // Offered beside every other provider, a step to its page; the page asks for the key.
    let offered = page("/?p=providers");
    for word in ["daytona", "e2b", "freestyle", "blaxel", "gaara-sandboxes"] { assert!(offered.contains(&format!(r#"href="/?p=provider&id={word}">Connect"#)), "{word}: {}", words(&offered)) }
    let asks = page("/?p=provider&id=freestyle");
    assert!(asks.contains(r#"action="/runners/key""#) && asks.contains("https://dash.freestyle.sh") && words(&asks).contains("Never shown again, never given to a job."), "{}", words(&asks));
    assert!(words(&page("/?p=provider&id=daytona")).contains("write:sandboxes and delete:sandboxes") && words(&page("/?p=provider&id=e2b")).contains("about two minutes"));
    // Not one the provider takes, not one at all, no such provider: nothing kept, and the key not said back.
    let long = "k".repeat(501);
    for (provider, token, says) in [("freestyle", long.as_str(), "That is not an API key"), ("freestyle", &long[1..], "Freestyle did not accept the key"), ("freestyle", "wrong-key", "Freestyle did not accept the key"), ("freestyle", "two words", "That is not an API key"), ("freestyle", " ", "That is not an API key"), ("acme", KEY, "Unknown provider")] {
        let (status, _, said) = post(&link, "/runners/key", &[("provider", provider), ("token", token)]);
        assert!(status == 400 && said.contains(says) && !said.contains("wrong-key"), "{provider} {token}: {status} {}", words(&said));
    }
    assert!(kept(&served, "SANDBOX_KEY_FREESTYLE").is_none());
    let (status, to, said) = post(&link, "/runners/key", &[("provider", "freestyle"), ("token", &format!(" {KEY}\n"))]);
    assert!(status == 303 && to == "/?p=provider&id=freestyle", "{status} {to} {}", words(&said));
    assert_eq!(kept(&served, "SANDBOX_KEY_FREESTYLE").as_deref(), Some(KEY));
    let its = page("/?p=provider&id=freestyle");
    assert!(words(&its).contains("API key Kept in your control plane's secrets") && words(&its).contains("0 of 10") && !its.contains("/freestyle/signin"), "{}", words(&its));
    for at in ["/?p=provider&id=freestyle", "/?p=providers", "/?p=routing", "/?p=overview"] { assert!(!page(at).contains(KEY), "{at}") }
    assert!(words(&page("/?p=routing")).contains("Freestyle"));
    // What it is, what it cost, and what removing it deletes, as a provider reached with a key: no launcher, no app.
    assert!(words(&its).contains("by SuperCI's count"), "{}", words(&its));
    assert!(words(&its).contains("The machines SuperCI started") && !its.contains("superci-runners-"), "{}", words(&its));
    // (A limit of its own: the order is saved, with it in it.)
    assert_eq!(post(&link, "/routing", &[("action", "pool"), ("cloud", "freestyle"), ("current", "freestyle"), ("max", "5"), ("spend", "cap"), ("usd", "10")]).0, 303);
    // A job runs there; its machine is this control plane's, and goes with the provider: another's stays.
    let (id, queued) = served.github.queue("build", "superci", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    assert_eq!(boxes.machines("freestyle").len(), 1, "{:?}", served.store.under(&format!("job:{id}")));
    assert_eq!(served.webhook(served.github.start(id)), 202);
    boxes.put("freestyle", "vmother", "superci-another-1");
    let (status, _, said) = post(&link, "/runners/remove", &[("cloud", "freestyle")]);
    assert!(status == 409 && said.contains("1 job is running on Freestyle"), "{status} {}", words(&said));
    assert!(words(&page("/?p=provider&id=freestyle")).contains("Stop 1 and disconnect"));
    let (_, second) = served.github.queue("test", "superci", served.now_ms());
    assert_eq!((served.webhook(second), boxes.machines("freestyle").len()), (202, 3));
    let (status, _, said) = post(&link, "/runners/remove", &[("cloud", "freestyle")]);
    assert!(status == 409 && said.contains("2 jobs are running on Freestyle"), "{status} {}", words(&said));
    let its = words(&page("/?p=provider&id=freestyle"));
    assert!(its.contains("2 jobs running there stop, and fail on GitHub") && its.contains("Stop 2 and disconnect"), "{its}");
    let (status, to, said) = post(&link, "/runners/remove", &[("cloud", "freestyle"), ("stop", "on")]);
    assert!(status == 303 && to == "/?p=routing", "{status} {to} {}", words(&said));
    assert_eq!(boxes.machines("freestyle"), [("vmother".to_string(), "superci-another-1".to_string())]);
    assert!(kept(&served, "SANDBOX_KEY_FREESTYLE").is_none());
    assert!(page("/?p=provider&id=freestyle").contains(r#"action="/runners/key""#));
    // Connected again: back in the order, where one removed would otherwise stay out.
    assert_eq!(post(&link, "/runners/key", &[("provider", "freestyle"), ("token", KEY)]).0, 303);
    let order = || serde_json::from_str::<serde_json::Value>(&served.store.0.lock().unwrap()["settings"]).unwrap()["routing"]["order"].as_array().unwrap().iter().map(|p| p["cloud"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(order(), ["freestyle"]);
    // Its key replaced, and given again after its secret was deleted by hand: its place in the order is as it was.
    assert_eq!(post(&link, "/runners/key", &[("provider", "freestyle"), ("token", KEY)]).0, 303);
    served.aws.params.lock().unwrap().remove(&format!("/superci/{PLANE}/SANDBOX_KEY_FREESTYLE"));
    assert_eq!(post(&link, "/runners/key", &[("provider", "freestyle"), ("token", KEY)]).0, 303);
    assert_eq!((order(), kept(&served, "SANDBOX_KEY_FREESTYLE").as_deref()), (vec!["freestyle".to_string()], Some(KEY)));
    // Limits: an amount for it and for its account, not free only.
    assert_eq!(post(&link, "/routing", &[("action", "pool"), ("cloud", "freestyle"), ("current", "freestyle"), ("max", "3"), ("spend", "cap"), ("usd", "20")]).0, 303);
    let (status, _, said) = post(&link, "/routing", &[("action", "pool"), ("cloud", "freestyle"), ("current", "freestyle"), ("max", ""), ("spend", "free")]);
    assert!(status == 400 && said.contains("Free only is not for this one yet"), "{status} {}", words(&said));
    // (The first job, whose machine was stopped, is still running as far as GitHub has said; the second never began.)
    let its = words(&page("/?p=provider&id=freestyle"));
    assert!(its.contains("1 of 3"), "{its}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Gaara's sandboxes, a row beside its CI: what its machines start from is made with the key and goes with it, its plan is
/// read from its own answer, and a key for sandboxes alone works, its slower starts said.
#[test]
fn gaaras_sandboxes_start_from_a_snapshot_made_with_its_key_on_the_plan_it_says() {
    let (served, home) = alone();
    let boxes = &served.github.sandboxes;
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let page = |at: &str| part(&link, &format!("{at}&fragment=1")).1;
    // Both ways of it are offered, each told from the other.
    let offered = words(&page("/?p=providers"));
    assert!(offered.contains("Gaara Sandboxes With your API key · 2 to 8 CPU by its plan · Linux, no Docker") && offered.contains("Gaara Through its GitHub App"), "{offered}");
    let asks = page("/?p=provider&id=gaara-sandboxes");
    assert!(asks.contains("https://app.gaara.sh/keys"));
    for said in ["Open Gaara", "Pick Full access, and no end date.", "about 15 seconds", "No Docker:", "up to 2 CPU and 4 GB (4 and 8 on its Starter plan, 8 and 16 on Pro)"] { assert!(words(&asks).contains(said), "{said}: {}", words(&asks)) }
    // A key it does not take, or an account that starts nothing now: not kept.
    let connect = |key: &str| post(&link, "/runners/key", &[("provider", "gaara-sandboxes"), ("token", key)]);
    let (status, _, said) = connect("wrong-key");
    assert!(status == 400 && said.contains("Gaara Sandboxes did not accept the key") && !said.contains("wrong-key"), "{status} {}", words(&said));
    boxes.fail("POST", "/v1/sandboxes", 503);
    let (status, _, said) = connect(KEY);
    assert!(status == 400 && said.contains("Gaara took the key, but started no machine for SuperCI") && said.contains("The key is not kept."), "{status} {}", words(&said));
    boxes.fail_none();
    assert!(kept(&served, "SANDBOX_KEY_GAARA").is_none() && boxes.gaara_kept().is_empty());
    // For its sandboxes alone: connected, with nothing kept there, and that said.
    let (status, to, said) = connect(SANDBOXES_ONLY);
    assert!(status == 303 && to == "/?p=provider&id=gaara-sandboxes", "{status} {}", words(&said));
    let its = words(&page("/?p=provider&id=gaara-sandboxes"));
    assert!(its.contains("Its key cannot use snapshots, so each job starts some 5 seconds later"), "{its}");
    assert!(boxes.gaara_kept().is_empty() && kept(&served, "SANDBOX_KEY_GAARA").as_deref() == Some(SANDBOXES_ONLY));
    let plan = || serde_json::from_str::<serde_json::Value>(&served.store.0.lock().unwrap()["settings"]).unwrap()["routing"]["account_plan"]["gaara-sandboxes"].clone();
    assert_eq!(plan(), "pro");
    // As many jobs at once as that plan runs, until another number is set.
    let listed = superci(&home, &["runners", "list"], None).1;
    assert!(listed.lines().any(|l| l.contains("gaara-sandboxes") && l.contains("up to 200 jobs at once")), "{listed}");
    let runs = |label: &str| {
        let (id, queued) = served.github.queue("build", label, served.now_ms());
        assert_eq!(served.webhook(queued), 202);
        let made = boxes.machines("gaara-sandboxes").len();
        assert_eq!(served.webhook(served.github.start(id)), 202);
        assert_eq!(served.webhook(served.github.finish(id, "success", "ok", served.now_ms())), 202);
        (made, boxes.machines("gaara-sandboxes").len())
    };
    assert_eq!(runs("superci"), (1, 0));
    // (However long that takes there.)
    boxes.gaara_works(2);
    // With a key for everything: what its machines start from is made, a job of its plan's largest size starts from it.
    assert_eq!(connect(KEY).0, 303);
    assert_eq!((boxes.gaara_kept(), boxes.machines("gaara-sandboxes")), (vec!["superci-runner".to_string()], vec![]));
    assert_eq!(runs("superci/cpu=8/provider=gaara-sandboxes"), (1, 0));
    // Made anew with the next key, its plan known already; gone with the provider.
    assert_eq!((connect(KEY).0, boxes.gaara_kept().len(), plan()), (303, 1, "pro".into()));
    assert!(words(&page("/?p=provider&id=gaara-sandboxes")).contains("The machines SuperCI started, and the snapshot they start from"));
    let (status, _, said) = post(&link, "/runners/remove", &[("cloud", "gaara-sandboxes")]);
    assert!(status == 303, "{status} {}", words(&said));
    assert!(boxes.gaara_kept().is_empty() && kept(&served, "SANDBOX_KEY_GAARA").is_none());
    // And from the command line, by the name of the variable its key is in.
    let (ok, said) = superci(&home, &["runners", "create", "gaara-sandboxes"], None);
    assert!(!ok && said.contains("SUPERCI_GAARA_KEY"), "{said}");
    let (ok, said) = superci(&home, &["runners", "create", "gaara-sandboxes"], Some(KEY));
    assert!(ok && said.contains("gaara-sandboxes runs jobs now.") && boxes.gaara_kept().len() == 1, "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// The plan Gaara says an account is on: one SuperCI does not know changes nothing, and one the control plane does not
/// take is said beside the key, which is kept.
#[test]
fn gaaras_plan_not_kept_is_said_and_its_key_stays() {
    let (served, home) = alone();
    let file = home.join("workspaces/default/sign-ins.json");
    let mut signed_in: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    signed_in["plane"]["Aws"]["url"] = superci_testkit::front(&served.url, |_, target, status, body| if target.starts_with("/settings") { (500, br#"{"error":"the store is down"}"#.to_vec()) } else { (status, body) }).into();
    std::fs::write(&file, signed_in.to_string()).unwrap();
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let page = || words(&part(&link, "/?p=provider&id=gaara-sandboxes&fragment=1").1);
    for (plan, said) in [("trial", false), ("starter", true)] {
        served.github.sandboxes.gaara_on(plan);
        let (status, to, body) = post(&link, "/runners/key", &[("provider", "gaara-sandboxes"), ("token", KEY)]);
        assert!(status == 303 && to == "/?p=provider&id=gaara-sandboxes", "{plan}: {status} {}", words(&body));
        assert_eq!(kept(&served, "SANDBOX_KEY_GAARA").as_deref(), Some(KEY), "{plan}");
        let its = page();
        assert_eq!(its.contains("Gaara Sandboxes is connected, but its plan could not be kept") && its.contains("the store is down"), said, "{plan}: {its}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// Each provider runs a job by its key, in a machine deleted when the job is over (by the sweep, if not then); each is
/// among what a job would take elsewhere, on the page a workflow is set up on, and a queue's runner; GitLab's jobs none
/// of them runs yet.
#[test]
fn each_provider_runs_a_job_and_is_shown_where_a_runner_is_chosen() {
    let (served, home) = alone();
    served.connect_gitlab();
    let boxes = &served.github.sandboxes;
    let all = ["daytona", "e2b", "freestyle", "blaxel", "gaara-sandboxes"];
    for word in all { served.aws.put(&format!("/superci/{PLANE}/{}", superci_core::sandboxes::Sandboxes::of(word).unwrap().secret()), KEY) }
    let state = |key: String| served.store.under(&key).into_iter().next().map(|(_, j)| j).unwrap_or_default();
    // (A call refused at one provider's other addresses is no matter to these.)
    boxes.fail("POST", "/v3/templates", 500);
    let mut left = vec![];
    for word in all {
        let (id, queued) = served.github.queue("build", &format!("superci/provider={word}"), served.now_ms());
        assert_eq!(served.webhook(queued), 202);
        let j = state(format!("job:{id}"));
        assert!(j["state"] == "launched" && j["cloud"] == word, "{word}: {j}");
        let made = boxes.machines(word);
        assert_eq!(made.len(), 1, "{word}: {made:?}");
        assert_eq!(served.webhook(served.github.start(id)), 202);
        assert_eq!(served.webhook(served.github.finish(id, "success", "ok", served.now_ms())), 202);
        assert!(boxes.machines(word).is_empty(), "{word}: {:?}", boxes.machines(word));
        left.push((word, made[0].1.clone()));
    }
    // One of each still there after its job: found by the sweep, and deleted.
    for (word, name) in &left { boxes.put(word, &format!("left-{word}"), name) }
    served.later(11 * 60_000);
    served.upkeep();
    for word in all { assert!(boxes.machines(word).is_empty(), "{word}: {:?}", boxes.machines(word)) }
    // What a job would take on each: said with their prices.
    let (id, queued) = served.github.queue("build", "superci", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    let mut r = ureq::get(&format!("{}/job/log?id={id}", served.url)).header("authorization", &format!("Bearer {}", served.key)).call().unwrap();
    let log: serde_json::Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap();
    for word in all { assert!(log["estimates"].as_array().is_some_and(|e| e.iter().any(|x| x["row"] == word && x["usd_per_minute"].as_f64().is_some_and(|u| u > 0.0))), "{word}: {log}") }
    // A GitLab job: said why not.
    let (id, pending) = served.gitlab.pending("test", &["superci/provider=freestyle"], served.now_ms());
    assert!(served.gitlab_webhook(pending) < 300);
    let j = state(format!("job:gl{id}"));
    assert!(j["error"].as_str().is_some_and(|e| e.contains("Freestyle runs no GitLab jobs yet")), "{j}");
    // A queue of its own, with a provider for its runner.
    let (ok, said) = superci(&home, &["queues", "create", "heavy-2"], None);
    assert!(ok, "{said}");
    let (ok, said) = superci(&home, &["runners", "order", "freestyle", "--queue=heavy-2"], None);
    assert!(ok && said.contains("reestyle"), "{said}");
    // In the dashboard: its key replaced (no template made anew is spoken of), and in the machine picker.
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let its = words(&part(&link, "/?p=provider&id=e2b&fragment=1").1);
    assert!(its.contains("Replace") && !its.contains("about two minutes"), "{its}");
    // The queue's page, by its whole name; a name with what no queue's has is read without it.
    for name in ["heavy-2", "HEAVYheavy-2"] { let its = part(&link, &format!("/?p=queue&name={name}&fragment=1")).1; assert!(its.contains("heavy-2") && !its.contains("No such queue"), "{name}: {}", words(&its)) }
    let setup = part(&link, "/?p=workflows&setup=standard&fragment=1").1;
    for name in ["Daytona", "E2B", "Freestyle", "Blaxel", "Gaara Sandboxes"] { assert!(setup.contains(name), "{name}: {}", words(&setup)) }
    let _ = std::fs::remove_dir_all(&home);
}

/// A key AWS would not keep, one the control plane never shows, an order it does not take and a key AWS would not
/// delete: each said, and what was there before stays.
#[test]
fn a_providers_key_that_could_not_be_kept_or_deleted_is_said() {
    use std::sync::{atomic::{AtomicBool, Ordering::SeqCst}, Arc};
    let (served, home) = alone();
    let taken = Arc::new(AtomicBool::new(false));
    let t = taken.clone();
    let at = superci_testkit::front(&served.url, move |method, target, status, body| {
        if method == "POST" && target.starts_with("/settings") && t.load(SeqCst) { (409, br#"{"error":"changed meanwhile","conflicts":[{"path":["routing","order"],"now":null}]}"#.to_vec()) } else { (status, body) }
    });
    *served.aws.plane_url.lock().unwrap() = at.clone();
    common::kept_at(&home, &at);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let give = || { let (status, _, said) = post(&link, "/runners/key", &[("provider", "freestyle"), ("token", KEY)]); (status, words(&said)) };
    let take = || { let (status, _, said) = post(&link, "/runners/remove", &[("cloud", "freestyle")]); (status, words(&said)) };
    let there = || kept(&served, "SANDBOX_KEY_FREESTYLE").is_some();
    let broken = json_error("InternalServerError", "An internal error occurred. Try again.");
    served.aws.fail("AmazonSSM.PutParameter|SANDBOX_KEY_", 500, &broken, None);
    let (status, said) = give();
    assert!(status >= 400 && said.contains("An internal error occurred") && !there(), "{status} {said}");
    served.aws.fail_none();
    served.aws.fail("AmazonSSM.PutParameter|SANDBOX_KEY_", 200, r#"{"Tier":"Standard","Version":1}"#, None);
    let (status, said) = give();
    assert!(status >= 400 && said.contains("did not show it within twenty seconds") && !there(), "{status} {said}");
    served.aws.fail_none();
    assert_eq!(give().0, 303);
    // (Its order kept, so that it has something to take it out of.)
    assert_eq!(post(&link, "/routing", &[("action", "pool"), ("cloud", "freestyle"), ("current", "freestyle"), ("max", "5"), ("spend", "cap"), ("usd", "10")]).0, 303);
    taken.store(true, SeqCst);
    let (status, said) = take();
    assert!(status >= 400 && said.contains("Changed on another computer meanwhile") && there(), "{status} {said}");
    taken.store(false, SeqCst);
    served.aws.fail("AmazonSSM.DeleteParameter|SANDBOX_KEY_", 500, &broken, None);
    let (status, said) = take();
    assert!(status >= 400 && said.contains("An internal error occurred") && there(), "{status} {said}");
    served.aws.fail_none();
    assert_eq!((take().0, there()), (303, false));
    // Given again, and its place in the order not taken: said.
    taken.store(true, SeqCst);
    let (status, said) = give();
    assert!(status >= 400 && said.contains("Changed on another computer meanwhile"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// From the command line: the key by its variable's name, never printed; E2B's template made first, and its plan's hour.
#[test]
fn the_command_line_keeps_a_providers_key_and_forgets_it() {
    let (served, home) = alone();
    let boxes = &served.github.sandboxes;
    let (ok, said) = superci(&home, &["runners", "create", "e2b"], None);
    assert!(!ok && said.contains("SUPERCI_E2B_KEY") && said.contains("not kept on this machine"), "{said}");
    let (ok, said) = superci(&home, &["runners", "create", "e2b", "--queue=release"], Some(KEY));
    assert!(!ok && said.contains("goes into the default queue"), "{said}");
    let (ok, said) = superci(&home, &["runners", "create", "e2b", "--dry-run", "--json"], Some(KEY));
    assert!(ok && said.contains("SUPERCI_E2B_KEY") && !said.contains(KEY) && kept(&served, "SANDBOX_KEY_E2B").is_none(), "{said}");
    // Its template fails, or is never ready: said, no key kept.
    boxes.fail("POST", "/v3/templates", 500);
    let (ok, said) = superci(&home, &["runners", "create", "e2b"], Some(KEY));
    assert!(!ok && said.contains("E2B: 500 refused") && kept(&served, "SANDBOX_KEY_E2B").is_none(), "{said}");
    boxes.fail_none();
    boxes.template_takes(1000);
    let (ok, said) = superci(&home, &["runners", "create", "e2b"], Some(KEY));
    assert!(!ok && said.contains("not ready in five minutes") && kept(&served, "SANDBOX_KEY_E2B").is_none(), "{said}");
    boxes.template_fails();
    let (ok, said) = superci(&home, &["runners", "create", "e2b"], Some(KEY));
    assert!(!ok && said.contains("the template was not made") && kept(&served, "SANDBOX_KEY_E2B").is_none(), "{said}");
    boxes.template_takes(2);
    let (ok, said) = superci(&home, &["runners", "create", "e2b"], Some(KEY));
    assert!(ok && said.contains("e2b runs jobs now.") && !said.contains(KEY), "{said}");
    assert_eq!(kept(&served, "SANDBOX_KEY_E2B").as_deref(), Some(KEY));
    let (ok, said) = superci(&home, &["accounts", "update", "e2b", "--plan=pro"], None);
    assert!(ok, "{said}");
    let (ok, said) = superci(&home, &["accounts", "update", "e2b", "--monthly-usd=30"], None);
    assert!(ok && said.contains("E2B"), "{said}");
    let (ok, said) = superci(&home, &["runners", "list"], None);
    assert!(ok && said.contains("e2b"), "{said}");
    let (ok, said) = superci(&home, &["runners", "delete", "e2b", "--confirm", "--only-here"], None);
    assert!(!ok && said.contains("machines and key go with it"), "{said}");
    // Its machines not deleted, or not even listed: removed all the same, and said.
    boxes.put("e2b", "sbx1", &format!("superci-{PLANE}-1"));
    boxes.fail("DELETE", "/sandboxes/sbx1", 500);
    let (ok, said) = superci(&home, &["runners", "delete", "e2b", "--confirm"], None);
    assert!(ok && kept(&served, "SANDBOX_KEY_E2B").is_none(), "{said}");
    boxes.fail_none();
    assert!(superci(&home, &["runners", "create", "daytona"], Some(KEY)).0);
    boxes.fail("GET", "app.daytona.io", 500);
    let (ok, said) = superci(&home, &["runners", "delete", "daytona", "--confirm"], None);
    assert!(ok && kept(&served, "SANDBOX_KEY_DAYTONA").is_none(), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Daytona's key with an API address of its own: checked there, kept with it, shown (the address alone) where the key is
/// replaced, and what every later call there is made to; from the command line too.
#[test]
fn a_daytona_key_is_used_at_the_address_it_came_with() {
    const OWN: &str = "https://app.daytona.io/eu/api";
    let (served, home) = alone();
    let boxes = &served.github.sandboxes;
    let secret = || kept(&served, "SANDBOX_KEY_DAYTONA");
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let page = |word: &str| part(&link, &format!("/?p=provider&id={word}&fragment=1")).1;
    let field = |at: &str| format!(r#"name="address" required value="{at}""#);
    assert!(page("daytona").contains(&field("https://app.daytona.io/api")) && !page("e2b").contains(r#"name="address""#));
    let give = |word: &str, address: &str| post(&link, "/runners/key", &[("provider", word), ("token", KEY), ("address", address)]);
    for (word, address) in [("daytona", "http://app.daytona.io/api"), ("daytona", "app.daytona.io"), ("freestyle", OWN)] {
        let (status, _, said) = give(word, address);
        assert!(status == 400 && said.contains("That is not an API address") && secret().is_none(), "{word} {address}: {status} {}", words(&said));
    }
    assert!(boxes.asked.lock().unwrap().is_empty());
    assert_eq!((give("daytona", &format!(" {OWN}/ ")).0, secret()), (303, Some(format!("{KEY} {OWN}"))));
    let its = page("daytona");
    assert!(its.contains(&field(OWN)) && !its.contains(KEY), "{}", words(&its));
    // A job there: every call to that address (the command's, to where its answer says).
    let (_, queued) = served.github.queue("build", "superci/provider=daytona", served.now_ms());
    assert_eq!((served.webhook(queued), boxes.machines("daytona").len()), (202, 1));
    let asked = boxes.asked.lock().unwrap().clone();
    assert!(asked.contains(&format!("POST {OWN}/sandbox")) && asked.iter().all(|a| a.contains(OWN) || a.contains("https://proxy.app.daytona.io/toolbox/")), "{asked:?}");
    // The usual one again: the key alone is kept. From the command line, by --url.
    assert_eq!((give("daytona", "https://app.daytona.io/api").0, secret().as_deref()), (303, Some(KEY)));
    assert!(page("daytona").contains(&field("https://app.daytona.io/api")));
    let (ok, said) = superci(&home, &["runners", "create", "daytona", &format!("--url={OWN}")], Some(KEY));
    assert!(ok && !said.contains(KEY) && secret() == Some(format!("{KEY} {OWN}")), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// A control plane that does not answer, or is too old to keep a key: said, the key nowhere.
#[test]
fn a_control_plane_too_old_for_a_providers_key_is_updated_first() {
    let (served, home) = alone();
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    served.answer_as("0.28.0", &["sandboxes"]);
    let page = words(&part(&link, "/?p=provider&id=daytona&fragment=1").1);
    assert!(page.contains("Update the control plane first"), "{page}");
    let (status, _, said) = post(&link, "/runners/key", &[("provider", "daytona"), ("token", KEY)]);
    assert!(status == 409 && said.contains("Update the control plane first") && kept(&served, "SANDBOX_KEY_DAYTONA").is_none(), "{status} {}", words(&said));
    served.answer_as("", &[]);
    served.down.store(true, std::sync::atomic::Ordering::SeqCst);
    let (status, _, said) = post(&link, "/runners/key", &[("provider", "daytona"), ("token", KEY)]);
    assert!(status == 503 && said.contains("did not answer yet"), "{status} {}", words(&said));
    let _ = std::fs::remove_dir_all(&home);
}

/// Two tabs opened at once each show the provider their own address names, not the one asked for last.
#[test]
fn two_pages_asked_for_at_once_each_show_their_own() {
    let (_served, home) = alone();
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    std::thread::scope(|all| {
        for (word, says) in [("daytona", "https://app.daytona.io/dashboard/keys"), ("e2b", "https://console.e2b.dev/?tab=keys"), ("freestyle", "https://dash.freestyle.sh"), ("blaxel", "https://app.blaxel.ai/profile/security")] {
            let link = &link;
            all.spawn(move || for _ in 0..8 {
                let page = part(link, &format!("/?p=provider&id={word}&fragment=1")).1;
                assert!(page.contains(says) && page.contains(&format!(r#"name="provider" value="{word}""#)), "{word}: {}", words(&page));
            });
        }
    });
}
