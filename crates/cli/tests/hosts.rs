//! Your own computers: one joins by a code a signed-in person approves (from the CLI or the dashboard), keeps only its
//! host key (the control plane only its hash), says it is there, and is taken out. (The computer's own side,
//! `superci-host`, is tested in its crate.)
mod common;
use common::{json, part, post, words};
use superci_testkit::{serve, Served};

fn ask(served: &Served, path: &str, key: Option<&str>, body: serde_json::Value) -> (u16, serde_json::Value) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.post(&format!("{}{path}", served.url));
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    let mut r = r.send(body.to_string()).unwrap();
    (r.status().as_u16(), serde_json::from_str(&r.body_mut().read_to_string().unwrap()).unwrap_or_default())
}

/// A computer that asks to join from somewhere, by what the proxies on the way say of it.
fn joins_from(served: &Served, forwarded_for: &str) -> u16 {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    agent.post(&format!("{}/hosts/join", served.url)).header("x-forwarded-for", forwarded_for).send(machine().to_string()).unwrap().status().as_u16()
}

fn machine() -> serde_json::Value { serde_json::json!({ "name": "build-box", "os": "linux", "arch": "x64", "cpus": 16, "memory_mb": 65536, "version": "0.23.0" }) }

#[test]
fn a_computer_joins_by_a_code_approved_from_the_cli_and_is_taken_out() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_, j) = ask(&served, "/hosts/join", None, machine());
    let code = j["code"].as_str().unwrap().to_string();
    // Listed as waiting, with the command that approves it.
    let (_, list) = json(&home, &["hosts", "list"]);
    assert!(list["waiting"][0]["code"] == code.as_str() && list["hosts"] == serde_json::json!([]), "{list}");
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "list"]).stdout).to_string();
    assert!(said.contains("No computers yet. On one: `curl -fsSL https://superci.dev/install-host.sh | sh`, then `superci-host serve --plane=") && said.contains(&format!("superci hosts approve {code}")), "{said}");
    // A code as typed by a person: any case, spaces for its dash. The CI had no runner of computers: `computers` is made.
    assert_eq!(json(&home, &["hosts", "approve", "nope"]).0, 2);
    let (status, done) = json(&home, &["hosts", "approve", &code.to_lowercase().replace('-', " ")]);
    assert_eq!(status, 0, "{done}");
    let (status, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": code, "device": j["device"] }));
    assert!(status == 200 && got["runner"] == "computers", "{got}");
    let key = got["key"].as_str().unwrap().to_string();
    // In the control plane only the key's hash.
    let stored = format!("{:?}", served.store.0.lock().unwrap());
    assert!(!stored.contains(&key) && stored.contains(&superci_core::crypto::sha256_hex(key.as_bytes())));
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": { "jobs": 2, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": [] })).0, 200);

    // Listed, and retrieved by its id; a code once used is gone.
    let (_, list) = json(&home, &["hosts", "list"]);
    let host = list["hosts"][0].clone();
    assert!(host["name"] == "build-box" && host["runner"] == "computers" && host.get("key_hash").is_none() && list["waiting"] == serde_json::json!([]), "{list}");
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "list"]).stdout).to_string();
    assert!(said.contains("build-box") && said.contains("Linux x64 · 16 CPU · 64 GB"), "{said}");
    let id = host["id"].as_str().unwrap().to_string();
    let (_, one) = json(&home, &["hosts", "retrieve", &id]);
    assert!(one["id"] == id.as_str() && one["on"] == true && one["running"] == serde_json::json!([]), "{one}");
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &id]).stdout).to_string();
    assert!(said.contains("On, with room for 2 more jobs."), "{said}");
    // What it runs, said as it runs it (a job none of its own: told to stop, and said all the same).
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": { "jobs": 1, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": ["stray"] })).1["stop"], serde_json::json!(["stray"]));
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "list"]).stdout).to_string();
    assert!(said.contains("1 running"), "{said}");
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &id]).stdout).to_string();
    assert!(said.contains("On, running stray; room for 1 more."), "{said}");
    // What it keeps, said; its caches cleared from the CLI.
    ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": { "jobs": 1, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": ["stray"], "stored": { "images": 12_000_000_000u64, "own_images": 7_000_000_000u64, "caches": 1_300_000_000u64, "layers": 0 }, "making": { "macos_image": "Installing macOS: 40%." } }));
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &id]).stdout).to_string();
    assert!(said.contains("Keeps images 19.0 GB, caches 1.3 GB, Docker Hub's layers none.") && said.contains("Making the macOS image: Installing macOS: 40%."), "{said}");
    assert_eq!(json(&home, &["hosts", "update", &id]).0, 2);
    assert_eq!(json(&home, &["hosts", "update", "--clear-caches"]).0, 2);
    let (status, cleared) = json(&home, &["hosts", "update", &id, "--clear-caches"]);
    assert_eq!(status, 0, "{cleared}");
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": { "jobs": 1, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 }, "running": ["stray"] })).1["clear"], true);
    // Too little free disk for a job's disk and the 10 GB it keeps free (enough for the disk alone): said, as why it has no room.
    ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": { "jobs": 0, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 30, "free_disk_gb": 35 }, "running": [] }));
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &id]).stdout).to_string();
    assert!(said.contains("Too little free disk for a job: 35 GB free, and a job's disk is 30 GB with 10 GB kept free"), "{said}");
    // (Room enough on its disk, none for a further job all the same: nothing said of its disk.)
    ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": { "jobs": 0, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 30, "free_disk_gb": 40 }, "running": [] }));
    assert!(!String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &id]).stdout).contains("Too little free disk"));
    let (status, none) = json(&home, &["hosts", "retrieve", "hnothere"]);
    assert!(status == 1 && none["error"].as_str().unwrap().contains("No computer hnothere"), "{none}");
    let (status, again) = json(&home, &["hosts", "approve", &code]);
    assert!(status != 0 && again["error"].as_str().unwrap().contains("No computer is waiting with this code"), "{again}");

    // Taken out: its key ends at once.
    let (status, unconfirmed) = json(&home, &["hosts", "delete", &id]);
    assert!(status != 0 && unconfirmed["error"].as_str().unwrap().contains("--confirm"), "{unconfirmed}");
    assert_eq!(json(&home, &["hosts", "delete"]).0, 2);
    // (The store refusing to take its record out: said, and it is there to take out again.)
    served.store_refuses(Some("host:"));
    let (status, refused) = json(&home, &["hosts", "delete", &id, "--confirm"]);
    served.store_refuses(None);
    assert!(status != 0 && !served.store.under(&format!("host:{id}")).is_empty(), "{refused}");
    let (status, gone) = json(&home, &["hosts", "delete", &id, "--confirm"]);
    assert_eq!(status, 0, "{gone}");
    // Said removed in so many words: what the computer forgets its key on.
    let (status, removed) = ask(&served, "/hosts/hello", Some(&key), serde_json::json!({}));
    assert!(status == 401 && removed["removed"] == true, "{removed}");
    // (Its key gone, it cannot take itself out again.)
    assert_eq!(ask(&served, "/hosts/leave", Some(&key), serde_json::json!({})).0, 401);
    let (_, list) = json(&home, &["hosts", "list"]);
    assert_eq!(list["hosts"], serde_json::json!([]));
    let (status, missing) = json(&home, &["hosts", "delete", &id, "--confirm"]);
    assert!(status != 0 && missing["error"].as_str().unwrap().contains("No such computer"), "{missing}");
    // Its runner deleted too: the next computer approved with none named makes `computers` again (its word is free).
    let (status, out) = json(&home, &["runners", "delete", "computers", "--confirm", "--only-here"]);
    assert_eq!(status, 0, "{out}");
    let (_, next) = ask(&served, "/hosts/join", None, machine());
    let (status, done) = json(&home, &["hosts", "approve", next["code"].as_str().unwrap()]);
    assert_eq!(status, 0, "{done}");
    let (_, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": next["code"], "device": next["device"] }));
    assert_eq!(got["runner"], "computers", "{got}");
}

