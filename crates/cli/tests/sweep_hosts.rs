//! A computer's join and life with each call and each of the control plane's store operations failing in turn, and
//! with outages from each on (`superci_testkit::sweep_with_outages`: a job placed again while the store is down): asked for a code, waiting, approved, its key taken, saying it is there, a job it does not run failed three times, listed, taken
//! out. Whatever fails, nothing panics, every refusal says why, a code never gives two keys, and the control plane
//! never keeps a key itself.
use serde_json::{json, Value};
use superci_testkit::{serve, sweep_with_outages, Fault, Outcome, Served};

fn ask(served: &Served, method: &str, path: &str, key: Option<&str>, body: Value) -> (u16, Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let url = format!("{}{path}", served.url);
    let r = match method {
        "GET" => { let mut r = agent.get(&url); if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) } r.call() }
        "DELETE" => { let mut r = agent.delete(&url); if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) } r.call() }
        _ => { let mut r = agent.post(&url); if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) } r.send(body.to_string()) }
    };
    match r { Ok(mut r) => (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default()), Err(_) => (0, Value::Null) }
}

/// The room a computer says it has: two jobs.
fn room() -> Value { json!({ "room": { "jobs": 2, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": [] }) }

fn life(fault: Fault) -> Outcome {
    let served = serve(|c| {
        c.records = serde_json::from_value(json!({ "accounts": [{ "name": "office", "provider": "machine" }], "runners": [{ "name": "office", "account": "office" }] })).unwrap();
        c.routing.order = vec![superci_core::plane::Pool::of("office"), superci_core::plane::Pool { off: true, ..superci_core::plane::Pool::of("cloudflare") }];
    });
    served.connect_github();
    served.arm(fault);
    let machine = json!({ "name": "build-box", "os": "linux", "arch": "x64", "cpus": 16, "memory_mb": 65536, "version": "0.23.0" });
    let (_, j) = ask(&served, "POST", "/hosts/join", None, machine);
    let poll = || ask(&served, "POST", "/hosts/join/poll", None, json!({ "code": j["code"], "device": j["device"] }));
    poll();
    let mut keys = vec![];
    if j["code"].is_string() {
        ask(&served, "POST", "/hosts/approve", Some(&served.key), json!({ "code": j["code"], "runner": "office" }));
        for _ in 0..3 { if let (200, k) = poll() { keys.push(k["key"].as_str().unwrap_or_default().to_string()) } }
    }
    for k in &keys { ask(&served, "POST", "/hosts/hello", Some(k), room()); }
    // Two jobs placed on it, each taken once however often it asks; one begins. Neither runs there: the one not
    // begun is placed again, and once the computer is lost, the one begun is run again.
    let (id, q) = served.github.queue("build", "superci", served.now_ms());
    served.webhook(q);
    let (other, q) = served.github.queue("lint", "superci", served.now_ms());
    served.webhook(q);
    let mut taken = 0;
    for k in &keys { for _ in 0..2 { taken += ask(&served, "POST", "/hosts/hello", Some(k), room()).1["work"].as_array().map_or(0, Vec::len) } }
    // (It begins only if a runner was registered for it.)
    if !served.github.runner_names().is_empty() { served.webhook(served.github.start(id)); }
    served.later(16_000);
    for k in &keys { ask(&served, "POST", "/hosts/hello", Some(k), room()); }
    let _ = served.try_upkeep();
    served.later(181_000);
    let _ = served.try_upkeep();
    // The one not begun, taken and not run till it has failed three times (its only runner).
    let _ = other;
    for _ in 0..3 {
        for k in &keys { ask(&served, "POST", "/hosts/hello", Some(k), room()); }
        served.later(16_000);
        for k in &keys { ask(&served, "POST", "/hosts/hello", Some(k), room()); }
        let _ = served.try_upkeep();
    }
    let (_, list) = ask(&served, "GET", "/hosts", Some(&served.key), Value::Null);
    // Its caches cleared (by the dashboard's key only), then it takes itself out; what is left taken out.
    for h in list["hosts"].as_array().into_iter().flatten() {
        for key in [&served.run_key, &served.key] { ask(&served, "POST", &format!("/hosts/{}/clear", h["id"].as_str().unwrap_or_default()), Some(key), Value::Null); }
    }
    for k in &keys { ask(&served, "POST", "/hosts/leave", Some(k), Value::Null); }
    for h in list["hosts"].as_array().into_iter().flatten() { ask(&served, "DELETE", &format!("/hosts/{}", h["id"].as_str().unwrap_or_default()), Some(&served.key), Value::Null); }
    // (After a long while, one more of each, with nothing failing.)
    served.faults().calm();
    let after: Vec<u16> = keys.iter().map(|k| ask(&served, "POST", "/hosts/hello", Some(k), room()).0).collect();
    let out = Outcome::new(served);
    let s = &out.served;
    out.check(keys.len() <= 1, || format!("one code gave {} keys", keys.len()));
    out.check(taken <= 2, || format!("two jobs were taken {taken} times"));
    let stored = format!("{:?}", s.store.0.lock().unwrap());
    out.check(keys.iter().all(|k| !stored.contains(k.as_str())), || "a host key kept as it is".into());
    // A computer taken out says no more; one whose removal failed may still.
    out.check(after.iter().all(|a| [200, 401].contains(a)), || format!("hello after: {after:?}"));
    for (asked, status, body) in s.faults().answers() {
        out.check(status < 400 || !body.trim().is_empty(), || format!("{asked} was answered {status} saying nothing"));
    }
    out
}

#[test]
fn a_computers_join_and_life_hold_with_each_call_and_store_operation_failing() {
    sweep_with_outages("a computer's join and life", life);
}
