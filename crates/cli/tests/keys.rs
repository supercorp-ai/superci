//! Providers reached with an API key of theirs (Daytona, E2B, Freestyle), from the dashboard and the command line: the
//! key checked by the provider, kept in the control plane's secrets and shown nowhere, a job run there, and the key and
//! the machines gone when it is removed.
mod common;
use common::{part, post, words};
use superci_testkit::{sandboxes::KEY, serve, Served, PLANE};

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
    for name in ["SUPERCI_FREESTYLE_KEY", "SUPERCI_E2B_KEY", "SUPERCI_DAYTONA_KEY"] { match key { Some(k) => c.env(name, k), None => c.env_remove(name) }; }
    let o = c.output().unwrap();
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
}

#[test]
fn a_provider_is_connected_by_its_key_runs_a_job_and_is_removed_with_its_machines() {
    let (served, home) = alone();
    let boxes = &served.github.sandboxes;
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_VIEWS_S", "0"), ("SUPERCI_PAUSE_MS", "1")]);
    let page = |at: &str| part(&link, &format!("{at}&fragment=1")).1;
    // Offered beside every other provider, a step to its page; the page asks for the key.
    let offered = page("/?p=providers");
    for word in ["daytona", "e2b", "freestyle"] { assert!(offered.contains(&format!(r#"href="/?p=provider&id={word}">Connect"#)), "{word}: {}", words(&offered)) }
    let asks = page("/?p=provider&id=freestyle");
    assert!(asks.contains(r#"action="/runners/key""#) && asks.contains("https://dash.freestyle.sh") && words(&asks).contains("Never shown again, never given to a job."), "{}", words(&asks));
    assert!(words(&page("/?p=provider&id=daytona")).contains("write:sandboxes and delete:sandboxes") && words(&page("/?p=provider&id=e2b")).contains("about two minutes"));
    // Not one the provider takes, not one at all, no such provider: nothing kept, and the key not said back.
    for (provider, token, says) in [("freestyle", "wrong-key", "Freestyle did not accept the key"), ("freestyle", "two words", "That is not an API key"), ("freestyle", " ", "That is not an API key"), ("acme", KEY, "Unknown provider")] {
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
    let (status, to, said) = post(&link, "/runners/remove", &[("cloud", "freestyle"), ("stop", "on")]);
    assert!(status == 303 && to == "/?p=routing", "{status} {to} {}", words(&said));
    assert_eq!(boxes.machines("freestyle"), [("vmother".to_string(), "superci-another-1".to_string())]);
    assert!(kept(&served, "SANDBOX_KEY_FREESTYLE").is_none());
    assert!(page("/?p=provider&id=freestyle").contains(r#"action="/runners/key""#));
    // Connected again: back in the order, where one removed would otherwise stay out.
    assert_eq!(post(&link, "/runners/key", &[("provider", "freestyle"), ("token", KEY)]).0, 303);
    let order = || serde_json::from_str::<serde_json::Value>(&served.store.0.lock().unwrap()["settings"]).unwrap()["routing"]["order"].as_array().unwrap().iter().map(|p| p["cloud"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(order(), ["freestyle"]);
    // Limits: an amount for it and for its account, not free only.
    assert_eq!(post(&link, "/routing", &[("action", "pool"), ("cloud", "freestyle"), ("current", "freestyle"), ("max", "3"), ("spend", "cap"), ("usd", "20")]).0, 303);
    let (status, _, said) = post(&link, "/routing", &[("action", "pool"), ("cloud", "freestyle"), ("current", "freestyle"), ("max", ""), ("spend", "free")]);
    assert!(status == 400 && said.contains("Free only is not for this one yet"), "{status} {}", words(&said));
    // (The job whose machine was stopped is still running, as far as GitHub has said.)
    let its = words(&page("/?p=provider&id=freestyle"));
    assert!(its.contains("1 of 3"), "{its}");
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
