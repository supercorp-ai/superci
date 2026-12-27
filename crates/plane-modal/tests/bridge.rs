//! The Modal control plane's program as plane.py runs it: the real `superci-plane`, given each request as one JSON
//! line on stdin, and what only Modal's client can do (its Dict, wake-ups, sandboxes) answered here as plane.py
//! answers it. Its calls to GitHub are answered by the test kit's stand-in.
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use superci_testkit::{Aws, GitHub, GitLab};

const PLANE: &str = "mdplane00001";

fn now_ms() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64 }

/// plane.py's side: the program it started, the Dict it keeps for it, and what was asked of it.
struct PlanePy {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    dict: BTreeMap<String, String>,
    asked: Vec<Value>,
    /// What the next question of this op is answered with instead (an error, an answer without what it should say).
    answers: BTreeMap<String, Value>,
    /// Questions it refuses each time, with what it says then.
    refuses: BTreeMap<String, Value>,
}

impl Drop for PlanePy {
    // (Stopped as Modal stops a container, so a coverage tool's buffered evidence is written; killed if it stays.)
    fn drop(&mut self) {
        self.input.take();
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM); }
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until { if let Ok(Some(_)) = self.child.try_wait() { return } std::thread::sleep(Duration::from_millis(20)) }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl PlanePy {
    fn start(aws: &Aws) -> PlanePy { Self::start_with(&aws.url, Some("AcmeCI")) }

    /// Started with the clouds' stand-in at `stand_in`, and its label from the deploy (none: the default).
    fn start_with(stand_in: &str, label: Option<&str>) -> PlanePy {
        let mut c = Command::new(env!("CARGO_BIN_EXE_superci-plane"));
        c.env("PLANE_ID", PLANE).env("SUPERCI_STAND_IN", stand_in).env_remove("LABEL").stdin(Stdio::piped()).stdout(Stdio::piped());
        if let Some(l) = label { c.env("LABEL", l); }
        let mut child = c.spawn().unwrap();
        let (input, output) = (child.stdin.take(), BufReader::new(child.stdout.take().unwrap()));
        PlanePy { child, input, output, dict: BTreeMap::new(), asked: vec![], answers: BTreeMap::new(), refuses: BTreeMap::new() }
    }

    fn line(&mut self) -> Option<Value> {
        let mut line = String::new();
        if self.output.read_line(&mut line).ok()? == 0 { return None }
        Some(serde_json::from_str(&line).unwrap())
    }

    fn send(&mut self, v: &Value) { let i = self.input.as_mut().unwrap(); writeln!(i, "{v}").unwrap(); i.flush().unwrap(); }

    /// A question answered, by its number.
    fn answer(&mut self, q: &Value, mut a: Value) { a["n"] = q["n"].clone(); self.send(&a) }

    /// A message given, its questions answered as plane.py answers them, until its answer (or the program's end).
    fn exchange(&mut self, msg: Value) -> Option<Value> {
        self.send(&msg);
        loop {
            let q = self.line()?;
            if q["type"] != "ask" { return Some(q) }
            self.answered(q);
        }
    }

    /// One question answered as plane.py answers it.
    fn answered(&mut self, q: Value) {
        self.asked.push(q.clone());
        let op = q["op"].as_str().unwrap().to_string();
        if let Some(a) = self.answers.remove(&op).or_else(|| self.refuses.get(&op).cloned()) { return self.answer(&q, a) }
        let key = q["key"].as_str().unwrap_or_default().to_string();
        let a = match op.as_str() {
            "get" => json!({ "value": self.dict.get(&key) }),
            "get_many" => json!({ "values": q["keys"].as_array().unwrap().iter().map(|k| self.dict.get(k.as_str().unwrap())).collect::<Vec<_>>() }),
            "put" => { self.dict.insert(key.clone(), q["value"].as_str().unwrap().into()); self.end(&key, q["until"].as_u64()); json!({}) }
            "put_many" => {
                for r in q["records"].as_array().unwrap() {
                    let key = r[0].as_str().unwrap();
                    self.dict.insert(key.into(), r[1].as_str().unwrap().into());
                    self.end(key, r[2].as_u64());
                }
                json!({})
            }
            "put_if_absent" => {
                let created = !self.dict.contains_key(&key);
                if created { self.dict.insert(key.clone(), q["value"].as_str().unwrap().into()); self.end(&key, None) }
                json!({ "created": created })
            }
            "swap" => {
                let swapped = self.dict.get(&key).map(String::as_str) == q["was"].as_str();
                if swapped { self.dict.insert(key.clone(), q["value"].as_str().unwrap().into()); self.end(&key, q["until"].as_u64()) }
                json!({ "swapped": swapped })
            }
            "delete" => { self.dict.remove(&key); self.dict.remove(&format!("~e:{key}")); json!({}) }
            "expire" => {
                let now = q["now_ms"].as_u64().unwrap();
                let due: Vec<(String, u64, String)> = self.dict.keys().filter_map(|m| { let (u, k) = m.strip_prefix("~x:")?.split_once(':')?; Some((m.clone(), u.parse().ok()?, k.to_string())) }).filter(|(_, u, _)| *u <= now).collect();
                let mut gone = 0;
                for (mark, until, k) in due {
                    if self.dict.get(&format!("~e:{k}")).map(String::as_str) == Some(until.to_string().as_str()) { self.dict.remove(&k); self.dict.remove(&format!("~e:{k}")); gone += 1 }
                    self.dict.remove(&mark);
                }
                json!({ "gone": gone })
            }
            "list" => { let p = q["prefix"].as_str().unwrap(); json!({ "items": self.dict.iter().filter(|(k, _)| k.starts_with(p)).map(|(k, v)| json!([k, v])).collect::<Vec<_>>() }) }
            "migrate" => json!({ "done": true }),
            "wake" => json!({}),
            "woken" => json!({ "woken": self.asked.iter().filter(|q| q["op"] == "woken").count() == 1 }),
            "sandbox_start" => json!({ "id": format!("sb-{}", self.asked.len()) }),
            "sandbox_stop" => json!({}),
            "sandbox_snapshot" => json!({ "id": format!("disk-of-{}", q["id"].as_str().unwrap()) }),
            "job_program" => json!({ "program": STANDARD.encode(b"ELF") }),
            other => panic!("plane.py has no {other}"),
        };
        self.answer(&q, a);
    }

    /// A record's end, as plane.py keeps it beside it (`~e:<key>`, and a mark `~x:<until>:<key>`); none: taken out.
    fn end(&mut self, key: &str, until: Option<u64>) {
        match until {
            Some(u) => { self.dict.insert(format!("~e:{key}"), u.to_string()); self.dict.insert(format!("~x:{u:013}:{key}"), String::new()); }
            None => { self.dict.remove(&format!("~e:{key}")); }
        }
    }

    /// An event delivered as plane.py delivers it: its answer, then what the program left for after it, handed back.
    fn deliver(&mut self, msg: Value) -> Option<Value> {
        let answer = self.exchange(msg.clone())?;
        if answer["later"].as_array().is_some_and(|l| !l.is_empty()) {
            let done = self.exchange(json!({ "kind": "later", "url": msg["url"], "what": answer["later"], "secrets": msg["secrets"] }))?;
            assert_eq!(done["type"], "done", "{done}");
        }
        Some(answer)
    }

    fn ops(&self) -> Vec<String> { self.asked.iter().map(|q| q["op"].as_str().unwrap().to_string()).collect() }
}

