//! A control plane whose people have pages and no commands: every message that says how something is done says it as whoever
//! runs it does (`superci_core::ways`). In a file of its own, as that is said once for a whole program.
use std::cell::RefCell;
use std::collections::BTreeMap;

use async_trait::async_trait;
use futures::executor::block_on;
use serde_json::{json, Value};
use superci_core::crypto::{hex, hmac_sha256};
use superci_core::io::{self, Clock, Http, Request, Response, Store, Timer};
use superci_core::plane::{Cache, Config, ControlPlane, Pool};
use superci_core::ways::{self, To, Ways};

struct Pages;
impl Ways for Pages {
    fn way(&self, to: To) -> String { format!("the page of {to:?}") }
    fn page(&self, to: To, plane: &str) -> Option<String> { Some(format!("{plane}/{}", match to { To::Computers => "computers".to_string(), To::CodeHost => "connect/github".into(), To::Order(q) => format!("routing/{q}"), _ => return None })) }
}

#[derive(Default)]
struct Memory(RefCell<BTreeMap<String, String>>);

#[async_trait(?Send)]
impl Store for Memory {
    async fn get(&self, key: &str) -> io::Result<Option<String>> { Ok(self.0.borrow().get(key).cloned()) }
    async fn put(&self, key: &str, value: String) -> io::Result<()> { self.0.borrow_mut().insert(key.into(), value); Ok(()) }
    async fn put_if_absent(&self, key: &str, value: String) -> io::Result<bool> { Ok(self.0.borrow_mut().try_insert_(key, value)) }
    async fn delete(&self, key: &str) -> io::Result<()> { self.0.borrow_mut().remove(key); Ok(()) }
    async fn list(&self, prefix: &str) -> io::Result<Vec<(String, String)>> { Ok(self.0.borrow().iter().filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.clone(), v.clone())).collect()) }
}
trait Absent { fn try_insert_(&mut self, key: &str, value: String) -> bool; }
impl Absent for BTreeMap<String, String> {
    fn try_insert_(&mut self, key: &str, value: String) -> bool { if self.contains_key(key) { return false } self.insert(key.into(), value); true }
}

/// GitHub and every cloud: nobody answers.
struct Nowhere;
#[async_trait(?Send)]
impl Http for Nowhere { async fn send(&self, r: Request) -> io::Result<Response> { Err(format!("nobody at {}", r.url)) } }
#[async_trait(?Send)]
impl Timer for Nowhere { async fn wake_in(&self, _: u64) -> io::Result<()> { Ok(()) } }
impl Clock for Nowhere { fn now_ms(&self) -> u64 { 1_790_000_000_000 } }

/// What becomes of a job that comes to a control plane set as `with` says.
fn job(label: &str, with: impl Fn(&mut Config)) -> String { job_after(0.0, label, with) }
/// The same, so many dollars spent there today.
fn job_after(spent: f64, label: &str, with: impl Fn(&mut Config)) -> String {
    let (store, cache) = (Memory::default(), Cache::default());
    let ran = json!({ "job_id": 9, "run_id": 1, "repo": "acme/app", "state": "done", "at_ms": 1_789_996_400_000u64, "ended_ms": 1_790_000_000_000u64, "installation_id": 42, "cloud": "aws", "usd_per_hour": spent, "seen_in_progress": true });
    store.0.borrow_mut().insert("job:9".into(), ran.to_string());
    let mut config = Config::new("abc123def456".into());
    config.app = Some(serde_json::from_value(json!({ "id": 99, "slug": "superci-acme", "pem": "", "webhook_secret": "whsec", "owner": "acme", "owner_is_org": true })).unwrap());
    (config.aws_own, config.aws_own_creds) = (Some(("111111111111".into(), "us-east-1".into())), Some(serde_json::from_value(json!({ "access_key_id": "AK", "secret_access_key": "sk", "session_token": null, "expires_at_ms": 1_800_000_000_000u64 })).unwrap()));
    config.routing.order = vec![Pool::of("aws")];
    with(&mut config);
    let body = json!({ "action": "queued", "workflow_job": { "id": 1, "run_id": 3, "name": "test", "labels": [label] }, "repository": { "full_name": "acme/app", "private": true }, "installation": { "id": 42 } }).to_string();
    let signed = format!("sha256={}", hex(&hmac_sha256(b"whsec", body.as_bytes())));
    let r = Request::new("POST", "https://plane.acme.example/webhook").with_header("x-github-event", "workflow_job").with_header("x-hub-signature-256", &signed).with_body(body);
    let a = block_on(ControlPlane { store: &store, http: &Nowhere, clock: &Nowhere, timer: &Nowhere, config: &config, cache: &cache, containers: None }.handle(r));
    let kept: Value = store.0.borrow().get("job:1").and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
    format!("{} {} {}", a.status, a.body_text(), kept["error"].as_str().unwrap_or_default())
}

#[test]
fn a_message_says_where_a_thing_is_done_as_whoever_runs_the_control_plane_does() {
    ways::are(&Pages);
    // (Once: what is said after changes nothing.)
    ways::are(&ways::Commands);
    let over = |said: String, has: &str| assert!(said.contains(has) && !said.contains("`superci"), "{said}\nhas not: {has}");
    over(job("superci", |c| c.routing.monthly_usd = Some(0.0)), "its jobs go only where they cost nothing (the page of Spend(Ci, Month) lets it spend)");
    over(job_after(2.0, "superci", |c| c.routing.monthly_usd = Some(2.0)), "or until the limit is raised (the page of Spend(Ci, Month))");
    over(job_after(2.0, "superci", |c| c.routing.daily_usd = Some(2.0)), "or until the limit is raised (the page of Spend(Ci, Day))");
    over(job("superci", |c| c.routing.daily_usd = Some(0.01)), "a shorter longest job (the page of Minutes(\"standard\")) or a higher limit (the page of Spend(Ci, Day)) makes room");
    over(job("superci/provider=gcp", |_| {}), "by its word, as the page of Runners has it");
    over(job("superci/image=ghcr.io/acme/ci:1", |_| {}), "or give it a name (the page of NameImage { name: None, reference: Some(\"ghcr.io/acme/ci:1\") })");
}

