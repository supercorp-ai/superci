#![cfg(unix)]
//! Images of one's own made, kept, looked into and given to jobs by a computer: the program whole, with this very test
//! standing in for the VMs (`a_vm`, by `SUPERCI_HOST_BOOT`), which asks its computer what it is for and says what it
//! did as `superci-job` does there. (What that does in a real one is tried by its own tests.)
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use superci_core::dockerfile::{Does, What};

fn asked(method: &str, url: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let r = if method == "GET" { agent.get(url).call() } else { agent.post(url).send(body) };
    let mut r = r.unwrap();
    (r.status().as_u16(), r.body_mut().with_config().limit(1 << 30).read_to_vec().unwrap())
}

/// Not a test: a VM, where this program is started as one. What a line does goes by its words: `breaks` ends it badly,
/// `goes off` ends the VM, `waits` waits for a file.
#[test]
fn a_vm() {
    let Some(dir) = std::env::var_os("SUPERCI_TEST_VM").map(PathBuf::from) else { return };
    let given: Value = serde_json::from_slice(&std::fs::read(dir.join("given.json")).unwrap()).unwrap();
    let script = given["given"].as_str().unwrap();
    println!("a VM of {}", given["disks"]);
    if script.contains("silent") || Path::new(&format!("{}.silent", std::env::var("SUPERCI_TEST_TOP").unwrap())).exists() { return }
    let address = "http://169.254.169.254:84";
    // (Its computer's program, at an address without a word: none in a build that carries none.)
    let home = format!("http://{}", given["forward"]["84"].as_str().unwrap());
    assert!([200, 404].contains(&asked("GET", &format!("{home}/program"), b"").0));
    let word: String = script.split(address).filter_map(|s| s.strip_prefix('/')).map(|s| s.chars().take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c)).collect::<String>()).find(|w| w != "program").unwrap();
    assert_eq!(asked("GET", &format!("{home}/another/work"), b"").0, 404);
    let home = format!("{home}/{word}");
    let say = |what: Value| { let (status, why) = asked("POST", &format!("{home}/said"), what.to_string().as_bytes()); assert_eq!(status, 200, "{}", String::from_utf8_lossy(&why)) };
    let work: Value = serde_json::from_slice(&asked("GET", &format!("{home}/work"), b"").1).unwrap();
    say(json!("began"));
    if let Some(make) = work.get("make") {
        let disk = PathBuf::from(given["disks"].as_array().unwrap().last().unwrap().as_str().unwrap());
        let disk = if disk.is_dir() { disk.join("disk.img") } else { disk };
        let done = [make["done"][0].as_u64().unwrap() as usize, make["done"][1].as_u64().unwrap() as usize];
        for (n, folder) in make["folders"].as_array().unwrap().iter().enumerate().skip(done[0]) {
            let of = |path: &str| folder["entries"].as_array().unwrap().iter().find(|e| e["path"] == path).map(|e| asked("GET", &format!("{home}/file/{}", e["id"].as_str().unwrap()), b"")).unwrap();
            let file = superci_core::dockerfile::read(&String::from_utf8(of("Dockerfile").1).unwrap()).unwrap();
            for (l, line) in file.lines.iter().enumerate().skip(if n == done[0] { done[1] } else { 0 }) {
                say(json!({ "line": { "folder": n, "line": l + 1, "of": file.lines.len(), "said": line.said } }));
                // (No VM is done at once: who waits for it looks a few times a second.)
                if l == 0 || n == done[0] && l == done[1] { std::thread::sleep(Duration::from_millis(700)) }
                let mut did = format!("{} of {}\n", l + 1, folder["name"]);
                match &line.does {
                    Does::Run(s) if s.contains("breaks") => { say(json!({ "output": "no such thing\n" })); return say(json!({ "broken": { "folder": n, "broken": { "at": line.at, "why": "it ended with 1" } } })) }
                    Does::Run(s) if s.contains("goes off") => return,
                    Does::Run(s) if s.contains("waits") => { let at = PathBuf::from(s.split_whitespace().last().unwrap()); std::fs::write(&at, "").unwrap(); while at.exists() { std::thread::sleep(Duration::from_millis(20)) } }
                    Does::Copy { what, .. } => for w in what {
                        did += &match w {
                            What::Xcode(v) => { let (status, tar) = asked("GET", &format!("{home}/xcode/{v}"), b""); let has = String::from_utf8_lossy(&tar).contains("Contents/version.plist"); format!("Xcode {v}: {status} {has}\n") }
                            What::Path(p) if folder["entries"].as_array().unwrap().iter().any(|e| e["path"] == p.as_str()) => { let (status, text) = of(p); format!("{p}: {status} {}\n", String::from_utf8_lossy(&text)) }
                            _ => String::new(),
                        }
                    },
                    _ => {}
                }
                say(json!({ "output": did }));
                std::fs::OpenOptions::new().append(true).open(&disk).unwrap().write_all(did.as_bytes()).unwrap();
                say(json!({ "done": { "folder": n, "line": l + 1 } }));
            }
        }
        say(json!({ "has": { "files": "", "installed": { "apt": "jq 1.8" } } }));
        say(json!("made"));
    } else if let Some(shell) = work.get("shell") {
        // A shell that says what it is, and each word typed, until its terminal's end.
        let mut c = std::net::TcpStream::connect(given["forward"]["84"].as_str().unwrap()).unwrap();
        write!(c, "POST /{word}/shell HTTP/1.1\r\ncontent-length: 0\r\n\r\nin {} as {}\r\n", given["disks"], shell["term"].as_str().unwrap()).unwrap();
        loop {
            let mut head = [0; 3];
            c.read_exact(&mut head).unwrap();
            if head[0] == 1 { c.read_exact(&mut [0; 2]).unwrap(); continue }
            let mut typed = vec![0; u16::from_be_bytes([head[1], head[2]]) as usize];
            c.read_exact(&mut typed).unwrap();
            c.write_all(&[b"typed ", &typed[..], b"\r\n"].concat()).unwrap();
            if typed == [4] { break }
        }
    } else {
        // A job: its worker says it runs, and ends as the test wants it to.
        let top = std::env::var("SUPERCI_TEST_TOP").unwrap();
        std::fs::write(format!("{top}.task"), work["do"].to_string()).unwrap();
        let ends = std::fs::read_to_string(format!("{top}.ends")).unwrap_or_default();
        if ends == "waits" {
            // (Until the job is cancelled, as its computer hears.)
            let (_, word) = asked("GET", &format!("{home}/word"), b"");
            std::fs::write(format!("{top}.word"), word).unwrap();
        }
        match ends.parse::<i32>() { Ok(code) => say(json!({ "ended": code })), Err(_) if ends == "why" => { asked("POST", &format!("{home}/why"), b"no program\nthe worker is not there\n"); } Err(_) => {} }
    }
}