/// A request through the endpoint, as plane.py hands it on (its body in base64), with the settings the dashboard's Dict
/// has.
fn request(method: &str, path: &str, headers: Value, body: &[u8], secrets: &Value) -> Value {
    json!({ "kind": "request", "method": method, "url": format!("https://acmeorg--superci-plane-{PLANE}.modal.run{path}"), "headers": headers, "body": STANDARD.encode(body), "secrets": secrets })
}

fn body(answer: &Value) -> String { String::from_utf8(STANDARD.decode(answer["body"].as_str().unwrap()).unwrap()).unwrap() }

fn aws() -> Aws {
    let aws = Aws::serve();
    *aws.github.lock().unwrap() = Some(GitHub::default());
    aws
}

#[test]
fn the_control_plane_answers_plane_py_keeps_its_dict_and_starts_sandboxes_as_modal_runs_it() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string(), "GITLAB": GitLab::connection().to_string(), "DEVICE_KEY_4102444800_TEST": "dashboard-key-for-tests-0001", "UNREAD": 1 });
    let mut py = PlanePy::start(&aws);
    // Its endpoint: what it answers, its label from the deploy, its state in the Dict.
    let health = py.exchange(request("GET", "/health", json!({ "Accept": "application/json", "x-number": 1 }), b"", &secrets)).unwrap();
    assert_eq!((health["type"].as_str(), health["status"].as_u64()), (Some("response"), Some(200)), "{health}");
    let said: Value = serde_json::from_str(&body(&health)).unwrap();
    assert_eq!((said["plane"].as_str(), said["label"].as_str()), (Some(PLANE), Some("acmeci")), "{said}");
    // A message saying nothing of its method, address or body: asked as a GET of /.
    let bare = py.exchange(json!({ "kind": "request", "secrets": {} })).unwrap();
    assert_eq!(bare["type"], "response", "{bare}");
    // A job queued at GitHub: its sandbox started by plane.py, as large as asked, with its runner's settings.
    // GitHub has its answer first (it waits ten seconds, and each read and write here is a call to Modal's API): the
    // sandbox is left for after, and started once plane.py hands that back.
    let (_, hook) = gh.queue("build", "acmeci", now_ms());
    let msg = request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1, "content-type": "application/json" }), &hook.0, &secrets);
    let started = py.exchange(msg.clone()).unwrap();
    assert!(started["status"].as_u64().unwrap() < 300, "{started} {}", body(&started));
    assert!(started["later"].as_array().is_some_and(|l| l.len() == 1) && !py.ops().iter().any(|o| o == "sandbox_start"), "{started} {:?}", py.ops());
    let done = py.exchange(json!({ "kind": "later", "url": msg["url"], "what": started["later"], "secrets": secrets })).unwrap();
    assert_eq!(done, json!({ "type": "done", "error": null }));
    let start = py.asked.iter().find(|q| q["op"] == "sandbox_start").cloned().unwrap_or_else(|| panic!("{:?}", py.ops()));
    assert!(start["jit"].as_str().is_some_and(|j| !j.is_empty()) && start["cpu"].as_u64().is_some(), "{start}");
    // One plane.py starts without saying its sandbox, one it could not start: the job not left as started.
    for answer in [json!({}), json!({ "error": "Modal has no room" })] {
        py.answers.insert("sandbox_start".into(), answer);
        let (_, hook) = gh.queue("test", "acmeci", now_ms());
        py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    }
    // A label it cannot read: a sandbox that fails the job, saying why.
    let (_, hook) = gh.queue("odd", "acmeci/cpu=banana", now_ms());
    py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    assert!(py.asked.iter().any(|q| q["op"] == "sandbox_start" && q["fail"].is_string()), "{:?}", py.ops());
    // A GitLab job: no sandbox (Modal runs no Docker).
    let lab = GitLab::default();
    let (_, pending) = lab.pending("gl-test", &["acmeci"], now_ms());
    let before = py.ops().iter().filter(|o| *o == "sandbox_start").count();
    py.deliver(request("POST", "/gitlab/webhook", json!({ "x-gitlab-event": "Job Hook", "x-gitlab-token": superci_testkit::gitlab::HOOK_SECRET }), &pending, &secrets)).unwrap();
    assert_eq!(py.ops().iter().filter(|o| *o == "sandbox_start").count(), before);
    // The first job's log, where GitHub keeps it (a link GitHub gives without following it).
    let first: u64 = start["name"].as_str().unwrap().rsplit('-').next().unwrap().parse().unwrap_or(0);
    let log = py.exchange(request("GET", &format!("/job/log?id={first}&link=1"), json!({ "authorization": "Bearer dashboard-key-for-tests-0001" }), b"", &secrets)).unwrap();
    eprintln!("log: {}", body(&log));
    // The first job done at GitHub: its sandbox stopped.
    let (id, _) = (first, ());
    py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": gh.start(id).1 }), &gh.start(id).0, &secrets)).unwrap();
    let fin = gh.finish(id, "success", "ok", now_ms());
    py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": fin.1 }), &fin.0, &secrets)).unwrap();
    // One cancelled at GitHub before its runner took it: its sandbox kept a moment for the next job, then stopped.
    let (cancelled, hook) = gh.queue("lint", "acmeci", now_ms());
    py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    let fin = gh.finish(cancelled, "cancelled", "", now_ms());
    py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": fin.1 }), &fin.0, &secrets)).unwrap();
    let stops = |py: &PlanePy| py.ops().iter().filter(|o| *o == "sandbox_stop").count();
    let before = stops(&py);
    let key = format!("job:{cancelled}");
    let mut kept: Value = serde_json::from_str(&py.dict[&key]).unwrap();
    kept["idle_since"] = json!(kept["idle_since"].as_u64().unwrap() - 21_000);
    py.dict.insert(key, kept.to_string());
    py.exchange(json!({ "kind": "alarm", "secrets": secrets })).unwrap();
    assert_eq!(stops(&py), before + 1, "{:?}", py.ops());
    // A list from the Dict with entries that are not a name and a value: left out; one not made.
    py.answers.insert("list".into(), json!({ "items": [[1, "x"], ["k", 2], "neither"] }));
    py.answers.insert("put_if_absent".into(), json!({ "error": "the Dict is busy" }));
    py.exchange(json!({ "kind": "alarm", "secrets": secrets })).unwrap();
    py.answers.insert("migrate".into(), json!({ "error": "the old Dict is not there" }));
    py.exchange(json!({ "kind": "alarm", "secrets": secrets })).unwrap();
    // The bridge must send these to plane.py, even when the caller ignores the result.
    assert!(py.asked.iter().any(|q| q["op"] == "put_if_absent" && q["key"].is_string() && q["value"].is_string()), "{:?}", py.ops());
    assert!(py.asked.iter().any(|q| q["op"] == "delete" && q["key"].is_string()), "{:?}", py.ops());
    assert!(py.asked.iter().any(|q| q["op"] == "wake" && q["at_ms"].is_u64()), "{:?}", py.ops());
    // Its upkeep, as the schedule calls it.
    let done = py.exchange(json!({ "kind": "alarm", "secrets": secrets })).unwrap();
    assert_eq!(done, json!({ "type": "done", "error": null }));
    // Each write with its end one question (plane.py keeps ends beside records), and what has passed its end taken out
    // by plane.py in one.
    assert!(py.asked.iter().any(|q| q["op"] == "put" && q["until"].is_u64()) && py.ops().iter().any(|o| o == "swap") && py.ops().iter().any(|o| o == "expire"), "{:?}", py.ops());
    assert!(!py.asked.iter().any(|q| q["key"].as_str().is_some_and(|k| k.starts_with("~e:") || k.starts_with("~x:"))), "no end asked for apart");
    // The Dict not answering (what it lists, then what it holds): said, the upkeep's error given back.
    for op in ["list", "get"] {
        py.answers.insert(op.into(), json!({ "error": "the Dict is not there" }));
        let failed = py.exchange(json!({ "kind": "alarm", "secrets": secrets })).unwrap();
        assert!(failed["error"].as_str().is_some_and(|e| e.contains("the Dict is not there")), "{op}: {failed}");
        py.answers.clear();
    }
    // plane.py gone while the program waits for an answer: said as the request's answer, and the program ends.
    py.send(&request("GET", "/health", json!({}), b"", &secrets));
    let q = py.line().unwrap();
    assert_eq!(q["type"], "ask", "{q}");
    py.input.take();
    let last = py.line().unwrap();
    assert_eq!((last["status"].as_u64(), body(&last).as_str()), (Some(500), "plane.py went away"));
    assert_eq!(py.line(), None);
}

