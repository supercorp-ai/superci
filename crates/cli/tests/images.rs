//! The images a CI's jobs run in, from a computer that looks after it: listed and said whole, made again and deleted,
//! built by hand by `superci-host` here, and the Xcodes its Macs lack. (How each is made is tested where it is made.)
mod common;
use common::{json, part, post, superci, words};
use serde_json::{json, Value};
use superci_testkit::{serve, Served};

const DAY: u64 = 86_400_000;

fn text(home: &std::path::Path, args: &[&str]) -> (bool, String) {
    let o = superci(home, args);
    (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr))
}

fn put(served: &Served, key: &str, v: Value) { served.store.0.lock().unwrap().insert(key.into(), v.to_string()); }

/// A CI with two Macs, which keep images of its repositories' folders and one of SuperCI's own, and with Modal, which
/// keeps one of them too.
fn some(served: &Served) {
    let now = served.now_ms();
    let has = |v: &str| json!({ "files": "f1", "installed": { "npm eslint": v } });
    let kept = |name: &str, repo: &str, id: &str| json!({ "name": name, "repo": repo, "commit": "0123456789", "id": id, "made_ms": now - 2 * DAY, "used_ms": now - DAY, "seconds": 75, "bytes": 1_300_000_000u64 });
    let mut api = kept("api", "acme/app", "a1");
    api["has"] = has("10.2.0");
    let studio = json!([api, kept("web", "acme/app", "w1"), kept("web", "acme/site", "w2"), kept("xcode-27", "", "x1"),
        { "name": "ios", "repo": "acme/app", "id": "i1", "making": { "line": 2, "of": 3, "said": "RUN brew install swiftlint" } }]);
    for (id, name, xcodes, images) in [("h1", "studio", json!(["27.3", "26.3"]), studio), ("h2", "mini", json!(["27.3"]), json!([]))] {
        let room = json!({ "jobs": 2, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "macos_jobs": 2, "own_images": ["macos-26", "macos-27"], "xcodes": xcodes });
        put(served, &format!("host:{id}"), json!({ "id": id, "runner": "macs", "machine": { "name": name, "os": "macos", "arch": "arm64", "cpus": 8, "memory_mb": 32768, "version": "0.29.0" }, "key_hash": id, "by": "octocat", "joined_ms": now - DAY, "last_ms": now, "room": room, "images": images }));
    }
    put(served, "snap:modal:images:p1", json!({ "id": "im-1", "name": "api", "repo": "acme/app", "made": now - 3 * DAY, "used": now - 3 * DAY, "bytes": 0, "has": has("10.1.0") }));
}

/// Which images a computer is told to drop.
fn dropped(served: &Served, host: &str) -> Value { served.store.under(&format!("host:{host}"))[0].1.get("drop_images").cloned().unwrap_or(json!([])) }

