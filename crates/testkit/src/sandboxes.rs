//! Daytona, E2B, Freestyle, Blaxel and Microsandbox as the control plane and the dashboard find them: machines made, listed and deleted with
//! a key, a command run in one, and E2B's template. The answers' shapes are each provider's own API description's (read
//! 2026-12-22, Microsandbox's 2027-01-01; Blaxel's from a real account, 2026-12-23).
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use superci_core::io::{Request, Response};

/// The key each of them takes.
pub const KEY: &str = "sandbox-key-for-tests";

#[derive(Default)]
struct Kept {
    /// Each machine: its id to its provider's word, and the runner's name on it.
    machines: BTreeMap<String, (&'static str, String)>,
    next: u32,
    /// How many times E2B says its template is still being made.
    building: u32,
    /// It says making it failed.
    broken: bool,
    /// The machines Freestyle keeps to start others from, by name.
    snapshots: Vec<String>,
    /// Microsandbox says its account is a free trial's: 1 GiB of memory a sandbox.
    trial: bool,
    failing: Vec<(String, String, u16)>,
}

#[derive(Clone, Default)]
pub struct Sandboxes { kept: Arc<Mutex<Kept>>, pub asked: Arc<Mutex<Vec<String>>> }

impl Sandboxes {
    /// The machines there are at a provider: each one's id and the runner's name it carries.
    pub fn machines(&self, word: &str) -> Vec<(String, String)> { self.kept.lock().unwrap().machines.iter().filter(|(_, (w, _))| *w == word).map(|(id, (_, n))| (id.clone(), n.clone())).collect() }