/// AWS connected to a control plane in Modal, as to one elsewhere: by the one-time token among its settings, never by
/// another; then a job for AWS gets a machine there, not a sandbox.
#[test]
fn aws_is_connected_by_the_token_in_its_settings_and_starts_a_jobs_machine() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let mut secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string() });
    let mut py = PlanePy::start(&aws);
    let report = |token: &str, secrets: &Value| request("POST", "/aws/callback", json!({ "content-type": "application/json" }),
        json!({ "token": token, "accountId": "123456789012", "region": "us-east-1", "roleArn": format!("arn:aws:iam::123456789012:role/superci-plane-{PLANE}") }).to_string().as_bytes(), secrets);
    let none = py.exchange(report("connect-token-0123456789", &secrets)).unwrap();
    assert_eq!((none["status"].as_u64(), body(&none).as_str()), (Some(409), "no AWS connection in progress"));
    secrets["AWS_CONNECT"] = json!({ "region": "us-east-1", "token": "connect-token-0123456789" }).to_string().into();
    assert_eq!(py.exchange(report("another-token-0123456789", &secrets)).unwrap()["status"], 403);
    let connected = py.exchange(report("connect-token-0123456789", &secrets)).unwrap();
    let said: Value = serde_json::from_str(&body(&connected)).unwrap();
    assert_eq!((connected["status"].as_u64(), &said["connected"]), (Some(200), &json!(true)), "{said}");
    let (_, hook) = gh.queue("build", "acmeci/provider=aws", now_ms());
    py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    assert!(!py.ops().iter().any(|o| o == "sandbox_start"), "{:?}", py.ops());
    let asked = aws.asked.lock().unwrap().iter().map(|a| a.to_string()).collect::<Vec<_>>();
    assert!(asked.iter().any(|a| a.contains("CreateFleet") || a.contains("RunInstances")), "{asked:?}");
}

