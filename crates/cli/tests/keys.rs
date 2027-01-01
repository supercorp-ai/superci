//! Providers reached with an API key of theirs (Daytona, E2B, Freestyle, Blaxel, Microsandbox), from the dashboard and the command line: the
//! key checked by the provider, kept in the control plane's secrets and shown nowhere, a job run there, and the key and
//! the machines gone when it is removed.
mod common;
use common::{part, post, words};
use superci_testkit::{json_error, sandboxes::KEY, serve, Served, PLANE};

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
    for name in ["SUPERCI_FREESTYLE_KEY", "SUPERCI_E2B_KEY", "SUPERCI_DAYTONA_KEY", "SUPERCI_BLAXEL_KEY", "SUPERCI_MICROSANDBOX_KEY"] { match key { Some(k) => c.env(name, k), None => c.env_remove(name) }; }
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
    for word in ["daytona", "e2b", "freestyle", "blaxel", "microsandbox"] { assert!(offered.contains(&format!(r#"href="/?p=provider&id={word}">Connect"#)), "{word}: {}", words(&offered)) }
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

/// Each provider runs a job by its key, in a machine deleted when the job is over (by the sweep, if not then); each is
/// among what a job would take elsewhere, on the page a workflow is set up on, and a queue's runner; GitLab's jobs none
/// of them runs yet.
#[test]
fn each_provider_runs_a_job_and_is_shown_where_a_runner_is_chosen() {
    let (served, home) = alone();
    served.connect_gitlab();
    let boxes = &served.github.sandboxes;
    let all = ["daytona", "e2b", "freestyle", "blaxel", "microsandbox"];
    for word in all { served.aws.put(&format!("/superci/{PLANE}/SANDBOX_KEY_{}", word.to_uppercase()), KEY) }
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
    for name in ["Daytona", "E2B", "Freestyle", "Blaxel", "Microsandbox"] { assert!(setup.contains(name), "{name}: {}", words(&setup)) }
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

/// Microsandbox's key: kept once its account's sandboxes are as large as a job, refused for a free trial's, and where
/// Microsandbox does not say how large they may be.
#[test]
fn a_microsandbox_key_is_kept_only_where_a_job_fits() {
    let (served, home) = alone();
    let boxes = &served.github.sandboxes;
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let page = || words(&part(&link, "/?p=provider&id=microsandbox&fragment=1").1);
    let asks = page();
    assert!(asks.contains("up to 16 CPU and 16 GB (32 and 32 on its Teams plan)") && asks.contains("needs the Builder plan"), "{asks}");
    let give = || { let (status, _, said) = post(&link, "/runners/key", &[("provider", "microsandbox"), ("token", KEY)]); (status, words(&said)) };
    // A control plane from before it: asked to be updated, where one of the four it knows is taken as ever.
    served.answer_as("0.36.0", &["takes_keys_of"]);
    let (status, said) = give();
    assert!(status == 409 && said.contains("Update the control plane first") && page().contains("Update the control plane first"), "{status} {said}");
    assert!(!words(&part(&link, "/?p=provider&id=freestyle&fragment=1").1).contains("Update the control plane first"));
    served.answer_as("", &[]);
    boxes.on_trial(true);
    let (status, said) = give();
    assert!(status == 400 && said.contains("too small for jobs") && said.contains("at most 1024 MiB of memory"), "{status} {said}");
    boxes.on_trial(false);
    boxes.fail("GET", "/v1/quotas", 502);
    let (status, said) = give();
    assert!(status == 400 && said.contains("did not say what this account may run") && said.contains("Microsandbox: 502 refused. The key is not kept."), "{status} {said}");
    assert!(kept(&served, "SANDBOX_KEY_MICROSANDBOX").is_none());
    boxes.fail_none();
    assert_eq!(give().0, 303);
    assert_eq!(kept(&served, "SANDBOX_KEY_MICROSANDBOX").as_deref(), Some(KEY));
    // From the command line as well, its key in a variable of its own.
    let (ok, said) = superci(&home, &["runners", "delete", "microsandbox", "--confirm"], None);
    assert!(ok && kept(&served, "SANDBOX_KEY_MICROSANDBOX").is_none(), "{said}");
    let (ok, said) = superci(&home, &["runners", "create", "microsandbox"], Some(KEY));
    assert!(ok && kept(&served, "SANDBOX_KEY_MICROSANDBOX").as_deref() == Some(KEY), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Two tabs opened at once each show the provider their own address names, not the one asked for last.
#[test]
fn two_pages_asked_for_at_once_each_show_their_own() {
    let (_served, home) = alone();
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    std::thread::scope(|all| {
        for (word, says) in [("daytona", "https://app.daytona.io/dashboard/keys"), ("e2b", "https://console.e2b.dev/?tab=keys"), ("freestyle", "https://dash.freestyle.sh"), ("blaxel", "https://app.blaxel.ai/profile/security"), ("microsandbox", "https://dashboard.microsandbox.dev/api-keys")] {
            let link = &link;
            all.spawn(move || for _ in 0..8 {
                let page = part(link, &format!("/?p=provider&id={word}&fragment=1")).1;
                assert!(page.contains(says) && page.contains(&format!(r#"name="provider" value="{word}""#)), "{word}: {}", words(&page));
            });
        }
    });
}
