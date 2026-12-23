//! A job's cache node on "this computer" (`superci-host cache-node`, what each job's process serves at the metadata
//! address): the job's questions go on to the real control plane (the test kit's), which scopes them with GitHub's
//! token as for every machine and names objects in place of a bucket's links; the node keeps those on the computer.
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use superci_testkit::serve;

/// A cache node this test started: ended with the test however it ends (one left running would hold its output).
struct Node(std::process::Child);
impl Drop for Node { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

#[test]
fn a_jobs_cache_is_kept_on_its_computer_as_its_control_plane_allows_and_only_that() {
    let served = serve(|_| {});
    served.connect_github();
    // A computer's job's link to the cache (as `start` makes it): no AWS account needed.
    let link = "host-cache-link-000000000001";
    served.store.0.lock().unwrap().insert(format!("cachem:{link}"), serde_json::json!({ "region": "host-habc", "arch": "x86_64", "until": u64::MAX / 4, "runner": "a-runner" }).to_string());
    let dir = std::env::temp_dir().join(format!("superci-host-cache-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    let mut node = Node(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["cache-node", &format!("--plane={}", served.url), &format!("--dir={}", dir.display())]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut at = String::new();
    BufReader::new(node.0.stdout.take().unwrap()).read_line(&mut at).unwrap();
    let base = format!("http://{}", at.trim());
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let post = |what: &str, body: serde_json::Value| -> (u16, serde_json::Value) {
        let mut r = agent.post(&format!("{base}/cache/{link}/{what}")).send(body.to_string()).unwrap();
        (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default())
    };
    // (Its links are at the metadata address, which the job's network sends here.)
    let here = |url: &str| { assert!(url.starts_with("http://169.254.169.254:82/o/c/"), "{url}"); url.replace("http://169.254.169.254:82", &base) };
    let token = |ac: serde_json::Value| superci_testkit::GitHub::job_token(&serde_json::json!({ "repository_id": "197814629", "ac": ac.to_string(), "exp": 4_102_444_800u64 }));
    let main = token(serde_json::json!([{ "Scope": "refs/heads/main", "Permission": 3 }]));
    let reads = token(serde_json::json!([{ "Scope": "refs/heads/main", "Permission": 1 }]));
    let version = "c".repeat(64);

    // Nothing yet; then saved through it, in two pieces, onto the computer's folder.
    assert_eq!(post("lookup", serde_json::json!({ "token": main, "key": "deps", "version": version })).1["hit"], false);
    assert_eq!(post("begin", serde_json::json!({ "token": main, "key": "deps", "version": version })).1["ok"], true);
    let (_, signed) = post("sign", serde_json::json!({ "token": main, "key": "deps", "version": version, "names": ["p00000", "p00001"] }));
    let urls: Vec<String> = signed["urls"].as_array().unwrap().iter().map(|u| here(u.as_str().unwrap())).collect();
    assert_eq!(agent.put(&urls[0]).send(&b"hello "[..]).unwrap().status(), 200);
    assert_eq!(agent.put(&urls[1]).send(&b"world"[..]).unwrap().status(), 200);
    assert_eq!(post("finish", serde_json::json!({ "token": main, "key": "deps", "version": version, "pieces": [["p00000", 6], ["p00001", 5]] })).1["ok"], true);
    // Found again, read whole and by range; nothing else of the folder is.
    let (_, hit) = post("lookup", serde_json::json!({ "token": reads, "key": "deps", "version": version }));
    assert!(hit["hit"] == true && hit["size"] == 11, "{hit}");
    let pieces: Vec<String> = hit["pieces"].as_array().unwrap().iter().map(|p| here(p["url"].as_str().unwrap())).collect();
    assert_eq!(agent.get(&pieces[0]).call().unwrap().body_mut().read_to_string().unwrap(), "hello ");
    let mut part = agent.get(&pieces[1]).header("range", "bytes=1-3").call().unwrap();
    assert_eq!((part.status().as_u16(), part.headers()["content-range"].to_str().unwrap().to_string(), part.body_mut().read_to_string().unwrap()), (206, "bytes 1-3/5".to_string(), "orl".to_string()));
    assert_eq!(agent.get(&pieces[1]).header("range", "bytes=9-").call().unwrap().status(), 416);
    let other = pieces[0].replace("p00000", "p00009");
    assert_eq!(agent.get(&other).call().unwrap().status(), 403);
    // A job that only reads may not write: the control plane refuses, and the node takes nothing it was not given.
    assert_eq!(post("begin", serde_json::json!({ "token": reads, "key": "more", "version": version })).0, 403);
    assert_eq!(agent.put(&pieces[0]).send(&b"over"[..]).unwrap().status(), 403);
    assert_eq!(agent.put(&urls[0]).send(&b"over"[..]).unwrap().status(), 403, "(written once)");
    assert_eq!(agent.put(&format!("{base}/o/../../etc/x")).send(&b"x"[..]).unwrap().status(), 403);
    // Kept in the computer's own namespace for it.
    let kept: Vec<String> = served.store.0.lock().unwrap().keys().filter(|k| k.starts_with("cache:")).cloned().collect();
    assert!(kept.iter().all(|k| k.contains("-host-habc:")), "{kept:?}");
    // An entry whose objects the computer no longer has (cleared, or another computer's): a miss.
    std::fs::remove_dir_all(dir.join("c")).unwrap();
    assert_eq!(post("lookup", serde_json::json!({ "token": main, "key": "deps", "version": version })).1["hit"], false);
    // Its start's script points at the node; the program comes from the computer (when this build carries it).
    let script = agent.get(&format!("{base}/cache/{link}/cache")).call().unwrap().body_mut().read_to_string().unwrap();
    assert!(script.contains(&format!("c='http://169.254.169.254:82/cache/{link}'")), "{script}");
    // A job on main with no action before its build: its runner says its ref to the control plane through the node, and
    // its tools, which show no token (an older `superci-cache`), keep main's artifacts.
    let (id, _) = served.github.queue("build", "ubuntu-latest", served.now_ms());
    served.github.cancel(id, served.now_ms());
    let run = id - 60_000_000_000;
    {
        let mut m = served.store.0.lock().unwrap();
        m.insert(format!("cachem:{link}"), serde_json::json!({ "region": "host-habc", "arch": "x86_64", "until": u64::MAX / 4, "runner": "a-runner", "job": format!("job:{id}") }).to_string());
        m.insert("runner:a-runner".into(), id.to_string());
        m.insert(format!("job:{id}"), serde_json::json!({ "job_id": id, "run_id": run, "repo": "acme/app", "repo_id": 197814629, "branch": "main", "default_branch": "main", "state": "running", "at_ms": served.now_ms(), "installation_id": 42, "cloud": "computers", "seen_in_progress": true, "name": "build" }).to_string());
    }
    let begin = |hash: &str| post("tool-begin", serde_json::json!({ "tool": "turbo", "hash": hash })).0;
    assert_eq!(begin("aaaaaaaaaaaaaaaa"), 409, "nothing says yet that it is on main");
    let hook = agent.get(&format!("{base}/cache/{link}/hook")).call().unwrap().body_mut().read_to_string().unwrap();
    assert!(hook.contains(&format!("'http://169.254.169.254:82/cache/{link}/ref'")), "{hook}");
    let code = hook.split("code=").nth(1).unwrap().split('"').next().unwrap();
    let said = agent.post(&format!("{base}/cache/{link}/ref")).send(format!("code={code}&run={run}&ref=refs%2Fheads%2Fmain")).unwrap().status().as_u16();
    assert_eq!((said, begin("aaaaaaaaaaaaaaaa")), (200, 200));
    let program = agent.get(&format!("{base}/cache/{link}/program")).call().unwrap().status().as_u16();
    let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vm/x86_64/superci-cache").exists();
    assert!(program == 200 || !built && program == 404, "{program}");
    drop(node);
}

#[test]
fn docker_hubs_layers_pulled_through_the_computer_are_kept_by_digest_and_names_always_asked_of_docker_hub() {
    let dir = std::env::temp_dir().join(format!("superci-host-registry-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    // Docker Hub's alpine:3.20, recorded 2026-12-12. Only amd64, annotations removed and the
    // manifest digest recomputed. The config bytes (whose digest the mirror checks) are unchanged.
    use sha2::{Digest, Sha256};
    let index_bytes = include_bytes!("fixtures/alpine/index.json");
    let manifest_bytes = include_bytes!("fixtures/alpine/manifest.json");
    let config_bytes = include_bytes!("fixtures/alpine/config.json");
    let tag = "/v2/library/alpine/manifests/3.20";
    let image_path = format!("/v2/library/alpine/manifests/sha256:{:x}", Sha256::digest(manifest_bytes));
    let config_path = format!("/v2/library/alpine/blobs/sha256:{:x}", Sha256::digest(config_bytes));
    let (asked, seen) = std::sync::mpsc::channel();
    let registry = answering(move |path, _| {
        asked.send(path.to_owned()).unwrap();
        if path == tag { index_bytes.to_vec() }
        else if path == image_path { manifest_bytes.to_vec() }
        else if path == config_path { config_bytes.to_vec() }
        else { Vec::new() }
    });
    let mut node = Node(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["cache-node", "--plane=http://127.0.0.1:9", &format!("--dir={}", dir.join("cache").display()), &format!("--registry={}", dir.join("registry").display())])
        .env("SUPERCI_HOST_REGISTRY", registry).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut out = BufReader::new(node.0.stdout.take().unwrap());
    let (mut cache, mut at) = (String::new(), String::new());
    out.read_line(&mut cache).unwrap();
    out.read_line(&mut at).unwrap();
    let base = format!("http://{}", at.trim());
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    // Docker's first question: no sign-in asked.
    assert_eq!(agent.get(&format!("{base}/v2/")).call().unwrap().status(), 200);
    // A tag's manifest, as Docker Hub says it (an index), then this computer's image's, then its config (a small blob).
    let accept = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
    let manifest = |at: &str| -> serde_json::Value {
        let mut r = agent.get(&format!("{base}/v2/library/alpine/manifests/{at}")).header("accept", accept).call().unwrap();
        assert_eq!(r.status(), 200, "manifest {at}");
        r.body_mut().read_json().unwrap()
    };
    let index = manifest("3.20");
    let amd64 = index["manifests"].as_array().unwrap().iter().find(|m| m["platform"]["architecture"] == "amd64").unwrap()["digest"].as_str().unwrap().to_string();
    let image = manifest(&amd64);
    let config = image["config"]["digest"].as_str().unwrap().to_string();
    let blob = |d: &str| { let mut r = agent.get(&format!("{base}/v2/library/alpine/blobs/{d}")).call().unwrap(); (r.status().as_u16(), r.body_mut().read_to_vec().unwrap()) };
    let (status, first) = blob(&config);
    assert_eq!(status, 200);
    let kept = dir.join("registry").join(config.replace(':', "-"));
    let there = || std::fs::read_dir(dir.join("registry")).map(|d| d.flatten().map(|e| (e.file_name(), e.metadata().map(|m| m.len()).ok())).collect::<Vec<_>>());
    assert!(kept.is_file(), "kept by its digest: {} bytes given, {:?} kept", first.len(), there());
    // Again: from the computer (Docker Hub not asked: what is kept is given as it is).
    std::fs::write(&kept, b"what the computer keeps").unwrap();
    assert_eq!(blob(&config), (200, b"what the computer keeps".to_vec()));
    assert_eq!(first, config_bytes.as_slice());
    assert_eq!(manifest("3.20"), index);
    assert_eq!(seen.try_iter().collect::<Vec<_>>(), [tag.to_owned(), format!("/v2/library/alpine/manifests/{amd64}"), format!("/v2/library/alpine/blobs/{config}"), tag.to_owned()]);
    // Docker with containerd's image store says which registry it asks for: Docker Hub's is served, another's is not.
    assert_eq!(agent.get(&format!("{base}/v2/library/alpine/blobs/{config}?ns=docker.io")).call().unwrap().body_mut().read_to_vec().unwrap(), b"what the computer keeps");
    assert_eq!(agent.get(&format!("{base}/v2/library/alpine/blobs/{config}?ns=ghcr.io")).call().unwrap().status(), 404);
    // What is not a digest, or not Docker's question, is not taken.
    assert_eq!(blob("latest").0, 404);
    assert_eq!(agent.get(&format!("{base}/v2/library/../x/blobs/{config}")).call().unwrap().status(), 404);
    assert_eq!(agent.post(&format!("{base}/v2/library/alpine/blobs/uploads/")).send(&b""[..]).unwrap().status(), 405);
    drop(node);
}

/// A local upstream for the cache node. Each reply depends on the request path and body.
fn answering(mut answer: impl FnMut(&str, Vec<u8>) -> Vec<u8> + Send + 'static) -> String {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || for mut c in l.incoming().flatten() {
        let mut r = BufReader::new(c.try_clone().unwrap());
        let mut request = String::new();
        if r.read_line(&mut request).unwrap_or(0) == 0 { continue }
        let mut length = 0;
        loop {
            let mut h = String::new();
            if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() { break }
            if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") { length = v.trim().parse().unwrap_or(0) }
        }
        let mut body = vec![0; length];
        let _ = r.read_exact(&mut body);
        let body = answer(request.split_whitespace().nth(1).unwrap_or_default(), body);
        let _ = c.write_all(&[format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len()).into_bytes(), body].concat());
    });
    url
}

/// What a node is asked that it does not take, and what its control plane names that it does not, each refused; an
/// object written once and whole, read whole, by a range or empty; and its folder kept to its age and size.
#[test]
fn a_cache_node_refuses_what_is_not_a_jobs_question_and_keeps_its_folder_to_its_size() {
    let dir = std::env::temp_dir().join(format!("superci-host-node-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    // Kept before it starts: an object past its age, a piece unfinished for two days, one unfinished an hour, and two
    // (sparse) of 600 MB each, the older of which goes (one GB at most).
    std::fs::create_dir_all(dir.join("c/old")).unwrap();
    let file = |name: &str, len: u64, secs: u64| {
        let f = std::fs::File::create(dir.join(name)).unwrap();
        f.set_len(len).unwrap();
        f.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(secs)).unwrap();
    };
    file("c/old/x", 1, 10 * 86_400);
    file("c/old/y.part-1", 1, 2 * 86_400);
    file("c/old/z.part-2", 1, 3600);
    file("c/big-older", 600 << 20, 7200);
    file("c/big-newer", 600 << 20, 60);
    let plane = answering(|_, body| body);
    let mut node = Node(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["cache-node", &format!("--plane={plane}"), &format!("--dir={}", dir.display()), "--most-gb=1"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut at = String::new();
    BufReader::new(node.0.stdout.take().unwrap()).read_line(&mut at).unwrap();
    let base = format!("http://{}", at.trim());
    let mut left: Vec<String> = ["c/old/x", "c/old/y.part-1", "c/old/z.part-2", "c/big-older", "c/big-newer"].into_iter().filter(|f| dir.join(f).exists()).map(String::from).collect();
    left.sort();
    assert_eq!(left, ["c/big-newer", "c/old/z.part-2"]);
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    // Not a job's question: another path, method or shape, or more than a question is.
    for (method, path) in [("GET", "/nothing"), ("DELETE", "/cache/l/lookup"), ("GET", "/cache/l/a/b"), ("PUT", "/cache/l/lookup")] {
        let status = match method { "GET" => agent.get(&format!("{base}{path}")).call(), "DELETE" => agent.delete(&format!("{base}{path}")).call(), _ => agent.put(&format!("{base}{path}")).send(&b""[..]) }.unwrap().status();
        assert_eq!(status, 404, "{method} {path}");
    }
    // (Said by its length, before it is sent: refused at once.)
    let mut big = std::net::TcpStream::connect(at.trim()).unwrap();
    std::io::Write::write_all(&mut big, format!("POST /cache/l/lookup HTTP/1.1\r\ncontent-length: {}\r\n\r\n", (1 << 20) + 1).as_bytes()).unwrap();
    let mut said = String::new();
    let _ = std::io::Read::read_to_string(&mut big, &mut said);
    assert!(said.starts_with("HTTP/1.1 413"), "{said}");
    // Asked with its question cut short: nothing done.
    let mut raw = std::net::TcpStream::connect(at.trim()).unwrap();
    std::io::Write::write_all(&mut raw, b"GET /nothing HTTP/1.1\r\nhost: x\r\n").unwrap();
    raw.shutdown(std::net::Shutdown::Write).unwrap();
    let mut said = String::new();
    let _ = std::io::Read::read_to_string(&mut raw, &mut said);
    assert!(said.starts_with("HTTP/1.1 404"), "{said}");
    // What the control plane names: only an object's own folders and file.
    let ask = |what: &str, body: serde_json::Value| -> (u16, serde_json::Value) {
        let mut r = agent.post(&format!("{base}/cache/l/{what}?q=1")).send(body.to_string()).unwrap();
        (r.status().as_u16(), r.body_mut().read_json().unwrap_or_default())
    };
    let long = "a".repeat(512);
    for name in ["", long.as_str(), "a//b", "a/./b", "a/../b", "a/b c"] {
        assert_eq!(ask("sign", serde_json::json!({ "urls": [format!("superci-host:{name}")] })).0, 502, "{name:?}");
    }
    // An answer that is not JSON goes back as it is.
    let mut r = agent.post(&format!("{base}/cache/l/sign")).send(&b"not json"[..]).unwrap();
    assert_eq!((r.status().as_u16(), r.body_mut().read_to_string().unwrap()), (200, "not json".to_string()));
    // Written once and whole: one cut short is not kept, and may be sent again.
    let (_, signed) = ask("sign", serde_json::json!({ "urls": ["superci-host:c/e/empty", "superci-host:c/e/five"] }));
    let url = |u: &serde_json::Value| u.as_str().unwrap().replace("http://169.254.169.254:82", &base);
    let (empty, five) = (url(&signed["urls"][0]), url(&signed["urls"][1]));
    let mut cut = std::net::TcpStream::connect(at.trim()).unwrap();
    std::io::Write::write_all(&mut cut, format!("PUT {} HTTP/1.1\r\ncontent-length: 5\r\n\r\nab", five.trim_start_matches(&base)).as_bytes()).unwrap();
    cut.shutdown(std::net::Shutdown::Write).unwrap();
    let mut said = String::new();
    let _ = std::io::Read::read_to_string(&mut cut, &mut said);
    assert!(said.starts_with("HTTP/1.1 400") && !dir.join("c/e/five").exists(), "{said}");
    assert_eq!(agent.put(&five).send(&b"12345"[..]).unwrap().status(), 200);
    assert_eq!(agent.put(&empty).send(&b""[..]).unwrap().status(), 200);
    // Read: empty, whole, and a range that is none.
    let (_, found) = ask("lookup", serde_json::json!({ "pieces": [{ "url": "superci-host:c/e/empty" }, { "url": "superci-host:c/e/five" }] }));
    let (empty, five) = (url(&found["pieces"][0]["url"]), url(&found["pieces"][1]["url"]));
    let mut r = agent.get(&empty).call().unwrap();
    assert_eq!((r.status().as_u16(), r.body_mut().read_to_vec().unwrap().len()), (200, 0));
    assert_eq!(agent.get(&five).header("range", "bytes=3-1").call().unwrap().status(), 416);
    // Gone from the folder since it was found: not found.
    std::fs::remove_file(dir.join("c/e/five")).unwrap();
    assert_eq!(agent.get(&five).call().unwrap().status(), 404);
    drop(node);
    // A control plane that does not answer: said as the node's own error.
    let mut node = Node(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["cache-node", "--plane=http://127.0.0.1:9", &format!("--dir={}", dir.display())]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut at = String::new();
    BufReader::new(node.0.stdout.take().unwrap()).read_line(&mut at).unwrap();
    assert_eq!(agent.post(&format!("http://{}/cache/l/lookup", at.trim())).send(&b"{}"[..]).unwrap().status(), 502);
    drop(node);
    // A macOS job's node gives macOS's program: none, where this build carries none (a Linux computer's).
    let mut node = Node(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["cache-node", "--plane=http://127.0.0.1:9", &format!("--dir={}", dir.display()), "--macos"]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut at = String::new();
    BufReader::new(node.0.stdout.take().unwrap()).read_line(&mut at).unwrap();
    let built = cfg!(target_os = "macos") && std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vm/aarch64/superci-cache-macos").exists();
    assert_eq!(agent.get(&format!("http://{}/cache/l/program", at.trim())).call().unwrap().status().as_u16(), if built { 200 } else { 404 });
    drop(node);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A job's lines and its runner's own log, sent to its node as they grow: kept in the job's folder with its steps told;
/// anything else is refused. Each step of that failing in turn is said, and the node goes on.
#[test]
fn a_jobs_steps_lines_are_kept_as_its_vm_sends_them() {
    let root = std::env::temp_dir().join(format!("superci-host-steps-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    std::fs::create_dir_all(&root).unwrap();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    // (Each answer's status, 0 for none; where the steps are kept; what the node said.)
    let flow = |name: &str, env: &[(&str, &str)]| -> (Vec<u16>, std::path::PathBuf, String) {
        let (dir, steps) = (root.join(format!("{name}-cache")), root.join(format!("{name}-steps")));
        let err = root.join(format!("{name}-err"));
        let mut node = Node(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["cache-node", "--plane=http://127.0.0.1:9", &format!("--dir={}", dir.display()), &format!("--steps={}", steps.display())]).envs(env.iter().copied()).stdout(Stdio::piped()).stderr(std::fs::File::create(&err).unwrap()).spawn().unwrap());
        let mut at = String::new();
        BufReader::new(node.0.stdout.take().unwrap()).read_line(&mut at).unwrap();
        let post = |path: &str, body: &str| agent.post(&format!("http://{}/steps/{path}", at.trim())).send(body.as_bytes()).map_or(0, |r| r.status().as_u16());
        let said = if at.trim().is_empty() { vec![] } else {
            vec![post("1.log?at=0", "2026-12-22T16:20:11.1Z hello\n"), post("worker.log?at=0", "[2026-12-22 16:20:10Z INFO StepsRunner] Processing step: DisplayName='Run make'\n"), post("1.log?at=29", "2026-12-22T16:20:12.1Z more\n"), post("other.log", "x")]
        };
        drop(node);
        (said, steps, std::fs::read_to_string(err).unwrap())
    };
    let list = root.join("list");
    let (said, steps, _) = flow("whole", &[("SUPERCI_HOST_FAULTS", list.to_str().unwrap())]);
    assert_eq!(said, [200, 200, 200, 404]);
    assert_eq!(std::fs::read_to_string(steps.join("1.log")).unwrap(), "2026-12-22T16:20:11.1Z hello\n2026-12-22T16:20:12.1Z more\n");
    let told: serde_json::Value = serde_json::from_slice(&std::fs::read(steps.join("steps.json")).unwrap()).unwrap();
    assert_eq!((told["steps"][1]["name"].as_str(), told["steps"][1]["state"].as_str()), (Some("Run make"), Some("running")));
    // (More than a page's room: refused by its length, before it is sent.)
    let mut node = Node(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["cache-node", "--plane=http://127.0.0.1:9", &format!("--dir={}", root.join("big").display())]).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap());
    let mut at = String::new();
    BufReader::new(node.0.stdout.take().unwrap()).read_line(&mut at).unwrap();
    let mut big = std::net::TcpStream::connect(at.trim()).unwrap();
    std::io::Write::write_all(&mut big, format!("POST /steps/1.log?at=0 HTTP/1.1\r\ncontent-length: {}\r\n\r\n", (128u64 << 20) + 1).as_bytes()).unwrap();
    let mut said = String::new();
    BufReader::new(&mut big).read_line(&mut said).unwrap();
    assert!(said.starts_with("HTTP/1.1 404"), "{said}");
    drop((big, node));
    // Each step failing in turn.
    let mut all: Vec<String> = std::fs::read_to_string(&list).unwrap().lines().map(String::from).collect();
    all.sort();
    assert!(all.iter().filter(|s| s.contains("/steps.rs:")).count() >= 5, "{all:?}");
    for (i, step) in all.iter().enumerate() {
        let file = root.join(format!("failed-{i}"));
        let (said, _, err) = flow(&format!("fail-{i}"), &[("SUPERCI_HOST_FAULTS", file.to_str().unwrap()), ("SUPERCI_HOST_FAULT", step)]);
        assert!(std::fs::read_to_string(&file).unwrap().lines().any(|l| l == format!("failed {step}")), "{step} did not fail");
        assert!(!err.contains("panicked"), "{step}: {err}");
        if step.contains("/steps.rs:") { assert!(said.contains(&500) && said.last() == Some(&404), "{step}: {said:?}") }
    }
    std::fs::remove_dir_all(root).unwrap();
}