/// A line that is not a message, or not even text, ends it, as plane.py going away does.
#[test]
fn a_line_that_is_no_message_ends_the_program() {
    for line in [&b"not json\n"[..], b"\xff\xfe\n"] {
        let aws = aws();
        let mut py = PlanePy::start(&aws);
        let i = py.input.as_mut().unwrap();
        i.write_all(line).unwrap();
        i.flush().unwrap();
        assert_eq!(py.line(), None);
        assert!(py.child.wait().unwrap().success());
    }
}

/// An address that answers each request as given: a header that is not text, then a body cut short.
fn odd_server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let at = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || for mut s in listener.incoming().flatten() {
        let mut head = [0u8; 4096];
        let _ = std::io::Read::read(&mut s, &mut head);
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nx-odd: \xff\xfe\r\ncontent-length: 1000\r\nconnection: close\r\n\r\nshort");
    });
    at
}

/// GitHub not reached, or answering amiss (a header that is not text, a body cut short), or an address no request
/// can be made to: the job not started, said in its answer; with no label from the deploy, the default one.
#[test]
fn github_out_of_reach_leaves_the_job_unstarted() {
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string() });
    let closed = "http://127.0.0.1:1".to_string();
    for at in [odd_server(), closed, "http://not a host".to_string()] {
        let gh = GitHub::default();
        let mut py = PlanePy::start_with(&at, None);
        let health = py.exchange(request("GET", "/health", json!({}), b"", &secrets)).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&body(&health)).unwrap()["label"], "superci");
        let (_, hook) = gh.queue("build", "superci", now_ms());
        let answer = py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
        assert_eq!(answer["type"], "response", "{answer}");
        assert!(!py.ops().iter().any(|o| o == "sandbox_start"), "{at}: {:?}", py.ops());
    }
}

