//! Jobs on your own computers, as the control plane places them: a job goes to a computer of a runner in its queue
//! that is on and has room for it, as an offer that computer takes once, on its next ask, with its runner's
//! single-use config; one not taken in time goes to the next runner; a computer that stops answering is lost, as a
//! spot machine taken back, and told to stop the job when it comes back. (The computer's own side, `superci-host`,
//! is tested in its crate; here it is played by its requests.)
mod common;
use serde_json::{json, Value};
use superci_testkit::{serve, Served};

fn ask(served: &Served, path: &str, key: Option<&str>, body: Value) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.post(&format!("{}{path}", served.url));
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    let mut r = r.send(body.to_string()).unwrap();
    (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap_or_default())
}

/// A control plane whose CI has the runner of computers `computers`, in its order before what is after it (`cloudflare`: its own containers).
fn with_order(order: &[&str]) -> Served { with_order_and(order, |_| {}) }

/// The same, with more set.
fn with_order_and(order: &[&str], more: impl Fn(&mut superci_core::plane::Config) + Send + 'static) -> Served {
    let served = serve(ordered(order, more));
    served.connect_github();
    served
}

/// Its settings: the runner of computers, and the order.
fn ordered(order: &[&str], more: impl Fn(&mut superci_core::plane::Config) + Send + 'static) -> impl Fn(&mut superci_core::plane::Config) + Send + 'static {
    let order: Vec<String> = order.iter().map(|o| o.to_string()).collect();
    move |c| {
        more(c);
        c.records = serde_json::from_value(json!({ "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "computers", "account": "computers" }] })).unwrap();
        // (Cloudflare, its own containers, turned off unless in the order: the default queue would take it after.)
        c.routing.order = order.iter().map(|o| superci_core::plane::Pool::of(o)).collect();
        if !order.iter().any(|o| o == "cloudflare") { c.routing.order.push(superci_core::plane::Pool { off: true, ..superci_core::plane::Pool::of("cloudflare") }) }
    }
}

/// A computer of `arch` joined to `computers`: its key and id.
fn joined(served: &Served, arch: &str) -> (String, String) { joined_as(served, "linux", arch) }

fn joined_as(served: &Served, os: &str, arch: &str) -> (String, String) {
    let (_, j) = ask(served, "/hosts/join", None, json!({ "name": "build-box", "os": os, "arch": arch, "cpus": 16, "memory_mb": 65536, "version": "0.23.0" }));
    assert_eq!(ask(served, "/hosts/approve", Some(&served.key), json!({ "code": j["code"], "runner": "computers" })).0, 200);
    let (_, k) = ask(served, "/hosts/join/poll", None, json!({ "code": j["code"], "device": j["device"] }));
    (k["key"].as_str().unwrap().to_string(), k["host"].as_str().unwrap().to_string())
}

/// Room for `jobs` jobs of at most 4 CPUs and 16 GB each, 8 CPUs and 32 GB in all.
fn room(jobs: u32) -> Value { json!({ "jobs": jobs, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }) }

/// The computer asks, saying its room and what it runs: what it is given.
fn hello(served: &Served, key: &str, room: Value, running: &[&str]) -> Value {
    let (status, said) = ask(served, "/hosts/hello", Some(key), json!({ "room": room, "running": running }));
    assert_eq!(status, 200, "{said}");
    said
}

fn job(served: &Served, id: u64) -> Value { served.store.under(&format!("job:{id}")).into_iter().find(|(k, _)| *k == format!("job:{id}")).map(|(_, v)| v).unwrap_or_default() }

/// A job queued with `label`: its id.
fn queued(served: &Served, label: &str) -> u64 {
    let (id, q) = served.github.queue("build", label, served.now_ms());
    assert_eq!(served.webhook(q), 202);
    id
}

#[test]
fn github_sizes_fall_through_without_shrinking_and_a_finishing_vm_gets_one_heartbeat() {
    for (public, memory, expected) in [(true, 16384, "4cpu-16gb"), (false, 8192, "2cpu-8gb"), (true, 8192, "")] {
        let served = with_order_and(&["computers", "cloudflare"], |c| c.routing.public_repos = vec!["acme/app".into()]);
        served.github.set_public(public);
        let (key, _) = joined_as(&served, "macos", "x64");
        let mut r = room(1);
        r["github_sizing"] = true.into();
        r["job_memory_mb"] = memory.into();
        hello(&served, &key, r.clone(), &[]);
        let j = job(&served, queued(&served, "superci"));
        if expected.is_empty() {
            assert_eq!(j["cloud"], "cloudflare", "{j}");
            assert_eq!(j["computer_note"], "build-box gives a job at most 4 CPUs and 8 GB of memory, and this one asks for 4 CPUs and 16 GB", "{j}");
            assert!(served.store.under("hwork:").is_empty());
        } else {
            assert_eq!(j["machine_type"], expected, "{j}");
            let assigned = hello(&served, &key, r, &[]);
            assert_eq!(assigned["work"][0]["cpu"], if public { 4 } else { 2 });
        }
    }
    // No suggestion that the computer was passed over when the first row was always Cloudflare.
    let served = with_order(&["cloudflare", "computers"]);
    let placed = job(&served, queued(&served, "superci"));
    assert_eq!(placed["cloud"], "cloudflare");
    assert!(placed["computer_note"].is_null(), "{placed}");

    // Fail exactly the read of a stopping VM and the write of the waiting job. Neither may
    // register an extra runner or lose the job. Find the operations by name on the first pass.
    use superci_testkit::Fault;
    let mut fail = [None; 4];
    for pass in 0..4 {
        let released = pass != 1;
        let served = with_order(&["computers", "cloudflare"]);
        let (key, _) = joined(&served, "x64");
        hello(&served, &key, room(1), &[]);
        let first = queued(&served, "superci");
        let given = hello(&served, &key, room(1), &[]);
        let name = given["work"][0]["name"].as_str().unwrap();
        hello(&served, &key, room(0), &[name]);
        served.webhook(served.github.start(first));
        served.webhook(served.github.finish(first, "success", "done", served.now_ms()));
        assert_eq!(hello(&served, &key, room(0), &[name])["stop"], json!([name]));
        let jits = || served.github.asked.lock().unwrap().iter().filter(|a| a.contains("generate-jitconfig")).count();
        let before = jits();
        served.arm(fail[pass].map_or(Fault::None, Fault::Store));
        let next = queued(&served, "superci");
        served.aws.faults.stop();
        let ops = served.aws.faults.store_ops();
        if pass == 0 {
            let read = ops.iter().position(|op| op.starts_with("get_many hwork:")).unwrap_or_else(|| panic!("{ops:?}"));
            let write = ops.iter().enumerate().skip(read + 1).find(|(_, op)| **op == format!("swap job:{next}")).unwrap_or_else(|| panic!("{ops:?}")).0;
            fail[2] = Some(read + 1);
            fail[3] = Some(write + 1);
        } else if pass >= 2 {
            assert_eq!(served.aws.faults.fired().len(), 1, "{ops:?}");
        }
        let waiting = job(&served, next);
        assert_eq!(waiting["state"], "waiting", "{waiting}");
        assert_eq!(jits(), before);
        served.later(if pass < 2 { 3000 } else { 21_000 });
        if released { hello(&served, &key, room(1), &[]); }
        served.upkeep();
        let placed = job(&served, next);
        assert_eq!(placed["cloud"], if released { "computers" } else { "cloudflare" }, "{placed}");
        assert_eq!(placed["computer_note"].is_null(), released);
        assert_eq!(jits(), before + 1);
    }
}

#[test]
fn a_job_goes_to_a_computer_with_room_which_takes_it_once_and_stops_it_when_it_ends() {
    let served = with_order(&["computers", "cloudflare"]);
    let (key, host) = joined(&served, "x64");
    assert_eq!(hello(&served, &key, room(2), &[])["work"], json!([]));
    let id = queued(&served, "superci");
    let j = job(&served, id);
    let machine = j["machine_id"].as_str().unwrap().to_string();
    let name = j["runner"].as_str().unwrap().to_string();
    assert!(j["cloud"] == "computers" && j["state"] == "launched" && machine == format!("{host}/{name}") && j["usd_per_hour"] == 0.0 && j["machine_type"] == "4cpu-16gb" && j["computer"] == "build-box", "{j}");
    assert!(served.machines.0.lock().unwrap().is_empty());
    // Taken on its next ask, once: its runner's config, its size, the longest it may run.
    let said = hello(&served, &key, room(2), &[]);
    let work = &said["work"][0];
    assert!(work["name"] == name.as_str() && work["work"]["jit"].is_string() && work["work"]["max_minutes"] == 360 && work["cpu"] == 4 && work["ram_gb"] == 16 && said["ask_s"] == 3, "{said}");
    // Its cache through the computer's own cache node, at the metadata address: the cache's records are a machine's
    // of the computer's own region.
    assert!(work["work"]["script"].as_str().unwrap().contains(&format!("c='{}/cache/", superci_core::hosts::CACHE_NODE)), "{said}");
    let cached = served.store.under("cachem:");
    assert!(cached.len() == 1 && cached[0].1["region"] == format!("host-{host}").as_str() && cached[0].1["arch"] == "x86_64", "{cached:?}");
    // (Artifacts are kept in this control plane's bucket, not the computer's: here, a control plane with none, said.)
    let token = superci_testkit::GitHub::job_token(&json!({ "repository_id": "197814629", "ac": json!([{ "Scope": "refs/heads/main", "Permission": 3 }]).to_string(), "exp": 4_102_444_800u64 }));
    let link = cached[0].0.trim_start_matches("cachem:");
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let said = agent.post(&format!("{}/cache/{link}/artifact-begin", served.url)).send(json!({ "token": token, "name": "report" }).to_string()).unwrap().body_mut().read_to_string().unwrap();
    assert!(said.contains("this control plane has no AWS account"), "{said}");
    assert_eq!(hello(&served, &key, room(1), &[&name])["work"], json!([]));
    // Listed with its room.
    let (_, list) = common_list(&served);
    assert!(list["hosts"][0]["room"]["jobs"] == 1 && list["hosts"][0]["running"] == json!([name]), "{list}");
    // (What it runs said again at once, its room the same: kept all the same.)
    hello(&served, &key, room(1), &[]);
    assert_eq!(common_list(&served).1["hosts"][0]["running"], json!([]));
    // Its version as it says it now (superci-host updated itself since it joined as 0.23.0); one not a version, or
    // none, leaves it as it was.
    let version = |body: Value| { assert_eq!(ask(&served, "/hosts/hello", Some(&key), body).0, 200); common_list(&served).1["hosts"][0]["version"].clone() };
    assert_eq!(version(json!({ "room": room(1), "running": [], "version": "0.24.0-rc.1" })), "0.24.0-rc.1");
    assert_eq!(version(json!({ "room": room(1), "running": [], "version": "0.24.0; rm" })), "0.24.0-rc.1");
    assert_eq!(version(json!({ "room": room(1), "running": [] })), "0.24.0-rc.1");

    // It ran and ended: the computer is told to stop its VM, until it has; then it is forgotten.
    served.webhook(served.github.start(id));
    served.webhook(served.github.finish(id, "success", "done", served.now_ms()));
    assert_eq!(hello(&served, &key, room(1), &[&name])["stop"], json!([name]));
    assert_eq!(hello(&served, &key, room(2), &[])["stop"], json!([]));
    assert!(served.store.under("hwork:").is_empty());
    // What it runs that is none of its own (placed again elsewhere while it was not heard from): stopped.
    assert_eq!(hello(&served, &key, room(1), &["acmeci-elsewhere-1"])["stop"], json!(["acmeci-elsewhere-1"]));

    // A second job, whose VM ended by itself (its runner could not start): forgotten a while after it was taken,
    // and the job placed again.
    let again = queued(&served, "superci");
    let name = job(&served, again)["runner"].as_str().unwrap().to_string();
    assert_eq!(hello(&served, &key, room(2), &[])["work"][0]["name"], name.as_str());
    // (Not running yet a moment after it was taken: kept, its VM still starting.)
    assert_eq!(hello(&served, &key, room(2), &[])["stop"], json!([]));
    assert_eq!(served.store.under("hwork:").len(), 1);
    served.later(16_000);
    hello(&served, &key, room(2), &[]);
    assert!(served.store.under("hwork:").is_empty());
    served.upkeep();
    let j = job(&served, again);
    assert!(j["cloud"] == "cloudflare" && j["error"].is_null() && j["computer"].is_null(), "{j}");

    // Its only runner, whose computer takes it and does not run it three times (its VM ends at once each time): it
    // fails, saying why, rather than being placed there again for good.
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "x64");
    hello(&served, &key, room(2), &[]);
    let id = queued(&served, "superci");
    // (GitHub not answering what the job's state is: not failed there.)
    served.github.fail("GET", "/actions/jobs/", 500, "a bad day");
    for time in 1..=3 {
        let name = job(&served, id)["runner"].as_str().unwrap().to_string();
        assert_eq!(hello(&served, &key, room(2), &[])["work"][0]["name"], name.as_str(), "taken, time {time}");
        served.later(16_000);
        hello(&served, &key, room(2), &[]);
        served.upkeep();
        let j = job(&served, id);
        if time < 3 { assert!(j["cloud"] == "computers" && j["state"] != "failed", "{j}") }
        else { assert!(j["state"] == "failed" && j["error"] == "computers: its computer did not run it, three times", "{j}") }
    }
    served.github.fail_none();
    assert_eq!(hello(&served, &key, room(2), &[])["work"], json!([]));

    // The same, as GitHub has it: queued there still, it fails there too (a failing runner registered for it); not
    // when its record is for another job, of another App this control plane has not, or on GitLab.
    for (edit, failing) in [(json!({}), 1), (json!({ "for_job": 77 }), 0), (json!({ "app_id": 999 }), 0), (json!({ "provider": "gitlab" }), 0)] {
        let served = with_order(&["computers"]);
        let (key, _) = joined(&served, "x64");
        hello(&served, &key, room(2), &[]);
        let id = queued(&served, "superci");
        let jits = || served.github.asked.lock().unwrap().iter().filter(|a| a.contains("generate-jitconfig")).count();
        for time in 1..=3 {
            hello(&served, &key, room(2), &[]);
            served.later(16_000);
            hello(&served, &key, room(2), &[]);
            if time == 3 {
                let mut m = served.store.0.lock().unwrap();
                let k = format!("job:{id}");
                let mut j: Value = serde_json::from_str(&m[&k]).unwrap();
                for (f, v) in edit.as_object().unwrap() { j[f] = v.clone() }
                m.insert(k, j.to_string());
            }
            let before = jits();
            served.upkeep();
            if time == 3 { assert_eq!(jits() - before, failing, "{edit}") }
        }
        let j = job(&served, id);
        assert!(j["state"] == "failed" && j["error"] == "computers: its computer did not run it, three times", "{edit}: {j}");
    }
}

/// A job on a computer has GitHub's cache there when the cache is on and the control plane at an address the computer
/// can trust (https).
#[test]
fn a_computers_job_has_its_cache_only_with_the_cache_on_an_https_control_plane_and_github() {
    // (At an https address, its cache; a GitLab job there has GitLab's own.)
    for (off, public, gitlab, cached) in [(true, None, false, false), (false, Some("http://plane.acme.test"), false, false), (false, Some("https://plane.acme.test"), false, true), (false, None, true, false)] {
        let served = with_order_and(&["computers"], move |c| c.routing.cache.off = off);
        if let Some(p) = public { *served.public.lock().unwrap() = Some(p.into()) }
        let (key, _) = joined(&served, "x64");
        hello(&served, &key, room(2), &[]);
        if gitlab {
            served.connect_gitlab();
            assert_eq!(ask(&served, "/gitlab/projects", Some(&served.key), json!({ "all_on": true })).0, 200);
            let (_, pending) = served.gitlab.pending("tests", &["superci"], served.now_ms());
            served.gitlab_webhook(pending);
        } else { queued(&served, "superci"); }
        let said = hello(&served, &key, room(2), &[]);
        let script = said["work"][0]["work"]["script"].as_str().unwrap_or_default();
        assert!(!script.is_empty() && script.contains("/cache/") == cached && served.store.under("cachem:").is_empty() != cached, "{off} {public:?} {gitlab}: {said}");
    }
}

/// The computers' list, as the CLI reads it.
fn common_list(served: &Served) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.get(&format!("{}/hosts", served.url)).header("authorization", &format!("Bearer {}", served.key)).call().unwrap();
    (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap())
}

#[test]
fn a_job_waits_while_the_computers_are_off_or_busy_and_fails_when_none_could_run_it() {
    // No computer yet; one off; all busy: the job waits, saying why.
    let served = with_order(&["computers"]);
    let id = queued(&served, "superci");
    assert_eq!(job(&served, id)["error"], "waiting: computers has no computers yet");
    let (key, host) = joined(&served, "x64");
    hello(&served, &key, room(0), &[]);
    served.upkeep();
    assert_eq!(job(&served, id)["error"], "waiting: build-box runs as many jobs as it may at once");
    served.later(61_000);
    served.upkeep();
    assert_eq!(job(&served, id)["error"], "waiting: computers has none of its computers on");
    // (Its computer, off, said with the job that waits for it, in the CLI and on its page; on again, not.)
    assert_eq!(common_list(&served).1["hosts"][0]["jobs_waiting"], 1);
    let home = common::signed_in(&served);
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &host]).stdout).to_string();
    assert!(said.contains("Off; 1 job waits for it."), "{said}");
    let (mut child, link) = common::dashboard(&home);
    let page = common::words(&common::part(&link, "/?p=provider&id=computers&fragment=1").1);
    assert!(page.contains("Off · ") && page.contains("1 job waits for it"), "{page}");
    let _ = child.kill();
    hello(&served, &key, room(0), &[]);
    assert!(common_list(&served).1["hosts"][0].get("jobs_waiting").is_none());
    // Room for a job, but not CPUs or memory enough for its machine: busy all the same.
    for (short, of) in [(json!({ "jobs": 1, "cpus": 2, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }), "CPUs (2 left for jobs, 4 needed)"), (json!({ "jobs": 1, "cpus": 8, "memory_mb": 8192, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }), "memory (8 GB left for jobs, 16 GB needed)")] {
        hello(&served, &key, short, &[]);
        served.upkeep();
        assert_eq!(job(&served, id)["error"], format!("waiting: build-box is short of {of}"));
    }
    // Another computer, of another architecture, beside one busy: busy (not one that could never run it).
    let (arm, _) = joined(&served, "arm64");
    hello(&served, &arm, room(2), &[]);
    hello(&served, &key, room(0), &[]);
    served.upkeep();
    assert_eq!(job(&served, id)["error"], "waiting: build-box runs as many jobs as it may at once");
    // On with room: it goes there.
    hello(&served, &key, room(2), &[]);
    served.upkeep();
    assert_eq!(job(&served, id)["cloud"], "computers");

    // Larger than any of its computers gives a job, and one has that much: it fails (Cloudflare, connected though turned off,
    // ends it at GitHub), saying which one could give it more. Larger than any has: it fails, saying that.
    for (label, asks) in [("superci/cpu=8", "8 CPUs"), ("superci/ram=64", "4 CPUs and 64 GB")] {
        let j = job(&served, queued(&served, label));
        assert!(j["state"] == "failed" && j["error"].as_str().unwrap().ends_with(&format!(": Cloudflare is turned off; build-box gives a job at most 4 CPUs and 16 GB of memory, and this one asks for {asks}: give a job more on build-box (SuperCI's Resources, or superci-host's --cpus and --memory-gb)")), "{j}");
    }
    for (label, why) in [("superci/cpu=32", "computers runs at most 4 CPU"), ("superci/ram=128", "computers runs at most 16 GB memory")] {
        let j = job(&served, queued(&served, label));
        assert!(j["state"] == "failed" && j["error"].as_str().unwrap().contains(why), "{j}");
    }
    // A job naming an Ubuntu its computers' image is not: it fails, saying so (a computer that does not say its image's
    // is 24.04, as a superci-host from before it said so); one that says it, it goes there.
    let j = job(&served, queued(&served, "superci/image=ubuntu26"));
    assert!(j["state"] == "failed" && j["error"].as_str().unwrap().contains("no ubuntu26 image (only ubuntu24)"), "{j}");
    let mut r = room(2);
    r["images"] = json!(["ubuntu26"]);
    hello(&served, &key, r, &[]);
    hello(&served, &arm, room(0), &[]);
    let j = job(&served, queued(&served, "superci/image=ubuntu26"));
    assert_eq!(j["cloud"], "computers", "{j}");

    // Its room taken by another job as it was offered: it waits, as for any runner that is full.
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "x64");
    hello(&served, &key, room(1), &[]);
    served.written_meanwhile("host:", 1, |v| v.map(|h| h.replace(r#""jobs":1"#, r#""jobs":0"#)));
    let id = queued(&served, "superci");
    let j = job(&served, id);
    assert!(j["state"] == "waiting" && j["error"] == "waiting: computers has no computer with room for it now", "{j}");
    // (Then a second job, the room of the first taken by its offer: waits for it.)
    hello(&served, &key, room(1), &[]);
    served.upkeep();
    let second = queued(&served, "superci");
    assert_eq!(job(&served, second)["error"], "waiting: build-box runs as many jobs as it may at once");
    // A computer whose take of its job crossed another request's write: takes it on its next ask.
    served.written_meanwhile("hwork:", 1, |v| v.map(|o| format!("{o} ")));
    assert_eq!(hello(&served, &key, room(1), &[])["work"], json!([]));
    assert_eq!(hello(&served, &key, room(1), &[])["work"][0]["name"], job(&served, id)["runner"]);
}

#[test]
fn a_job_not_taken_in_time_goes_to_the_next_runner_and_one_on_a_computer_lost_runs_again() {
    // Not taken within 15 seconds: placed again, the next runner first; the offer withdrawn.
    let served = with_order(&["computers", "cloudflare"]);
    let (key, _) = joined(&served, "x64");
    hello(&served, &key, room(2), &[]);
    let id = queued(&served, "superci");
    assert_eq!(job(&served, id)["cloud"], "computers");
    served.upkeep();
    assert_eq!(job(&served, id)["cloud"], "computers");
    // (Its computer with no room for it now: not taken.)
    assert_eq!(hello(&served, &key, room(0), &[])["work"], json!([]));
    served.later(16_000);
    hello(&served, &key, room(2), &[]);
    served.upkeep();
    let j = job(&served, id);
    assert!(j["cloud"] == "cloudflare" && served.store.under("hwork:").is_empty() && served.machines.0.lock().unwrap().len() == 1, "{j}");
    assert_eq!(hello(&served, &key, room(2), &[])["work"], json!([]));

    // Taken, and the computer stops answering before its job began: placed again elsewhere.
    let (key, _) = joined(&served, "x64");
    hello(&served, &key, room(2), &[]);
    let lost = queued(&served, "superci");
    assert_eq!(job(&served, lost)["cloud"], "computers");
    hello(&served, &key, room(2), &[]);
    served.later(181_000);
    served.upkeep();
    assert_eq!(job(&served, lost)["cloud"], "cloudflare");

    // Taken, begun, and the computer lost: run again once its run has finished, and told to stop it when it comes back.
    let served = with_order(&["computers", "cloudflare"]);
    let (key, _) = joined(&served, "x64");
    hello(&served, &key, room(2), &[]);
    let id = queued(&served, "superci");
    let name = hello(&served, &key, room(2), &[])["work"][0]["name"].as_str().unwrap().to_string();
    served.webhook(served.github.start(id));
    served.upkeep();
    assert!(job(&served, id)["interrupted"].is_null());
    // (Silent two and a half minutes: not lost yet, its job left to it.)
    served.later(150_000);
    served.upkeep();
    assert!(job(&served, id)["interrupted"].is_null());
    served.later(31_000);
    served.upkeep();
    assert_eq!(job(&served, id)["interrupted"], true);
    served.upkeep();
    assert_eq!(hello(&served, &key, room(1), &[&name])["stop"], json!([name]));
    served.webhook(served.github.finish(id, "failure", "lost", served.now_ms()));
    let j = job(&served, id);
    assert!(j["error"].as_str().unwrap().starts_with("its computer stopped answering; SuperCI runs the job again by itself, where the order says") && j["rerun"]["state"] == "pending", "{j}");

    // A computer taken out while its job waits to be taken: lost, placed again.
    let served = with_order(&["computers", "cloudflare"]);
    let (key, host) = joined(&served, "x64");
    hello(&served, &key, room(2), &[]);
    let id = queued(&served, "superci");
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    assert_eq!(agent.delete(&format!("{}/hosts/{host}", served.url)).header("authorization", &format!("Bearer {}", served.key)).call().unwrap().status().as_u16(), 200);
    served.upkeep();
    assert_eq!(job(&served, id)["cloud"], "cloudflare");
}

/// A run from a computer has only its control plane to notice that a job's computer is gone (GitHub notices a runner of
/// its own): the job is over at once and started again, once, saying why. Its computer lost, or back without the job; one
/// at its longest time is ended, and not started again.
#[test]
fn a_run_from_a_computers_job_whose_computer_is_lost_or_runs_it_no_more_is_started_again_once() {
    let served = with_order_and(&["computers"], |c| c.routing.max_minutes = Some(20));
    let (key, _) = joined(&served, "x64");
    let made = || {
        let workflow = "jobs:\n  build:\n    runs-on: superci\n    steps:\n      - run: make\n";
        let (status, said) = ask(&served, "/runs", Some(&served.run_key), json!({ "workflow": workflow, "path": ".github/workflows/ci.yml", "repository": "acme/app", "ref": "refs/heads/main", "sha": "0".repeat(40), "actor": "someone", "event_name": "push" }));
        assert_eq!(status, 200, "{said}");
        format!("run:{}", said["run_id"].as_str().unwrap())
    };
    let first = |run: &str| served.store.under(run).into_iter().find(|(k, _)| k == run).map(|(_, v)| v["jobs"][0].clone()).unwrap();
    let id = |j: &Value| j["job_id"].as_str().unwrap_or_default().parse::<u64>().unwrap_or_default();
    // Its computer takes it and its runner begins it, as a real one does; its machine's name.
    let begins = |run: &str| {
        let taken = hello(&served, &key, room(2), &[])["work"][0]["name"].as_str().unwrap().to_string();
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        for line in include_str!("../../core/tests/fixtures/runner/runner-requests.jsonl").lines().take(20) {
            let r: Value = serde_json::from_str(line).unwrap();
            let path = r["path"].as_str().unwrap().trim_start_matches("/runner/server");
            let at = ureq::http::Request::builder().method(r["method"].as_str().unwrap()).uri(format!("{}/runner/{}{path}", served.url, first(run)["token"].as_str().unwrap()));
            agent.run(at.body(r["request"].as_str().unwrap().to_string()).unwrap()).unwrap();
        }
        let j = job(&served, id(&first(run)));
        assert!(j["state"] == "running" && j["seen_in_progress"] == true && j["runner"] == *taken, "{j}");
        taken
    };

    // Not heard from for three minutes in the middle of its job: over, and started again; told to stop it once back.
    hello(&served, &key, room(2), &[]);
    let run = made();
    let (was, name) = (id(&first(&run)), begins(&run));
    served.later(150_000);
    served.upkeep();
    assert_eq!(job(&served, was)["state"], "running");
    served.later(31_000);
    served.upkeep();
    let (j, again) = (job(&served, was), first(&run));
    assert!(j["state"] == "failed" && j["ended_ms"].is_u64() && j["error"] == "its computer stopped answering; SuperCI starts the job again by itself, where the order says", "{j}");
    assert!(again["state"] == "started" && id(&again) != was && again["restarted"] == json!({ "job_id": was.to_string(), "why": "its computer stopped answering" }), "{again}");
    assert_eq!(hello(&served, &key, room(1), &[&name])["stop"], json!([name]));
    served.upkeep();

    // Back at once, and without it (started again, or its machine died): the same, but for a job started again already.
    let name = begins(&run);
    served.later(16_000);
    hello(&served, &key, room(2), &[&name]);
    served.upkeep();
    assert_eq!(first(&run)["state"], "started");
    hello(&served, &key, room(2), &[]);
    served.upkeep();
    assert!(first(&run)["state"] == "done" && first(&run)["result"] == "failure", "{}", first(&run));
    let run = made();
    let was = id(&first(&run));
    begins(&run);
    served.later(16_000);
    hello(&served, &key, room(2), &[]);
    served.upkeep();
    assert!(id(&first(&run)) != was && first(&run)["restarted"]["why"] == "its computer does not run it any more", "{}", first(&run));

    // Ended by its computer at its longest time: over soon after, saying that, and not started again.
    hello(&served, &key, room(2), &[]);
    let run = made();
    let (was, name) = (id(&first(&run)), begins(&run));
    for _ in 0..10 { served.later(120_000); hello(&served, &key, room(2), &[&name]); }
    hello(&served, &key, room(2), &[]);
    served.upkeep();
    assert!(job(&served, was)["state"] == "running" && id(&first(&run)) == was, "{}", job(&served, was));
    served.later(301_000);
    hello(&served, &key, room(2), &[]);
    served.upkeep();
    assert!(job(&served, was)["error"] == "it ran past its longest time (20 minutes), and its machine was ended" && first(&run)["result"] == "failure" && id(&first(&run)) == was, "{} {}", job(&served, was), first(&run));
}

/// `image=ios` names a folder of the job's repository, which the computer reads and makes itself: the job goes to one
/// that makes images on what the job runs on, first to one that has this image, and is told as such: the runner's
/// config beside the script and not in it, and the queue's check asked by the computer before anything runs.
#[test]
fn a_job_with_an_image_of_its_repository_goes_to_a_computer_that_makes_images() {
    let served = with_order(&["computers"]);
    let (old, _) = joined(&served, "x64");
    let makes = |on: &[&str]| { let mut r = room(2); r["own_images"] = json!(on); r };
    let said = |key: &str, room: Value, images: Value| { let (status, v) = ask(&served, "/hosts/hello", Some(key), json!({ "room": room, "running": [], "images": images })); assert_eq!(status, 200, "{v}"); v };
    // A computer whose superci-host makes none (an earlier version, or no space for one): the job has nowhere to run.
    hello(&served, &old, room(2), &[]);
    let none = queued(&served, "superci/image=ios");
    let j = job(&served, none);
    assert!(j["state"] == "failed" && j["error"].as_str().unwrap().contains("no images made from a repository's folder (image=ios)"), "{j}");
    // (What this control plane knows no such base by is left out of its room.)
    let (new, host) = joined(&served, "x64");
    said(&new, makes(&["ubuntu-26.04", "ubuntu-99.04"]), json!([]));
    let kept = served.store.under(&format!("host:{host}"))[0].1.clone();
    assert_eq!(kept["room"]["own_images"], json!(["ubuntu-26.04"]));
    // On another Ubuntu than the computer's: not there.
    let other = queued(&served, "superci/image=ios/os=ubuntu-24.04");
    assert!(job(&served, other)["error"].as_str().unwrap().contains("no images made on ubuntu"), "{}", job(&served, other));
    // The computer that makes them is given it.
    let id = queued(&served, "superci/image=ios");
    let name = job(&served, id)["runner"].as_str().unwrap().to_string();
    assert_eq!(said(&old, room(2), json!([]))["work"], json!([]));
    let work = said(&new, makes(&["ubuntu-26.04"]), json!([]))["work"][0].clone();
    let (told, script) = (&work["work"], work["work"]["script"].as_str().unwrap());
    let jit = told["jit"].as_str().unwrap();
    assert!(work["name"] == name.as_str() && told["image"] == "ios" && told["repo"].is_string() && told.get("check").is_none(), "{work}");
    assert!(script.contains("superci-job") && script.contains("$SUPERCI_JOB") && !script.contains("run.sh --jitconfig") && !script.contains(jit), "{script}");

    // Two that make images, one of which has this one already, of this repository: that one, though the other joined first.
    let (third, there) = joined(&served, "x64");
    let ios = json!([{ "name": "ios", "repo": told["repo"], "commit": "0f1e", "id": "aa11", "made_ms": 5, "seconds": 90, "bytes": 1024 }]);
    said(&third, makes(&["ubuntu-26.04"]), ios.clone());
    let id = queued(&served, "superci/image=ios");
    assert!(job(&served, id)["machine_id"].as_str().unwrap().starts_with(&format!("{there}/")), "{}", job(&served, id));
    let list = common_list(&served).1;
    assert_eq!(list["hosts"].as_array().unwrap().iter().filter_map(|h| h.get("images")).collect::<Vec<_>>(), [&ios]);
    // Another repository's image by the same name is not this one: placed as with none.
    said(&third, makes(&["ubuntu-26.04"]), json!([{ "name": "ios", "repo": "acme/other", "id": "bb22", "making": { "line": 2, "of": 5, "said": "RUN brew install xcodegen" } }]));
    let kept = served.store.under(&format!("host:{there}"))[0].1.clone();
    assert_eq!((kept["images"][0]["making"]["line"].as_u64(), kept["images"][0]["repo"].as_str()), (Some(2), Some("acme/other")));
}

/// GitHub's small image, on a computer that says it can have it: a job that names it goes there and is told as one with an
/// image of its own is, by any way its label says it; one that names no image is not, and is on the computer's own.
#[test]
fn a_job_on_githubs_small_image_goes_to_a_computer_that_has_it() {
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "x64");
    let makes = |on: &[&str], wait: Value| { let mut r = room(4); (r["own_images"], r["images_wait"]) = (json!(on), wait); r };
    let said = |room: Value| { let (status, v) = ask(&served, "/hosts/hello", Some(&key), json!({ "room": room, "running": [] })); assert_eq!(status, 200, "{v}"); v["work"].clone() };
    // One whose superci-host knows nothing of it.
    said(makes(&["ubuntu-26.04"], json!({})));
    let none = queued(&served, "superci/image=ubuntu-slim");
    assert!(job(&served, none)["error"].as_str().unwrap().contains("no ubuntu-slim image"), "{}", job(&served, none));
    let both = ["ubuntu-26.04", "ubuntu-slim"];
    for (label, image) in [("superci/image=ubuntu-slim", "ubuntu-slim"), ("superci/os=ubuntu-slim", "ubuntu-slim"), ("superci/os=ubuntu-slim/image=ios", "ios")] {
        said(makes(&both, json!({})));
        let id = queued(&served, label);
        assert!(job(&served, id)["runner"].is_string(), "{label}: {}", job(&served, id));
        // (Not taken while there is no room for it; that the other can be made on is no matter.)
        assert_eq!(said(makes(&both, json!({ "ubuntu-slim": 4 }))), json!([]), "{label}");
        let work = said(makes(&both, json!({ "ubuntu-26.04": 4 })))[0]["work"].clone();
        assert!(work["image"] == image && work["base"] == "ubuntu-slim" && work["jit"].is_string() && work["script"].as_str().unwrap().contains("$SUPERCI_JOB"), "{label}: {work}");
    }
    // One of a folder on the computer's own Ubuntu waits for that; the small one being there is no matter.
    said(makes(&both, json!({})));
    queued(&served, "superci/image=ios");
    assert_eq!(said(makes(&both, json!({ "ubuntu-26.04": 4 }))), json!([]));
    let work = said(makes(&both, json!({ "ubuntu-slim": 4 })))[0]["work"].clone();
    assert!(work["image"] == "ios" && work["base"] != "ubuntu-slim", "{work}");
    // One that names none, and one of a folder that says nothing of the small one: on the computer's own Ubuntu alone.
    said(makes(&both, json!({})));
    queued(&served, "superci");
    let work = said(makes(&both, json!({ "ubuntu-26.04": 4 })))[0]["work"].clone();
    assert!(work["image"].is_null() && work["base"].is_null() && work["script"].as_str().unwrap().contains("run.sh --jitconfig"), "{work}");
    said(makes(&["ubuntu-slim"], json!({})));
    let ios = queued(&served, "superci/image=ios");
    assert!(job(&served, ios)["error"].as_str().unwrap().contains("no images made on Linux, only on ubuntu-slim (image=ios)"), "{}", job(&served, ios));
    // Too little room for it: the job waits, and says so.
    said(makes(&both, json!({ "ubuntu-slim": 4 })));
    let id = queued(&served, "superci/image=ubuntu-slim");
    assert_eq!(job(&served, id)["error"], "waiting: build-box needs 4 GB more for an image, on its disk or in what jobs may use of it");
}

/// A computer that makes images, but none just now (it was just started, or has too little disk for one): the job waits
/// for it and says why, and is given to it once one can be made.
#[test]
fn a_job_with_an_image_waits_for_a_computer_that_can_make_none_just_now() {
    let makes = |wait: Value| { let mut r = room(2); (r["own_images"], r["images_wait"]) = (json!(["ubuntu-26.04"]), wait); r };
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "x64");
    let said = |served: &Served, key: &str, room: Value| { let (status, v) = ask(served, "/hosts/hello", Some(key), json!({ "room": room, "running": [], "making": if room["images_wait"]["ubuntu-26.04"] == 0 { json!({ "image": "Pulling" }) } else { json!({}) } })); assert_eq!(status, 200, "{v}"); v };
    for (wait, why) in [(json!({ "ubuntu-26.04": 0 }), "is making the image its jobs start from"), (json!({ "ubuntu-26.04": 12 }), "needs 12 GB more for an image, on its disk or in what jobs may use of it")] {
        said(&served, &key, makes(wait.clone()));
        let id = queued(&served, "superci/image=ios");
        let j = job(&served, id);
        assert!(j["state"] == "waiting" && j["error"] == format!("waiting: build-box {why}") && j["computer_note"].is_null(), "{j}");
        // (A job on the image as it is has nothing to wait for.)
        let plain = queued(&served, "superci");
        assert!(job(&served, plain)["runner"].is_string(), "{}", job(&served, plain));
        assert_eq!(said(&served, &key, makes(wait))["work"].as_array().unwrap().len(), 1);
        said(&served, &key, makes(json!({})));
        served.upkeep();
        let work = said(&served, &key, makes(json!({})))["work"].clone();
        assert!(work[0]["work"]["image"] == "ios" && work[0]["name"] == job(&served, id)["runner"], "{work}");
    }
    // Offered, and then none can be made any more: not taken, till one can be.
    let id = queued(&served, "superci/image=ios");
    assert!(job(&served, id)["runner"].is_string());
    assert_eq!(said(&served, &key, makes(json!({ "ubuntu-26.04": 3 })))["work"], json!([]));
    assert_eq!(said(&served, &key, makes(json!({})))["work"][0]["work"]["image"], "ios");
}

