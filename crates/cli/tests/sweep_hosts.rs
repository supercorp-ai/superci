//! A computer's join and life with each of the control plane's store operations failing in turn
//! (`superci_testkit::sweep`): asked for a code, waiting, approved, its key taken, saying it is there, listed, taken
//! out. Whatever fails, nothing panics, every refusal says why, a code never gives two keys, and the control plane
//! never keeps a key itself.
use serde_json::{json, Value};
use superci_testkit::{serve, sweep, Fault, Outcome, Served};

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

fn life(fault: Fault) -> Outcome {
    let served = serve(|c| c.records = serde_json::from_value(json!({ "accounts": [{ "name": "office", "provider": "machine" }], "runners": [{ "name": "office", "account": "office" }] })).unwrap());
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
    for k in &keys { ask(&served, "POST", "/hosts/hello", Some(k), json!({})); }
    served.later(61_000);
    for k in &keys { ask(&served, "POST", "/hosts/hello", Some(k), json!({})); }
    let (_, list) = ask(&served, "GET", "/hosts", Some(&served.key), Value::Null);
    for h in list["hosts"].as_array().into_iter().flatten() { ask(&served, "DELETE", &format!("/hosts/{}", h["id"].as_str().unwrap_or_default()), Some(&served.key), Value::Null); }
    // (After a long while, one more of each, with nothing failing.)
    served.faults().calm();
    let after: Vec<u16> = keys.iter().map(|k| ask(&served, "POST", "/hosts/hello", Some(k), json!({})).0).collect();
    let out = Outcome::new(served);
    let s = &out.served;
    out.check(keys.len() <= 1, || format!("one code gave {} keys", keys.len()));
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
fn a_computers_join_and_life_hold_with_each_store_operation_failing() {
    sweep("a computer's join and life", life);
}