/// A run from a computer: its job's sandbox started with the control plane's own runner service, which hands the job to
/// the runner once, then tells it to wait, at once (plane.py holds that answer, once it has let go of the program, so
/// that the runner's other calls are not held behind it).
#[test]
fn a_run_from_a_computer_hands_its_job_once_then_tells_the_runner_to_wait() {
    let aws = aws();
    let key = "superci_run_0123456789abcdef0123456789abcdef";
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string(), "READ_KEY_4102444800_AGENT": format!("{}:runs", superci_core::crypto::sha256_hex(key.as_bytes())) });
    let mut py = PlanePy::start(&aws);
    let workflow = "jobs:\n  test:\n    runs-on: acmeci\n    steps:\n      - run: echo hi\n";
    let made = py.deliver(request("POST", "/runs", json!({ "authorization": format!("Bearer {key}") }), json!({ "workflow": workflow, "path": ".github/workflows/ci.yml", "repository": "acme/app" }).to_string().as_bytes(), &secrets)).unwrap();
    assert_eq!(made["status"].as_u64(), Some(200), "{}", body(&made));
    let start = py.asked.iter().find(|q| q["op"] == "sandbox_start").cloned().unwrap_or_else(|| panic!("{:?}", py.ops()));
    let unb64 = |v: &Value| -> Value { serde_json::from_slice(&STANDARD.decode(v.as_str().unwrap()).unwrap()).unwrap() };
    let server = unb64(&unb64(&start["jit"])[".runner"])["ServerUrl"].as_str().unwrap().to_string();
    let path = server.split_once(".modal.run").unwrap().1.to_string();
    let message = |py: &mut PlanePy| py.exchange(request("GET", &format!("{path}/_apis/distributedtask/pools/1/Message/1"), json!({}), b"", &secrets)).unwrap();
    let first = message(&mut py);
    assert!(body(&first).contains("PipelineAgentJobRequest"), "{}", body(&first));
    let began = Instant::now();
    let then = message(&mut py);
    assert_eq!((then["status"].as_u64(), then["headers"]["x-superci-hold"].as_str()), (Some(204), Some("20000")), "{then}");
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
}

/// A GitHub job its routing sends to AWS (through the role its AWS account gave it), AWS refusing the first request
/// for its rate: asked again after a wait, as the other control planes do, and its machine started.
#[test]
fn a_job_on_aws_is_asked_again_after_a_wait_when_aws_refuses_it_for_its_rate() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    aws.replaying(include_str!("../../cli/fixtures/aws/launch/spot.jsonl"), &[]);
    aws.fail("RunInstances", 503, &superci_testkit::ec2_error("RequestLimitExceeded", "Request limit exceeded."), Some(1));
    let routing = json!({ "order": [{ "cloud": "aws", "max_jobs": 100 }] });
    let secrets = json!({ "GITHUB_APP": GitHub::app().to_string(), "ROUTING": routing.to_string() });
    let mut py = PlanePy::start(&aws);
    py.dict.insert("aws".into(), json!({ "account_id": "111111111111", "region": "us-east-1", "role_arn": format!("arn:aws:iam::111111111111:role/superci-plane-{PLANE}"), "connected": true }).to_string());
    py.dict.insert("aws:no-fleet".into(), now_ms().to_string());
    let (_, hook) = gh.queue("build", "acmeci", now_ms());
    let answer = py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    assert!(answer["status"].as_u64().unwrap() < 300, "{answer} {}", body(&answer));
    let runs = aws.asked.lock().unwrap().iter().filter(|a| a["asked"].as_str().unwrap_or_default().contains("Action=RunInstances")).count();
    let asked: Vec<String> = aws.asked.lock().unwrap().iter().map(|a| format!("{} {}", a["url"], a["asked"].as_str().unwrap_or_default().chars().take(60).collect::<String>())).collect();
    assert!(runs >= 2, "{runs} RunInstances: {}\n{asked:#?}", py.dict["job:90000000001"]);
}