#[test]
fn a_computer_waiting_is_approved_on_the_dashboard_into_the_runner_chosen() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (link_child, link) = common::dashboard(&home);
    let mut link_child = link_child;
    // None yet: the page says so, and reads itself again soon (one may be on its way).
    let none = (0..40).map(|_| { std::thread::sleep(std::time::Duration::from_millis(250)); part(&link, "/?p=provider&id=machine&fragment=1").1 }).find(|p| p.contains("No computers yet")).unwrap_or_default();
    assert!(none.contains(r#"<div data-refresh="3">"#), "{none}");
    // (The dialog's last step says where the code will show.)
    assert!(none.contains(r#"<div data-live="pc-codes"><p class="pc-wait"><i></i>After Open in SuperCI, its code shows here.</p></div>"#), "{none}");
    // Two runners of computers: which one is asked.
    let (_, first) = ask(&served, "/hosts/join", None, machine());
    let (status, _, said) = post(&link, "/hosts/approve", &[("code", first["code"].as_str().unwrap()), ("runner", "office")]);
    assert_eq!(status, 303, "{}", words(&said));
    let (_, second) = ask(&served, "/hosts/join", None, machine());
    let (status, _, said) = post(&link, "/hosts/approve", &[("code", second["code"].as_str().unwrap()), ("runner", "lab")]);
    assert_eq!(status, 303, "{}", words(&said));
    let (_, third) = ask(&served, "/hosts/join", None, machine());
    let (status, _, said) = post(&link, "/hosts/approve", &[("code", third["code"].as_str().unwrap())]);
    assert!(status == 400 && words(&said).contains("lab, office"), "{}", words(&said));

    // The page: the command, the code waiting with a choice of runner, the computers joined.
    let page = (0..40).map(|_| { std::thread::sleep(std::time::Duration::from_millis(250)); words(&part(&link, "/?p=provider&id=machine&fragment=1").1) }).find(|p| p.contains("Waiting")).unwrap_or_default();
    // (The command in a dialog: a Mac's app first, then Windows' and Linux's.)
    assert!(page.contains("SuperCI for Mac Runs jobs from the menu bar"), "{page}");
    assert!(page.contains("curl -fsSL https://superci.dev/install-host.sh | sh") && page.contains(&format!("superci-host serve --plane={}", served.url)) && page.contains(third["code"].as_str().unwrap()) && page.contains("Linux · x64 · 16 CPU · 64 GB"), "{page}");
    let html = part(&link, "/?p=provider&id=machine&fragment=1").1;
    assert!(html.contains(&format!("href=\"superci://join?plane={}\"", served.url.replace(':', "%3A").replace('/', "%2F"))), "{html}");
    // (The app itself, downloaded from the latest release, as the install line fetches it.)
    assert!(html.contains(r#"<a class="button primary sm" href="https://github.com/supercorp-ai/superci/releases/latest/download/SuperCI-mac.zip" download>"#) && page.contains("Download for Mac or in Terminal"), "{page}");
    // (Windows' app the same way; Linux's packages, this release's, then a server's two lines.)
    assert!(html.contains(r#"href="https://github.com/supercorp-ai/superci/releases/latest/download/SuperCI-windows-x64-setup.exe" download>"#) && page.contains("SuperCI for Windows Runs Linux jobs from the tray") && page.contains("Download for Windows Installs for you alone"), "{page}");
    let release = format!("https://github.com/supercorp-ai/superci/releases/download/v{0}/superci-app", env!("CARGO_PKG_VERSION"));
    assert!(html.contains(&format!(r#"href="{release}_{0}_amd64.deb" download>"#, env!("CARGO_PKG_VERSION"))) && html.contains(&format!(r#"href="{release}-{0}-1.x86_64.rpm" download>"#, env!("CARGO_PKG_VERSION"))), "{html}");
    assert!(page.contains("SuperCI for Linux Runs jobs from the tray") && page.contains("On a server with no desktop"), "{page}");
    assert_eq!(html.matches(r#"name="pc-os""#).count(), 3, "{html}");
    // (The code waiting, inside the dialog too, under "Approve its code here": the page reads it again while the
    // dialog stays open, so it shows there without closing it. In each of the four places that step is.)
    let live: Vec<&str> = html.split(r#"<div data-live="pc-codes">"#).skip(1).collect();
    assert!(live.len() == 4 && live.iter().all(|l| l.split("</li>").next().unwrap_or_default().contains(third["code"].as_str().unwrap())), "{html}");
    // A computer waiting: read again soon, so its approval shows without a reload.
    assert!(html.contains(r#"<div data-refresh="3">"#), "{html}");
    // Said on every other page too, with the way here, and by the dot at Providers in the sidebar; not above the list that
    // has it already.
    let runs = part(&link, "/?p=runs&fragment=1").1;
    assert!(words(&runs).contains("build-box is waiting for your approval to run jobs. Review") && runs.contains(r#"<a class="button secondary sm" href="/?p=provider&id=machine">Review</a>"#) && runs.contains(r#"data-marks="providers""#), "{runs}");
    assert!(!page.contains("is waiting for your approval"), "{page}");
    assert!(html.contains(r#"<select name="runner" aria-label="Runner"><option>lab</option><option>office</option></select>"#), "{html}");
    // Providers lists it, no longer "Soon".
    let listed = part(&link, "/?p=providers&fragment=1").1;
    let providers = words(&listed);
    assert!(providers.contains("Your own computer Your own Mac, Windows or Linux machine, a clean VM per job Set up") && !providers.contains("Your own computer, Google Cloud"), "{providers}");
    // The computer that waits, first in its list: no connection yet, so not counted among them.
    assert!(providers.contains("build-box Your own computer 16 CPU · 64 GB Waiting for approval") && !providers.contains("is waiting for your approval"), "{providers}");
    assert!(listed.contains(&format!(r#"<span class="count">{}</span>"#, listed.matches(r#"<a class="conn-row" href="#).count())) && listed.matches(r#"<a class="conn-row" data-asks href="#).count() == 1, "{listed}");
    // A row for each runner of computers, opening their page (not taken for a Modal workspace's).
    assert!(providers.contains("office Clean VM per job") && providers.contains("lab Clean VM per job") && !providers.contains("Modal · office") && !providers.contains("Modal · lab"), "{providers}");
    assert!(words(&part(&link, "/?p=provider&id=office&fragment=1").1).contains("Add a computer"));
    // Its runners are rows of Routing, put in order as any other.
    let routing = words(&part(&link, "/?p=routing&fragment=1").1);
    assert!(routing.contains("office Your own computers, a clean VM per job") && routing.contains("lab Your own computers"), "{routing}");
    let (code, order) = json(&home, &["runners", "order", "office", "cloudflare"]);
    assert!(code == 0 && order["order"] == serde_json::json!(["office", "cloudflare"]), "{order}");
    // Listed with what they take at once: their computers' room, not an account's.
    let listed = String::from_utf8_lossy(&common::superci(&home, &["runners", "list"]).stdout).to_string();
    assert!(listed.contains("1. office         jobs at once: as many as its computers have room for") && listed.contains("2. cloudflare"), "{listed}");

    // Joined once each asks again; their key is given once.
    let (status, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": first["code"], "device": first["device"] }));
    assert!(status == 200 && got["runner"] == "office", "{got}");
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": first["code"], "device": first["device"] })).0, 404);
    let (_, lab) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": second["code"], "device": second["device"] }));
    let page = words(&part(&link, "/?p=provider&id=machine&fragment=1").1);
    assert!(page.contains("build-box Linux · x64 · 16 CPU · 64 GB · office On") && page.contains("64 GB · lab On"), "{page}");
    assert!(page.contains("Jobs · 24h 0 This month 0 min Stored"), "{page}");
    // What one runs, on its row.
    let room = serde_json::json!({ "jobs": 1, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 });
    ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": room, "running": ["stray"] }));
    assert!(words(&part(&link, "/?p=provider&id=machine&fragment=1").1).contains("64 GB · lab 1 running"));
    // (Room for a job now, however little free disk it says.)
    let busy = serde_json::json!({ "jobs": 1, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "free_disk_gb": 20 });
    ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": busy, "running": [] }));
    assert!(!words(&part(&link, "/?p=provider&id=machine&fragment=1").1).contains("Too little disk"));
    let short = serde_json::json!({ "jobs": 0, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "free_disk_gb": 20 });
    ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": short, "running": [] }));
    assert!(words(&part(&link, "/?p=provider&id=machine&fragment=1").1).contains("64 GB · lab Too little disk"));
    // Why it takes no jobs, in its own words (its image could not be made), on its row.
    let noted = serde_json::json!({ "jobs": 0, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "notes": ["No jobs: GitHub's full image needs about 42 GB <here>."] });
    ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": noted, "running": [] }));
    let page = part(&link, "/?p=provider&id=machine&fragment=1").1;
    assert!(page.contains("No jobs: GitHub&#39;s full image needs about 42 GB &lt;here&gt;."), "{page}");
    let many = serde_json::json!({ "jobs": 0, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60, "notes": ["a", "b", "c", "d", "e"] });
    assert_eq!(ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": many, "running": [] })).0, 400);
    // A note that is none, or that would break its line.
    for note in ["", "a\u{7}b"] {
        let mut r = noted.clone();
        r["notes"] = serde_json::json!([note]);
        assert_eq!(ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": r, "running": [] })).0, 400, "{note:?}");
    }
    // Its image's Ubuntu: the two there are; one this control plane does not know is left out, the computer kept.
    for (images, status) in [(serde_json::json!(["ubuntu26"]), 200), (serde_json::json!(["ubuntu24", "ubuntu26"]), 200), (serde_json::json!([]), 200), (serde_json::json!(["ubuntu24", "ubuntu26", "ubuntu24"]), 400), (serde_json::json!(["debian"]), 200)] {
        let mut r = room.clone();
        r["images"] = images.clone();
        assert_eq!(ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": r, "running": [] })).0, status, "{images}");
    }
    // What it keeps that is no size: left out.
    ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": room, "running": [], "stored": { "images": "big" } }));
    // What it keeps, and its caches cleared on the page: told once on its next ask.
    ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": room, "running": ["stray"], "stored": { "images": 12_000_000_000u64, "own_images": 7_000_000_000u64, "caches": 2_000_000_000u64, "layers": 500_000_000u64, "other": 1 },
        "making": { "image": "Pulling acme/app:1: layer 1 of 2 (3 MB).", "macos_image": 40, "other": "x" } }));
    let page = words(&part(&link, "/?p=provider&id=machine&fragment=1").1);
    assert!(page.contains("Images 19.0 GB · caches 2.5 GB") && page.contains("Clear caches") && page.contains("Making the Linux image: Pulling acme/app:1: layer 1 of 2 (3 MB).") && !page.contains("macOS image"), "{page}");
    let (status, _, _) = post(&link, "/hosts/clear", &[("id", lab["host"].as_str().unwrap())]);
    assert_eq!(status, 303);
    assert!(words(&part(&link, "/?p=provider&id=machine&fragment=1").1).contains("caches 2.5 GB · clearing"));
    assert_eq!(ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": room, "running": ["stray"] })).1["clear"], true);
    assert_eq!(ask(&served, "/hosts/hello", lab["key"].as_str(), serde_json::json!({ "room": room, "running": ["stray"] })).1["clear"], false);
    assert!(served.store.under("change:").iter().any(|(_, c)| c["what"].as_str().unwrap_or_default().ends_with("'s caches cleared")), "{:?}", served.store.under("change:"));
    let (status, _, said) = post(&link, "/hosts/clear", &[("id", "hnothere")]);
    assert!(status == 404 && words(&said).contains("No such computer"), "{}", words(&said));
    // (The store refusing to note who cleared them: not done, said so.)
    served.store_refuses(Some("change:"));
    let (status, _, said) = post(&link, "/hosts/clear", &[("id", lab["host"].as_str().unwrap())]);
    served.store_refuses(None);
    assert!(status != 303, "{status} {}", words(&said));

    // Removed on the page.
    let (status, _, _) = post(&link, "/hosts/remove", &[("id", lab["host"].as_str().unwrap())]);
    assert_eq!(status, 303);
    let (status, _, said) = post(&link, "/hosts/remove", &[("id", lab["host"].as_str().unwrap())]);
    assert!(status == 404 && words(&said).contains("No such computer"), "{}", words(&said));
    // A word a runner cannot have, and one taken by a provider.
    for word in ["Bad Word", "aws"] {
        let (status, _, said) = post(&link, "/hosts/approve", &[("code", third["code"].as_str().unwrap()), ("runner", word)]);
        assert!(status == 400 && words(&said).contains("cannot be its runner"), "{word}: {}", words(&said));
    }
    // Approved: nothing waits, and nothing says so. Two more that ask are counted.
    assert_eq!(post(&link, "/hosts/approve", &[("code", third["code"].as_str().unwrap()), ("runner", "lab")]).0, 303);
    let runs = || (0..40).map(|_| { std::thread::sleep(std::time::Duration::from_millis(250)); part(&link, "/?p=runs&fragment=1").1 });
    let calm = runs().find(|p| p.contains("data-marks=")).unwrap_or_default();
    assert!(calm.contains(r#"data-marks="""#) && !calm.contains("for your approval"), "{calm}");
    for _ in 0..2 { ask(&served, "/hosts/join", None, machine()); }
    let two = runs().find(|p| p.contains("for your approval")).map(|p| words(&p)).unwrap_or_default();
    assert!(two.contains("2 computers are waiting for your approval to run jobs. Review"), "{two}");
    let _ = link_child.kill();
}

/// Each system `superci-host` is published for joins, and is called by its own name where it waits on the dashboard and where
/// the CLI lists it: never another's (issue 335).
#[test]
fn a_computer_of_each_system_joins_and_is_called_by_its_name() {
    for (os, arch, name) in [("linux", "x64", "Linux"), ("macos", "arm64", "macOS"), ("windows", "x64", "Windows")] {
        let served = serve(|_| {});
        let home = common::signed_in(&served);
        let cli = |args: &[&str]| { let o = common::command(&home).args(args).output().unwrap(); format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr)) };
        let (status, j) = ask(&served, "/hosts/join", None, serde_json::json!({ "name": "office", "os": os, "arch": arch, "cpus": 16, "memory_mb": 65536, "version": "0.33.1" }));
        assert_eq!(status, 200, "{os}: {j}");
        let is = format!("{name} {arch}");
        let (_dashboard, link) = common::dashboard(&home);
        let on_page = |state: &str| (0..80).map(|_| { std::thread::sleep(std::time::Duration::from_millis(250)); words(&part(&link, "/?p=provider&id=machine&fragment=1").1) })
            .find(|p| p.contains(state)).unwrap_or_default();
        let page = on_page("Waiting");
        assert!(page.contains(&format!("{name} · {arch}")), "{os}: {page}");
        let approved = cli(&["hosts", "approve", j["code"].as_str().unwrap()]);
        // (It is one of the computers once it has taken its key.)
        assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] })).0, 200, "{approved}");
        let listed = cli(&["hosts", "list"]);
        assert!(listed.contains("office") && listed.contains(&is), "{approved} {listed}");
    }
}

#[test]
fn joins_are_refused_what_they_cannot_be() {
    let served = serve(|_| {});
    // What a computer says of itself must be one.
    for bad in [serde_json::json!({}), serde_json::json!({ "name": "", "os": "linux", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1" }),
        serde_json::json!({ "name": "a", "os": "freebsd", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1" }), serde_json::json!({ "name": "a", "os": "linux", "arch": "x64", "cpus": 0, "memory_mb": 1024, "version": "1" }),
        serde_json::json!({ "name": "a", "os": "linux", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1 2" })] {
        assert_eq!(ask(&served, "/hosts/join", None, bad.clone()).0, 400, "{bad}");
    }
    // A code asked with the wrong secret, or not one at all.
    let (_, j) = ask(&served, "/hosts/join", None, machine());
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": "nope" })).0, 404);
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": "AEIO-UAEI", "device": "x" })).0, 400);
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": "BBBB-BBBB", "device": "x" })).0, 404);
    // Waiting: not yet.
    let (status, w) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    assert!(status == 202 && w["waiting"] == true, "{w}");
    // Twenty at once at most from one network (whatever else it writes of itself), and a hundred in all.
    for _ in 0..19 { assert_eq!(ask(&served, "/hosts/join", None, machine()).0, 200) }
    assert_eq!(ask(&served, "/hosts/join", None, machine()).0, 429);
    for i in 0..20 { assert_eq!(joins_from(&served, &format!("198.51.100.{i}, 203.0.113.9")), 200) }
    assert_eq!(joins_from(&served, "192.0.2.1, 203.0.113.9, 10.0.0.1"), 429);
    for i in 0..60 { assert_eq!(joins_from(&served, &format!("2001:db8:{i:x}::1")), 200) }
    assert_eq!(joins_from(&served, "2001:db8:ffff::1"), 429);
    // Ten minutes later, gone; and room again.
    served.later(10 * 60_000);
    assert_eq!(ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] })).0, 404);
    assert_eq!(ask(&served, "/hosts/join", None, machine()).0, 200);
    // Approving needs a device key, and a runner of computers there is.
    assert_eq!(ask(&served, "/hosts/approve", None, serde_json::json!({ "code": j["code"], "runner": "computers" })).0, 404);
    let (status, no) = ask(&served, "/hosts/approve", Some(&served.key), serde_json::json!({ "code": j["code"], "runner": "computers" }));
    assert!(status == 400 && no["error"].as_str().unwrap().contains("no runner of your own computers"), "{no}");
    // A key that is no host's.
    assert_eq!(ask(&served, "/hosts/hello", Some("superci_host_00"), serde_json::json!({})).0, 401);
    assert_eq!(ask(&served, "/hosts/hello", Some(&served.key), serde_json::json!({})).0, 401);
}


/// A control plane whose CI has, besides its runner of computers `office`, a deleted one and a Modal account and runner
/// of other words.
fn with_records() -> Served {
    serve(|c| c.records = serde_json::from_value(serde_json::json!({
        "accounts": [{ "name": "acct-x", "provider": "modal" }, { "name": "office", "provider": "machine" }, { "name": "old-lab", "provider": "machine" }, { "name": "cf-old", "provider": "cloudflare" }],
        "runners": [{ "name": "run-y", "account": "acct-x" }, { "name": "office", "account": "office" }, { "name": "old-lab", "account": "old-lab", "gone": true }, { "name": "was-y", "account": "acct-x", "gone": true },
            { "name": "cf-old", "account": "cf-old", "gone": true }],
    })).unwrap())
}

fn delete(served: &Served, path: &str, key: Option<&str>) -> u16 {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut r = agent.delete(&format!("{}{path}", served.url));
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    r.call().unwrap().status().as_u16()
}

#[test]
fn only_a_runner_of_computers_there_is_takes_one_and_what_a_computer_says_must_be_one() {
    let served = with_records();
    let home = common::signed_in(&served);
    let mac = serde_json::json!({ "name": "studio", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 32768, "version": "0.23.0-rc.1" });
    let (_, j) = ask(&served, "/hosts/join", None, mac);
    let code = j["code"].as_str().unwrap().to_string();
    // A deleted runner, or another provider's, takes none.
    for runner in ["old-lab", "run-y"] {
        let (status, no) = ask(&served, "/hosts/approve", Some(&served.key), serde_json::json!({ "code": code, "runner": runner }));
        assert!(status == 400 && no["error"] == "Say which runner: office", "{runner}: {no}");
    }
    assert_eq!(ask(&served, "/hosts/approve", Some(&served.key), serde_json::json!({ "code": "x", "runner": "office" })).0, 400);
    // On the page: macOS, and one runner (nothing to choose).
    let (mut child, link) = common::dashboard(&home);
    let page = (0..40).map(|_| { std::thread::sleep(std::time::Duration::from_millis(250)); part(&link, "/?p=provider&id=machine&fragment=1").1 }).find(|p| p.contains("Waiting")).unwrap_or_default();
    assert!(words(&page).contains("macOS · arm64 · 12 CPU · 32 GB") && !page.contains("<select"), "{}", words(&page));
    // Words a runner of computers cannot be made with: another account's, another runner's, or one the control plane
    // keeps for its own (refused by it, said).
    // (A deleted runner of another account's, or of another provider's account of its word, is no word a runner of
    // computers takes back.)
    for (word, why) in [("acct-x", "cannot be its runner"), ("run-y", "cannot be its runner"), ("was-y", "cannot be its runner"), ("cf-old", "cannot be its runner"), ("aws-on-demand", "needs no record")] {
        let (status, _, said) = post(&link, "/hosts/approve", &[("code", &code), ("runner", word)]);
        assert!(status >= 400 && words(&said).contains(why), "{word}: {status} {}", words(&said));
    }
    // From the CLI, into the runner named; listed as macOS.
    let (status, done) = json(&home, &["hosts", "approve", &code, "--runner=office"]);
    assert_eq!(status, 0, "{done}");
    let (_, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": code, "device": j["device"] }));
    assert_eq!(got["runner"], "office");
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "list"]).stdout).to_string();
    assert!(said.contains("studio") && said.contains("macOS arm64 · 12 CPU · 32 GB"), "{said}");
    // Nothing waiting: the page says only its computers.
    let page = words(&part(&link, "/?p=provider&id=machine&fragment=1").1);
    // (One runner of computers: not named on each row.)
    assert!(!page.contains("Waiting") && page.contains("studio macOS · arm64 · 12 CPU · 32 GB On") && !page.contains("· office"), "{page}");
    // (Then now and then: what its computers run.)
    assert!(part(&link, "/?p=provider&id=machine&fragment=1").1.contains(r#"<div data-refresh="10">"#));
    // Its room for macOS jobs as it says it: some, none now (its image being made, or two running), or none taken at all.
    let key = got["key"].as_str().unwrap().to_string();
    let id = json(&home, &["hosts", "list"]).1["hosts"][0]["id"].as_str().unwrap().to_string();
    // (On the page, in its menu.)
    for (macos, cli, page) in [(Some(1), "Room for 1 more macOS job (two at once at most).", "Room for 1 macOS job Images"), (Some(2), "Room for 2 more macOS jobs", "Room for 2 macOS jobs Images"),
        (Some(0), "Room for 0 more macOS jobs", "No room for macOS jobs now Images"), (None, "Takes no macOS jobs.", "32 GB On")] {
        let mut room = serde_json::json!({ "jobs": 1, "cpus": 8, "memory_mb": 16384, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 60 });
        if let Some(m) = macos { room["macos_jobs"] = m.into() }
        assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": room, "running": [] })).0, 200);
        let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &id]).stdout).to_string();
        assert!(said.contains(cli), "{cli}: {said}");
        let shown = words(&part(&link, "/?p=provider&id=machine&fragment=1").1);
        assert!(shown.contains(page) && (macos.is_some() || !shown.contains("macOS job")), "{page}: {shown}");
    }
    // Not heard from for a minute: off, and when it was last seen; its room and notes not said.
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": { "jobs": 0, "cpus": 8, "memory_mb": 16384, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 60, "macos_jobs": 1, "notes": ["No Linux jobs: too little room."] }, "running": [] })).0, 200);
    served.later(61_000);
    let said = String::from_utf8_lossy(&common::superci(&home, &["hosts", "retrieve", &id]).stdout).to_string();
    assert!(said.contains("Off.") && !said.contains("macOS jobs") && !said.contains("too little room"), "{said}");
    assert!(String::from_utf8_lossy(&common::superci(&home, &["hosts", "list"]).stdout).contains(" off"));
    let shown = words(&part(&link, "/?p=provider&id=machine&fragment=1").1);
    assert!(shown.contains("32 GB Off · ") && !shown.contains("macOS job") && !shown.contains("too little room"), "{shown}");
    let _ = child.kill();

    // What a computer says of itself: a name with a control character, another architecture, too little memory, a
    // version too long.
    for bad in [serde_json::json!({ "name": "a\u{7}b", "os": "linux", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1" }),
        serde_json::json!({ "name": "a", "os": "linux", "arch": "riscv", "cpus": 1, "memory_mb": 1024, "version": "1" }),
        serde_json::json!({ "name": "a", "os": "linux", "arch": "x64", "cpus": 1, "memory_mb": 100, "version": "1" }),
        serde_json::json!({ "name": "a", "os": "linux", "arch": "x64", "cpus": 1, "memory_mb": 1024, "version": "1".repeat(33) })] {
        assert_eq!(ask(&served, "/hosts/join", None, bad.clone()).0, 400, "{bad}");
    }
    // Who may list and take out computers.
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    assert_eq!(agent.get(&format!("{}/hosts", served.url)).call().unwrap().status().as_u16(), 404);
    assert_eq!(delete(&served, "/hosts/habc", None), 404);
}

#[test]
fn a_code_is_approved_once_in_its_ten_minutes_and_its_key_given_once_whatever_else_writes_meanwhile() {
    let served = with_records();
    let approve = |code: &serde_json::Value| ask(&served, "/hosts/approve", Some(&served.key), serde_json::json!({ "code": code, "runner": "office" }));
    // Approved twice: the second is refused; approved as another request approves it: refused too.
    let (_, j) = ask(&served, "/hosts/join", None, machine());
    assert_eq!(approve(&j["code"]).0, 200);
    let (status, twice) = approve(&j["code"]);
    assert!(status == 409 && twice["error"] == "This code is approved already", "{twice}");
    let (_, other) = ask(&served, "/hosts/join", None, machine());
    served.written_meanwhile("hjoin:", 1, |_| Some("{}".into()));
    assert_eq!(approve(&other["code"]).0, 409);
    // Its key asked for by two at once: the one that comes second gets none, and the code is gone for both after.
    served.written_meanwhile("hjoin:", 1, |_| Some("{}".into()));
    let (status, used) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    assert!(status == 404 && used["error"] == "This code was used: ask for another", "{used}");
    let (status, gone) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    assert!(status == 404 && gone["error"] == "This code is not waiting: ask for another", "{gone}");
    // A code another join took meanwhile: asked again.
    served.written_meanwhile("hjoin:", 1, |_| Some("{}".into()));
    let (status, again) = ask(&served, "/hosts/join", None, machine());
    assert!(status == 503 && again["error"] == "Try again", "{again}");
    // Past its ten minutes: not approved.
    let (_, late) = ask(&served, "/hosts/join", None, machine());
    served.later(10 * 60_000);
    let (status, no) = approve(&late["code"]);
    assert!(status == 404 && no["error"] == "No computer is waiting with this code", "{no}");
}

/// A workspace that keeps a control plane at an address nothing answers, as `home` keeps the served one.
fn home_of_a_plane_not_answering(served: &Served) -> std::path::PathBuf {
    let home = common::signed_in(served);
    let file = home.join("workspaces/default/sign-ins.json");
    let kept = std::fs::read_to_string(&file).unwrap().replace(&served.url, "http://127.0.0.1:9");
    std::fs::write(&file, kept).unwrap();
    home
}

#[test]
fn computers_are_not_changed_without_a_control_plane_or_a_sign_in_to_its_cloud_and_one_not_answering_is_said() {
    let served = serve(|_| {});
    // No control plane yet.
    let account = superci_testkit::Aws::serve();
    let alone = common::aws_only(&account);
    for args in [&["hosts", "approve", "BCDF-GHJK"][..], &["hosts", "list"], &["hosts", "delete", "habc", "--confirm"], &["hosts", "update", "habc", "--clear-caches"]] {
        let (status, v) = json(&alone, args);
        assert!(status != 0 && v["error"].as_str().is_some_and(|e| !e.is_empty()), "{args:?}: {v}");
    }
    let (mut child, link) = common::dashboard(&alone);
    for path in ["/hosts/approve", "/hosts/remove", "/hosts/clear", "/permissions/later"] { assert!(post(&link, path, &[("code", "BCDF-GHJK"), ("id", "habc")]).0 >= 400, "{path}") }
    let _ = child.kill();
    // Its key alone, no sign-in to its cloud: nothing changed.
    let keyed = common::home(&served);
    for args in [&["hosts", "approve", "BCDF-GHJK"][..], &["hosts", "delete", "habc", "--confirm"], &["hosts", "update", "habc", "--clear-caches"]] {
        let (status, v) = json(&keyed, args);
        assert!(status != 0 && v["error"].as_str().is_some_and(|e| !e.is_empty()), "{args:?}: {v}");
    }
    // A control plane that does not answer.
    let away = home_of_a_plane_not_answering(&served);
    let (status, v) = json(&away, &["hosts", "list"]);
    assert!(status != 0 && v["error"].as_str().is_some_and(|e| !e.is_empty()), "{v}");
    let (mut child, link) = common::dashboard(&away);
    let (status, _, said) = post(&link, "/hosts/approve", &[("code", "BCDF-GHJK")]);
    assert!(status == 503 && words(&said).contains("did not answer"), "{status} {}", words(&said));
    let (status, _, said) = post(&link, "/hosts/remove", &[("id", "habc")]);
    assert!(status == 503 && words(&said).contains("Not removed") && words(&said).contains("did not answer"), "{status} {}", words(&said));
    let _ = child.kill();
}

#[test]
fn the_runner_of_computers_removed_takes_its_computers_out_with_no_sign_in_asked() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_, j) = ask(&served, "/hosts/join", None, machine());
    assert_eq!(json(&home, &["hosts", "approve", j["code"].as_str().unwrap()]).0, 0);
    let (_, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    let key = got["key"].as_str().unwrap().to_string();
    let room = serde_json::json!({ "jobs": 1, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 });
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": room, "running": [] })).0, 200);
    // (No cloud is signed in to for it: there is none.)
    let (status, done) = json(&home, &["runners", "delete", "computers", "--confirm"]);
    assert_eq!(status, 0, "{done}");
    let said = String::from_utf8_lossy(&common::superci(&home, &["runners", "list"]).stdout).to_string();
    assert!(!said.contains("computers"), "{said}");
    // Its computer out of the CI, its key ended.
    let (_, list) = json(&home, &["hosts", "list"]);
    assert_eq!(list["hosts"], serde_json::json!([]), "{list}");
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": room, "running": [] })).0, 401);
}

#[test]
fn a_computer_the_control_plane_does_not_take_out_with_its_runner_is_said_as_left() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_, j) = ask(&served, "/hosts/join", None, machine());
    assert_eq!(json(&home, &["hosts", "approve", j["code"].as_str().unwrap()]).0, 0);
    let (_, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    let key = got["key"].as_str().unwrap().to_string();
    // (The control plane busy for all that is asked of its computers: what goes past them is left as it is, saying why.)
    let down = superci_testkit::busy_for(&served.url, "/hosts", 1000);
    let file = home.join("workspaces/default/sign-ins.json");
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace(&served.url, &down)).unwrap();
    let (mut child, link) = common::dashboard(&home);
    let (_, _, said) = post(&link, "/routing", &[("action", "arch_fine"), ("runner", "computers"), ("arch", "x64"), ("fine", "yes")]);
    assert!(words(&said).contains("the control plane answered 503"), "{}", words(&said));
    let _ = child.kill();
    // (Busy for each computer's own address: the runner goes, its computer is not taken out.)
    let busy = superci_testkit::busy_for(&served.url, "/hosts/h", 1000);
    std::fs::write(&file, std::fs::read_to_string(&file).unwrap().replace(&down, &busy)).unwrap();
    let (status, done) = json(&home, &["runners", "delete", "computers", "--confirm"]);
    assert!(status == 0 && done.to_string().contains("the computer ") && done.to_string().contains("(503)"), "{done}");
    // Still in the CI, its key working: taken out by hand.
    let room = serde_json::json!({ "jobs": 1, "cpus": 8, "memory_mb": 32768, "job_cpus": 4, "job_memory_mb": 16384, "job_disk_gb": 60 });
    assert_eq!(ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": room, "running": [] })).0, 200);
}

/// A PC that gives a job less than GitHub does, as SuperCI up to 0.33.1 set one of 16 GB (half of it, rounded down: 7 GB,
/// where a private repository's job takes 8): said before any job runs, on Routing, on the page that changes it and by the
/// CLI; a job waits for it and says so on its page; and once the plain label asks for less, from that page, it runs there.
#[test]
fn a_pc_that_gives_a_job_too_little_is_said_and_its_jobs_ask_for_less_from_where_it_is_said() {
    let served = serve(|c| c.containers = false);
    served.connect_github();
    let home = common::signed_in(&served);
    let (_, j) = ask(&served, "/hosts/join", None, serde_json::json!({ "name": "Office PC", "os": "windows", "arch": "x64", "cpus": 4, "memory_mb": 15 * 1024, "version": "0.34.0" }));
    assert_eq!(json(&home, &["hosts", "approve", j["code"].as_str().unwrap()]).0, 0);
    let (_, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    let key = got["key"].as_str().unwrap().to_string();
    let hello = |gb: u64| {
        let room = serde_json::json!({ "jobs": 1, "cpus": 2, "memory_mb": gb * 1024, "job_cpus": 2, "job_memory_mb": gb * 1024, "job_disk_gb": 60, "github_sizing": true });
        let (status, said) = ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": room, "running": [] }));
        assert_eq!(status, 200, "{said}");
        said
    };
    hello(7);
    let (mut child, link) = common::dashboard(&home);
    let on = || std::thread::sleep(std::time::Duration::from_millis(250));
    let page = |path: &str, has: &str| (0..80).map(|_| { on(); words(&part(&link, &format!("{path}&fragment=1")).1) }).find(|p| p.contains(has))
        .unwrap_or_else(|| panic!("{path} never said {has:?}: {}", words(&part(&link, &format!("{path}&fragment=1")).1)));
    let list = || String::from_utf8_lossy(&common::superci(&home, &["hosts", "list"]).stdout).to_string();
    let takes = "/?p=provider&id=computers&takes=standard";

    let routing = page("/?p=routing", "have nowhere to run, so they wait");
    for said in ["Office PC · x64 Jobs do not fit", "They ask for 2 CPUs and 8 GB of memory, Office PC gives a job at most 2 CPUs and 7 GB, and no other provider is connected. Fix this"] { assert!(routing.contains(said), "{said}: {routing}") }
    let ways = page(takes, "Jobs for Office PC");
    for said in ["Give each job more on Office PC Recommended 2 CPUs and 8 GB of memory, as GitHub gives a private repository's job.", "ask for less 2 CPUs and 7 GB of memory, what Office PC gives a job now.", "Use 2 CPUs and 7 GB"] { assert!(ways.contains(said), "{said}: {ways}") }
    let said = list();
    assert!(said.contains("Office PC gives a job at most 2 CPUs and 7 GB, and no other provider is connected.") && said.contains("superci-host's --cpus=2 --memory-gb=8") && said.contains("`superci machine update --cpu=2 --ram=7`") && said.contains("`superci runners update computers --without=size`"), "{said}");

    // A job waits for it, and says so.
    let (id, queued) = served.github.queue("tests", "superci", served.now_ms());
    assert_eq!(served.webhook(queued), 202);
    let job = page(&format!("/?p=job&id={id}"), "Waiting for a runner");
    assert!(job.contains("Office PC gives a job at most 2 CPUs and 7 GB of memory, and this one asks for 2 CPUs and 8 GB. The job starts by itself once that changes. Fix this"), "{job}");
    assert!(page("/?p=overview", "1 job waits: it asks for 2 CPUs and 8 GB of memory, and Office PC gives a job at most 2 CPUs and 7 GB").contains("tests in acme/app. Fix this"));

    // Left as it is, by the CLI: said no more, beside what it runs. And taken back, of a size as of an architecture.
    let (status, done) = json(&home, &["runners", "update", "computers", "--without=size", "--dry-run"]);
    assert!(status == 0 && done.to_string().contains("let jobs that ask for more than they give one go past computers"), "{done}");
    let (status, done) = json(&home, &["runners", "update", "computers", "--without=size"]);
    assert!(status == 0 && done["without"] == "size", "{done}");
    let left = page("/?p=routing", "Smaller jobs only");
    assert!(!left.contains("nowhere to run, so") && !list().contains("nowhere to run"), "{left}");
    assert!(page(takes, "Leave it Chosen").contains("Show the note again"));
    assert_eq!(post(&link, "/routing", &[("action", "arch_fine"), ("runner", "computers"), ("arch", "size"), ("fine", "no")]).0, 303);
    page("/?p=routing", "have nowhere to run, so they wait");

    // Asked for less, from its page: the default queue's machine says so, and the job that waited is this PC's.
    let (status, _, said) = post(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "asks"), ("cpu", "none"), ("ram", "7"), ("to", "runners")]);
    assert!(status == 400 && words(&said).contains("That machine is not understood"), "{}", words(&said));
    let (status, to, said) = post(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "asks"), ("cpu", "2"), ("ram", "7"), ("to", "runners")]);
    assert_eq!((status, to.as_str()), (303, "/?p=routing&q=standard"), "{}", words(&said));
    let asked = page("/?p=routing", "Office PC · x64 Available").replace("Skipped runners are left out.", "");
    assert!(!asked.contains("Fix this") && !asked.contains("Skipped"), "{asked}");
    assert_eq!(json(&home, &["machine", "retrieve"]).1["machine"], serde_json::json!({ "cpu": 2, "ram_gb": 7 }));
    assert!(page(takes, "Nothing to change here").contains("Nothing set here keeps jobs from Office PC now."));
    // (The PC is heard from again first: one silent for so long gets none.)
    served.later(30_000);
    let first = hello(7);
    served.upkeep();
    let given = if first["work"][0].is_object() { first } else { hello(7) };
    assert!(given["work"][0]["cpu"] == 2 && given["work"][0]["ram_gb"] == 7, "{given}");
    let _ = child.kill();
}

/// A Mac let in with nothing else connected, then beside Cloudflare: that `runs-on: superci` asks for x64 and skips it is
/// said before any job runs, on Routing, on the computers' page and by the CLI; a job that waits for it says so on its page
/// and on Overview, and one that went on says it went past; and each way to change it is taken from where it is said
/// (issue 336).
#[test]
fn jobs_that_skip_a_mac_are_said_before_they_run_and_changed_from_where_it_is_said() {
    let beside = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let others = beside.clone();
    let served = serve(move |c| c.containers = others.load(std::sync::atomic::Ordering::SeqCst));
    served.connect_github();
    let home = common::signed_in(&served);
    let (_, j) = ask(&served, "/hosts/join", None, serde_json::json!({ "name": "MacBook Pro", "os": "macos", "arch": "arm64", "cpus": 12, "memory_mb": 36864, "version": "0.33.1" }));
    assert_eq!(json(&home, &["hosts", "approve", j["code"].as_str().unwrap()]).0, 0);
    let (_, got) = ask(&served, "/hosts/join/poll", None, serde_json::json!({ "code": j["code"], "device": j["device"] }));
    let key = got["key"].as_str().unwrap().to_string();
    let hello = |more: serde_json::Value, making: serde_json::Value| {
        let mut room = serde_json::json!({ "jobs": 2, "cpus": 8, "memory_mb": 24576, "job_cpus": 8, "job_memory_mb": 24576, "job_disk_gb": 60 });
        for (k, v) in more.as_object().unwrap() { room[k] = v.clone() }
        let (status, said) = ask(&served, "/hosts/hello", Some(&key), serde_json::json!({ "room": room, "running": [], "making": making }));
        assert_eq!(status, 200, "{said}");
    };
    let (none, on) = (serde_json::json!({}), || std::thread::sleep(std::time::Duration::from_millis(250)));
    hello(none.clone(), none.clone());
    let (mut child, link) = common::dashboard(&home);
    // A page's words once it has these (it reads its control plane anew every few seconds).
    let page = |path: &str, has: &str| (0..80).map(|_| { on(); words(&part(&link, &format!("{path}&fragment=1")).1) }).find(|p| p.contains(has))
        .unwrap_or_else(|| panic!("{path} never said {has:?}: {}", words(&part(&link, &format!("{path}&fragment=1")).1)));
    let list = || String::from_utf8_lossy(&common::superci(&home, &["hosts", "list"]).stdout).to_string();
    let takes = "/?p=provider&id=computers&takes=standard";

    // Alone, before any job.
    let routing = page("/?p=routing", "have nowhere to run, so they wait");
    for said in ["superci Asks for x64", "Nowhere yet Jobs wait", "MacBook Pro · arm64 No x64 jobs", "Skipped", "They ask for x64, MacBook Pro runs arm64, and no other provider is connected. Fix this"] { assert!(routing.contains(said), "{said}: {routing}") }
    assert!(part(&link, "/?p=routing&fragment=1").1.contains(r#"href="/?p=provider&amp;id=computers&amp;takes=standard">Fix this</a>"#));
    assert!(page("/?p=provider&id=machine", "have nowhere to run").contains("no other provider is connected. Fix this"));
    let said = list();
    assert!(said.contains("Jobs with `runs-on: superci` have nowhere to run, so they wait. They ask for x64, MacBook Pro runs arm64, and no other provider is connected.") && said.contains("`superci machine update --arch=arm64`") && said.contains("`superci runners update computers --without=x64`"), "{said}");
    assert_eq!(json(&home, &["hosts", "list"]).1["skips"][0]["lack"]["arch"], "x64");
    // The queue's own page has its runners with the same.
    assert!(page(takes, "Jobs for MacBook Pro").contains("Let superci ask for arm64 Recommended Works right away"));

    // Two jobs: they wait, and say for what.
    let queue = |name: &str| { let (id, q) = served.github.queue(name, "superci", served.now_ms()); assert_eq!(served.webhook(q), 202); id };
    let first = queue("tests");
    let job = page(&format!("/?p=job&id={first}"), "Waiting for a runner");
    assert!(job.contains("Waiting for a runner MacBook Pro runs arm64 jobs, and this one asks for x64. The job starts by itself once that changes. Fix this"), "{job}");
    assert!(page("/?p=overview", "1 job waits: it asks for x64, and MacBook Pro runs arm64").contains("tests in acme/app. Fix this"));
    queue("lint");
    assert!(page("/?p=overview", "2 jobs wait: they ask for x64, and MacBook Pro runs arm64").contains("lint in acme/app, and 1 more. Fix this"));
    assert!(page("/?p=routing", "2 jobs wait now.").contains("have nowhere to run"));

    // Left as it is, from its page: no line any more, and the row still says what it runs. Taken back by the CLI.
    let (status, to, said) = post(&link, "/routing", &[("action", "arch_fine"), ("runner", "computers"), ("arch", "x64"), ("fine", "yes")]);
    assert_eq!((status, to.as_str()), (303, "/?p=routing"), "{}", words(&said));
    let left = page("/?p=routing", "arm64 jobs only");
    assert!(!left.contains("nowhere to run, so") && left.contains("Nowhere yet Jobs wait"), "{left}");
    assert!(page(takes, "Leave it Chosen").contains("Show the note again") && !list().contains("nowhere to run"));
    for bad in [&["--without=mips"][..], &["--without="]] { assert_eq!(json(&home, &[&["runners", "update", "computers"][..], bad].concat()).0, 2, "{bad:?}") }
    assert_eq!(json(&home, &["runners", "update", "--without=x64"]).0, 2);
    // (Too large a job as well: each is kept beside the other, and both are taken back at once.)
    let (status, done) = json(&home, &["runners", "update", "computers", "--without=size"]);
    assert!(status == 0 && done["without"] == "size" && !list().contains("nowhere to run"), "{done}");
    let (status, done) = json(&home, &["runners", "update", "computers", "--without=none"]);
    assert!(status == 0 && done["without"].is_null(), "{done}");
    page("/?p=routing", "have nowhere to run, so they wait");
    let (status, done) = json(&home, &["runners", "update", "computers", "--without=x64", "--dry-run"]);
    assert!(status == 0 && done.to_string().contains("let jobs that ask for x64 go past computers"), "{done}");
    // (What is no runner of computers, or no architecture; and a control plane that knows nothing of it.)
    for (runner, arch, fine) in [("cloudflare", "x64", "yes"), ("computers", "mips", "yes"), ("computers", "", "yes"), ("computers", "mips", "no")] {
        let (status, _, said) = post(&link, "/routing", &[("action", "arch_fine"), ("runner", runner), ("arch", arch), ("fine", fine)]);
        assert!(status == 400 && words(&said).contains("Nothing has changed."), "{runner} {arch} {fine}: {status} {}", words(&said));
    }
    // (One from before says nothing of them: neither can be left out there, nor is it listed.)
    served.then_answer("", &[("/hosts", &["skips"])]);
    let (status, _, said) = post(&link, "/routing", &[("action", "arch_fine"), ("runner", "computers"), ("arch", "x64"), ("fine", "yes")]);
    assert!(status == 409 && words(&said).contains("Update the control plane first"), "{status} {}", words(&said));
    served.then_answer("", &[("/hosts", &["skips"])]);
    let (_, old) = json(&home, &["hosts", "list"]);
    assert!(old["hosts"][0]["name"] == "MacBook Pro" && old["skips"].is_null(), "{old}");

    // Its x64 image being made, then done.
    hello(serde_json::json!({ "x64_soon": true }), serde_json::json!({ "x64_image": "Making the x64 image: 62%." }));
    let making = page("/?p=routing", "MacBook Pro is making its x64 image · 62%");
    assert!(making.contains("Getting ready for x64") && making.contains("Not yet") && making.contains("wait until then.") && !making.contains("Fix this"), "{making}");
    // (Those that wait: once they are looked at again, a while later.)
    served.later(30_000);
    served.upkeep();
    hello(serde_json::json!({ "x64_soon": true }), serde_json::json!({ "x64_image": "Making the x64 image: 62%." }));
    page(&format!("/?p=job&id={first}"), "MacBook Pro is getting ready for x64 jobs. The job starts by itself once it is ready.");
    assert!(!page("/?p=overview", "Overview").contains("Fix this"));
    hello(serde_json::json!({ "x64": true }), none.clone());
    // (Its row no more; Preview's own sentence has the word.)
    let ready = page("/?p=routing", "MacBook Pro · arm64, x64").replace("Skipped runners are left out.", "");
    assert!(ready.contains("Available") && !ready.contains("Skipped") && !ready.contains("Fix this"), "{ready}");
    assert!(page(takes, "Nothing to change here").contains("Nothing set here keeps jobs from MacBook Pro now."));
    hello(none.clone(), none.clone());

    // Cloudflare beside it, after it in the order: such jobs go there, and the row they go to is marked.
    beside.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(json(&home, &["runners", "order", "computers", "cloudflare"]).0, 0);
    let both = page("/?p=routing", "go past MacBook Pro to Cloudflare");
    assert!(both.contains("They ask for x64, and it runs arm64."), "{both}");
    let went = queue("build");
    let job = page(&format!("/?p=job&id={went}"), "It went past MacBook Pro");
    assert!(job.contains("MacBook Pro runs arm64 jobs, and this one asks for x64. Fix this"), "{job}");
    assert!(page("/?p=routing", "1 job went past it this week.").contains("go past MacBook Pro to Cloudflare"));
    let shown = String::from_utf8_lossy(&common::superci(&home, &["jobs", "retrieve", &went.to_string()]).stdout).to_string();
    assert!(shown.contains("  Your computers: MacBook Pro runs arm64 jobs, and this one asks for x64"), "{shown}");
    assert_eq!(json(&home, &["jobs", "retrieve", &went.to_string()]).1["skipped"][0]["row"], "computers");
    // (Cloudflare has no arm64 machines: said where that is offered.)
    assert!(page(takes, "Jobs for MacBook Pro").contains("Run x64 jobs on MacBook Pro too Recommended Your workflows stay as they are, and a job gets the same kind of machine here and at Cloudflare."));
    assert!(page(takes, "Jobs for MacBook Pro").contains("Cloudflare has no arm64 machines, so these jobs no longer go there."));

    // Off for a while: the row says so.
    served.later(600_000);
    assert!(page("/?p=routing", "MacBook Pro · arm64 Off").contains("Skipped"));
    hello(none.clone(), none.clone());

    // arm64 for the plain label, from the page: no more of it, and the default queue's machine says so.
    let (status, _, said) = post(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "asks"), ("arch", "mips"), ("to", "runners")]);
    assert!(status == 400 && words(&said).contains("That machine is not understood"), "{}", words(&said));
    // (Machines of a family that is x64's: nothing changes.)
    assert_eq!(json(&home, &["machine", "update", "--family=m8a"]).0, 0);
    let (status, _, said) = post(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "asks"), ("arch", "arm64"), ("to", "runners")]);
    assert!(status == 400 && words(&said).contains("That machine does not go together") && words(&said).contains("m8a machines are x64"), "{}", words(&said));
    assert_eq!(json(&home, &["machine", "update", "--family=default"]).0, 0);
    let (status, to, said) = post(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "asks"), ("arch", "arm64"), ("to", "runners")]);
    assert_eq!((status, to.as_str()), (303, "/?p=routing&q=standard"), "{}", words(&said));
    let asked = page("/?p=routing", "MacBook Pro · arm64 Available").replace("Skipped runners are left out.", "");
    assert!(!asked.contains("Fix this") && !asked.contains("Skipped"), "{asked}");
    assert_eq!(json(&home, &["machine", "retrieve"]).1["machine"]["arch"], "arm64");
    // (And back: x64 is what it asks for anyway, so it is not kept.)
    assert_eq!(post(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "asks"), ("arch", "x64"), ("to", "runners")]).0, 303);
    page("/?p=routing", "go past MacBook Pro to Cloudflare");
    let before = json(&home, &["machine", "retrieve"]).1["machine"].clone();
    assert!(before["arch"].is_null());
    // (Asked for nothing: it stays as it is.)
    assert_eq!(post(&link, "/queue", &[("action", "update"), ("name", "standard"), ("part", "asks"), ("to", "runners")]).0, 303);
    assert_eq!(json(&home, &["machine", "retrieve"]).1["machine"], before);
    let _ = child.kill();
}

/// A computer given a dashboard's address in place of the control plane's (issue 344) is told where that is found: by the
/// one on this computer, and by a team's. Neither says the address itself to whoever asks.
#[test]
fn a_computer_given_a_dashboards_address_is_told_the_right_one() {
    let served = serve(|_| {});
    let home = common::signed_in(&served);
    let (_dashboard, link) = common::dashboard(&home);
    let at = link.split("/?").next().unwrap().to_string();
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let asks = |path: &str| { let mut r = agent.post(&format!("{at}{path}")).header("content-type", "application/json").send(machine().to_string()).unwrap(); (r.status().as_u16(), serde_json::from_str::<serde_json::Value>(&r.body_mut().read_to_string().unwrap()).unwrap_or_default()) };
    for path in ["/hosts/join", "/?p=planes/hosts/join"] {
        assert_eq!(asks(path), (409, serde_json::json!({ "error": "That is the address of your dashboard. The control plane's is on it: Providers, Your computers, Add a computer" })), "{path}");
    }
    let t = common::team(&home, "https://ci.acme.dev", &[]);
    let said = common::Visitor::of(&t).asks("POST", "/hosts/join", &[("content-type", "application/json"), ("sec-fetch-site", "")], machine().to_string().as_bytes());
    assert_eq!((said.status, said.json()), (409, serde_json::json!({ "error": "That is your team's dashboard. Open it there, then Providers, Your computers, Add a computer" })));
    assert!(!said.body.contains(&served.url));
}