#[test]
fn a_computer_says_its_room_or_is_refused() {
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "x64");
    // Each of its numbers beyond what a computer has, on its own.
    let mut bad = vec![json!({}), json!({ "room": { "jobs": 1 } })];
    for (field, beyond) in [("jobs", 65), ("cpus", 1025), ("memory_mb", (16 << 20) + 1), ("job_cpus", 0), ("job_memory_mb", 512), ("job_disk_gb", 0)] {
        let mut r = room(1);
        r[field] = beyond.into();
        bad.push(json!({ "room": r }));
    }
    for bad in bad {
        let (status, said) = ask(&served, "/hosts/hello", Some(&key), bad);
        assert!(status == 400 && said["error"].as_str().unwrap().contains("Say the computer's room"), "{said}");
    }
    // (Heard from within half a minute and with the same room: its record is not written again.)
    hello(&served, &key, room(2), &[]);
    let before = served.store.under("host:");
    served.later(20_000);
    hello(&served, &key, room(2), &[]);
    assert_eq!(served.store.under("host:"), before);
}

#[test]
fn a_macos_job_goes_to_a_mac_that_takes_macos_jobs_two_at_most() {
    let served = with_order(&["computers"]);
    // A Linux computer, and a Mac that takes no macOS jobs: a macOS job is not theirs.
    let (linux, _) = joined(&served, "arm64");
    hello(&served, &linux, room(2), &[]);
    let (mac, _) = joined_as(&served, "macos", "arm64");
    hello(&served, &mac, room(2), &[]);
    let id = queued(&served, "superci/os=macos");
    let j = job(&served, id);
    assert!(j["state"] == "failed" && j["error"].as_str().unwrap().contains("Linux only"), "{j}");
    // A Mac making its macOS image: the job waits for it.
    let mac_room = |jobs: u32, macos: u32| { let mut r = room(jobs); r["macos_jobs"] = macos.into(); r };
    hello(&served, &mac, mac_room(2, 0), &[]);
    let id = queued(&served, "superci/os=macos");
    assert_eq!(job(&served, id)["error"], "waiting: build-box runs as many macOS jobs as it may at once");
    // The Mac asleep, the Linux computer on: a job waits for the Mac, never refused for good.
    served.later(61_000);
    hello(&served, &linux, room(2), &[]);
    let asleep = queued(&served, "superci/os=macos/cpu=2");
    assert_eq!(job(&served, asleep)["error"], "waiting: computers has no computer on that could run it");
    assert_eq!(served.webhook(served.github.cancel(asleep, served.now_ms())), 202);
    // Made: the job goes to the Mac, with the script its macOS VM runs (the runner its image carries, GitHub's cache
    // through the Mac's cache node), not to Linux.
    hello(&served, &mac, mac_room(2, 2), &[]);
    served.upkeep();
    assert_eq!(hello(&served, &linux, room(2), &[])["work"], json!([]));
    let said = hello(&served, &mac, mac_room(2, 2), &[]);
    let work = &said["work"][0]["work"];
    let script = work["script"].as_str().unwrap();
    assert!(work["os"] == "macos" && script.contains("cd /Users/runner/actions-runner && sudo -u runner -H env \"PATH=$PATH:/opt/homebrew/bin:/opt/homebrew/sbin:/usr/local/bin\" LANG=en_US.UTF-8 ./run.sh --jitconfig ") && script.contains("shutdown -h now")
        && script.contains("c='http://169.254.169.254:82/cache/") && script.contains("SUPERCI_CACHE_LISTEN=127.0.0.1 $f serve $e"), "{said}");
    // On main, in a repository no job of which needed its runner's word (see `aws::ref_hook`): not asked for it, so the
    // job has no step more than it had.
    assert!(!script.contains("$c/hook"), "{script}");
    let wanted = format!("refwanted:{}", job(&served, id)["repo_id"]);
    served.store.0.lock().unwrap().insert(wanted, "yes".into());
    // Its runner works where GitHub's Macs do (a Linux path is no folder the runner can make there).
    let jit = script.split("--jitconfig ").nth(1).unwrap().split_whitespace().next().unwrap();
    let files: serde_json::Value = serde_json::from_slice(&base64::Engine::decode(&base64::engine::general_purpose::STANDARD, jit).unwrap()).unwrap();
    let runner: serde_json::Value = serde_json::from_slice(&base64::Engine::decode(&base64::engine::general_purpose::STANDARD, files[".runner"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(runner["workFolder"], "/Users/runner/work");
    // Apple's two at once: a third waits while two run, though the Mac has room for more jobs.
    let (a, b) = (queued(&served, "superci/os=macos"), queued(&served, "superci/os=macos"));
    let next = hello(&served, &mac, mac_room(3, 1), &[said["work"][0]["name"].as_str().unwrap()]);
    assert_eq!(next["work"].as_array().unwrap().len(), 1);
    // (One needed it since: these on main are asked, after the cache's link is known and before the runner starts.)
    let script = next["work"][0]["work"]["script"].as_str().unwrap();
    assert!(script.find("c='http").unwrap() < script.find("\"$c/hook\"|bash").unwrap() && script.find("\"$c/hook\"|bash").unwrap() < script.find("./run.sh").unwrap(), "{script}");
    let waiting = [a, b].into_iter().filter(|i| job(&served, *i)["error"] == "waiting: build-box is busy with 2 jobs (0 CPUs left for jobs, 4 needed)").count();
    assert_eq!(waiting, 1);
    // A Linux job beside them goes to Linux or the Mac as ever (the Mac's macOS room is not its room).
    let linux_job = queued(&served, "superci/arch=arm64");
    assert_eq!(job(&served, linux_job)["cloud"], "computers");
    assert!(served.store.under("cachem:").iter().any(|(_, m)| m["arch"] == "aarch64"), "{:?}", served.store.under("cachem:"));
    // A computer that says more than two macOS jobs at once is refused.
    let (status, said) = ask(&served, "/hosts/hello", Some(&mac), json!({ "room": mac_room(4, 3), "running": [] }));
    assert!(status == 400 && said["error"].as_str().unwrap().contains("Say the computer's room"), "{said}");
    // GitHub's answer that is no runner configuration: nothing offered to a Mac with room for it.
    let (free, _) = joined_as(&served, "macos", "arm64");
    hello(&served, &free, mac_room(2, 2), &[]);
    served.github.answer_with("POST", "generate-jitconfig", 201, &[], &json!({ "runner": { "id": 91, "name": "superci-runner-91" }, "encoded_jit_config": "not a configuration!" }).to_string());
    let bad = queued(&served, "superci/os=macos");
    assert!(job(&served, bad)["error"].as_str().unwrap_or_default().contains("invalid runner config"), "{}", job(&served, bad));
    let bad = queued(&served, "superci/arch=arm64");
    assert!(job(&served, bad)["error"].as_str().unwrap_or_default().contains("invalid runner config"), "{}", job(&served, bad));
    served.github.fail_none();
}

#[test]
fn a_mac_without_room_for_linux_jobs_takes_macos_jobs_still() {
    let served = with_order(&["computers"]);
    // Its Linux image's disk could not be made (too little room): no Linux jobs, but its macOS image is made.
    let (mac, _) = joined_as(&served, "macos", "arm64");
    let mut r = room(2);
    (r["macos_jobs"], r["linux_jobs"]) = (1.into(), 0.into());
    hello(&served, &mac, r.clone(), &[]);
    let linux_job = queued(&served, "superci/arch=arm64");
    assert_eq!(job(&served, linux_job)["error"], "waiting: build-box takes no Linux jobs just now");
    let (mac_job, _) = served.github.queue("build", "superci/os=macos", served.now_ms());
    served.github.set_commit(mac_job, "feature", "9fceb02d0ae598e95dc970b74767f19372d61af8");
    let wanted = format!("refwanted:{}", job(&served, linux_job)["repo_id"]);
    served.store.0.lock().unwrap().insert(wanted, "yes".into());
    assert_eq!(served.webhook(served.github.event("queued", mac_job)), 202);
    served.upkeep();
    let said = hello(&served, &mac, r.clone(), &[]);
    let work = said["work"].as_array().unwrap();
    // (On a branch of its own: its start asks nothing of who it is.)
    assert!(!work[0]["work"]["script"].as_str().unwrap().contains("$c/hook"), "{said}");
    assert!(work.len() == 1 && work[0]["work"]["os"] == "macos" && job(&served, mac_job)["cloud"] == "computers", "{said}");
    // More Linux jobs than jobs is no room a computer has.
    r["linux_jobs"] = 3.into();
    let (status, said) = ask(&served, "/hosts/hello", Some(&mac), json!({ "room": r, "running": [] }));
    assert!(status == 400 && said["error"].as_str().unwrap().contains("Say the computer's room"), "{said}");
}

/// A computer's room, as jobs are placed on it between its asks: each takes its CPUs and memory, and a job the rest
/// does not fit waits (here two 4-CPU, 16 GB jobs fit in 8 CPUs, or in 32 GB; the third does not).
#[test]
fn jobs_placed_on_a_computer_take_its_cpus_and_memory_until_the_next_does_not_fit() {
    for (short_of, said) in [(json!({ "jobs": 3, "cpus": 8, "memory_mb": 65536, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }), "0 CPUs left for jobs, 4 needed"),
        (json!({ "jobs": 3, "cpus": 16, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }), "0 GB of memory left for jobs, 16 GB needed")] {
        let served = with_order(&["computers"]);
        let (key, _) = joined(&served, "x64");
        hello(&served, &key, short_of.clone(), &[]);
        let ids: Vec<u64> = (0..3).map(|_| queued(&served, "superci")).collect();
        assert!(job(&served, ids[0])["cloud"] == "computers" && job(&served, ids[1])["cloud"] == "computers", "{short_of}");
        // (Busy with those two from the moment they are placed on it: it is nothing the computer lacks.)
        let busy = |n: &str| assert_eq!(job(&served, ids[2])["error"], format!("waiting: build-box is busy with {n} ({said})"), "{short_of}");
        busy("2 jobs");
        // (Its next ask says its room again: the two taken, and nothing for a third. Then it says that it runs them.)
        let taken = hello(&served, &key, short_of.clone(), &[]);
        let names: Vec<&str> = taken["work"].as_array().unwrap().iter().map(|w| w["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), 2, "{short_of}");
        let mut full = short_of.clone();
        for (k, each) in [("jobs", 2), ("cpus", 8), ("memory_mb", 32768)] { full[k] = (full[k].as_u64().unwrap() - each).into() }
        for running in [&names[..0], &names[..1], &names[..]] {
            hello(&served, &key, full.clone(), running);
            served.upkeep();
            busy("2 jobs");
        }
        // (One of them over, the other goes on: room for the third, which is placed.)
        let mut one = short_of.clone();
        for (k, each) in [("jobs", 1), ("cpus", 4), ("memory_mb", 16384)] { one[k] = (one[k].as_u64().unwrap() - each).into() }
        hello(&served, &key, one, &names[..1]);
        served.upkeep();
        assert_eq!(job(&served, ids[2])["cloud"], "computers", "{}", job(&served, ids[2]));
        assert!(job(&served, ids[2])["runner"].is_string(), "{}", job(&served, ids[2]));
    }
}

/// A computer whose VMs give back the memory their jobs do not use (a Mac's, `grows`): a job whose runs never said is
/// counted at half what it asks for, one whose last runs used less at what they used, half again and 2 GB, so more run
/// at once; on a computer whose VMs keep all they are given, at all it asks for.
#[test]
fn a_job_is_counted_at_what_its_last_runs_used_where_vms_give_memory_back() {
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "arm64");
    let grows = json!({ "jobs": 3, "cpus": 12, "memory_mb": 12000, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "grows": true });
    hello(&served, &key, grows.clone(), &[]);
    // (Its runs never said: half its 16 GB, 8 GB, so one in 12000 MB and the next waits.)
    let first = queued(&served, "superci/arch=arm64");
    let second = queued(&served, "superci/arch=arm64");
    assert_eq!(job(&served, first)["cloud"], "computers", "{}", job(&served, first));
    assert_eq!(job(&served, second)["error"], "waiting: build-box is busy with 1 job (3 GB of memory left for jobs, 8 GB needed)");
    // Its last run's VM said it used 1000 MB at most: counted at 3548 MB, so it fits in what is left.
    let j = job(&served, first);
    let at = superci_core::history::prefix(j["repo"].as_str().unwrap(), j["workflow"].as_str().unwrap(), j["name"].as_str().unwrap());
    {
        let mut m = served.store.0.lock().unwrap();
        m.insert(format!("{at}0000000000001-900"), json!({ "job_id": 900, "run_id": 1, "attempt": 1, "repo": j["repo"], "workflow": j["workflow"], "name": j["name"], "queued_ms": 0, "started_ms": 1, "ended_ms": 1 }).to_string());
        m.insert("peak:900".into(), "1000".into());
    }
    served.upkeep();
    let third = queued(&served, "superci/arch=arm64");
    assert_eq!(job(&served, second)["cloud"], "computers", "{}", job(&served, second));
    assert_eq!(job(&served, third)["error"], "waiting: build-box is busy with 2 jobs (0 GB of memory left for jobs, 4 GB needed)");
    let mut counted: Vec<Value> = served.store.under("hwork:").into_iter().map(|(_, o)| o["counted_mb"].clone()).collect();
    counted.sort_by_key(|c| c.as_u64());
    assert_eq!(counted, [json!(3548), json!(8192)]);
    // (Taken by the computer, counted the same.)
    assert_eq!(hello(&served, &key, grows.clone(), &[])["work"].as_array().map(Vec::len), Some(2));
    // A computer whose VMs keep all they are given: the same job at all it asks for.
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "arm64");
    let mut whole = grows;
    whole["grows"] = false.into();
    hello(&served, &key, whole, &[]);
    served.store.0.lock().unwrap().insert(format!("{at}0000000000001-900"), json!({ "job_id": 900, "run_id": 1, "attempt": 1, "repo": j["repo"], "workflow": j["workflow"], "name": j["name"], "queued_ms": 0, "started_ms": 1, "ended_ms": 1 }).to_string());
    served.store.0.lock().unwrap().insert("peak:900".into(), "1000".into());
    let id = queued(&served, "superci/arch=arm64");
    assert_eq!(job(&served, id)["error"], "waiting: build-box is short of memory (11 GB left for jobs, 16 GB needed)");
}

/// A computer says the most memory each of its ended jobs used (its VM's init said): kept with that job, for its record;
/// a peak of a job none of its own, or not a number, is left.
#[test]
fn a_computer_says_the_most_memory_each_job_used_and_it_is_kept_with_the_job() {
    let served = with_order(&["computers"]);
    let (key, _) = joined(&served, "x64");
    hello(&served, &key, room(1), &[]);
    let id = queued(&served, "superci");
    let name = hello(&served, &key, room(1), &[])["work"][0]["name"].as_str().unwrap().to_string();
    let (status, said) = ask(&served, "/hosts/hello", Some(&key), json!({ "room": room(1), "running": [], "peaks": { name.clone(): 3100, "superci-someone-elses": 900, "x": "much" } }));
    assert_eq!(status, 200, "{said}");
    let peaks: Vec<(String, Value)> = served.store.under("peak:");
    assert_eq!(peaks, vec![(format!("peak:{id}"), json!(3100))]);
}

/// How long the control plane keeps what a computer has not taken yet: a code waiting to be approved ten minutes (and
/// it says until when), a job offered to it the longest a job may run and a day more; the store ends each then.
#[test]
fn a_waiting_code_is_kept_ten_minutes_and_an_offer_the_longest_a_job_runs_and_a_day() {
    // (A store that keeps each record's end beside it, as a Durable Object's does.)
    let served = superci_testkit::serve_with_ends(ordered(&["computers"], |_| {}));
    served.connect_github();
    let ended = |key: &str| served.store.under(&format!("~e:{key}")).into_iter().find(|(k, _)| *k == format!("~e:{key}")).and_then(|(_, v)| v.as_u64()).unwrap_or_default();
    let before = served.now_ms();
    let (_, j) = ask(&served, "/hosts/join", None, json!({ "name": "build-box", "os": "linux", "arch": "x64", "cpus": 16, "memory_mb": 65536, "version": "0.23.0" }));
    let after = served.now_ms();
    let ten = superci_core::hosts::JOIN_MS;
    let until = j["until_ms"].as_u64().unwrap();
    assert!((before + ten..=after + ten).contains(&until), "{j}");
    let code = j["code"].as_str().unwrap();
    assert!((before + ten..=after + ten).contains(&ended(&format!("hjoin:{code}"))), "{:?}", served.store.under("~e:"));

    let (key, host) = joined(&served, "x64");
    hello(&served, &key, room(2), &[]);
    let before = served.now_ms();
    let id = queued(&served, "superci");
    let after = served.now_ms();
    let name = job(&served, id)["runner"].as_str().unwrap().to_string();
    let kept = superci_core::plane::MAX_JOB_MINUTES as u64 * 60_000 + 86_400_000;
    let offer = served.store.under("~e:hwork:").into_iter().find(|(k, _)| k.contains(&host) && k.ends_with(&name)).and_then(|(_, v)| v.as_u64()).unwrap_or_default();
    assert!((before + kept..=after + kept).contains(&offer), "{offer}: {:?}", served.store.under("~e:hwork:"));
    let offered = |served: &Served| served.store.under("~e:hwork:").into_iter().find(|(k, _)| k.contains(&host) && k.ends_with(&name)).and_then(|(_, v)| v.as_u64()).unwrap_or_default();
    // Taken: kept as long again from then; and again from when it is told to stop (its job ended).
    served.later(5_000);
    let before = served.now_ms();
    assert_eq!(hello(&served, &key, room(2), &[])["work"].as_array().map(Vec::len), Some(1));
    assert!((before + kept..=served.now_ms() + kept).contains(&offered(&served)), "{:?}", served.store.under("~e:hwork:"));
    served.later(5_000);
    let before = served.now_ms();
    served.webhook(served.github.start(id));
    served.webhook(served.github.finish(id, "success", "done", served.now_ms()));
    assert!((before + kept..=served.now_ms() + kept).contains(&offered(&served)), "{:?}", served.store.under("~e:hwork:"));
}

/// Each computer its own key, and each code drawn from all its letters: two computers joined have keys of 64 hex
/// digits that differ, and ten codes use letters from the whole alphabet (not only its first ones).
#[test]
fn each_computer_has_a_key_of_its_own_and_codes_use_every_letter() {
    let served = with_order(&["computers"]);
    let (a, b) = (joined(&served, "x64").0, joined(&served, "x64").0);
    let hex = |k: &str| k.strip_prefix(superci_core::hosts::KEY_PREFIX).is_some_and(|h| h.len() == 64 && h.bytes().all(|c| c.is_ascii_hexdigit()));
    assert!(a != b && hex(&a) && hex(&b), "{a} {b}");
    let codes: String = (0..10).map(|_| superci_core::hosts::new_code()).collect();
    assert!(codes.bytes().any(|c| b"QRSTVWXZ".contains(&c)), "{codes}");
}