/// The status a page shows reads the jobs it lists, their machines' starts and each day's totals several at once: as
/// many questions to plane.py (each a call to Modal's API) for fifty jobs as for five.
#[test]
fn the_status_reads_its_records_several_at_once_however_many_jobs_there_are() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string(), "DEVICE_KEY_4102444800_TEST": "dashboard-key-for-tests-0001" });
    let mut py = PlanePy::start(&aws);
    // (Its jobs indexed, as every control plane's are once its upkeep has run.)
    py.dict.insert("indexed".into(), now_ms().to_string());
    let (mut questions, mut queued) = (vec![], 0);
    for jobs in [5, 50] {
        while queued < jobs {
            queued += 1;
            let (_, hook) = gh.queue("build", "acmeci", now_ms());
            py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
        }
        // (Asked twice: the first after a new key also notes it.)
        let status = |py: &mut PlanePy| py.exchange(request("GET", "/status", json!({ "authorization": "Bearer dashboard-key-for-tests-0001" }), b"", &secrets)).unwrap();
        py.answers.insert("migrate".into(), json!({ "done": false }));
        let pending: Value = serde_json::from_str(&body(&status(&mut py))).unwrap();
        assert_eq!(pending["store"]["moved"], false);
        status(&mut py);
        let before = py.asked.len();
        let status = status(&mut py);
        let said: Value = serde_json::from_str(&body(&status)).unwrap();
        assert_eq!(said["store"]["moved"], true);
        assert!(py.asked[before..].iter().any(|q| q["op"] == "migrate" && q["budget"] == 0));
        assert_eq!(said["jobs"].as_array().map(Vec::len), Some(jobs), "{}", body(&status));
        let asked: Vec<String> = py.ops()[before..].to_vec();
        assert!(asked.iter().any(|o| o == "get_many"), "{asked:?}");
        questions.push(asked.len());
    }
    assert_eq!(questions[0], questions[1], "as many questions for 50 jobs as for 5");
}

/// What plane.py refuses (the Dict not answering a read of several, a swap, an expiry; a read of several answered with
/// too few) is said as the control plane's own error, as is a job left for after its answer that cannot be started
/// then; a status with nothing to read of several asks for none.
#[test]
fn what_plane_py_refuses_is_said_as_the_control_planes_error() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string(), "DEVICE_KEY_4102444800_TEST": "dashboard-key-for-tests-0001" });
    let mut py = PlanePy::start(&aws);
    let status = |py: &mut PlanePy| py.exchange(request("GET", "/status", json!({ "authorization": "Bearer dashboard-key-for-tests-0001" }), b"", &secrets)).unwrap();
    // (Its indexes made by its first upkeep: the status reads the days' totals several at once.)
    py.exchange(json!({ "kind": "alarm", "secrets": secrets })).unwrap();
    assert_eq!(status(&mut py)["status"].as_u64(), Some(200));
    for (answer, says) in [(json!({ "error": "the Dict is busy" }), "the Dict is busy"), (json!({ "values": [] }), "plane.py did not say each record asked for")] {
        py.answers.insert("get_many".into(), answer);
        let r = status(&mut py);
        assert!(r["status"].as_u64() >= Some(500) && body(&r).contains(says), "{r} {}", body(&r));
    }
    // A job queued with the Dict refusing its swaps: not claimed, said.
    py.answers.insert("swap".into(), json!({ "error": "the Dict is busy" }));
    let (_, hook) = gh.queue("build", "acmeci", now_ms());
    let r = py.exchange(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    assert_eq!(r["type"], "response", "{r}");
    py.answers.clear();
    // One claimed, its start left for after; the Dict not answering then: the left work's error given back.
    let (_, hook) = gh.queue("test", "acmeci", now_ms());
    let msg = request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets);
    let answered = py.exchange(msg.clone()).unwrap();
    assert!(answered["later"].as_array().is_some_and(|l| !l.is_empty()), "{answered}");
    py.refuses.insert("get".into(), json!({ "error": "the Dict is not there" }));
    let done = py.exchange(json!({ "kind": "later", "url": msg["url"], "what": answered["later"], "secrets": secrets })).unwrap();
    assert!(done["error"].as_str().is_some_and(|e| e.contains("the Dict is not there")), "{done}");
    // A first upkeep (it takes out what passed its end), the Dict refusing that: it goes on, the refusal asked once.
    let mut py = PlanePy::start(&aws);
    py.answers.insert("expire".into(), json!({ "error": "the Dict is busy" }));
    let done = py.exchange(json!({ "kind": "alarm", "secrets": secrets })).unwrap();
    assert!(done["type"] == "done" && py.ops().iter().filter(|o| *o == "expire").count() == 1, "{done} {:?}", py.ops());
}