#[test]
fn a_cis_images_are_listed_said_whole_made_again_and_deleted() {
    let served = serve(|_| {});
    let home = common::home(&served);
    // None yet, and no AWS here: how a job makes its own.
    let (ok, none) = text(&home, &["images", "list"]);
    assert!(ok && none.contains("No images yet. A job makes its own: a folder in .github/images"), "{none}");
    assert!(text(&home, &["xcodes", "list"]).1.contains("No Mac here makes images"));
    // (Asked of an AWS account that is not signed in to: said, until there is something else to list.)
    let signed = common::signed_in(&served);
    let other = ["images", "list", "--account=222222222222"];
    let (ok, none) = text(&signed, &other);
    assert!(!ok && none.contains("222222222222"), "{none}");
    some(&served);
    assert!(text(&signed, &other).1.contains("web"));
    let (ok, all) = text(&home, &["images", "list"]);
    let line = |name: &str| all.lines().find(|l| l.starts_with(name)).unwrap_or_else(|| panic!("no {name}: {all}")).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(ok && line("api") == "api acme/app studio, Modal 1.3 GB used 24 h ago", "{all}");
    assert!(line("ios") == "ios acme/app studio being made on studio, line 2 of 3" && line("xcode-27").starts_with("xcode-27 SuperCI's studio") && !all.contains("What AWS machines start from"), "{all}");
    assert_eq!(json(&home, &["images", "list"]).1["own"].as_array().map(Vec::len), Some(5));
    // One, whole; SuperCI's own with their files, or that they have none.
    let (ok, api) = text(&home, &["images", "retrieve", "api"]);
    assert!(ok && api.contains("api  (acme/app)") && api.contains("in 1m 15s, of 0123456") && api.contains("Not the same everywhere: eslint is"), "{api}");
    assert_eq!(json(&home, &["images", "retrieve", "ios"]).1["name"], "ios");
    let (ok, ours) = text(&home, &["images", "retrieve", "xcode-27"]);
    assert!(ok && ours.contains("COPY --from=mac Xcode_27.3.app /Applications/Xcode_27.3.app") && ours.contains("xcode-27  (SuperCI's)") && ours.contains("  studio: 1.3 GB, made 2 days ago"), "{ours}");
    for (name, says) in [("ubuntu-26.04", "ubuntu-26.04 is GitHub's own runner image: what Linux jobs run in, with no file of its own."), ("ubuntu-slim", "GitHub's own small image: what Linux jobs run in"), ("windows-2025", "GitHub's own runner image: what Windows jobs run in")] {
        let (ok, said) = text(&home, &["images", "retrieve", name]);
        assert!(ok && said.contains(says), "{name}: {said}");
    }
    assert_eq!(json(&home, &["images", "retrieve", "macos-27-base"]).1["ours"], true);
    let refused = |args: &[&str], code: i32, says: &str| { let (c, said) = json(&home, args); assert!(c == code && said["error"].as_str().is_some_and(|e| e.contains(says)), "{args:?}: {c} {said}") };
    refused(&["images", "retrieve"], 2, "Say which: `superci images retrieve NAME`");
    refused(&["images", "retrieve", "none"], 1, "No image none is kept anywhere");
    refused(&["images", "retrieve", "web"], 1, "Several repositories have an image web. Say whose: acme/");

    // Made again by the next job, or what is kept deleted: that repository's alone, where it is kept, once said so.
    refused(&["images", "update", "xcode-27"], 1, "xcode-27 is one of SuperCI's own");
    refused(&["images", "delete", "api"], 2, "--confirm");
    refused(&["images", "update", "none"], 1, "No image none is kept anywhere");
    let (ok, would) = text(&home, &["images", "update", "api", "--dry-run"]);
    assert!(ok && would.contains("have api made again by the next job that names it") && dropped(&served, "h1") == json!([]), "{would}");
    let (code, again) = json(&home, &["images", "update", "api"]);
    assert_eq!((code, &again["versions"], dropped(&served, "h1"), served.store.under("snap:").len()), (0, &json!(2), json!(["a1"]), 0), "{again}");
    let (ok, gone) = text(&home, &["images", "delete", "acme/site:web", "--confirm"]);
    assert!(ok && gone.contains("What was kept of acme/site:web is deleted. A job that names it makes it again.") && dropped(&served, "h1") == json!(["a1", "w2"]), "{gone}");
    assert!(text(&home, &["images", "update", "acme/app:web"]).1.contains("The next job that names acme/app:web makes it again."));

    // With a sign-in to AWS: what its machines start from, after those.
    served.aws.replaying(include_str!("../fixtures/aws/project-paid/look.jsonl"), &[]);
    let (ok, both) = text(&signed, &["images", "list"]);
    assert!(ok && both.find("What AWS machines start from:").is_some_and(|at| at > both.find("xcode-27").unwrap() && both[at..].contains("eu-north-1")), "{both}");

    // A key that only reads: reads, and changes nothing.
    let made = json(&signed, &["keys", "create", "reader"]).1;
    let bare = common::temp("reader");
    let with = |args: &[&str]| { let o = common::command(&bare).args(args).env("SUPERCI_PLANE", &served.url).env("SUPERCI_KEY", made["env"]["SUPERCI_KEY"].as_str().unwrap()).output().unwrap(); (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)) };
    assert!(with(&["images", "list"]).1.contains("api") && with(&["xcodes", "list"]).1.contains("27.3"));
    for args in [&["images", "update", "api"][..], &["images", "delete", "api", "--confirm"], &["xcodes", "retry", "26.3"]] { let (ok, said) = with(args); assert!(!ok && said.contains("SUPERCI_KEY only reads"), "{args:?}: {said}") }
    for dir in [home, signed, bare] { let _ = std::fs::remove_dir_all(dir); }
}