    /// A machine that is there already (another control plane's, or one whose job is over).
    pub fn put(&self, word: &'static str, id: &str, name: &str) { self.kept.lock().unwrap().machines.insert(id.into(), (word, name.into())); }

    /// E2B's template is still being made the next `times` it is asked for.
    pub fn template_takes(&self, times: u32) { let mut k = self.kept.lock().unwrap(); (k.building, k.broken) = (times, false) }

    /// E2B says it could not make its template.
    pub fn template_fails(&self) { self.kept.lock().unwrap().broken = true }

    /// Microsandbox's account is a free trial's from now on, or is not.
    pub fn on_trial(&self, trial: bool) { self.kept.lock().unwrap().trial = trial }

    /// A call (its method, and a part of its address) answered with this status from now on; `fail_none` clears them.
    pub fn fail(&self, method: &str, part: &str, status: u16) { self.kept.lock().unwrap().failing.push((method.into(), part.into(), status)) }

    pub fn fail_none(&self) { self.kept.lock().unwrap().failing.clear() }

    pub(crate) fn answer(&self, r: &Request) -> Option<Response> {
        let url = url::Url::parse(&r.url).ok()?;
        let host = url.host_str()?;
        let word = match host {
            "app.daytona.io" | "proxy.app.daytona.io" => "daytona",
            "api.freestyle.sh" => "freestyle",
            "api.blaxel.ai" => "blaxel",
            "api.microsandbox.dev" => "microsandbox",
            h if h.ends_with(".bl.run") => "blaxel",
            h if h.ends_with(".e2b.app") => "e2b",
            _ => return None,
        };
        self.asked.lock().unwrap().push(format!("{} {}", r.method, r.url));
        let ok = |status: u16, v: Value| Some(Response::new(status, "application/json", v.to_string()));
        let header = |name: &str| r.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str()).unwrap_or_default();
        let mut kept = self.kept.lock().unwrap();
        if let Some((_, _, status)) = kept.failing.iter().find(|(m, part, _)| *m == r.method && r.url.contains(part.as_str())) { return ok(*status, json!({ "message": "refused" })) }
        // (A command in an E2B machine is asked of the machine itself, with its own token.)
        if word == "e2b" && host != "api.e2b.app" {
            let end = json!({ "event": { "end": { "exited": true } } }).to_string();
            let frame = |flags: u8, s: &str| [&[flags][..], &(s.len() as u32).to_be_bytes(), s.as_bytes()].concat();
            return Some(Response::new(200, "application/connect+json", [frame(0, &end), frame(2, "{}")].concat()))
        }
        if header("authorization") != format!("Bearer {KEY}") && header("x-api-key") != KEY { return ok(401, json!({ "message": "Invalid credentials" })) }
        let path = url.path().to_string();
        let id = path.rsplit('/').next().unwrap_or_default().to_string();
        let asks: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        match r.method.as_str() {
            "GET" if path == "/v1/quotas" => ok(200, json!({ "max_vcpus_per_sandbox": if kept.trial { 2 } else { 16 }, "max_memory_mib_per_sandbox": if kept.trial { 1024 } else { 16384 }, "max_concurrent_running": if kept.trial { 3 } else { 1000 } })),
            "GET" if path.ends_with("/status") => {
                if kept.broken { return ok(200, json!({ "status": "error", "reason": { "message": "no room" } })) }
                let ready = kept.building == 0;
                kept.building = kept.building.saturating_sub(1);
                ok(200, json!({ "status": if ready { "ready" } else { "building" } }))
            }
            // (As a team without E2B's private beta of resizable templates is answered, 2026-12-23.)
            "POST" if path == "/v3/templates" && asks["maxCpuCount"].is_u64() => ok(400, json!({ "message": "Resizable templates are not enabled for your team" })),
            // (A template's size is its machines': none is made of another, or from a template that is not there.)
            "POST" if path == "/v2/sandboxes" && (asks["cpuCount"].is_u64() || !asks["templateID"].as_str().is_some_and(|t| t.starts_with("superci-runner-"))) => ok(404, json!({ "message": "template not found" })),
            "POST" if path == "/v3/templates" => ok(202, json!({ "templateID": "tpl1", "buildID": "bld1" })),
            "POST" if path.starts_with("/v2/templates/") => ok(202, json!({})),
            "POST" if path.ends_with("/process/execute") => ok(200, json!({ "exitCode": 0, "result": "" })),
            "POST" if host.ends_with(".bl.run") => ok(200, json!({ "status": "completed", "exitCode": 0, "stdout": "", "stderr": "" })),
            "POST" if word == "microsandbox" && path.ends_with("/exec") => ok(200, json!({ "exit_code": 0, "stdout": "", "stderr": "", "timed_out": false })),
            // (Made and started in one call, from an image, with a name no other has.)
            "POST" if word == "microsandbox" && (url.query() != Some("start=true") || !asks["spec"]["reference"].is_string()) => ok(400, json!({ "error": { "code": "invalid_request", "message": "not a sandbox to start" } })),
            "POST" if word == "microsandbox" && kept.machines.values().any(|(w, n)| *w == word && asks["spec"]["name"] == n.as_str()) => ok(409, json!({ "error": { "code": "sandbox_name_taken", "message": "a sandbox of this name exists" } })),
            "POST" if path.ends_with("/exec-await") => ok(200, json!({ "statusCode": 0, "stdout": "", "stderr": "" })),
            // (Started from its own images or one kept there; a name is one's alone.)
            "POST" if path == "/v5/vms" && !asks["snapshotId"].as_str().is_some_and(|s| s.starts_with("freestyle/") || kept.snapshots.iter().any(|k| k == s)) => ok(400, json!({ "message": "snapshot does not exist" })),
            "POST" if path.ends_with("/snapshot") => {
                let slug = asks["slug"].as_str().unwrap_or_default().to_string();
                if kept.snapshots.contains(&slug) { return ok(409, json!({ "message": "slug taken" })) }
                kept.snapshots.push(slug);
                ok(200, json!({ "snapshotId": "sh-1", "snapshot": {} }))
            }
            "POST" => {
                let name = asks["labels"]["superci"].as_str().or(asks["metadata"]["superci"].as_str()).or(asks["metadata"]["labels"]["superci"].as_str()).or(asks["spec"]["labels"]["superci"].as_str()).unwrap_or_default().to_string();
                kept.next += 1;
                // (Blaxel's id is the name it is given.)
                let id = if word == "blaxel" { name.clone() } else { format!("{word}{}", kept.next) };
                kept.machines.insert(id.clone(), (word, name));
                ok(200, match word { "e2b" => json!({ "sandboxID": id, "domain": "e2b.app", "envdAccessToken": "in-it" }), "daytona" => json!({ "id": id, "state": "started", "toolboxProxyUrl": "https://proxy.app.daytona.io/toolbox" }), "blaxel" => json!({ "metadata": { "name": id, "url": format!("https://sbx-{id}.us-pdx-1.bl.run") }, "status": "DEPLOYED", "state": "STANDBY" }), "microsandbox" => json!({ "id": id, "name": asks["spec"]["name"], "status": "running", "spec": null }), _ => json!({ "id": id, "state": "running" }) })
            }
            "DELETE" => { kept.machines.remove(&id); ok(200, json!({})) }
            _ => {
                let rows: Vec<Value> = kept.machines.iter().filter(|(_, (w, _))| *w == word).map(|(id, (_, name))| match word {
                    "daytona" => json!({ "id": id, "state": "started", "labels": { "superci": name } }),
                    "e2b" => json!({ "sandboxID": id, "metadata": { "superci": name } }),
                    "blaxel" => json!({ "metadata": { "name": id, "labels": { "superci": name } }, "status": "DEPLOYED" }),
                    "microsandbox" => json!({ "id": id, "name": name, "status": "running", "spec": { "labels": { "superci": name } } }),
                    _ => json!({ "id": id, "metadata": { "superci": name } }),
                }).collect();
                ok(200, match word { "daytona" => json!({ "items": rows }), "e2b" | "blaxel" => json!(rows), "microsandbox" => json!({ "data": rows, "has_more": false, "next_cursor": null }), _ => json!({ "vms": rows }) })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What E2B refuses of a team without its private beta, so a request it would refuse fails its test here too.
    #[test]
    fn e2b_makes_machines_of_its_templates_sizes_alone() {
        let at = |path: &str, asks: Value| {
            let r = Request::new("POST", &format!("https://api.e2b.app{path}")).with_header("x-api-key", KEY).with_body(asks.to_string().into_bytes());
            Sandboxes::default().answer(&r).unwrap().status
        };
        assert_eq!([at("/v3/templates", json!({ "maxCpuCount": 8 })), at("/v3/templates", json!({ "cpuCount": 8 }))], [400, 202]);
        let machine = |asks: Value| at("/v2/sandboxes", asks);
        assert_eq!([
            machine(json!({ "templateID": "superci-runner-2cpu" })), machine(json!({ "templateID": "superci-runner-2cpu", "cpuCount": 2 })),
            machine(json!({ "templateID": "base" })), machine(json!({})),
        ], [200, 404, 404, 404]);
    }

    /// A machine of Freestyle's starts from one of its images, or from one kept before; a name is kept once.
    #[test]
    fn freestyle_starts_from_its_own_images_and_from_what_was_kept() {
        let boxes = Sandboxes::default();
        let ask = |path: &str, asks: Value| boxes.answer(&Request::new("POST", &format!("https://api.freestyle.sh/v5/vms{path}")).with_header("authorization", &format!("Bearer {KEY}")).with_body(asks.to_string().into_bytes())).unwrap().status;
        let (own, kept) = (json!({ "snapshotId": "freestyle/ubuntu" }), json!({ "snapshotId": "superci-ubuntu" }));
        assert_eq!([ask("", json!({})), ask("", kept.clone()), ask("", own)], [400, 400, 200]);
        assert_eq!([ask("/freestyle1/snapshot", json!({ "slug": "superci-ubuntu" })), ask("/freestyle1/snapshot", json!({ "slug": "superci-ubuntu" })), ask("", kept)], [200, 409, 200]);
        assert_eq!(boxes.machines("freestyle").len(), 2);
    }

    /// A sandbox of Microsandbox's is made and started in one call, from an image, and its name is its own; what its account
    /// may run is said by its plan.
    #[test]
    fn microsandbox_starts_from_an_image_under_a_name_of_its_own() {
        let boxes = Sandboxes::default();
        let ask = |method: &str, path: &str, asks: Value| { let a = boxes.answer(&Request::new(method, &format!("https://api.microsandbox.dev/v1{path}")).with_header("authorization", &format!("Bearer {KEY}")).with_body(asks.to_string().into_bytes())).unwrap(); (a.status, serde_json::from_slice::<Value>(&a.body).unwrap()) };
        let spec = json!({ "spec": { "reference": "ghcr.io/acme/ci", "name": "n1", "labels": { "superci": "n1" } } });
        assert_eq!([ask("POST", "/sandboxes", spec.clone()).0, ask("POST", "/sandboxes?start=true", json!({ "spec": {} })).0, ask("POST", "/sandboxes?start=true", spec.clone()).0, ask("POST", "/sandboxes?start=true", spec).0], [400, 400, 200, 409]);
        assert_eq!((boxes.machines("microsandbox").len(), ask("GET", "/sandboxes", json!({})).1["data"][0]["spec"]["labels"]["superci"].as_str()), (1, Some("n1")));
        let most = || ask("GET", "/quotas", json!({})).1["max_memory_mib_per_sandbox"].as_u64();
        assert_eq!(most(), Some(16384));
        boxes.on_trial(true);
        assert_eq!(most(), Some(1024));
    }

    /// A template built is no machine; a machine's id is the provider's own, or, at Blaxel alone, the name it is given.
    #[test]
    fn a_machine_is_made_by_its_own_request_alone_and_has_its_providers_id() {
        let boxes = Sandboxes::default();
        let ask = |url: &str, asks: Value| boxes.answer(&Request::new("POST", url).with_header("authorization", &format!("Bearer {KEY}")).with_body(asks.to_string().into_bytes())).unwrap().status;
        assert_eq!((ask("https://api.e2b.app/v2/templates/tpl1/builds/bld1", json!({})), boxes.machines("e2b")), (202, vec![]));
        let name = "superci-abc-1";
        assert_eq!((ask("https://api.blaxel.ai/v0/sandboxes", json!({ "metadata": { "labels": { "superci": name } } })), boxes.machines("blaxel")), (200, vec![(name.to_string(), name.to_string())]));
        assert_eq!((ask("https://app.daytona.io/api/sandbox", json!({ "labels": { "superci": name } })), boxes.machines("daytona")), (200, vec![("daytona2".to_string(), name.to_string())]));
    }
}