/// While a sandbox takes long to start, the sweep that waits for it asks whether another was wanted, and has what waits
/// now started beside it: plane.py runs no other sweep meanwhile.
#[test]
fn a_sweep_waiting_for_a_slow_sandbox_starts_the_job_that_came_meanwhile() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string() });
    let mut py = PlanePy::start(&aws);
    let waits = |py: &mut PlanePy| {
        let (id, _) = gh.queue("build", "acmeci", now_ms());
        let job = json!({ "job_id": id, "run_id": 3, "repo": superci_testkit::github::REPO, "state": "waiting", "label": "acmeci", "at_ms": now_ms() - 60_000, "installation_id": superci_testkit::github::INSTALLATION, "app_id": superci_testkit::github::APP_ID, "cloud": "", "seen_in_progress": false });
        py.dict.insert(format!("job:{id}"), job.to_string());
        py.dict.insert(format!("live:{id}"), String::new());
        id
    };
    py.dict.insert("plane_url".into(), json!("https://acme--superci-plane.modal.run").to_string());
    let first = waits(&mut py);
    let mut later = 0;
    py.send(&json!({ "kind": "alarm", "secrets": secrets }));
    // (The first sandbox is not up until the second is asked for.)
    let mut held = None;
    let done = loop {
        let q = py.line().unwrap();
        if q["type"] != "ask" { break q }
        if q["op"] == "sandbox_start" && held.is_none() { held = Some(q); continue }
        if q["op"] == "woken" && later == 0 { later = waits(&mut py) }
        let second = q["op"] == "sandbox_start";
        py.answered(q);
        if second { py.answered(held.clone().unwrap()) }
    };
    assert_eq!(done, json!({ "type": "done", "error": null }));
    let state = |id: u64| py.dict.get(&format!("job:{id}")).map(|j| serde_json::from_str::<Value>(j).unwrap()["state"].as_str().unwrap().to_string());
    assert_eq!((state(first).as_deref(), state(later).as_deref()), (Some("launched"), Some("launched")), "{:?} {:?}", py.ops(), py.dict);
}

/// A new job's indexes are written with one question (each write is a call to Modal's API, made side by side by
/// plane.py): among the live jobs, the recent ones and its run's.
#[test]
fn a_new_jobs_indexes_are_one_question() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string() });
    let mut py = PlanePy::start(&aws);
    let (_, hook) = gh.queue("build", "acmeci", now_ms());
    py.exchange(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    let kind = |r: &Value| r[0].as_str().unwrap().split(':').next().unwrap().to_string();
    let first = py.asked.iter().find(|q| q["op"] == "put_many").unwrap()["records"].as_array().unwrap();
    assert_eq!(first.iter().map(kind).collect::<Vec<_>>(), ["live", "recent", "runjob"], "{first:?}");
    assert!(first[0][2].is_null() && first[1][2].as_u64() > Some(now_ms()), "{first:?}");
    assert!(first.iter().all(|r| py.dict.contains_key(r[0].as_str().unwrap())), "{first:?}");
}

/// Modal's Functions put in the order, and an image of the control plane's own: a job gets a Function from that image,
/// told its link; one asking for no preemptible machine, a sandbox from it.
#[test]
fn a_function_and_a_sandbox_from_an_image_of_its_own_are_started_by_plane_py() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let routing = json!({ "order": [{ "cloud": "modal-functions" }, { "cloud": "modal" }], "images": { "own": { "reference": "ghcr.io/acme/ci:1", "modal_secret": "ghcr-read" } } });
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string(), "ROUTING": routing.to_string() });
    let mut py = PlanePy::start(&aws);
    for label in ["acmeci/image=own", "acmeci/image=own/spot=false"] {
        let (_, hook) = gh.queue("build", label, now_ms());
        py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
    }
    let starts: Vec<&Value> = py.asked.iter().filter(|q| q["op"] == "sandbox_start").collect();
    assert_eq!(starts.len(), 2, "{:?}", py.ops());
    assert!(starts.iter().all(|q| q["image"] == "ghcr.io/acme/ci:1" && q["image_secret"] == "ghcr-read"), "{starts:?}");
    assert!(starts[0]["function"] == true && starts[0]["notice"].as_str().is_some_and(|n| n.contains("/interrupted?runner=")), "{}", starts[0]);
    assert!(starts[1].get("function").is_none(), "{}", starts[1]);
}