fn git(at: &Path, args: &[&str]) -> String {
    let o = Command::new("git").current_dir(at).args(args).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// A computer that joined no CI, its service's word of how images are made on it there; and a repository.
struct World { top: PathBuf, repo: PathBuf, folder: PathBuf }

impl Drop for World { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.top); } }

impl World {
    fn new(what: &str, files: &[(&str, &str)]) -> World {
        let top = std::env::temp_dir().join(format!("superci-host-{what}-{}-{}", std::process::id(), superci_core::crypto::random_id(8)));
        let w = World { repo: top.join("app"), folder: top.join("host"), top };
        std::fs::create_dir_all(&w.repo).unwrap();
        std::fs::create_dir_all(&w.folder).unwrap();
        git(&w.repo, &["init", "-q"]);
        for (path, text) in files { w.put(path, text) }
        w.commit();
        let vm = w.top.join("vm");
        std::fs::write(&vm, format!("#!/bin/sh\nSUPERCI_TEST_TOP='{}' SUPERCI_TEST_VM=\"$1\" exec '{}' a_vm --exact --nocapture\n", w.top.join("t").display(), std::env::current_exe().unwrap().display())).unwrap();
        std::fs::set_permissions(&vm, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        // (An Ubuntu disk, and a Mac's image as one is kept: its disk, its storage, which hardware it is for.)
        let mac = w.mac();
        std::fs::create_dir_all(&mac).unwrap();
        for (f, text) in [("disk.img", "macOS\n"), ("aux.img", "aux"), ("hardware", "none"), ("ready", ""), ("password", "aB3\n")] { std::fs::write(mac.join(f), text).unwrap() }
        std::fs::write(w.folder.join("ubuntu.ext4"), "").unwrap();
        std::fs::write(w.folder.join("status.json"), json!({ "makes": {
            "linux": { "bases": { "ubuntu-26.04": w.folder.join("ubuntu.ext4") }, "cpu": 2, "memory_mb": 2048 },
            "macos": { "bases": { "macos-27": mac, "macos-26": w.folder.join("macos/macos-26/25G83-2") }, "cpu": 2, "memory_mb": 4096, "places": 1 },
        } }).to_string()).unwrap();
        w
    }
    fn mac(&self) -> PathBuf { self.folder.join("macos/macos-27/26C62-2") }
    fn put(&self, path: &str, text: &str) {
        let at = self.repo.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    fn commit(&self) -> String {
        git(&self.repo, &["add", "-A"]);
        git(&self.repo, &["-c", "user.name=A", "-c", "user.email=a@example.com", "commit", "-qm", "images", "--allow-empty"]);
        git(&self.repo, &["rev-parse", "HEAD"])
    }
    /// One of the test's own files, which the VM reads and writes too.
    fn at(&self, name: &str) -> PathBuf { self.top.join(format!("t.{name}")) }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_superci-host"));
        c.args(args).current_dir(&self.repo).env("SUPERCI_HOST_BOOT", self.top.join("vm")).env("SUPERCI_HOST_WORTH_MS", "0").env("SUPERCI_HOST_APPLICATIONS", self.top.join("Applications")).env("SUPERCI_HOST_OS", "macos")
            .env("TERM", "vt100").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }
    fn images(&self, args: &[&str]) -> Command { self.command(&[&["images"], args, &[&format!("--folder={}", self.folder.display())]].concat()) }
    fn says(&self, args: &[&str]) -> (bool, String) { said(self.images(args).spawn().unwrap()) }
    fn list(&self) -> Vec<Value> { serde_json::from_str(&self.says(&["list"]).1).unwrap() }
    /// An Xcode this computer took its own copy of before.
    fn xcode(&self, version: &str) {
        let app = self.folder.join(format!("xcodes/Xcode_{version}.app/Contents"));
        std::fs::create_dir_all(app.join("Developer/usr/bin")).unwrap();
        std::fs::write(app.join("version.plist"), format!("<plist><dict><key>CFBundleShortVersionString</key>\n<string>{version}</string></dict></plist>")).unwrap();
        std::fs::write(app.join("Developer/usr/bin/xcodebuild"), "").unwrap();
    }
}

/// What a program said in all, once it ended (a minute at most), and whether it ended well.
fn said(mut child: Child) -> (bool, String) {
    let until = Instant::now() + Duration::from_secs(60);
    let (mut out, mut err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let read = |r: &mut dyn Read| { let mut s = vec![]; let _ = r.read_to_end(&mut s); String::from_utf8_lossy(&s).into_owned() };
    std::thread::scope(|s| {
        let (o, e) = (s.spawn(move || read(&mut out)), s.spawn(move || read(&mut err)));
        let ended = loop {
            if let Some(end) = child.try_wait().unwrap() { break end }
            if Instant::now() > until { child.kill().unwrap(); }
            std::thread::sleep(Duration::from_millis(20));
        };
        let said = o.join().unwrap() + &e.join().unwrap();
        assert!(Instant::now() < until, "it did not end: {said}");
        (ended.success(), said)
    })
}

fn waits(what: &str, ok: impl Fn() -> bool) { let until = Instant::now() + Duration::from_secs(30); while !ok() { assert!(Instant::now() < until, "{what}"); std::thread::sleep(Duration::from_millis(20)) } }

const API: &str = "FROM superci/ubuntu-26.04\nCOPY tool.sh /opt/tool.sh\nRUN make tools\n";
fn api() -> [(&'static str, &'static str); 2] { [(".github/images/api/Dockerfile", API), (".github/images/api/tool.sh", "echo tool")] }

#[test]
fn a_folder_is_made_an_image_by_hand_kept_and_mended_from_the_line_that_broke() {
    let w = World::new("by-hand", &api());
    let (ok, first) = w.says(&["build", "api"]);
    assert!(ok && first.contains("api 1/2  COPY tool.sh /opt/tool.sh\n") && first.contains("tool.sh: 200 echo tool\n") && first.contains("api is there (made in "), "{first}");
    let (ok, again) = w.says(&["build", "api"]);
    assert_eq!((ok, again.as_str()), (true, "api is there (made before, nothing in it changed).\n"));
    let all = w.list();
    assert_eq!((all.len(), all[0]["name"].as_str(), all[0]["has"]["installed"]["apt"].as_str()), (1, Some("api"), Some("jq 1.8")), "{all:?}");

    // A line that breaks: where, and why; and it is looked into as that line left it.
    w.put(".github/images/api/Dockerfile", &format!("{API}RUN breaks\n"));
    let (ok, broke) = w.says(&["build", "api"]);
    assert!(!ok && broke.contains("api 3/3  RUN breaks\n") && broke.contains(".github/images/api/Dockerfile, line 4: it ended with 1\nMend that line and run it again") && !broke.contains("api 1/3"), "{broke}");
    let mut shell = w.images(&["shell", "api"]).stdin(Stdio::piped()).spawn().unwrap();
    shell.stdin.take().unwrap().write_all(b"ls").unwrap();
    let (ok, looked) = said(shell);
    assert!(ok && looked.contains("api as line 4 left it when it failed") && looked.contains("own.raw") && looked.contains(" as vt100\r\ntyped ls\r\ntyped \u{4}\r\n"), "{looked}");
    // Mended: only its new line is done.
    w.put(".github/images/api/Dockerfile", &format!("{API}RUN make more\n"));
    let (ok, mended) = w.says(&["build", "api"]);
    assert!(ok && mended.contains("api 3/3  RUN make more\n") && !mended.contains("api 2/3") && w.list().len() == 2, "{mended}");
    let (ok, looked) = w.says(&["shell", "api"]);
    assert!(ok && looked.contains("nothing in it changed") && looked.contains("What you do here is thrown away; exit ends it.") && looked.contains("typed \u{4}"), "{looked}");

    // A line the machine went off at, and a machine that said nothing at all.
    w.put(".github/images/api/Dockerfile", &format!("{API}RUN goes off\n"));
    let (ok, off) = w.says(&["build", "api"]);
    assert!(!ok && off.contains("line 4: the machine went off at this line (RUN goes off). A line cannot restart it"), "{off}");
    std::fs::write(w.at("silent"), "").unwrap();
    w.put(".github/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nRUN other\n");
    let (ok, silent) = w.says(&["build", "api"]);
    assert!(!ok && silent.contains("This computer could not make api: "), "{silent}");
    std::fs::remove_file(w.at("silent")).unwrap();

    // Stopped by hand while a line runs: those before it are kept.
    let at = w.at("line");
    w.put(".github/images/api/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN one\nRUN waits {}\n", at.display()));
    let child = w.images(&["build", "api"]).spawn().unwrap();
    waits("its line did not run", || at.exists());
    unsafe { libc::kill(child.id() as i32, libc::SIGINT); }
    let (ok, stopped) = said(child);
    assert!(!ok && stopped.contains("Stopped. The lines of api done so far are kept."), "{stopped}");
    let next = w.images(&["build", "api"]).spawn().unwrap();
    std::fs::remove_file(&at).unwrap();
    waits("its line did not run again", || at.exists());
    std::fs::remove_file(&at).unwrap();
    let (ok, whole) = said(next);
    assert!(ok && !whole.contains("api 1/2") && whole.contains("api 2/2"), "{whole}");

    // Taken away, by its name or the beginning of its id.
    let (ok, no) = w.says(&["delete", "ios"]);
    assert!(!ok && no.contains("No image ios here."), "{no}");
    let id = w.list()[0]["id"].as_str().unwrap().to_string();
    let (ok, one) = w.says(&["delete", &id[..8]]);
    assert!(ok && one.contains("api is deleted. A job that asks for it makes it again.") && w.list().len() == 2, "{one}");
    assert!(w.says(&["delete", "api"]).0 && w.list().is_empty());
}

#[test]
fn what_no_image_can_be_made_of_is_said_before_anything_is_made() {
    let w = World::new("not-made", &api());
    let no = |args: &[&str]| { let (ok, said) = w.says(args); assert!(!ok, "{said}"); said };
    assert!(no(&["build", "ios"]).contains("There is no .github/images/ios/Dockerfile"));
    assert!(no(&["build"]).contains("images build NAME | shell NAME | list | delete ID"));
    // On another system than this computer's jobs run on, and one of a day.
    w.put(".github/images/old/Dockerfile", "FROM superci/ubuntu-24.04\nRUN one\n");
    assert!(no(&["build", "old"]).contains("ubuntu-24.04"));
    w.put(".github/images/dated/Dockerfile", "FROM superci/ubuntu-26.04:20261213\nRUN one\n");
    let dated = no(&["build", "dated"]);
    assert!(dated.contains("This computer has the newest ubuntu-26.04 only, not the one of 20261213"), "{dated}");
    w.put(".github/images/win/Dockerfile", "FROM superci/windows-2025\nRUN one\n");
    assert!(no(&["build", "win"]).contains("Windows images are made where their jobs run"));
    // One of SuperCI's own names, and SuperCI's own as it is.
    w.put(".github/images/ubuntu-26.04/Dockerfile", API);
    let own = no(&["build", "./.github/images/ubuntu-26.04"]);
    assert!(own.contains("An image's name is 2 to 32 lowercase letters"), "{own}");
    assert!(no(&["build", "ubuntu-26.04"]).contains("ubuntu-26.04 is no image of one's own"));
    assert!(no(&["here", "api"]).contains("images here NAME: only as a step of a job"));
    let (_, list) = said(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["images", "list"]).env_remove("HOME").env_remove("SUPERCI_HOME").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
    assert!(list.contains("--folder"), "{list}");
    assert!(w.list().is_empty());
    // In several CIs, whose is said; and one it is not in.
    let of = |n: u32| json!({ "plane": format!("https://ci{n}.example.com"), "host": format!("h{n}"), "key": "k", "runner": "computers" });
    std::fs::write(w.folder.join("host.json"), json!({ "joins": [of(1), of(2)] }).to_string()).unwrap();
    assert!(no(&["build", "api"]).contains("Say which: --plane=https://ci1.example.com or --plane=https://ci2.example.com"));
    assert!(no(&["build", "api", "--plane=https://other.example.com"]).contains("This computer is not in the CI at https://other.example.com."));
    let (ok, made) = w.says(&["build", "api", "--plane=https://ci2.example.com/"]);
    assert!(ok && w.folder.join("images/h2").is_dir() && !w.folder.join("images/h1").exists(), "{made}");
}

#[test]
fn a_macs_image_is_made_on_superics_own_with_the_xcode_this_mac_has() {
    let w = World::new("mac", &[(".github/images/ios/Dockerfile", "FROM superci/xcode-27\nRUN brew install xcbeautify\n")]);
    // Without that Xcode it is said where to get it, and nothing is made.
    let (ok, lacks) = w.says(&["build", "ios"]);
    assert!(!ok && lacks.contains(".github/images/ios/Dockerfile, line 1: This Mac has no Xcode 27. Get it: https://superci.dev/xcode/27"), "{lacks}");
    w.xcode("27.3");
    // SuperCI's own is made first, once for all who build on it; then the folder's.
    let (ok, made) = w.says(&["build", "ios"]);
    assert!(ok && made.contains("Xcode 27.3: 200 true\n") && made.contains("ios 1/1  RUN brew install xcbeautify\n") && made.contains("ios is there (made in "), "{made}");
    let all = w.list();
    assert!(all.len() == 3 && all.iter().any(|i| i["name"] == "ios") && all.iter().any(|i| i["xcodes"] == json!(["27.3"])), "{all:?}");
    let own = std::fs::read_dir(w.folder.join("images/superci")).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "img")).unwrap().path();
    assert!(std::fs::read_to_string(own.join("disk.img")).unwrap().starts_with("macOS\n1 of ") && std::fs::read_to_string(w.mac().join("disk.img")).unwrap() == "macOS\n");
    let (ok, ready) = w.says(&["build", "xcode-27.3"]);
    assert!(ok && ready.contains("xcode-27.3 is there (made before"), "{ready}");
    let (ok, looked) = w.says(&["shell", "ios"]);
    assert!(ok && looked.contains(".img") && looked.contains(" as vt100\r\n"), "{looked}");
    // Another Xcode than it has; an older macOS is made on a Mac alone.
    let (ok, other) = w.says(&["build", "xcode-26.3"]);
    assert!(!ok && other.contains("This Mac has no Xcode 26.3 (it has 27.3). Get it: https://superci.dev/xcode/26.3"), "{other}");
    // (On a Mac it would be Apple's own download.)
    if cfg!(target_os = "linux") {
        w.put(".github/images/older/Dockerfile", "FROM superci/macos-26-base\nRUN one\n");
        let (ok, older) = w.says(&["build", "older"]);
        assert!(!ok && older.contains("This computer could not make macos-26: ") && older.contains("is made on a Mac"), "{older}");
    }
}