/// What is left until jobs come to a computer, said to its app: each with the page where it is done, where its people have one.
#[test]
fn a_computers_app_is_told_the_page_where_each_thing_left_is_done() {
    ways::are(&Pages);
    let (store, cache) = (Memory::default(), Cache::default());
    let key = "superci_host_key-of-h1";
    let host = json!({ "id": "h1", "runner": "computers", "machine": { "name": "Office PC", "os": "windows", "arch": "x64", "cpus": 4, "memory_mb": 15360, "version": "0.34.0" }, "key_hash": superci_core::crypto::sha256_hex(key.as_bytes()), "by": "octocat", "joined_ms": 1_789_000_000_000u64, "last_ms": 1_790_000_000_000u64,
        "room": { "jobs": 1, "cpus": 4, "memory_mb": 7168, "job_cpus": 4, "job_memory_mb": 7168, "job_disk_gb": 60, "github_sizing": true } });
    store.0.borrow_mut().extend([("host:h1".to_string(), host.to_string()), (format!("hkey:{}", superci_core::crypto::sha256_hex(key.as_bytes())), "h1".into())]);
    let mut config = Config::new("abc123def456".into());
    config.records = serde_json::from_value(json!({ "accounts": [{ "name": "computers", "provider": "machine" }], "runners": [{ "name": "computers", "account": "computers" }] })).unwrap();
    config.routing.order = vec![Pool::of("computers")];
    let lacks = |config: &Config| {
        let r = Request::new("POST", "https://plane.acme.example/hosts/hello").with_header("authorization", &format!("Bearer {key}")).with_body(json!({ "room": host["room"], "running": [], "lacks": true }).to_string());
        let a = block_on(ControlPlane { store: &store, http: &Nowhere, clock: &Nowhere, timer: &Nowhere, config, cache: &cache, containers: None }.handle(r));
        let said: Value = serde_json::from_str(&a.body_text()).unwrap();
        said["lacks"].as_array().unwrap().iter().map(|l| format!("{} {} {}", l["what"].as_str().unwrap(), l["button"].as_str().unwrap_or("-"), l["page"].as_str().unwrap_or("-"))).collect::<Vec<_>>()
    };
    let at = "https://plane.acme.example";
    // Not connected to GitHub; and what the app does itself has no page.
    assert_eq!(lacks(&config), [format!("github Connect GitHub {at}/connect/github"), "size Give jobs more -".into()]);
    // In no order; and jobs of another architecture, which only their label can change.
    let off = Config { routing: superci_core::plane::Routing { order: vec![Pool { off: true, ..Pool::of("computers") }], ..config.routing.clone() }, ..config.clone() };
    assert_eq!(lacks(&off)[1], format!("off Change the order {at}/routing/standard"));
    config.machine.arch = Some("arm64".into());
    assert_eq!(lacks(&config)[1], format!("arch Fix this {at}/computers"));
}

/// SuperCI's own way of each: a command, of the queue it is for where that is not the default one.
#[test]
fn what_a_job_waits_for_is_done_by_a_command_too() {
    let of = |to: To| ways::Commands.way(to);
    assert_eq!([of(To::Computers), of(To::CodeHost), of(To::Order("web"))], ["`superci hosts list`", "`superci connections create github OWNER`", "`superci runners order CLOUD... --queue=web`"]);
    let machine = |queue, arch, size| of(To::Machine { queue, arch, size });
    assert_eq!([machine("standard", Some("arm64"), None), machine("web", None, Some((2, 7))), machine("web", Some("arm64"), Some((2, 7)))],
        ["`superci machine update --arch=arm64`", "`superci machine update --cpu=2 --ram=7 --queue=web`", "`superci machine update --arch=arm64 --cpu=2 --ram=7 --queue=web`"]);
}

/// No message names a command by itself, or whoever has none would read it: each is said by `ways`. (But those read
/// beside the command they name: what a computer asks a cloud to be allowed, and what a team's own people are told.)
#[test]
fn every_command_a_message_names_is_said_by_ways() {
    fn files(at: &std::path::Path, all: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(at).unwrap() { let p = e.unwrap().path(); if p.is_dir() { files(&p, all) } else if p.extension().is_some_and(|x| x == "rs") { all.push(p) } }
    }
    let mut all = vec![];
    files(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut all);
    let mut named = vec![];
    for p in &all {
        let name = p.file_name().unwrap().to_str().unwrap();
        if ["ways.rs", "permissions.rs", "people.rs"].contains(&name) { continue }
        let text = std::fs::read_to_string(p).unwrap();
        let said = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        // (A comment may name one: they begin a line, or follow its code.)
        for l in said.lines().filter(|l| !l.trim_start().starts_with("//")) {
            if let Some(i) = l.find("`superci ").filter(|i| l[..*i].matches('"').count() % 2 == 1) { named.push(format!("{name}: {}", &l[i..].chars().take(60).collect::<String>())) }
        }
    }
    assert!(all.len() > 40 && named.is_empty(), "{named:#?}");
}