/// A job with an image of its repository's own: its sandbox is asked for with its order (again later, while Modal fetches
/// what it starts from), has `superci-job` from plane.py, and its disk is kept once the image is made; the next job's
/// sandbox starts from that disk. A disk Modal does not keep is said.
#[test]
fn a_job_with_an_image_of_its_own_starts_from_the_disk_kept_of_the_last() {
    let aws = aws();
    let gh = aws.github.lock().unwrap().clone().unwrap();
    let secrets = json!({ "CONTAINERS": "on", "GITHUB_APP": GitHub::app().to_string() });
    let mut py = PlanePy::start(&aws);
    let queue = |py: &mut PlanePy| {
        let (id, hook) = gh.queue("build", "acmeci/os=ubuntu-slim/image=api", now_ms());
        py.deliver(request("POST", "/webhook", json!({ "x-github-event": "workflow_job", "x-hub-signature-256": hook.1 }), &hook.0, &secrets)).unwrap();
        let q = py.asked.iter().rfind(|q| q["op"] == "sandbox_start").expect("a sandbox asked for").clone();
        let order: Value = serde_json::from_str(q["order"].as_str().expect("its order")).unwrap();
        let link = order["link"].as_str().and_then(|l| l.find("/cache/").map(|at| l[at..].to_string())).expect("its link");
        (id, q, link)
    };
    let asked = |py: &mut PlanePy, method: &str, path: &str, given: &Value| { let a = py.deliver(request(method, path, json!({}), given.to_string().as_bytes(), &secrets)).unwrap(); (a["status"].as_u64(), body(&a)) };
    // Modal is fetching the small image, for the first time: the job waits, and says so.
    py.answers.insert("sandbox_start".into(), json!({ "fetching": true }));
    let (id, ..) = queue(&mut py);
    assert!(py.dict[&format!("job:{id}")].contains("waiting: Modal is fetching the image this job starts from"), "{}", py.dict[&format!("job:{id}")]);

    let (_, q, link) = queue(&mut py);
    assert_eq!((q["image"].as_str(), q["from"].is_null()), (Some(superci_core::ours::slim().as_str()), true), "{q}");
    q["start"].as_str().expect("its start script");
    // The program: none where plane.py cannot read it, or says none.
    let program = format!("{link}/image-program");
    for none in [json!({ "error": "FileNotFoundError: /opt/superci/superci-job" }), json!({})] {
        py.answers.insert("job_program".into(), none);
        assert_eq!(asked(&mut py, "GET", &program, &Value::Null).0, Some(404));
    }
    assert_eq!(asked(&mut py, "GET", &program, &Value::Null), (Some(200), "ELF".to_string()));
    // Its disk: not kept, said why; still being kept; kept, and what the next one starts from.
    let made = |py: &mut PlanePy, link: &str| {
        let (_, said) = asked(py, "POST", &format!("{link}/image"), &json!({ "fingerprints": ["a".repeat(64)], "name": "api", "repo": "acme/app", "fork": null, "has": 0 }));
        let said: Value = serde_json::from_str(&said).unwrap();
        assert_eq!(said["go"], "here", "{said}");
        json!({ "key": said["key"] })
    };
    let snap = |py: &mut PlanePy, link: &str, key: &Value| serde_json::from_str::<Value>(&asked(py, "POST", &format!("{link}/image-snap"), key).1).unwrap();
    let key = made(&mut py, &link);
    py.answers.insert("sandbox_snapshot".into(), json!({ "error": "the disk is too large" }));
    assert_eq!(snap(&mut py, &link, &key), json!({ "ok": false, "why": "the disk is too large" }));
    let (_, q, link) = queue(&mut py);
    assert!(q["from"].is_null(), "{q}");
    let key = made(&mut py, &link);
    py.answers.insert("sandbox_snapshot".into(), json!({ "id": null }));
    assert_eq!([snap(&mut py, &link, &key)["done"].as_bool(), snap(&mut py, &link, &key)["done"].as_bool()], [Some(false), Some(true)]);
    let (_, q, _) = queue(&mut py);
    assert_eq!(q["from"].as_str().map(|f| &f[..8]), Some("disk-of-"), "{q}");
}