/// GitHub as a runner has it: one job, given once, of a commit of the test's repository, and what it is told.
#[derive(Default)]
struct There { at: String, repo: PathBuf, sha: String, may: String, given: bool, cancelled: bool, asked: Vec<(String, Value)>, event: Value }

struct Site(Arc<Mutex<There>>);

impl Site {
    fn new(w: &World) -> Site {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let there = Arc::new(Mutex::new(There { at: format!("http://{}", l.local_addr().unwrap()), repo: w.repo.clone(), sha: w.commit(), may: "ok".into(), event: json!({ "repository": { "private": true } }), ..There::default() }));
        let own = there.clone();
        std::thread::spawn(move || for c in l.incoming().flatten() { let own = own.clone(); std::thread::spawn(move || Site::answer(c, &own)); });
        Site(there)
    }
    fn set(&self, what: impl FnOnce(&mut There)) { what(&mut self.0.lock().unwrap()) }
    /// What was said at addresses with this in them, as one text.
    fn told(&self, at: &str) -> String { self.0.lock().unwrap().asked.iter().filter(|(a, _)| a.contains(at)).map(|(_, v)| v.to_string()).collect() }

    fn answer(mut c: std::net::TcpStream, there: &Mutex<There>) {
        let mut r = std::io::BufReader::new(c.try_clone().unwrap());
        let mut line = || { let mut l = String::new(); std::io::BufRead::read_line(&mut r, &mut l).unwrap_or(0); l.trim_end().to_string() };
        let first = line();
        let mut length = 0;
        loop { let l = line(); if l.is_empty() { break } if let Some(n) = l.to_ascii_lowercase().strip_prefix("content-length:") { length = n.trim().parse().unwrap() } }
        let mut body = vec![0; length];
        r.read_exact(&mut body).unwrap();
        let (status, said) = Site::says(first.split(' ').nth(1).unwrap_or_default(), &body, there);
        let _ = c.write_all(format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", said.len()).as_bytes()).and_then(|()| c.write_all(&said));
    }

    fn says(at: &str, body: &[u8], there: &Mutex<There>) -> (u16, Vec<u8>) {
        let ok = |v: Value| (200, v.to_string().into_bytes());
        let mut t = there.lock().unwrap();
        if at.ends_with("/git-upload-pack") {
            let mut c = Command::new("git").args(["-c", "uploadpack.allowFilter=true", "-c", "uploadpack.allowAnySHA1InWant=true", "upload-pack", "--stateless-rpc"]).arg(&t.repo).env("GIT_PROTOCOL", "version=2").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            c.stdin.take().unwrap().write_all(body).unwrap();
            return (200, c.wait_with_output().unwrap().stdout)
        }
        // (Nothing for a runner at work, unless its job is cancelled: asked again after a moment.)
        if at.starts_with("/broker/message") && at.contains("status=Busy") {
            if t.cancelled { return ok(json!({ "messageId": 2, "messageType": "JobCancellation", "body": json!({ "jobId": "job-1", "timeout": "00:00:30" }).to_string() })) }
            drop(t);
            std::thread::sleep(Duration::from_millis(100));
            return (202, vec![])
        }
        t.asked.push((at.into(), serde_json::from_slice(body).unwrap_or(Value::Null)));
        let url = t.at.clone();
        match at.split('?').next().unwrap_or_default() {
            "/token" => ok(json!({ "access_token": "runner-token", "expires_in": 3600 })),
            "/broker/session" => ok(json!({ "sessionId": "s-1" })),
            "/broker/message" if t.given => (202, vec![]),
            "/broker/message" => { t.given = true; ok(json!({ "messageId": 1, "messageType": "RunnerJobRequest", "body": json!({ "runner_request_id": "r-1", "run_service_url": format!("{url}/run/") }).to_string() })) }
            "/run/acquirejob" => {
                let github = json!({ "repository": "acme/app", "sha": t.sha, "run_id": "7", "ref_type": "branch", "server_url": url, "event": t.event });
                ok(json!({ "jobId": "job-1", "jobDisplayName": "test", "plan": { "planId": "plan-1" }, "contextData": { "github": superci_core::runner_service::context(&github) },
                    "variables": { "system.github.token": { "value": "job-token", "isSecret": true }, "system.github.job": { "value": "test" }, "system.github.launch_endpoint": { "value": format!("{url}/launch/") } },
                    "resources": { "endpoints": [{ "name": "SystemVssConnection", "url": format!("{url}/run/"), "authorization": { "parameters": { "AccessToken": "job-key" } } }] } }))
            }
            "/run/renewjob" => ok(json!({ "lockedUntil": "2026-12-24T01:00:00Z" })),
            "/may" => (200, t.may.clone().into_bytes()),
            _ => ok(json!({ "ok": true })),
        }
    }

    /// The runner's registration, as GitHub gives one.
    fn jit(&self) -> String {
        let at = self.0.lock().unwrap().at.clone();
        let b64 = |v: &Value| superci_core::crypto::b64(v.to_string().as_bytes());
        let part = |v: &str| -> Value { use base64::Engine; serde_json::from_slice(&base64::engine::general_purpose::STANDARD.decode(v).unwrap()).unwrap() };
        let mut all = part(&superci_core::runner_service::jit_config(&format!("{at}/abc"), "job-1"));
        let (mut runner, mut signs) = (part(all[".runner"].as_str().unwrap()), part(all[".credentials"].as_str().unwrap()));
        runner["ServerUrlV2"] = json!(format!("{at}/broker/"));
        signs["Data"]["AuthorizationUrl"] = json!(format!("{at}/token"));
        (all[".runner"], all[".credentials"]) = (json!(b64(&runner)), json!(b64(&signs)));
        b64(&all)
    }
}

impl World {
    /// A job's process, as its computer's service starts it: `image`, the name its label has.
    fn job(&self, site: &Site, name: &str, image: &str, macos: bool) -> Child {
        let dir = self.folder.join("jobs").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        site.set(|t| (t.given, t.asked) = (false, vec![]));
        let at = site.0.lock().unwrap().at.clone();
        let status: Value = serde_json::from_slice(&std::fs::read(self.folder.join("status.json")).unwrap()).unwrap();
        let bases = status["makes"][if macos { "macos" } else { "linux" }]["bases"].clone();
        let own = json!({ "word": image, "jit": site.jit(), "check": format!("{at}/may"), "xcodes": { "27": "27.3" }, "store": self.folder.join("images/h1"), "folder": self.folder, "places": 1, "most_gb": 1, "bases": bases });
        let mut job = json!({ "name": name, "cpu": 2, "memory_mb": 2048, "disk_gb": 1, "max_minutes": 5, "disk": self.folder.join("ubuntu.ext4"), "image": self.mac(), "script": "#!/bin/bash\necho its script\n", "plane": "http://127.0.0.1:9", "cache": self.folder.join("cache"), "cache_gb": 1, "registry": self.folder.join("registry"), "own": own });
        if macos { job["os"] = json!("macos") }
        std::fs::write(dir.join("job.json"), job.to_string()).unwrap();
        self.command(&["job", &format!("--dir={}", dir.display())]).spawn().unwrap()
    }
    /// What became of its image, as its folder says it.
    fn state(&self, name: &str) -> Value { serde_json::from_slice(&std::fs::read(self.folder.join("jobs").join(name).join("image.json")).unwrap_or_default()).unwrap_or_default() }
    /// What its lines wrote at the end of an image's disk, else empty.
    fn end(&self, image: &Path) -> String {
        let mut f = std::fs::File::open(image).unwrap();
        std::io::Seek::seek(&mut f, std::io::SeekFrom::End(-200)).unwrap();
        let mut end = String::new();
        f.read_to_string(&mut end).unwrap();
        end.trim_start_matches('\0').to_string()
    }
    fn ends(&self, how: &str) { std::fs::write(self.at("ends"), how).unwrap() }
    fn task(&self) -> Value { serde_json::from_slice(&std::fs::read(self.at("task")).unwrap()).unwrap() }
}

#[test]
fn a_job_has_its_image_made_on_its_computer_and_the_next_one_finds_it() {
    let w = World::new("job", &api());
    let site = Site::new(&w);
    w.ends("100");
    let (ok, first) = said(w.job(&site, "one", "api", false));
    assert!(ok && first.contains("Job test of acme/app is taken; its image is api.") && first.contains("api is there.") && first.contains("The job's VM ended."), "{first}");
    assert_eq!((w.state("one")["state"].as_str(), w.state("one")["progress"]["of"].as_u64()), (Some("running"), Some(2)), "{}", w.state("one"));
    // Its VM has the image between the computer's disk and its own, and its script knows where to ask.
    let given: Value = serde_json::from_slice(&std::fs::read(w.folder.join("jobs/one/given.json")).unwrap()).unwrap();
    let kept = std::fs::read_dir(w.folder.join("images/h1")).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "img")).unwrap().path();
    assert_eq!(given["disks"], json!([w.folder.join("ubuntu.ext4"), w.folder.join("jobs/one/own.raw"), kept]));
    assert!(given["given"].as_str().unwrap().contains("export SUPERCI_JOB=http://169.254.169.254:84/") && !w.folder.join("jobs/one/own.raw").exists());
    assert_eq!(w.end(&kept), "1 of \"api\"\ntool.sh: 200 echo tool\n2 of \"api\"\n");
    assert!(w.task().to_string().contains("job-token"), "GitHub's worker is given the job whole");
    // (Its worker ended the job itself: nothing more is told of it.)
    assert_eq!(site.told("completejob"), "");
    let (ok, second) = said(w.job(&site, "two", "api", false));
    assert!(ok && second.contains("api is there.") && w.state("two")["progress"]["line"] == 0, "{second} {}", w.state("two"));

    // A machine that went off before its job was done, and one whose worker never began: GitHub is told why.
    w.ends("");
    let (_, off) = said(w.job(&site, "three", "api", false));
    assert!(off.contains("The job's VM ended.") && site.told("completejob").contains("The job's machine went off before the job was done (ended)"), "{off} {}", site.told("completejob"));
    w.ends("why");
    let (_, why) = said(w.job(&site, "four", "api", false));
    assert!(why.contains("What the job's machine said last:\nno program\nthe worker is not there") && site.told("completejob").contains("(ended): the worker is not there"), "{why} {}", site.told("completejob"));

    // Cancelled while it runs: its VM hears it.
    w.ends("waits");
    let child = w.job(&site, "five", "api", false);
    waits("it did not run", || w.state("five")["state"] == "running" && w.at("task").exists());
    site.set(|t| t.cancelled = true);
    said(child);
    let word: Value = serde_json::from_slice(&std::fs::read(w.at("word")).unwrap()).unwrap();
    assert!(word["cancelled"].as_u64().is_some_and(|s| s <= 30), "{word}");
    site.set(|t| t.cancelled = false);

    // One the control plane does not let run, and one with nothing for it any more.
    site.set(|t| t.may = "the repository is not in this CI".into());
    let (_, may) = said(w.job(&site, "six", "api", false));
    assert!(w.state("six")["state"] == "stopped" && site.told("completejob").contains("the repository is not in this CI"), "{may} {}", site.told("completejob"));
    site.set(|t| t.may = "ok".into());
}

