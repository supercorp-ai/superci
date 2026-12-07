//! A job's cache node on "this computer" (`superci-computer cache-node`, what each job's process serves at the metadata
//! address): the job's questions go on to the real control plane (the test kit's), which scopes them with GitHub's
//! token as for every machine and names objects in place of a bucket's links; the node keeps those on the computer.
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use superci_testkit::serve;

#[test]
fn a_jobs_cache_is_kept_on_its_computer_as_its_control_plane_allows_and_only_that() {
    let served = serve(|_| {});
    served.connect_github();
    // A computer's job's link to the cache (as `start` makes it): no AWS account needed.
    let link = "host-cache-link-000000000001";
    served.store.0.lock().unwrap().insert(format!("cachem:{link}"), serde_json::json!({ "region": "host-habc", "arch": "x86_64", "until": u64::MAX / 4, "runner": "a-runner" }).to_string());
    let dir = std::env::temp_dir().join(format!("superci-computer-cache-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    let mut node = Command::new(env!("CARGO_BIN_EXE_superci-computer")).args(["cache-node", &format!("--plane={}", served.url), &format!("--dir={}", dir.display())]).stdout(Stdio::piped()).spawn().unwrap();
    let mut at = String::new();
    BufReader::new(node.stdout.take().unwrap()).read_line(&mut at).unwrap();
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
    let program = agent.get(&format!("{base}/cache/{link}/program")).call().unwrap().status().as_u16();
    let built = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/vm/x86_64/superci-cache").exists();
    assert!(program == 200 || !built && program == 404, "{program}");
    let _ = node.kill();
    let _ = node.wait();
}

#[test]
fn docker_hubs_layers_pulled_through_the_computer_are_kept_by_digest_and_names_always_asked_of_docker_hub() {
    let dir = std::env::temp_dir().join(format!("superci-computer-registry-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
    let mut node = Command::new(env!("CARGO_BIN_EXE_superci-computer")).args(["cache-node", "--plane=http://127.0.0.1:9", &format!("--dir={}", dir.join("cache").display()), &format!("--registry={}", dir.join("registry").display())]).stdout(Stdio::piped()).spawn().unwrap();
    let mut out = BufReader::new(node.stdout.take().unwrap());
    let (mut cache, mut at) = (String::new(), String::new());
    out.read_line(&mut cache).unwrap();
    out.read_line(&mut at).unwrap();
    let base = format!("http://{}", at.trim());
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    // Docker's first question: no sign-in asked.
    assert_eq!(agent.get(&format!("{base}/v2/")).call().unwrap().status(), 200);
    // A tag's manifest, as Docker Hub says it (an index), then this computer's image's, then its config (a small blob).
    let accept = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
    let manifest = |at: &str| -> serde_json::Value { agent.get(&format!("{base}/v2/library/alpine/manifests/{at}")).header("accept", accept).call().unwrap().body_mut().read_json().unwrap() };
    let index = manifest("3.20");
    let amd64 = index["manifests"].as_array().unwrap().iter().find(|m| m["platform"]["architecture"] == "amd64").unwrap()["digest"].as_str().unwrap().to_string();
    let image = manifest(&amd64);
    let config = image["config"]["digest"].as_str().unwrap().to_string();
    let blob = |d: &str| { let mut r = agent.get(&format!("{base}/v2/library/alpine/blobs/{d}")).call().unwrap(); (r.status().as_u16(), r.body_mut().read_to_vec().unwrap()) };
    let (status, first) = blob(&config);
    assert_eq!(status, 200);
    let kept = dir.join("registry").join(config.replace(':', "-"));
    assert!(kept.is_file(), "kept by its digest");
    // Again: from the computer (Docker Hub not asked: what is kept is given as it is).
    std::fs::write(&kept, b"what the computer keeps").unwrap();
    assert_eq!(blob(&config), (200, b"what the computer keeps".to_vec()));
    assert!(!first.is_empty());
    // Docker with containerd's image store says which registry it asks for: Docker Hub's is served, another's is not.
    assert_eq!(agent.get(&format!("{base}/v2/library/alpine/blobs/{config}?ns=docker.io")).call().unwrap().body_mut().read_to_vec().unwrap(), b"what the computer keeps");
    assert_eq!(agent.get(&format!("{base}/v2/library/alpine/blobs/{config}?ns=ghcr.io")).call().unwrap().status(), 404);
    // What is not a digest, or not Docker's question, is not taken.
    assert_eq!(blob("latest").0, 404);
    assert_eq!(agent.get(&format!("{base}/v2/library/../x/blobs/{config}")).call().unwrap().status(), 404);
    assert_eq!(agent.post(&format!("{base}/v2/library/alpine/blobs/uploads/")).send(&b""[..]).unwrap().status(), 405);
    let _ = node.kill();
    let _ = node.wait();
}