/// Jobs a Mac stopped for want of an Xcode, run again when a person says so, from the CLI and the dashboard.
#[test]
fn what_a_missing_xcode_stopped_is_listed_and_run_again() {
    let served = serve(|_| {});
    served.connect_github();
    let home = common::signed_in(&served);
    some(&served);
    let stopped = |jobs: &[&str]| {
        let all: Vec<Value> = jobs.iter().map(|j| json!({ "job": j, "repo": "acme/app", "name": "test", "host": "h1", "at_ms": served.now_ms() })).collect();
        put(&served, "xcode:26.3", json!({ "version": "26.3", "went": {}, "stopped": all, "last_ms": served.now_ms() }));
    };
    let ids: Vec<String> = (0..2).map(|n| { let (id, queued) = served.github.queue(&format!("test {n}"), "superci", served.now_ms()); assert_eq!(served.webhook(queued), 202); format!("job:{id}") }).collect();
    assert_eq!(json(&home, &["xcodes", "retry"]).0, 2);
    assert!(text(&home, &["xcodes", "retry", "26.3"]).1.contains("No job was stopped for want of Xcode 26.3, or each was run again."));
    stopped(&[&ids[0]]);
    let (ok, list) = text(&home, &["xcodes", "list"]);
    assert!(ok && list.contains("26.3         missing on mini, on studio: 1 job stopped. `superci xcodes retry 26.3` runs the stopped ones again") && list.contains("27.3         on"), "{list}");
    assert_eq!(json(&home, &["xcodes", "list"]).1["wanted"][0]["version"], "26.3");
    let (ok, would) = text(&home, &["xcodes", "retry", "26.3", "--dry-run"]);
    assert!(ok && would.contains("run the jobs again that were stopped for want of Xcode 26.3"), "{would}");
    let (ok, one) = text(&home, &["xcodes", "retry", "26.3"]);
    assert!(ok && one.contains("1 job runs again."), "{one}");
    stopped(&[&ids[0], &ids[1]]);
    // (With this CI's key alone, no cloud signed in to.)
    let keyed = common::home(&served);
    assert!(text(&keyed, &["xcodes", "retry", "26.3"]).1.contains("2 jobs run again."));
    let _ = std::fs::remove_dir_all(keyed);
    // One that is known no more: said, and the command ends so.
    stopped(&["job:1"]);
    let (ok, refused) = text(&home, &["xcodes", "retry", "26.3"]);
    assert!(!ok && refused.contains("0 jobs run again.") && refused.contains("1 not: its record is gone"), "{refused}");

    // On the dashboard: its page, then one image's, with what each button does.
    let (mut child, link) = common::dashboard(&home);
    stopped(&[&ids[0]]);
    let page = |path: &str| words(&part(&link, path).1);
    let all = page("/?p=images&fragment=1");
    assert!(all.contains("api acme/app") && all.contains("Being made · line 2 of 3") && all.contains("Xcode 26.3 On studio, missing on mini · 1 job stopped") && all.contains("Run the stopped job"), "{all}");
    let (status, to, _) = post(&link, "/xcodes/again", &[("version", "26.3")]);
    assert!(status == 303 && to.starts_with("/?p=images"), "{status} {to}");
    let after = page("/?p=images&fragment=1");
    assert!(!after.contains("Run the stopped job"), "{after}");
    // (Jobs went elsewhere for want of it, none was stopped: nothing to run again.)
    let today = (served.now_ms() / DAY).to_string();
    put(&served, "xcode:26.3", json!({ "version": "26.3", "went": { today: 3 }, "stopped": [], "last_ms": served.now_ms() }));
    let went = page("/?p=images&fragment=1");
    assert!(went.contains("3 jobs ran elsewhere this week") && !went.contains("stopped job"), "{went}");
    stopped(&["job:1"]);
    let (status, _, said) = post(&link, "/xcodes/again", &[("version", "26.3")]);
    assert!(status >= 400 && words(&said).contains("1 of these jobs could not be run again: its record is gone"), "{status} {said}");
    let one = page("/?p=images&image=api&repo=acme%2Fapp&fragment=1");
    assert!(one.contains("From acme/app") && one.contains("Not the same everywhere") && one.contains("eslint 10.2.0 on studio, 10.1.0 on Modal"), "{one}");
    let (status, to, _) = post(&link, "/images/forget", &[("name", "api"), ("repo", "acme/app")]);
    assert!(status == 303 && to.contains("p=images&image=api&repo=acme%2Fapp") && dropped(&served, "h1") == json!(["a1"]), "{status} {to}");
    let (status, to, _) = post(&link, "/images/forget", &[("name", "web"), ("repo", "acme/app"), ("then", "list")]);
    assert!(status == 303 && to.contains("p=images") && !to.contains("image=web") && dropped(&served, "h1") == json!(["a1", "w1"]), "{status} {to}");
    let (status, _, said) = post(&link, "/images/forget", &[("name", "none"), ("repo", "acme/app")]);
    assert!(status >= 400 && words(&said).contains("Nothing is kept of an image none here"), "{status} {said}");
    let _ = child.kill();
    let _ = std::fs::remove_dir_all(&home);
}