#[test]
fn a_job_whose_image_cannot_be_made_ends_with_the_line_and_what_a_fork_makes_is_its_own() {
    let w = World::new("job-broken", &[(".github/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nRUN one\nRUN breaks\n")]);
    let site = Site::new(&w);
    let (_, broke) = said(w.job(&site, "one", "api", false));
    let state = w.state("one");
    assert!(state["state"] == "stopped" && state["progress"]["line"] == 2 && state["log"].as_str().is_some_and(|l| l.ends_with("log.txt")), "{state}");
    let told = site.told("completejob");
    assert!(told.contains(".github/images/api/Dockerfile") && told.contains("it ended with 1") && broke.contains("it ended with 1"), "{told} {broke}");
    // On a system this computer has not: the label is what can ask for it.
    w.put(".github/images/old/Dockerfile", "FROM superci/ubuntu-24.04\nRUN one\n");
    let sha = w.commit();
    site.set(|t| t.sha = sha);
    let (_, old) = said(w.job(&site, "two", "old", false));
    assert!(site.told("completejob").contains("ubuntu-24.04") && w.state("two")["state"] == "stopped", "{old} {}", site.told("completejob"));

    // Cancelled while its image is made: that goes on, for the next one.
    let at = w.at("line");
    w.put(".github/images/api/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN one\nRUN waits {}\n", at.display()));
    let sha = w.commit();
    site.set(|t| t.sha = sha);
    let child = w.job(&site, "three", "api", false);
    waits("its line did not run", || at.exists() && w.state("three")["progress"]["line"] == 2);
    site.set(|t| t.cancelled = true);
    let (_, cancelled) = said(child);
    assert!(cancelled.contains("cancelled"), "{cancelled}");
    site.set(|t| t.cancelled = false);
    std::fs::remove_file(&at).unwrap();
    let made = || std::fs::read_dir(w.folder.join("images/h1")).unwrap().flatten().any(|e| e.path().extension().is_some_and(|x| x == "json"));
    waits("the image was not made on", made);

    // A fork's pull request: it begins from what the others made, and what it makes is found by its own jobs alone.
    w.ends("100");
    w.put(".github/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nRUN one\nRUN of a fork\n");
    let sha = w.commit();
    site.set(|t| { t.sha = sha; t.event = json!({ "repository": { "private": false, "full_name": "acme/app" }, "pull_request": { "number": 9, "head": { "repo": { "full_name": "someone/app", "fork": true } } } }) });
    let (_, fork) = said(w.job(&site, "four", "api", false));
    let kept = |at: &str| std::fs::read_dir(w.folder.join(at)).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "img")).count();
    let forks: Vec<_> = std::fs::read_dir(w.folder.join("images/h1/forks")).into_iter().flatten().flatten().map(|e| format!("images/h1/forks/{}", e.file_name().to_string_lossy())).collect();
    assert!(fork.contains("api is there.") && kept("images/h1") == 1 && forks.len() == 1 && kept(&forks[0]) == 1, "{fork} {forks:?}");
}

#[test]
fn a_macs_job_waits_for_the_xcode_its_image_is_made_with_or_says_which_is_missing() {
    let w = World::new("job-mac", &[(".github/images/ios/Dockerfile", "FROM superci/xcode-27\nRUN brew install xcbeautify\n")]);
    let site = Site::new(&w);
    let (_, lacks) = said(w.job(&site, "one", "ios", true));
    let told = site.told("completejob");
    assert!(w.state("one")["xcode"] == "27" && told.contains("This Mac has no Xcode 27. Get it: https://superci.dev/xcode/27") && lacks.contains("no Xcode 27"), "{told} {lacks}");
    w.xcode("27.3");
    if !cfg!(target_os = "macos") { return }
    w.ends("100");
    let (ok, ran) = said(w.job(&site, "two", "ios", true));
    assert!(ok && ran.contains("ios is there.") && ran.contains("The job's VM ended."), "{ran}");
    let given: Value = serde_json::from_slice(&std::fs::read(w.folder.join("jobs/two/given.json")).unwrap()).unwrap();
    assert!(given["disks"][0].as_str().unwrap().contains("/images/h1/") && given["given"].as_str().unwrap().contains("export SUPERCI_JOB=http://169.254.169.254:84/"), "{given}");
}
