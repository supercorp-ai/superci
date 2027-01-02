//! Daytona, E2B, Freestyle, Blaxel and Gaara's sandboxes as the control plane and the dashboard find them: machines made, listed and deleted with
//! a key, a command run in one, and E2B's template. The answers' shapes are each provider's own API description's (read
//! 2026-12-22; Blaxel's from a real account, 2026-12-23, and Gaara's, 2027-01-02).
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use superci_core::io::{Request, Response};

/// The key each of them takes.
pub const KEY: &str = "sandbox-key-for-tests";

/// One of Gaara's for its sandboxes alone: it may list, keep and delete no snapshot, nor start from one.
pub const SANDBOXES_ONLY: &str = "sandboxes-only-key-for-tests";

#[derive(Default)]
struct Kept {
    /// Each machine: its id to its provider's word, and the runner's name on it.
    machines: BTreeMap<String, (&'static str, String)>,
    next: u32,
    /// How many times E2B says its template is still being made.
    building: u32,
    /// It says making it failed.
    broken: bool,
    /// What Gaara's machines are started from there, by name, each with its id.
    gaara: Vec<(String, String)>,
    /// The plan Gaara says its account is on (none: Pro).
    gaara_plan: Option<String>,
    /// How many times Gaara says that a command is still running.
    gaara_works: u32,
    /// The machines Freestyle keeps to start others from, by name.
    snapshots: Vec<String>,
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

    /// A call (its method, and a part of its address) answered with this status from now on; `fail_none` clears them.
    pub fn fail(&self, method: &str, part: &str, status: u16) { self.kept.lock().unwrap().failing.push((method.into(), part.into(), status)) }

    /// Gaara's account is on this plan from now on.
    pub fn gaara_on(&self, plan: &str) { self.kept.lock().unwrap().gaara_plan = Some(plan.into()) }

    /// A command on a machine at Gaara is still running the next `times` it is asked for.
    pub fn gaara_works(&self, times: u32) { self.kept.lock().unwrap().gaara_works = times }

    /// The names of the snapshots kept at Gaara.
    pub fn gaara_kept(&self) -> Vec<String> { self.kept.lock().unwrap().gaara.iter().map(|(n, _)| n.clone()).collect() }

    pub fn fail_none(&self) { self.kept.lock().unwrap().failing.clear() }

    pub(crate) fn answer(&self, r: &Request) -> Option<Response> {
        let url = url::Url::parse(&r.url).ok()?;
        let host = url.host_str()?;
        let word = match host {
            "app.daytona.io" | "proxy.app.daytona.io" => "daytona",
            "api.freestyle.sh" => "freestyle",
            "api.blaxel.ai" => "blaxel",
            "app.gaara.sh" => "gaara-sandboxes",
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
        if word == "gaara-sandboxes" { return Some(kept.at_gaara(r, url.path(), header("authorization"))) }
        if header("authorization") != format!("Bearer {KEY}") && header("x-api-key") != KEY { return ok(401, json!({ "message": "Invalid credentials" })) }
        let path = url.path().to_string();
        let id = path.rsplit('/').next().unwrap_or_default().to_string();
        let asks: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        match r.method.as_str() {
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
                let name = asks["labels"]["superci"].as_str().or(asks["metadata"]["superci"].as_str()).or(asks["metadata"]["labels"]["superci"].as_str()).unwrap_or_default().to_string();
                kept.next += 1;
                // (Blaxel's id is the name it is given.)
                let id = if word == "blaxel" { name.clone() } else { format!("{word}{}", kept.next) };
                kept.machines.insert(id.clone(), (word, name));
                ok(200, match word { "e2b" => json!({ "sandboxID": id, "domain": "e2b.app", "envdAccessToken": "in-it" }), "daytona" => json!({ "id": id, "state": "started", "toolboxProxyUrl": "https://proxy.app.daytona.io/toolbox" }), "blaxel" => json!({ "metadata": { "name": id, "url": format!("https://sbx-{id}.us-pdx-1.bl.run") }, "status": "DEPLOYED", "state": "STANDBY" }), _ => json!({ "id": id, "state": "running" }) })
            }
            "DELETE" => { kept.machines.remove(&id); ok(200, json!({})) }
            _ => {
                let rows: Vec<Value> = kept.machines.iter().filter(|(_, (w, _))| *w == word).map(|(id, (_, name))| match word {
                    "daytona" => json!({ "id": id, "state": "started", "labels": { "superci": name } }),
                    "e2b" => json!({ "sandboxID": id, "metadata": { "superci": name } }),
                    "blaxel" => json!({ "metadata": { "name": id, "labels": { "superci": name } }, "status": "DEPLOYED" }),
                    _ => json!({ "id": id, "metadata": { "superci": name } }),
                }).collect();
                ok(200, match word { "daytona" => json!({ "items": rows }), "e2b" | "blaxel" => json!(rows), _ => json!({ "vms": rows }) })
            }
        }
    }
}

impl Kept {
    /// Gaara's answers, with its codes: a snapshot's name is one's alone, and no machine starts from one that is not there.
    fn at_gaara(&mut self, r: &Request, path: &str, auth: &str) -> Response {
        let answer = |status: u16, v: Value| Response::new(status, "application/json", v.to_string());
        let no = |status: u16, code: &str, said: &str| answer(status, json!({ "code": code, "error": said }));
        let only = auth == format!("Bearer {SANDBOXES_ONLY}");
        if !only && auth != format!("Bearer {KEY}") { return no(401, "not_logged_in", "You're not logged in.") }
        let asks: Value = serde_json::from_slice(&r.body).unwrap_or_default();
        let parts: Vec<&str> = path.trim_start_matches("/v1/").split('/').collect();
        if only && (path.contains("/snapshots") || asks["from_snapshot"].is_string()) { return no(403, "key_no_right", "This API key isn't allowed to do that.") }
        match (r.method.as_str(), parts.as_slice()) {
            ("GET", ["snapshots"]) => answer(200, json!({ "snapshots": self.gaara.iter().map(|(n, id)| json!({ "id": id, "name": n })).collect::<Vec<_>>() })),
            ("DELETE", ["snapshots", id]) => { self.gaara.retain(|(_, i)| i != id); answer(200, json!({ "ok": true })) }
            ("POST", ["sandboxes", _, "snapshots"]) => {
                let name = asks["name"].as_str().unwrap_or_default().to_string();
                if self.gaara.iter().any(|(n, _)| *n == name) { return no(409, "name_in_use", "You already have a snapshot with this name.") }
                self.next += 1;
                let id = format!("snap_{}", self.next);
                self.gaara.push((name.clone(), id.clone()));
                answer(201, json!({ "id": id, "name": name }))
            }
            ("POST", ["sandboxes", _, "commands"]) => answer(202, json!({ "command_id": asks["command_id"], "state": "running" })),
            ("GET", ["sandboxes", _, "commands", id]) if self.gaara_works > 0 => { self.gaara_works -= 1; answer(200, json!({ "command_id": id, "state": "running" })) }
            ("GET", ["sandboxes", _, "commands", id]) => answer(200, json!({ "command_id": id, "state": "finished", "exit_code": 0, "end_reason": "exited" })),
            ("POST", ["sandboxes"]) if asks["from_snapshot"].as_str().is_some_and(|s| !self.gaara.iter().any(|(n, _)| n == s)) => no(404, "not_found", "Not found"),
            ("POST", ["sandboxes"]) => {
                self.next += 1;
                let id = format!("gaara{}", self.next);
                self.machines.insert(id.clone(), ("gaara-sandboxes", asks["labels"]["superci"].as_str().unwrap_or_default().to_string()));
                answer(201, json!({ "id": id, "state": "running", "labels": asks["labels"], "money": { "plan": { "id": self.gaara_plan.as_deref().unwrap_or("pro") } } }))
            }
            ("GET", ["sandboxes"]) => answer(200, json!({ "sandboxes": self.machines.iter().filter(|(_, (w, _))| *w == "gaara-sandboxes").map(|(id, (_, name))| json!({ "id": id, "state": "running", "labels": { "superci": name } })).collect::<Vec<_>>() })),
            ("DELETE", ["sandboxes", id]) => { self.machines.remove(*id); answer(200, json!({ "ok": true })) }
            _ => no(404, "not_found", "Not found"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Gaara refuses: a key it does not know, one for its sandboxes alone at anything kept, a name twice, and a
    /// machine from what is not there.
    #[test]
    fn gaara_starts_from_what_is_kept_there_and_by_a_key_that_may() {
        let boxes = Sandboxes::default();
        let ask = |key: &str, method: &str, path: &str, asks: Value| boxes.answer(&Request::new(method, &format!("https://app.gaara.sh/v1/{path}")).with_header("authorization", &format!("Bearer {key}")).with_body(asks.to_string().into_bytes())).unwrap().status;
        let from = json!({ "from_snapshot": "superci-runner", "labels": { "superci": "superci-abc-1" } });
        assert_eq!([ask("other", "GET", "sandboxes", json!({})), ask(SANDBOXES_ONLY, "GET", "snapshots", json!({})), ask(SANDBOXES_ONLY, "POST", "sandboxes", from.clone()), ask(KEY, "POST", "sandboxes", from.clone())], [401, 403, 403, 404]);
        let name = json!({ "name": "superci-runner" });
        assert_eq!([ask(SANDBOXES_ONLY, "POST", "sandboxes", json!({})), ask(KEY, "POST", "sandboxes/gaara1/snapshots", name.clone()), ask(KEY, "POST", "sandboxes/gaara1/snapshots", name), ask(KEY, "POST", "sandboxes", from)], [201, 201, 409, 201]);
        assert_eq!((boxes.gaara_kept(), boxes.machines("gaara-sandboxes").len(), ask(KEY, "GET", "elsewhere", json!({}))), (vec!["superci-runner".to_string()], 2, 404));
        assert_eq!((ask(KEY, "DELETE", "snapshots/snap_2", json!({})), ask(KEY, "DELETE", "sandboxes/gaara1", json!({}))), (200, 200));
        assert_eq!((boxes.gaara_kept(), boxes.machines("gaara-sandboxes")), (vec![], vec![("gaara3".to_string(), "superci-abc-1".to_string())]));
    }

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