/// A control plane from before there were such images: what to do is said, in the terminal and on the page. Another
/// refusal is said as it is.
#[test]
fn an_older_control_plane_is_said_to_need_its_update() {
    let served = serve(|_| {});
    for (status, says, shown) in [(404, "This control plane is from before images of repositories' folders: `superci planes update`.", "Update your control plane first"), (500, "the control plane answered 500", "The images could not be read")] {
        let plane = superci_testkit::front(&served.url, move |_, target, s, body| if target == "/images" { (status, b"{}".to_vec()) } else { (s, body) });
        let home = common::home(&served);
        common::kept_at(&home, &plane);
        for args in [&["xcodes", "list"][..], &["images", "retrieve", "api"], &["images", "update", "api"]] { let (ok, said) = text(&home, args); assert!(!ok && said.contains(says), "{args:?}: {said}") }
        // (Nor is a control plane taken for another that is named.)
        for args in [&["xcodes", "retry", "26.3", "--plane=nowhere00000"][..], &["images", "update", "api", "--plane=nowhere00000"]] { let (ok, said) = text(&home, args); assert!(!ok && said.contains("nowhere00000") | said.contains(says), "{args:?}: {said}") }
        // (SuperCI's own are known all the same.)
        assert!(text(&home, &["images", "retrieve", "xcode-27.3"]).1.contains("COPY --from=mac Xcode_27.3.app"));
        assert!(!text(&home, &["images", "list"]).0);
        let (mut child, link) = common::dashboard(&home);
        let page = words(&part(&link, "/?p=images&fragment=1").1);
        assert!(page.contains(shown), "{page}");
        let _ = child.kill();
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// A change the control plane does not take, and a dashboard with no control plane: said, and nothing breaks.
#[test]
fn a_change_that_is_not_taken_is_said() {
    let served = serve(|_| {});
    some(&served);
    let plane = superci_testkit::front(&served.url, |method, target, s, body| if method == "POST" && ["/images/forget", "/xcodes/again"].contains(&target) { (500, br#"{"error":"its store did not answer"}"#.to_vec()) } else { (s, body) });
    let home = common::home(&served);
    common::kept_at(&home, &plane);
    for args in [&["images", "update", "api"][..], &["images", "delete", "api", "--confirm"], &["xcodes", "retry", "26.3"]] { let (ok, said) = text(&home, args); assert!(!ok && said.contains("500") && said.contains("its store did not answer"), "{args:?}: {said}") }
    let named = text(&home, &["images", "update", "api", "--plane=nowhere00000"]);
    assert!(!named.0 && named.1.contains("nowhere00000") && named.1.contains("Nothing was done"), "{named:?}");
    let forget = [("name", "api"), ("repo", "acme/app"), ("version", "26.3")];
    let (mut child, link) = common::dashboard(&home);
    for path in ["/images/forget", "/xcodes/again"] { let (status, _, said) = post(&link, path, &forget); assert!(status >= 400 && words(&said).contains("its store did not answer"), "{path}: {status}") }
    let _ = child.kill();
    let bare = common::aws_only(&served.aws);
    let (mut child, link) = common::dashboard(&bare);
    for path in ["/images/forget", "/xcodes/again"] { assert!(post(&link, path, &forget).0 >= 400, "{path}") }
    let (status, page) = part(&link, "/?p=images&fragment=1");
    assert!(status == 200 && !words(&page).is_empty(), "{status}");
    let _ = child.kill();
    for dir in [home, bare] { let _ = std::fs::remove_dir_all(dir); }
}

/// An image built, or looked into, here: by this computer's `superci-host`, for the CI in use where it has joined that.
#[cfg(unix)]
#[test]
fn an_image_is_built_here_by_the_computers_own_program() {
    use std::os::unix::fs::PermissionsExt;
    let served = serve(|_| {});
    let home = common::home(&served);
    let user = common::temp("user");
    let run = |args: &[&str], envs: &[(&str, &std::path::Path)]| { let o = common::command(&home).args(args).env("HOME", &user).env("PATH", "/usr/bin:/bin").env_remove("SUPERCI_HOST").envs(envs.iter().copied()).output().unwrap(); (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr)) };
    let program = |at: &std::path::Path, script: &str| { std::fs::create_dir_all(at.parent().unwrap()).unwrap(); std::fs::write(at, format!("#!/bin/sh\n{script}\n")).unwrap(); std::fs::set_permissions(at, std::fs::Permissions::from_mode(0o755)).unwrap(); };
    assert!(run(&["images", "build"], &[]).1.contains("Say which: `superci images build NAME`"));
    let (ok, none) = run(&["images", "build", "api"], &[]);
    assert!(!ok && none.contains("superci-host, SuperCI's program for your own computer, which is not on this one") && none.contains("install-host.sh"), "{none}");
    // One from before images; then one that has them, on a computer that has joined another CI, and this one.
    let at = user.join(".superci/bin/superci-host");
    program(&at, "echo 'superci-host serve'");
    assert!(run(&["images", "shell", "api"], &[]).1.contains("The superci-host on this computer is from before images"));
    let joined = |ends: u8| format!(r#"case "$1 $2" in "help ") echo "superci-host images build NAME";; "images list") exit {ends};; *) echo "it does: $*";; esac"#);
    program(&at, &joined(1));
    let (ok, built) = run(&["images", "build", "api"], &[]);
    assert!(ok && built.contains("it does: images build api\n"), "{built}");
    program(&at, &joined(0));
    let (ok, built) = run(&["images", "shell", "api"], &[]);
    assert!(ok && built.contains(&format!("it does: images shell api --plane={}\n", served.url)), "{built}");
    // Named by hand, on the path, and one that ends badly: it said why itself.
    let other = user.join("other/superci-host");
    program(&other, r#"case "$1" in help) echo "images build";; *) echo "line 2 ended with code 1"; exit 1;; esac"#);
    let (ok, failed) = run(&["images", "build", "api"], &[("SUPERCI_HOST", &other)]);
    assert!(!ok && failed.contains("line 2 ended with code 1") && failed.contains("api is not built."), "{failed}");
    std::fs::remove_file(&at).unwrap();
    assert!(run(&["images", "build", "api"], &[("PATH", other.parent().unwrap())]).1.contains("api is not built."));
    // What is there under its name, and does not run.
    program(&at, "");
    std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o644)).unwrap();
    let (ok, odd) = run(&["images", "build", "api"], &[]);
    assert!(!ok && odd.contains(&format!("{}: ", at.display())), "{odd}");
    for dir in [home, user] { let _ = std::fs::remove_dir_all(dir); }
}

/// A job whose image is being made: its record says how far that is, before the job has a log of GitHub's.
#[test]
fn a_jobs_record_says_how_far_its_image_is() {
    let served = serve(|_| {});
    served.connect_github();
    let home = common::home(&served);
    let (id, queued) = served.github.queue("test", "superci", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    put(&served, &format!("imagesaid:job:{id}"), json!({ "image": "api", "line": 2, "of": 3, "said": "RUN make", "log": "making", "over": false }));
    let (ok, said) = text(&home, &["jobs", "retrieve", &id.to_string()]);
    assert!(ok && said.contains("Its image api is being made: line 2 of 3, RUN make"), "{said}");
    let _ = std::fs::remove_dir_all(&home);
}
