//! Gitea's jobs, through the control plane and the CLI as they run (Gitea itself: `superci_testkit::Gitea`): a job's
//! life on a computer of one's own, a queue's rules asked before and after a runner takes its job, a job run again, one
//! nothing can run, what Gitea's events did not tell, and the commands that connect one and switch its repositories on.
mod common;
use serde_json::{json, Value};
use superci_core::plane::{standard_queue, Config, Pool};
use superci_testkit::{gitea, serve, Served, PLANE};

fn ask(served: &Served, method: &str, path: &str, key: Option<&str>, body: Value) -> (u16, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let url = format!("{}{path}", served.url);
    let auth = key.map(|k| format!("Bearer {k}")).unwrap_or_default();
    let mut r = if method == "GET" { agent.get(&url).header("authorization", &auth).call() } else { agent.post(&url).header("authorization", &auth).send(body.to_string()) }.unwrap();
    (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
}

fn repos(served: &Served, change: Value) -> (u16, String) { ask(served, "POST", "/gitea/repos", Some(&served.key), change) }

/// A control plane with a runner of computers alone in its order, Gitea connected and `acme/app` switched on, and one
/// computer joined: with that computer's key.
fn with_computer(more: impl Fn(&mut Config) + Send + 'static) -> (Served, String) {
    let served = serve(move |c| {
        c.records = serde_json::from_value(json!({ "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "computers", "account": "computers" }] })).unwrap();
        c.routing.order = vec![Pool::of("computers"), Pool { off: true, ..Pool::of("cloudflare") }];
        more(c);
    });
    served.connect_gitea();
    assert_eq!(repos(&served, json!({ "gitea": "", "repo": gitea::PATH, "enabled": true })).0, 200);
    let parsed = |(status, said): (u16, String)| { assert_eq!(status, 200, "{said}"); serde_json::from_str::<Value>(&said).unwrap() };
    let j = parsed(ask(&served, "POST", "/hosts/join", None, json!({ "name": "build-box", "os": "linux", "arch": "x64", "cpus": 16, "memory_mb": 65536, "version": "0.36.0" })));
    parsed(ask(&served, "POST", "/hosts/approve", Some(&served.key), json!({ "code": j["code"], "runner": "computers" })));
    let key = parsed(ask(&served, "POST", "/hosts/join/poll", None, json!({ "code": j["code"], "device": j["device"] })))["key"].as_str().unwrap().to_string();
    hello(&served, &key, &[]);
    (served, key)
}

/// The computer asks, saying what it runs: the jobs it is given.
fn hello(served: &Served, key: &str, running: &[&str]) -> Value {
    let (status, said) = ask(served, "POST", "/hosts/hello", Some(key), json!({ "room": { "jobs": 4, "cpus": 16, "memory_mb": 65536, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": running }));
    assert_eq!(status, 200, "{said}");
    serde_json::from_str::<Value>(&said).unwrap()["work"].clone()
}

/// A page's words, once the dashboard has read the control plane: its first look takes a moment.
fn read(link: &str, page: &str) -> String {
    for _ in 0..200 {
        let words = common::words(&common::part(link, page).1);
        if !words.contains("Reading your control plane") { return words }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("{page} was not read in ten seconds")
}

fn record(served: &Served, which: &str) -> Value { let key = format!("job:gt{which}"); served.store.under(&key).into_iter().find(|(k, _)| *k == key).map(|(_, j)| j).unwrap_or_default() }

fn sh(script: &str) -> String {
    // (What is written as base64 in it, read.)
    use base64::Engine;
    script.split(|c: char| !(c.is_ascii_alphanumeric() || "+/=".contains(c))).filter(|w| w.len() > 60).filter_map(|w| base64::engine::general_purpose::STANDARD.decode(w).ok()).filter_map(|b| String::from_utf8(b).ok()).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_gitea_job_gets_a_computer_and_a_runner_of_its_own_and_ends_as_gitea_says() {
    let (served, key) = with_computer(|_| {});
    let health: Value = serde_json::from_str(&ask(&served, "GET", "/health", None, json!({})).1).unwrap();
    assert_eq!(health["gitea"], true);
    // Only what the connection's secret signed is heard.
    let (id, (body, signature)) = served.gitea.queue("tests", &["superci"], served.now_ms());
    assert_eq!(served.gitea_webhook((body.clone(), "0".repeat(64))), 401);
    assert!(served.gitea.runners().is_empty() && record(&served, &id.to_string()).is_null());
    assert_eq!(served.gitea_webhook((body.clone(), signature.clone())), 200);
    let j = record(&served, &id.to_string());
    assert!(j["state"] == "launched" && j["provider"] == "gitea" && j["repo"] == "acme/app" && j["cloud"] == "computers" && j["workflow"] == ".gitea/workflows/ci.yml" && j["branch"] == "main", "{j}");
    // One runner, for this repository, one job and one label; told again, the same one.
    assert_eq!(served.gitea_webhook((body, signature)), 200);
    let runners = served.gitea.runners();
    assert!(runners.len() == 1 && runners[0].ephemeral && runners[0].labels == ["superci"] && Some(runners[0].id) == j["runner_id"].as_u64(), "{runners:?} {j}");
    assert!(served.gitea.asked.lock().unwrap().iter().any(|a| a == "POST https://gitea.com/api/v1/repos/acme/app/actions/runners/registration-token"));
    // Its machine is given that runner's own credentials, and never what registers others.
    let work = hello(&served, &key, &[]);
    let script = work[0]["work"]["script"].as_str().unwrap();
    let (told, inside) = (work.to_string(), sh(script));
    assert!(inside.contains(&format!("gitea-runner-token-for-tests-{}", runners[0].id)) && inside.contains(r#""ephemeral":true"#) && inside.contains("superci:docker://docker.gitea.com/runner-images:ubuntu-"), "{script}\n{inside}");
    for secret in [gitea::REGISTRATION, gitea::TOKEN, gitea::HOOK_SECRET] { assert!(!told.contains(secret) && !inside.contains(secret)) }
    // (A queue that takes every run: nothing stands before Docker.)
    assert!(!script.contains("gate.py") && script.contains("dl.gitea.com/gitea-runner/"), "{script}");
    let name = j["runner"].as_str().unwrap().to_string();
    hello(&served, &key, &[&name]);
    let (took, begun) = served.gitea.take(runners[0].id, served.now_ms()).unwrap();
    assert!(took == id && served.gitea_webhook(begun) == 200);
    assert_eq!(record(&served, &id.to_string())["state"], "running");
    served.later(60_000);
    assert_eq!(served.gitea_webhook(served.gitea.finish(id, "success", "line one\nall good\n", served.now_ms())), 200);
    let j = record(&served, &id.to_string());
    assert!(j["state"] == "done" && j["conclusion"] == "success" && served.gitea.runners().is_empty() && served.store.under("gtrunner:").is_empty(), "{j}");
    // Its log, and its page at Gitea, whose number for a run is not the run's id.
    let home = common::home(&served);
    let (code, said) = common::json(&home, &["jobs", "retrieve", &id.to_string()]);
    assert!(code == 0 && said.to_string().contains("all good") && said.to_string().contains(&format!("{}/jobs/{id}", j["web"].as_str().unwrap())), "{said}");
    let (_child, link) = common::dashboard(&home);
    let page = common::part(&link, &format!("/?p=job&id={id}&gl=gt--0&fragment=1")).1;
    assert!(page.contains("Gitea job") && page.contains(&format!("/job/view?id={id}&amp;gl=gt--0")), "{page}");
    assert!(common::part(&link, &format!("/job/view?id={id}&gl=gt--0")).1.contains("all good"));
    // What it took, beside nobody's price: a Gitea has no runners that charge, and no minute of its jobs is billed.
    let said = || { let (code, u) = common::json(&home, &["usage", "retrieve"]); assert_eq!(code, 0, "{u}"); u["usage"].clone() };
    let pages = || ["/?p=overview&fragment=1", "/?p=usage&fragment=1"].map(|p| read(&link, p));
    let lines = || String::from_utf8_lossy(&common::superci(&home, &["usage", "retrieve"]).stdout).to_string();
    let u = said();
    assert!(u["ran"] == 1 && u["billed_minutes"] == 0 && u["host_usd"] == 0.0, "{u}");
    for words in pages() { assert!(words.contains("Gitea bills no minutes") && !words.contains("billable") && !words.contains("would charge") && !words.contains("GitHub"), "{words}") }
    assert!(lines().contains("1.0 machine minutes.") && !lines().contains("GitHub") && !lines().contains("code host"), "{}", lines());
    // One from GitHub beside it: GitHub's alone is counted.
    served.connect_github();
    // (The computer asks again: a minute after it last did, it is not counted on.)
    hello(&served, &key, &[]);
    let (beside, queued) = served.github.queue("build", "superci", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    assert_eq!(served.webhook(served.github.start(beside)), 202);
    served.later(60_000);
    assert_eq!(served.webhook(served.github.finish(beside, "success", "ok", served.now_ms())), 202);
    let u = said();
    assert!(u["ran"] == 2 && u["billed_minutes"].as_u64().is_some_and(|m| m > 0), "{u}");
    // (What the dashboard read last is shown until it has read again.)
    let mut now = pages();
    for _ in 0..200 { if now[0].contains("GitHub") && now[1].contains("GitHub") { break } std::thread::sleep(std::time::Duration::from_millis(100)); now = pages() }
    let [overview, usage] = now;
    assert!(overview.contains("billable min on GitHub") && usage.contains("GitHub billable min") && !format!("{overview}{usage}").contains("Gitea bills"), "{overview}\n{usage}");
    assert!(lines().contains("minutes as GitHub bills them"), "{}", lines());
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_job_that_is_not_ours_or_waits_for_others_or_names_two_labels_starts_nothing() {
    let (served, _) = with_computer(|_| {});
    for labels in [&["ubuntu-latest"][..], &["superci", "gpu"], &[]] {
        let (id, event) = served.gitea.queue("tests", labels, served.now_ms());
        assert_eq!(served.gitea_webhook(event), 200);
        assert!(record(&served, &id.to_string()).is_null(), "{labels:?}");
    }
    // Waiting for another job, or an approval: until Gitea says it is queued.
    let (id, _) = served.gitea.queue("deploy", &["superci"], served.now_ms());
    for status in ["waiting", "pending"] { assert_eq!(served.gitea_webhook(served.gitea.set(id, "status", json!(status))), 200) }
    // An event from before, the job no longer queued by now.
    let (body, signature) = served.gitea.set(id, "status", json!("queued"));
    served.gitea.set(id, "status", json!("waiting"));
    assert_eq!(served.gitea_webhook((body, signature)), 200);
    assert!(record(&served, &id.to_string()).is_null() && served.gitea.runners().is_empty());
    // Not of a job at all.
    let body = br#"{"ref":"refs/heads/main"}"#.to_vec();
    let signature = superci_core::crypto::hex(&superci_core::crypto::hmac_sha256(gitea::HOOK_SECRET.as_bytes(), &body));
    assert_eq!(served.gitea_webhook((body, signature)), 200);
}

/// A queue for `main` alone, and no fork's: a job of a fork's pull request is refused before any machine is asked for,
/// and its run cancelled; a job of `main` runs, its machine's Docker behind the gate. The runner took another job with
/// the label than it was made for (Gitea gives it whichever waits): the gate is told of that one.
#[test]
fn a_refused_job_gets_no_machine_and_one_a_runner_took_all_the_same_is_refused_before_docker() {
    let (served, key) = with_computer(|c| {
        let mut q = standard_queue(&c.routing, &Default::default());
        q.allow.branches = vec!["main".into()];
        q.allow.forks = false;
        c.records.queues = vec![q];
    });
    served.gitea.pull(5, "main", true);
    let run = served.gitea.run("pull_request", "ci.yml@refs/pull/5/head");
    let (fork, event) = served.gitea.queue_in(run, "tests", &["superci"], served.now_ms());
    assert_eq!(served.gitea_webhook(event), 200);
    let j = record(&served, &fork.to_string());
    assert!(j["state"] == "failed" && j["refused"].is_string() && j["error"].as_str().unwrap().contains("its run was cancelled at Gitea") && served.gitea.runners().is_empty(), "{j}");
    assert_eq!(served.gitea.job(fork)["conclusion"], "cancelled");
    assert_eq!(hello(&served, &key, &[]), json!([]));
    // One it takes: its machine has the gate, with a link of its own.
    let (main, event) = served.gitea.queue("tests", &["superci"], served.now_ms());
    assert_eq!(served.gitea_webhook(event), 200);
    let j = record(&served, &main.to_string());
    let script = hello(&served, &key, &[])[0]["work"]["script"].as_str().unwrap().to_string();
    let check = format!("/gitea/check?gt={main}&t={}", j["check"].as_str().unwrap());
    assert!(script.contains("gate.py") && script.contains(&check) && sh(&script).contains("unix:///run/superci-docker.sock"), "{script}");
    let asked = || ask(&served, "POST", &check, None, json!({}));
    assert!(asked().1.starts_with("not known yet"), "its runner has no job");
    assert_eq!(ask(&served, "POST", &format!("/gitea/check?gt={main}&t=wrong-wrong-wrong-wrong"), None, json!({})).0, 404);
    assert_eq!(ask(&served, "POST", "/gitea/check", None, json!({})).0, 404);
    // Gitea gives its runner the fork's job, queued again.
    served.gitea.again(fork);
    let runner = served.gitea.runners()[0].id;
    let (took, _) = served.gitea.take(runner, served.now_ms()).unwrap();
    assert_eq!(took, fork);
    let (status, said) = asked();
    assert!(status == 200 && said.starts_with("no: ") && !said.contains('\n'), "{said}");
    assert!(record(&served, &fork.to_string())["refused"].is_string());
    // Gitea does not answer: neither yes nor no.
    served.gitea.fail("GET", "/actions/jobs", 500);
    assert!(asked().1.starts_with("not known yet"));
    served.gitea.fail_none();
    // Its own job, in the end: it may.
    served.gitea.finish(fork, "failure", "", served.now_ms());
    let (other, event) = served.gitea.queue("lint", &["superci"], served.now_ms());
    assert_eq!(served.gitea_webhook(event), 200);
    let its = record(&served, &other.to_string());
    served.gitea.finish(main, "cancelled", "", served.now_ms());
    served.gitea.take(its["runner_id"].as_u64().unwrap(), served.now_ms()).unwrap();
    assert_eq!(ask(&served, "POST", &format!("/gitea/check?gt={other}&t={}", its["check"].as_str().unwrap()), None, json!({})).1, "ok");
}

/// Where Gitea cancels no runs, a refused job waits on, and the runner made for another is given it: refused before Docker,
/// and the other gets a machine of its own at once, under a record of its own.
#[test]
fn a_job_whose_runner_was_given_a_refused_one_gets_another_machine() {
    let (served, key) = with_computer(|c| {
        let mut q = standard_queue(&c.routing, &Default::default());
        q.allow.branches = vec!["main".into()];
        c.records.queues = vec![q];
    });
    served.gitea.version("1.26.2");
    let other = served.gitea.run("push", "ci.yml@refs/heads/other");
    let (refused, event) = served.gitea.queue_in(other, "tests", &["superci"], served.now_ms());
    served.gitea_webhook(event);
    assert!(record(&served, &refused.to_string())["refused"].is_string() && served.gitea.job(refused)["status"] == "queued");
    let (main, event) = served.gitea.queue("tests", &["superci"], served.now_ms());
    served.gitea_webhook(event);
    let first = record(&served, &main.to_string());
    hello(&served, &key, &[]);
    let (took, begun) = served.gitea.take(first["runner_id"].as_u64().unwrap(), served.now_ms()).unwrap();
    assert_eq!(took, refused);
    // (Told twice: asked for once.)
    for _ in 0..2 { assert_eq!(served.gitea_webhook(begun.clone()), 200); }
    let (was, now) = (record(&served, &main.to_string()), record(&served, &format!("{main}-r1")));
    assert!(was["gitea_ran"] == refused && was["state"] == "running" && now["state"] == "launched" && now["runner_id"] != was["runner_id"] && record(&served, &format!("{main}-r2")).is_null(), "{was} {now}");
    served.gitea_webhook(served.gitea.finish(refused, "failure", "", served.now_ms()));
    let was = record(&served, &main.to_string());
    assert!(was["state"] == "done" && was["conclusion"].is_null() && was["error"].as_str().unwrap().contains("another job"), "{was}");
    assert_eq!(record(&served, &refused.to_string())["conclusion"], "failure");
    hello(&served, &key, &[]);
    let (took, begun) = served.gitea.take(now["runner_id"].as_u64().unwrap(), served.now_ms()).unwrap();
    assert!(took == main && served.gitea_webhook(begun) == 200);
    served.gitea_webhook(served.gitea.finish(main, "success", "", served.now_ms()));
    assert_eq!(record(&served, &format!("{main}-r1"))["conclusion"], "success");
}

/// Two jobs with the label, each runner given the other's: each record says how its own job ended.
#[test]
fn two_jobs_that_swap_runners_each_end_as_their_own() {
    let (served, key) = with_computer(|_| {});
    let (one, event) = served.gitea.queue("one", &["superci"], served.now_ms());
    served.gitea_webhook(event);
    let (two, event) = served.gitea.queue("two", &["superci"], served.now_ms());
    served.gitea_webhook(event);
    hello(&served, &key, &[]);
    // (The second's runner asks first, and is given the first.)
    for (of, is) in [(two, one), (one, two)] {
        let (took, begun) = served.gitea.take(record(&served, &of.to_string())["runner_id"].as_u64().unwrap(), served.now_ms()).unwrap();
        assert!(took == is && served.gitea_webhook(begun) == 200);
    }
    served.gitea_webhook(served.gitea.finish(one, "failure", "", served.now_ms()));
    served.gitea_webhook(served.gitea.finish(two, "success", "", served.now_ms()));
    for (id, ended) in [(one, "failure"), (two, "success")] { let j = record(&served, &id.to_string()); assert!(j["state"] == "done" && j["conclusion"] == ended, "{j}"); }
    assert!(record(&served, &format!("{one}-r1")).is_null() && record(&served, &format!("{two}-r1")).is_null());
}

/// Jobs no machine here is for: said, and their run cancelled once nothing else of it runs; where Gitea cancels no
/// runs by its API, left waiting, with that said too.
#[test]
fn a_job_nothing_can_run_has_its_run_cancelled_once_the_others_of_it_are_over() {
    let (served, key) = with_computer(|_| {});
    let run = served.gitea.run("push", "ci.yml@refs/heads/main");
    let (good, event) = served.gitea.queue_in(run, "tests", &["superci"], served.now_ms());
    assert_eq!(served.gitea_webhook(event), 200);
    let (mac, event) = served.gitea.queue_in(run, "mac", &["superci/os=macos"], served.now_ms());
    assert_eq!(served.gitea_webhook(event), 200);
    let j = record(&served, &mac.to_string());
    assert!(j["state"] == "failed" && j["error"].as_str().unwrap().contains("Gitea jobs run in Docker on Linux machines for now, not on macos machines") && j["fail_pending"].is_string() && served.gitea.job(good)["status"] == "queued", "{j}");
    hello(&served, &key, &[]);
    let name = record(&served, &good.to_string())["runner"].as_str().unwrap().to_string();
    served.later(61_000);
    hello(&served, &key, &[&name]);
    served.upkeep();
    assert_eq!(served.gitea.job(mac)["status"], "queued", "its other job has not ended");
    let runner = record(&served, &good.to_string())["runner_id"].as_u64().unwrap();
    let (_, begun) = served.gitea.take(runner, served.now_ms()).unwrap();
    served.gitea_webhook(begun);
    served.gitea_webhook(served.gitea.finish(good, "success", "", served.now_ms()));
    served.later(61_000);
    served.upkeep();
    let j = record(&served, &mac.to_string());
    assert!(served.gitea.job(mac)["conclusion"] == "cancelled" && j["fail_pending"].is_null() && j["error"].as_str().unwrap().ends_with("its run was cancelled at Gitea"), "{j}");
    // From before 28.0, which cancels none.
    served.gitea.version("1.26.2");
    let (gpu, event) = served.gitea.queue("train", &["superci/gpu=a10g"], served.now_ms());
    assert_eq!(served.gitea_webhook(event), 200);
    let j = record(&served, &gpu.to_string());
    assert!(served.gitea.job(gpu)["status"] == "queued" && j["fail_pending"].is_null() && j["error"].as_str().unwrap().contains("until its run is cancelled there"), "{j}");
}

/// Run again at Gitea, a job keeps its id there: each time has a record here of its own.
#[test]
fn a_job_run_again_under_its_id_gets_a_machine_and_a_record_of_its_own() {
    let (served, key) = with_computer(|_| {});
    let (id, event) = served.gitea.queue("tests", &["superci"], served.now_ms());
    served.gitea_webhook(event);
    for time in [String::new(), "-r1".into(), "-r2".into()] {
        let which = format!("{id}{time}");
        let j = record(&served, &which);
        assert_eq!(j["state"], "launched", "{which}: {j}");
        hello(&served, &key, &[]);
        let (_, begun) = served.gitea.take(j["runner_id"].as_u64().unwrap(), served.now_ms()).unwrap();
        served.gitea_webhook(begun);
        served.later(5_000);
        served.gitea_webhook(served.gitea.finish(id, "failure", &format!("time {which}\n"), served.now_ms()));
        assert!(record(&served, &which)["conclusion"] == "failure", "{}", record(&served, &which));
        served.later(5_000);
        assert_eq!(served.gitea_webhook(served.gitea.again(id)), 200);
    }
}

/// Gitea sends each event once: what it did not send is asked for, a job that waits and one that began and ended.
#[test]
fn what_gitea_did_not_tell_is_asked_for() {
    let (served, key) = with_computer(|_| {});
    let (id, _) = served.gitea.queue("tests", &["superci"], served.now_ms());
    served.later(200_000);
    hello(&served, &key, &[]);
    served.upkeep();
    let j = record(&served, &id.to_string());
    assert_eq!(j["state"], "launched", "{j}");
    hello(&served, &key, &[]);
    let name = j["runner"].as_str().unwrap().to_string();
    hello(&served, &key, &[&name]);
    served.gitea.take(j["runner_id"].as_u64().unwrap(), served.now_ms()).unwrap();
    let on = || { for _ in 0..4 { served.later(50_000); hello(&served, &key, &[&name]); } served.upkeep() };
    on();
    assert_eq!(record(&served, &id.to_string())["state"], "running");
    served.gitea.finish(id, "success", "", served.now_ms());
    on();
    let j = record(&served, &id.to_string());
    assert!(j["state"] == "done" && j["conclusion"] == "success", "{j}");
}

/// A computer lost while it ran a job: run again once Gitea says the job failed and its run is over.
#[test]
fn a_job_whose_computer_was_lost_is_run_again_once_its_run_is_over() {
    let (served, key) = with_computer(|_| {});
    let run = served.gitea.run("push", "ci.yml@refs/heads/main");
    let (id, event) = served.gitea.queue_in(run, "tests", &["superci"], served.now_ms());
    let (other, _) = served.gitea.queue_in(run, "elsewhere", &["ubuntu-latest"], served.now_ms());
    served.gitea_webhook(event);
    let j = record(&served, &id.to_string());
    hello(&served, &key, &[]);
    hello(&served, &key, &[j["runner"].as_str().unwrap()]);
    let (_, begun) = served.gitea.take(j["runner_id"].as_u64().unwrap(), served.now_ms()).unwrap();
    served.gitea_webhook(begun);
    served.later(10 * 60_000);
    served.upkeep();
    assert_eq!(record(&served, &id.to_string())["interrupted"], true);
    served.gitea_webhook(served.gitea.finish(id, "failure", "", served.now_ms()));
    assert_eq!(record(&served, &id.to_string())["rerun"]["state"], "pending");
    served.later(61_000);
    served.upkeep();
    assert_eq!(record(&served, &id.to_string())["rerun"]["state"], "pending", "its run goes on");
    served.gitea.finish(other, "success", "", served.now_ms());
    served.later(61_000);
    served.upkeep();
    let j = record(&served, &id.to_string());
    assert!(j["rerun"]["state"] == "asked" && served.gitea.job(id)["status"] == "queued" && j["error"].as_str().unwrap().contains("ran the job again by itself"), "{j}");
}

/// The commands: a Gitea connected (one too old, or a token it refuses, is not), its repositories listed and switched on
/// and off, connected again with the secret its webhooks then have, and disconnected.
#[test]
fn a_gitea_is_connected_switched_on_and_disconnected_from_the_command_line() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let run = |args: &[&str], token: &str| { let o = common::command(&home).args(args).env("SUPERCI_GITEA_TOKEN", token).output().unwrap(); (o.status.code().unwrap(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) };
    let create = ["connections", "create", "gitea", "--url=https://gitea.com"];
    let kept = || served.aws.settings(PLANE).into_iter().find(|(k, _)| k == "GITEA").map(|(_, v)| serde_json::from_str::<Value>(&v).unwrap_or_default());
    assert!(run(&["repositories", "list"], "").1.contains("Gitea is not connected"));
    assert!(run(&create, "").1.contains("SUPERCI_GITEA_TOKEN"));
    assert!(run(&["connections", "create", "gitea"], "t").1.contains("Say where it is"));
    assert!(run(&["connections", "create", "gitea", "--url=http://gitea.com"], "t").1.contains("https://"));
    served.gitea.version("1.25.5");
    let (code, said) = run(&create, gitea::TOKEN);
    assert!(code != 0 && said.contains("1.26.2 or newer") && kept().is_none(), "{said}");
    served.gitea.version("17.0.5+gitea-1.22.0");
    let (code, said) = run(&create, gitea::TOKEN);
    assert!(code != 0 && said.contains("this is Forgejo 17.0.5, not a Gitea") && kept().is_none(), "{said}");
    served.gitea.version("28.5.0");
    assert!(run(&create, "another-token").0 != 0 && kept().is_none());
    let (code, said) = run(&create, gitea::TOKEN);
    assert!(code == 0 && said.contains("Gitea is connected") && !said.contains(gitea::TOKEN), "{said}");
    let secret = kept().unwrap()["hook_secret"].as_str().unwrap().to_string();
    assert!(run(&["connections", "list"], "").1.contains("gitea  https://gitea.com"));
    let (_, listed) = run(&["repositories", "list"], "");
    assert!(listed.contains("off  acme/app") && !listed.contains("acme/docs"), "{listed}");
    let (code, said) = run(&["repositories", "update", "acme/app", "--enabled=true"], "");
    assert!(code == 0 && said.contains("runs-on: superci"), "{said}");
    assert_eq!(served.gitea.hooks(), [(format!("{}/gitea/webhook", served.url), secret.clone())]);
    assert!(run(&["repositories", "list", "--gitea=gitea.com"], "").1.contains("on   acme/app"));
    assert!(run(&["repositories", "list", "--gitea=git.acme.dev"], "").1.contains("Say which Gitea: gitea.com."));
    assert!(run(&["repositories", "update", "app", "--enabled=true"], "").1.contains("OWNER/NAME"));
    // Connected again: the one webhook there is has the new secret.
    assert_eq!(run(&create, gitea::TOKEN).0, 0);
    let again = kept().unwrap()["hook_secret"].as_str().unwrap().to_string();
    assert!(again != secret && served.gitea.hooks() == [(format!("{}/gitea/webhook", served.url), again)], "{:?}", served.gitea.hooks());
    assert_eq!(run(&["repositories", "update", "acme/app", "--enabled=false"], "").0, 0);
    assert!(served.gitea.hooks().is_empty());
    assert_eq!(run(&["repositories", "update", "acme/app", "--enabled=true"], "").0, 0);
    assert!(run(&["connections", "delete", "gitea"], "").1.contains("--confirm"));
    let (code, said) = run(&["connections", "delete", "gitea", "--confirm"], "");
    assert!(code == 0 && served.gitea.hooks().is_empty() && !run(&["connections", "list"], "").1.contains("gitea"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Two Giteas: each is named where there is a choice, by its address or its name, and one is taken out alone.
#[test]
fn of_two_giteas_each_is_said_by_its_address_or_its_name() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let run = |args: &[&str]| { let o = common::command(&home).args(args).env("SUPERCI_GITEA_TOKEN", gitea::TOKEN).output().unwrap(); (o.status.code().unwrap(), format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))) };
    let names = || served.aws.settings(PLANE).into_iter().map(|(k, _)| k).filter(|k| k.starts_with("GITEA")).collect::<Vec<_>>();
    for url in ["https://gitea.com", "https://gitea.com/two/"] { let (code, said) = run(&["connections", "create", "gitea", &format!("--url={url}")]); assert_eq!(code, 0, "{said}") }
    let (first, second) = (names()[0].clone(), names()[1].trim_start_matches("GITEA_").to_string());
    assert!(first == "GITEA" && second.starts_with('g') && second.len() > 3, "{:?}", names());
    let (_, list) = run(&["connections", "list"]);
    assert!(list.contains("gitea  https://gitea.com\n") && list.contains(&format!("gitea  https://gitea.com/two  ({second})")), "{list}");
    // None said: which there are. By its name, by its address; a name that is none's.
    for args in [&["repositories", "list"][..], &["repositories", "update", "acme/app", "--enabled=true"], &["connections", "delete", "gitea", "--confirm"], &["repositories", "list", "--gitea=gnone"], &["connections", "delete", "gitea", "gnone", "--confirm"]] {
        let (code, said) = run(args);
        assert!(code != 0 && said.contains("Say which Gitea: gitea.com, gitea.com/two."), "{args:?}: {said}");
    }
    for which in [second.as_str(), "https://gitea.com/two", "gitea.com"] { let (code, said) = run(&["repositories", "list", &format!("--gitea={which}")]); assert!(code == 0 && said.contains("off  acme/app"), "{which}: {said}") }
    assert_eq!(run(&["repositories", "update", "acme/app", "--enabled=true", &format!("--gitea={second}")]).0, 0);
    assert_eq!(served.gitea.hooks().len(), 1);
    assert!(run(&["repositories", "update", "acme/app", "--enabled=perhaps", "--gitea=gitea.com"]).0 != 0);
    assert!(run(&["repositories", "update", "acme/app", "--gitea=gitea.com", "--enabled"]).1.contains("--enabled needs a value"));
    // Gitea not saying a repository's webhooks; not answering; a person who is an administrator of none.
    served.gitea.fail("GET", "/hooks", 500);
    assert!(run(&["repositories", "list", "--gitea=gitea.com"]).1.contains("?    acme/app"));
    served.gitea.fail("GET", "/user/repos", 500);
    assert!(run(&["repositories", "list", "--gitea=gitea.com"]).0 != 0);
    served.gitea.fail_none();
    // In the dashboard, each by where it is.
    let (_child, link) = common::dashboard(&home);
    let hosts = read(&link, "/?p=repos&manage=1&fragment=1");
    assert!(hosts.contains("Gitea · gitea.com/two") && read(&link, "/?p=planes&fragment=1").contains("Gitea 2 connections"), "{hosts}");
    served.gitea.administers_none();
    assert!(read(&link, &format!("/?p=gitea&g={second}&fragment=1")).contains("No repositories you administer"));
    assert!(run(&["repositories", "list", "--gitea=gitea.com"]).1.contains("No repositories this token's person is an administrator of."));
    // The second taken out: the first stays as it was.
    let (code, said) = run(&["connections", "delete", "gitea", &second, "--confirm"]);
    assert!(code == 0 && names() == ["GITEA"], "{said} {:?}", names());
    let _ = std::fs::remove_dir_all(&home);
}

/// What stops a Gitea from being connected or taken out is said, and nothing is said to be done that was not.
#[test]
fn a_gitea_that_cannot_be_connected_or_taken_out_says_why() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard(&home);
    let words = |(status, _, said): (u16, String, String)| (status, common::words(&said));
    let connect = |token: &str| words(common::post(&link, "/gitea/connect", &[("url", "https://gitea.com"), ("token", token)]));
    read(&link, "/?p=overview&fragment=1");
    // Gitea not answering at all; a token it does not take; AWS not taking the setting.
    served.gitea.fail("GET", "/version", 502);
    let (status, said) = connect(gitea::TOKEN);
    assert!(status == 400 && said.contains("That Gitea cannot be connected") && said.contains("502"), "{status} {said}");
    served.gitea.fail_none();
    // A Forgejo, which says it is one by its version.
    served.gitea.version("17.0.5+gitea-1.22.0");
    let (status, said) = connect(gitea::TOKEN);
    assert!(status == 400 && said.contains("That Gitea cannot be connected") && said.contains("this is Forgejo 17.0.5, not a Gitea"), "{status} {said}");
    served.gitea.version("29.0.0");
    assert_eq!(connect("another").0, 400);
    let denied = superci_testkit::json_error("AccessDeniedException", "User is not authorized to perform: ssm:PutParameter");
    served.aws.fail("AmazonSSM.PutParameter|/GITEA", 400, &denied, None);
    let (status, said) = connect(gitea::TOKEN);
    assert!(status >= 400 && said.contains("not authorized"), "{status} {said}");
    served.aws.fail_none();
    // Connected, and again while Gitea does not take its webhooks' new secret: said.
    assert_eq!(connect(gitea::TOKEN).0, 303);
    assert_eq!(repos(&served, json!({ "gitea": "", "repo": gitea::PATH, "enabled": true })).0, 200);
    served.gitea.fail("GET", "/user/repos", 500);
    served.gitea.fail("GET", "/hooks", 500);
    let (status, said) = connect(gitea::TOKEN);
    assert!(status >= 400, "{status} {said}");
    served.gitea.fail_none();
    // Not taken out where AWS does not take that.
    for what in ["AmazonSSM.PutParameter|/GITEA", "AmazonSSM.DeleteParameter"] { served.aws.fail(what, 400, &denied, None) }
    for which in ["", "gother"] {
        let (status, said) = words(common::post(&link, "/gitea/disconnect", &[("gitea", which)]));
        assert!(status >= 400 && said.contains("not authorized"), "{which}: {status} {said}");
    }
    served.aws.fail_none();
    // Written, and the control plane never showing it: said, not taken as done.
    served.answer_as("0.36.0", &["giteas.*.url"]);
    let (status, said) = connect(gitea::TOKEN);
    assert!(status >= 400 && said.contains("did not show it within twenty seconds"), "{status} {said}");
    // Its token taken back at Gitea since.
    served.gitea.revoke();
    assert_eq!(connect(gitea::TOKEN).0, 400);
    // A control plane from before Gitea: update it first, on the page too.
    served.answer_as("0.35.0", &["giteas"]);
    let (status, said) = connect(gitea::TOKEN);
    assert!(status == 409 && said.contains("Update the control plane first"), "{status} {said}");
    assert!(read(&link, "/?p=gitea&fragment=1").contains("Gitea is not connected"));
    let _ = std::fs::remove_dir_all(&home);
    // One that does not answer: what it has is not known, and nothing is changed.
    let home = common::signed_in(&served);
    let file = home.join("workspaces/default/sign-ins.json");
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace(&served.url, "http://127.0.0.1:1")).unwrap();
    *served.aws.plane_url.lock().unwrap() = "http://127.0.0.1:1".into();
    for args in [&["repositories", "update", "acme/app", "--enabled=true"][..], &["connections", "delete", "gitea", "--confirm"]] {
        let o = common::superci(&home, args);
        let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(!o.status.success() && said.contains("did not answer"), "{args:?}: {said}");
    }
    let _ = std::fs::remove_dir_all(&home);
    // With no control plane at all.
    let account = superci_testkit::Aws::serve();
    let home = common::aws_only(&account);
    let (_child, link) = common::dashboard(&home);
    for path in ["/gitea/connect", "/gitea/repo", "/gitea/disconnect"] { assert!(common::post(&link, path, &[("url", "https://gitea.com"), ("token", "t")]).0 >= 400, "{path}") }
    let _ = std::fs::remove_dir_all(&home);
}

/// A job Gitea says no page of: its pages here say that, rather than link to nowhere.
#[test]
fn a_gitea_job_with_no_page_says_so() {
    let (served, _) = with_computer(|_| {});
    let (id, _) = served.gitea.queue("tests", &["superci"], served.now_ms());
    assert_eq!(served.gitea_webhook(served.gitea.set(id, "html_url", "".into())), 200);
    let run = served.gitea.job(id)["run_id"].as_u64().unwrap();
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard(&home);
    for page in [format!("/?p=job&id={id}&gl=gt--0&fragment=1"), format!("/?p=run&repo=acme/app&id={run}&fragment=1")] {
        let words = read(&link, &page);
        assert!(words.contains("Gitea did not say where its page is."), "{page}: {words}");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// A CI with two Giteas and nothing else moves to another control plane: both go along, one the other had from before
/// goes, and what is no connection of one is not written there.
#[test]
fn giteas_go_along_when_a_ci_moves() {
    let served = serve(|_| {});
    served.connect_gitea();
    served.aws.put(&format!("/superci/{PLANE}/CONTAINERS"), "off");
    let mut two = gitea::Gitea::connection();
    (two["url"], two["id"]) = ("https://gitea.com/two".into(), "gtwo".into());
    served.aws.put(&format!("/superci/{PLANE}/GITEA_gtwo"), &two.to_string());
    // (What the one before says it has, with one whose name can be none.)
    let old = superci_testkit::front(&served.url, |method, target, status, body| {
        let Some(mut v) = (method == "POST" && target.starts_with("/move/export")).then(|| serde_json::from_slice::<Value>(&body).ok()).flatten() else { return (status, body) };
        v["giteas"].as_array_mut().unwrap().push(json!({ "id": "No Name!", "url": "https://git.example.com" }));
        (status, v.to_string().into_bytes())
    });
    *served.aws.plane_url.lock().unwrap() = old.clone();
    let aws = served.aws.clone();
    let new = superci_testkit::serve_as("testplane0002", move |c| c.read_settings(&aws.settings("testplane0002")));
    for (k, v) in new.aws.settings("testplane0002") { served.aws.put(&format!("/superci/testplane0002/{k}"), &v) }
    let mut before = two.clone();
    before["id"] = "gbefore".into();
    for k in ["GITEA_gbefore", "GITEA_gtwo"] { served.aws.put(&format!("/superci/testplane0002/{k}"), &if k == "GITEA_gtwo" { two.to_string() } else { before.to_string() }) }
    new.store.0.lock().unwrap().insert("standby".into(), "1".into());
    let home = common::signed_in(&served);
    let file = home.join("workspaces/default/sign-ins.json");
    let mut kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    kept["plane"]["Aws"]["url"] = old.into();
    kept["planes_more"] = json!([{ "Aws": { "account_id": "111111111111", "region": "us-east-1", "url": new.url, "plane_id": "testplane0002", "label": "superci" } }]);
    kept["key"]["planes"] = json!([PLANE, "testplane0002"]);
    std::fs::write(&file, kept.to_string()).unwrap();
    served.aws.replaying(include_str!("../fixtures/aws/planes/delete.jsonl"), &[("http://new-plane.test", &new.url)]);
    let (_child, link) = common::dashboard_with(&home, &[("SUPERCI_MOVE_PAUSE_MS", "50")]);
    let until = |what: &str, holds: &dyn Fn() -> bool| { let end = std::time::Instant::now() + std::time::Duration::from_secs(60); while !holds() { assert!(std::time::Instant::now() < end, "{what}"); std::thread::sleep(std::time::Duration::from_millis(100)) } };
    until("both listed", &|| common::part(&link, "/?p=planes&inspect=deployments&fragment=1").1.contains(&new.url));
    let page = read(&link, "/?p=move&to=testplane0002&fragment=1");
    assert!(page.contains("Gitea and its webhooks") && !page.contains("GitHub App"), "{page}");
    let dialog = read(&link, "/?p=planes&inspect=deployments&fragment=1");
    assert!(dialog.contains("Gitea and its repositories' webhooks") && !dialog.contains("Your GitHub App and its installations"), "{dialog}");
    let (status, to, said) = common::post(&link, "/plane/move", &[("plane", "testplane0002")]);
    assert!(status == 303 && to == "/?p=planes&inspect=deployments", "{status} {to} {}", common::words(&said));
    until("moved", &|| !served.store.under("moved_to").is_empty());
    let mut there: Vec<String> = served.aws.settings("testplane0002").into_iter().map(|(k, _)| k).filter(|k| k.starts_with("GITEA")).collect();
    there.sort();
    assert_eq!(there, ["GITEA", "GITEA_gtwo"]);
    let _ = std::fs::remove_dir_all(&home);
}

/// A Gitea that makes runners for any number of jobs: its job gets none, and it is said why.
#[test]
fn a_gitea_that_makes_no_runners_for_one_job_runs_none_here() {
    let (served, _) = with_computer(|_| {});
    served.gitea.keeps_runners();
    let (id, event) = served.gitea.queue("tests", &["superci"], served.now_ms());
    served.gitea_webhook(event);
    let it = record(&served, &id.to_string());
    assert!(it["error"].as_str().is_some_and(|e| e.contains("registers no runners for one job alone")) && served.gitea.runners().is_empty(), "{it}");
}

/// In the browser: connected under Repositories with a token made there, a repository turned on and off on its page, a new
/// token given, and disconnected.
#[test]
fn a_gitea_is_connected_and_a_repository_switched_on_and_off_in_the_browser() {
    let Some(mut b) = superci_testkit::Browser::open(1300, 900) else { eprintln!("no Chrome here: skipped"); return };
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_child, link) = common::dashboard(&home);
    let shows = |words: &str| format!("document.querySelector('main') && document.querySelector('main').innerText.includes({})", json!(words));
    let until = |what: &str, holds: &dyn Fn() -> bool| { let end = std::time::Instant::now() + std::time::Duration::from_secs(15); while !holds() { assert!(std::time::Instant::now() < end, "{what}"); std::thread::sleep(std::time::Duration::from_millis(200)) } };
    let secret = || served.aws.settings(PLANE).into_iter().find(|(k, _)| k == "GITEA").and_then(|(_, v)| serde_json::from_str::<Value>(&v).ok()).and_then(|g| g["hook_secret"].as_str().map(str::to_string));
    b.goto(&format!("{link}&p=repos&open=gt-add"));
    b.wait("document.getElementById('gt-add') && document.getElementById('gt-add').open");
    // The link to where tokens are made follows the address typed, and is there for an address alone.
    assert_eq!(b.eval("document.querySelector('#gt-add [data-make]').parentNode.hidden"), true);
    b.fill("#gt-add input[name=url]", "https://gitea.com/");
    b.wait("document.querySelector('#gt-add [data-make]').href === 'https://gitea.com/user/settings/applications' && !document.querySelector('#gt-add [data-make]').parentNode.hidden");
    b.fill("#gt-add input[name=token]", gitea::TOKEN);
    b.eval("document.querySelector('#gt-add form').requestSubmit()");
    // Its page: each repository off until turned on.
    b.wait(&shows("acme/app"));
    b.wait(&shows("No events from Gitea yet"));
    let press = |b: &mut superci_testkit::Browser, words: &str| {
        b.wait(&format!(r#"[...document.querySelectorAll('main form[action="/gitea/repo"] button')].some(x => x.textContent === {0}) && !document.body.classList.contains('busy')"#, json!(words)));
        b.eval(&format!(r#"[...document.querySelectorAll('main form[action="/gitea/repo"] button')].find(x => x.textContent === {0}).click()"#, json!(words)));
    };
    press(&mut b, "Turn on");
    until("the repository on", &|| served.gitea.hooks().len() == 1);
    b.wait(&shows("Its jobs with your label run here"));
    // An event come since: said on its page.
    let (_, event) = served.gitea.queue("tests", &["superci"], served.now_ms());
    assert_eq!(served.gitea_webhook(event), 200);
    let page = || common::words(&common::part(&link, "/?p=gitea&g=&fragment=1").1);
    let heard = || page().contains("1 on · Last event from Gitea");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !heard() && std::time::Instant::now() < end { std::thread::sleep(std::time::Duration::from_millis(200)) }
    assert!(heard(), "{}", page());
    press(&mut b, "Turn off");
    until("the repository off", &|| served.gitea.hooks().is_empty());
    // A new token, given on its page: the same connection, its webhooks' secret a new one.
    let before = secret().unwrap();
    b.wait("!document.body.classList.contains('busy') && document.getElementById('gt-token')");
    b.eval("document.getElementById('gt-token').showModal()");
    b.fill("#gt-token input[name=token]", gitea::TOKEN);
    b.eval("document.querySelector('#gt-token form').requestSubmit()");
    until("the new token kept", &|| secret().is_some_and(|s| s != before));
    // Among the code hosts, with the way to its page; another can be added.
    let hosts = common::part(&link, "/?p=repos&manage=1&fragment=1").1;
    assert!(hosts.contains(r#"href="/?p=gitea&amp;g=""#) && common::words(&hosts).contains("gitea.com · jobs from the repositories you turn on") && hosts.contains("<strong>Another Gitea</strong>"), "{}", common::words(&hosts));
    // Gitea not answering, and one that is not connected: said.
    served.gitea.fail("GET", "/hooks", 500);
    assert!(page().contains("Gitea did not say whether its jobs come here"), "{}", page());
    served.gitea.fail("GET", "/user/repos", 500);
    assert!(page().contains("Gitea did not answer"), "{}", page());
    served.gitea.fail_none();
    b.goto(&format!("{link}&p=gitea&g=other"));
    b.wait(&shows("Gitea is not connected"));
    b.goto(&format!("{link}&p=gitea"));
    b.wait("document.querySelector('main form[action=\"/gitea/disconnect\"] button')");
    b.eval("document.querySelector('main form[action=\"/gitea/disconnect\"] button').click()");
    until("disconnected", &|| secret().is_none());
    let _ = std::fs::remove_dir_all(&home);
}

/// Gitea the one code host there is: a computer, each page that says what is left to do and the commands know that jobs
/// come, and nothing asks for GitHub.
#[test]
fn with_gitea_alone_nothing_says_that_github_is_missing() {
    let (served, key) = with_computer(|c| { (c.app, c.gitlab, c.label) = (None, None, "acmeci".into()); c.more_labels.clear(); });
    let status: Value = serde_json::from_str(&ask(&served, "GET", "/status", Some(&served.key), json!({})).1).unwrap();
    assert!(status["giteas"][0]["url"] == "https://gitea.com" && status["gitlabs"].as_array().is_none_or(|l| l.is_empty()), "{status}");
    let (_, said) = ask(&served, "POST", "/hosts/hello", Some(&key), json!({ "room": { "jobs": 4, "cpus": 16, "memory_mb": 65536, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": [], "lacks": true }));
    let said: Value = serde_json::from_str(&said).unwrap();
    assert!(said["lacks"].as_array().unwrap().iter().all(|l| l["what"] != "github"), "{}", said["lacks"]);
    let home = common::signed_in(&served);
    let o = common::superci(&home, &["repositories", "update", "acme/app", "--enabled=true"]);
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("runs-on: acmeci"), "{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    let (_child, link) = common::dashboard(&home);
    for page in ["/?p=overview&fragment=1", "/?p=repos&fragment=1", "/?p=computers&fragment=1", "/?p=provider&id=computers&fragment=1", "/?p=workflows&fragment=1", "/?p=routing&fragment=1", "/?p=providers&fragment=1"] {
        let words = read(&link, page);
        for asks in ["closest to GitHub", "Connect GitHub or GitLab", "Connect GitHub, GitLab or Gitea", "is not connected to GitHub yet", "Connect a code host, then", "Run from a computer: it has no page"] { assert!(!words.contains(asks), "{page} says \"{asks}\": {words}") }
    }
    // What is left is a first job, by the line a workflow of Gitea's needs.
    let words = read(&link, "/?p=overview&fragment=1");
    assert!(words.contains("Gitea · gitea.com") && words.contains("Run your first job") && words.contains("runs-on: acmeci") && !words.contains("tags: ["), "{words}");
    // Its control plane has its repositories, and says Gitea among what it is connected to.
    let (_, planes) = common::json(&home, &["planes", "list"]);
    assert_eq!(planes["control_planes"][0]["repositories"], true, "{planes}");
    let words = read(&link, "/?p=planes&fragment=1");
    assert!(words.contains("Gitea 1 connection"), "{words}");
    // Stopped: its workflows are to be changed back.
    served.aws.replaying(include_str!("../fixtures/aws/planes/delete.jsonl"), &[("testplane0002", PLANE), ("http://new-plane.test", &served.url)]);
    let (status, _, said) = common::post(&link, "/plane/leave", &[("confirm", "superci")]);
    let said = common::words(&said);
    assert!(status == 200 && said.contains("SuperCI is stopped") && said.contains("Change runs-on back in your workflows") && !said.contains("GitHub App"), "{status} {said}");
    let _ = std::fs::remove_dir_all(&home);
}

/// Stopping SuperCI: Gitea's webhooks and runners go.
#[test]
fn leaving_takes_the_webhooks_and_the_runners_out() {
    let (served, _) = with_computer(|_| {});
    let (_, event) = served.gitea.queue("tests", &["superci"], served.now_ms());
    served.gitea_webhook(event);
    assert!(served.gitea.hooks().len() == 1 && served.gitea.runners().len() == 1);
    let (status, said) = ask(&served, "POST", "/leave", Some(&served.key), json!({}));
    assert!(status == 200 && said.contains(r#""gitea_repos":1"#) && said.contains(r#""gitea_runners":1"#), "{said}");
    assert!(served.gitea.hooks().is_empty() && served.gitea.runners().is_empty());
}
