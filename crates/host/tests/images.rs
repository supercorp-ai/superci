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
    // (How each came up, for a test to see.)
    if let Ok(config) = serde_json::from_str::<Value>(script) { let _ = std::fs::OpenOptions::new().create(true).append(true).open(format!("{}.boots", std::env::var("SUPERCI_TEST_TOP").unwrap())).unwrap().write_all(format!("{}\n", config["boot"]).as_bytes()); }
    let _ = std::fs::copy(dir.join("order.json"), format!("{}.order", std::env::var("SUPERCI_TEST_TOP").unwrap()));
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
        // (Whether it is to sign its user in, a Mac's first thing.)
        std::fs::OpenOptions::new().create(true).append(true).open(format!("{}.signs", std::env::var("SUPERCI_TEST_TOP").unwrap())).unwrap().write_all(format!("{}\n", given["given"].to_string().contains("autoLoginUser")).as_bytes()).unwrap();
        std::fs::write(format!("{}.rosetta", std::env::var("SUPERCI_TEST_TOP").unwrap()), given["rosetta"].to_string()).unwrap();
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
                    Does::Run(s) if s.contains("breaks") || std::fs::read_to_string(format!("{}.breaks", std::env::var("SUPERCI_TEST_TOP").unwrap())).is_ok_and(|b| s.contains(&b)) => { say(json!({ "output": "no such thing\n" })); return say(json!({ "broken": { "folder": n, "broken": { "at": line.at, "why": "it ended with 1" } } })) }
                    Does::Run(s) if s.contains("goes off") => return,
                    Does::Run(s) if s.contains("talks much") => { let much = "much ".repeat(200_000); for _ in 0..22 { say(json!({ "output": much })) } }
                    Does::Run(s) if s.contains("waits") => { let at = PathBuf::from(s.split_whitespace().last().unwrap()); std::fs::write(&at, "").unwrap(); while at.exists() { std::thread::sleep(Duration::from_millis(20)) } }
                    Does::Copy { what, .. } => for w in what {
                        did += &match w {
                            What::Xcode(v) => { let (status, tar) = asked("GET", &format!("{home}/xcode/{v}"), b""); if status != 200 { return say(json!({ "broken": { "folder": n, "broken": { "at": line.at, "why": String::from_utf8_lossy(&tar) } } })) } let has = String::from_utf8_lossy(&tar).contains("Contents/version.plist"); format!("Xcode {v}: {status} {has}\n") }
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
        std::fs::write(format!("{}.own", std::env::var("SUPERCI_TEST_TOP").unwrap()), given["disks"][1].as_str().and_then(|d| std::fs::metadata(d).ok()).map_or(0, |m| m.len()).to_string()).unwrap();
        std::fs::write(format!("{}.rosetta", std::env::var("SUPERCI_TEST_TOP").unwrap()), given["rosetta"].to_string()).unwrap();
        // A shell that says what it is, and each word typed, until its terminal's end.
        let mut c = std::net::TcpStream::connect(given["forward"]["84"].as_str().unwrap()).unwrap();
        // (Hung up on, by a terminal that went off: it ends, as a shell does.)
        let ended = (|| -> std::io::Result<()> {
            write!(c, "POST /{word}/shell HTTP/1.1\r\ncontent-length: 0\r\n\r\nin {} at {} as {}\r\n", given["disks"], shell["size"], shell["term"].as_str().unwrap())?;
            loop {
                let mut head = [0; 3];
                if c.read_exact(&mut head).is_err() { let _ = c.write_all(b"no more is typed\r\n"); break }
                if head[0] == 1 {
                    let mut rows = [0; 2];
                    c.read_exact(&mut rows)?;
                    write!(c, "now {} by {}\r\n", u16::from_be_bytes([head[1], head[2]]), u16::from_be_bytes(rows))?;
                    continue
                }
                let mut typed = vec![0; u16::from_be_bytes([head[1], head[2]]) as usize];
                c.read_exact(&mut typed)?;
                c.write_all(&[b"typed ", &typed[..], b"\r\n"].concat())?;
                if typed == [4] { break }
            }
            Ok(())
        })();
        use std::io::ErrorKind::{BrokenPipe, ConnectionReset, UnexpectedEof};
        assert!(ended.as_ref().err().is_none_or(|e| [BrokenPipe, ConnectionReset, UnexpectedEof].contains(&e.kind())), "{ended:?}");
    } else {
        // A job: its worker says it runs, and ends as the test wants it to.
        let top = std::env::var("SUPERCI_TEST_TOP").unwrap();
        std::fs::write(format!("{top}.task"), work["do"].to_string()).unwrap();
        // (What only the making of an image is given.)
        assert_ne!(asked("GET", &format!("{home}/xcode/27.3"), b"").0, 200);
        // (GitLab's own runner does the steps of a GitLab job: asked of the computer.)
        if work["do"].get("gitlab").is_some() {
            let (status, runner) = asked("GET", &format!("{home}/gitlab-runner"), b"");
            std::fs::write(format!("{top}.runner"), format!("{status} {}", String::from_utf8_lossy(&runner))).unwrap();
        }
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
            "linux": { "bases": { "ubuntu-26.04": w.folder.join("ubuntu.ext4") }, "cpu": 3, "memory_mb": 3000 },
            "macos": { "bases": { "macos-27": mac, "macos-26": w.folder.join("macos/macos-26/25G83-2") }, "cpu": 2, "memory_mb": 4096, "places": 1 },
        } }).to_string()).unwrap();
        w
    }
    fn mac(&self) -> PathBuf { self.folder.join("macos/macos-27/26C62-2") }
    /// Where GitHub's small image is, for this computer's own jobs: said by its service too, as it says where it would be.
    fn slim(&self) -> PathBuf {
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let at = self.folder.join("ubuntu-slim").join(format!("{}-1-{arch}", superci_core::ours::SLIM_BUILD.replace('.', "-")));
        let mut status: Value = serde_json::from_slice(&std::fs::read(self.folder.join("status.json")).unwrap()).unwrap();
        status["makes"]["linux"]["bases"]["ubuntu-slim"] = json!(at);
        std::fs::write(self.folder.join("status.json"), status.to_string()).unwrap();
        std::fs::write(self.at("slim"), "the small one").unwrap();
        // (Making it takes 10 GB: there is room, whatever the computer this runs on has.)
        std::fs::write(self.at("room"), "400").unwrap();
        at
    }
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
        if let Ok(at) = std::fs::read_to_string(self.at("site")) { c.env("SUPERCI_STAND_IN", at).env("SUPERCI_STAND_IN_SUM", std::fs::read_to_string(self.at("sum")).unwrap_or_else(|_| superci_core::crypto::sha256_hex(b"GitLab's runner"))); }
        if self.at("room").exists() { c.env("SUPERCI_HOST_FREE", self.at("room")); }
        // (SuperCI's folder its own too: serving says there which folder this computer serves from.)
        c.args(args).current_dir(&self.repo).env("SUPERCI_HOME", self.top.join("home")).env("SUPERCI_HOST_BOOT", self.top.join("vm")).env("SUPERCI_HOST_SLIM", self.at("slim")).env("SUPERCI_HOST_WORTH_MS", "0").env("SUPERCI_HOST_APPLICATIONS", self.top.join("Applications")).env("SUPERCI_HOST_OS", "macos")
            .env("TERM", "vt100").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        c
    }
    fn images(&self, args: &[&str]) -> Command { self.command(&[&["images"], args, &[&format!("--folder={}", self.folder.display())]].concat()) }
    fn says(&self, args: &[&str]) -> (bool, String) { said(self.images(args).spawn().unwrap()) }
    fn list(&self) -> Vec<Value> { serde_json::from_str(&self.says(&["list"]).1).unwrap() }
    /// An Xcode this computer took its own copy of before.
    fn xcode(&self, version: &str) { self.app(&self.folder.join(format!("xcodes/Xcode_{version}.app")), version) }
    /// macOS's own `xip`, `codesign` and `cp`, stood in for.
    fn tools(&self) -> PathBuf {
        let tools = self.top.join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        // (Apple's file here: the name of the app that is in it. One not signed says so in its name.)
        for (name, does) in [("xip", "[ -s \"$2\" ] || { echo 'xip: error: not an archive' >&2; exit 1; }; /bin/cp -R \"$(cat \"$2\")\" ."), ("codesign", "case \"$3\" in *unsigned*) echo 'code object is not signed at all' >&2; exit 1;; esac"), ("cp", "[ -e \"$0.full\" ] && { echo 'no space left' >&2; exit 1; }; shift; exec /bin/cp \"$@\"")] {
            std::fs::write(tools.join(name), format!("#!/bin/sh\n{does}\n")).unwrap();
            std::fs::set_permissions(tools.join(name), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        }
        tools
    }
    /// An Xcode's few files that say what it is.
    fn app(&self, at: &Path, version: &str) {
        let app = at.join("Contents");
        std::fs::create_dir_all(app.join("Developer/usr/bin")).unwrap();
        std::fs::write(app.join("version.plist"), format!("<plist><dict><key>CFBundleShortVersionString</key>\n<string>{version}</string></dict></plist>")).unwrap();
        std::fs::write(app.join("Developer/usr/bin/xcodebuild"), "").unwrap();
    }
}

/// A file by its name, in a folder or below it.
fn find(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|e| if e.file_name() == name { Some(e.path()) } else { find(&e.path(), name) })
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

fn waits(what: &str, mut ok: impl FnMut() -> bool) { let until = Instant::now() + Duration::from_secs(30); while !ok() { assert!(Instant::now() < until, "{what}"); std::thread::sleep(Duration::from_millis(20)) } }

const API: &str = "FROM superci/ubuntu-26.04\nCOPY tool.sh /opt/tool.sh\nRUN make tools\n";
fn api() -> [(&'static str, &'static str); 2] { [(".github/images/api/Dockerfile", API), (".github/images/api/tool.sh", "echo tool")] }

#[test]
fn a_folder_is_made_an_image_by_hand_kept_and_mended_from_the_line_that_broke() {
    let w = World::new("by-hand", &api());
    let (ok, first) = w.says(&["build", "api"]);
    assert!(ok && first.contains("api 1/2  COPY tool.sh /opt/tool.sh\n") && first.contains("tool.sh: 200 echo tool\n") && first.contains("api is there (made in "), "{first}");
    // (With what the service says an image has here.)
    let order: Value = serde_json::from_slice(&std::fs::read(w.at("order")).unwrap()).unwrap();
    assert_eq!((order["cpu"].as_u64(), order["memory_mb"].as_u64()), (Some(3), Some(3000)));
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
    assert!(ok && looked.contains("api as line 4 left it when it failed") && looked.contains("own.raw") && looked.contains(" as vt100\r\ntyped ls\r\nno more is typed\r\n"), "{looked}");
    // (With a disk of its own to write to.)
    assert!(std::fs::read_to_string(w.at("own")).unwrap().parse::<u64>().unwrap() >= 1 << 30);
    // Mended: only its new line is done.
    w.put(".github/images/api/Dockerfile", &format!("{API}RUN make more\n"));
    let (ok, mended) = w.says(&["build", "api"]);
    assert!(ok && mended.contains("api 3/3  RUN make more\n") && !mended.contains("api 2/3") && w.list().len() == 2, "{mended}");
    // (What shells left whose computer went off goes with the next; one that is open stays.)
    let left = |name: &str| { let at = w.folder.join(name); std::fs::create_dir_all(&at).unwrap(); let f = std::fs::File::create(at.join("lock")).unwrap(); (at, f) };
    let ((gone, _), (open, its)) = (left("shell-1"), left("shell-2"));
    its.lock().unwrap();
    let (ok, looked) = w.says(&["shell", "api"]);
    assert!(!gone.exists() && open.exists(), "{looked}");
    assert!(ok && looked.contains("nothing in it changed") && looked.contains("What you do here is thrown away; exit ends it.") && looked.contains("no more is typed"), "{looked}");

    // A line the machine went off at (of an image on another: in its own file), and a machine that said nothing at all.
    w.put(".github/images/api/Dockerfile", API);
    w.put(".github/images/top/Dockerfile", "FROM api\n# on it\n\nRUN goes off\n");
    let (ok, off) = w.says(&["build", "top"]);
    assert!(!ok && off.contains("line 4: the machine went off at this line (RUN goes off). A line cannot restart it"), "{off}");
    std::fs::remove_dir_all(w.repo.join(".github/images/top")).unwrap();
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
    // Its terminal closed while a line runs: nothing goes on unseen.
    w.put(".github/images/api/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN one\nRUN again waits {}\n", at.display()));
    let child = w.images(&["build", "api"]).spawn().unwrap();
    waits("its line did not run", || at.exists());
    unsafe { libc::kill(child.id() as i32, libc::SIGHUP); }
    assert!(!said(child).0);
    let left = w.images(&["build", "api"]).spawn().unwrap();
    std::fs::remove_file(&at).unwrap();
    waits("the closed one's machine went on", || at.exists());
    std::fs::remove_file(&at).unwrap();
    assert!(said(left).0);

    // Taken away, by its name or the beginning of its id.
    let (ok, no) = w.says(&["delete", "ios"]);
    assert!(!ok && no.contains("No image ios here."), "{no}");
    let id = w.list()[0]["id"].as_str().unwrap().to_string();
    // (Neither five letters of it, nor while a job runs on it.)
    assert!(w.says(&["delete", &id[..5]]).1.contains(&format!("No image {} here.", &id[..5])));
    let file = std::fs::File::open(find(&w.folder.join("images"), &format!("{id}.json")).unwrap()).unwrap();
    file.lock_shared().unwrap();
    let (ok, used) = w.says(&["delete", &id]);
    assert!(!ok && used.contains("api is in use by a job."), "{used}");
    drop(file);
    // A step's own command does nothing outside a job.
    let mut step = w.images(&["here", "api"]);
    let (ok, no) = said(step.env_remove("GITHUB_ACTIONS").spawn().unwrap());
    assert!(!ok && no.contains("only as a step of a job, on its runner") && no.contains("images build NAME"), "{no}");
    let (ok, one) = w.says(&["delete", &id[..8]]);
    assert!(ok && one.contains("api is deleted. A job that asks for it makes it again.") && w.list().len() == 3, "{one}");
    assert!(w.says(&["delete", "api"]).0 && w.list().is_empty());
    // Made again, it is made from its first line: what was kept after its lines went with it.
    w.put(".github/images/api/Dockerfile", API);
    let (ok, anew) = w.says(&["build", "api"]);
    assert!(ok && anew.contains("api 1/2") && anew.contains("api 2/2"), "{anew}");
}

#[test]
fn a_shell_in_an_image_has_the_persons_terminal_and_leaves_it_as_it_was() {
    use std::os::fd::{AsRawFd, FromRawFd};
    let w = World::new("terminal", &api());
    assert!(w.says(&["build", "api"]).0);
    let size = |fd: i32, columns: u16, rows: u16| { let s = libc::winsize { ws_row: rows, ws_col: columns, ws_xpixel: 0, ws_ypixel: 0 }; assert_eq!(unsafe { libc::ioctl(fd, libc::TIOCSWINSZ as _, &s) }, 0) };
    let (mut ours, mut its) = (0, 0);
    // SAFETY: two numbers of this test's own, and terminals just opened, nobody else's.
    assert_eq!(unsafe { libc::openpty(&mut ours, &mut its, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) }, 0);
    let (mut person, terminal) = unsafe { (std::fs::File::from_raw_fd(ours), std::fs::File::from_raw_fd(its)) };
    size(its, 90, 30);
    // How a terminal is set: whether it waits for whole lines, and whether it shows what is typed.
    let set = || { let mut t: libc::termios = unsafe { std::mem::zeroed() }; assert_eq!(unsafe { libc::tcgetattr(terminal.as_raw_fd(), &mut t) }, 0); (t.c_iflag, t.c_oflag, t.c_cflag, t.c_lflag & (libc::ICANON | libc::ECHO | libc::ISIG)) };
    let before = set();
    assert_eq!(before.3, libc::ICANON | libc::ECHO | libc::ISIG);
    let end = || Stdio::from(terminal.try_clone().unwrap());
    let mut shell = w.images(&["shell", "api"]).stdin(end()).stdout(end()).spawn().unwrap();
    let shown = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let (mut screen, shows) = (person.try_clone().unwrap(), shown.clone());
    std::thread::spawn(move || { let mut b = [0; 4096]; while let Ok(n) = screen.read(&mut b) { if n == 0 { break } shows.lock().unwrap().push_str(&String::from_utf8_lossy(&b[..n])) } });
    let sees = |what: &str| waits(&format!("not shown: {what}"), || shown.lock().unwrap().contains(what));

    sees(" at [90,30] as vt100\r\n");
    // Each key goes there as it is pressed, Ctrl-C too, with nothing shown by the terminal itself.
    assert_eq!(set().3, 0);
    person.write_all(b"l").unwrap();
    sees("typed l\r\n");
    person.write_all(&[3]).unwrap();
    sees("typed \u{3}\r\n");
    // The window made larger, twice.
    for (columns, rows) in [(120, 44), (121, 44)] { size(its, columns, rows); sees(&format!("now {columns} by {rows}\r\n")) }
    // (One that has no size for a moment, as while it is taken elsewhere: nothing is said of that.)
    size(its, 0, 0);
    std::thread::sleep(Duration::from_secs(1));
    size(its, 122, 44);
    sees("now 122 by 44\r\n");
    // (Each size once, not again and again while it stays.)
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(shown.lock().unwrap().matches("now 122 by 44").count(), 1);
    assert!(!shown.lock().unwrap().contains("now 0 by"));
    person.write_all(&[4]).unwrap();
    let mut ended = None;
    waits("the shell did not end", || { ended = shell.try_wait().unwrap(); ended.is_some() });
    assert!(ended.unwrap().success());
    assert_eq!(set(), before);
}

#[test]
fn what_no_image_can_be_made_of_is_said_before_anything_is_made() {
    let w = World::new("not-made", &api());
    let no = |args: &[&str]| { let (ok, said) = w.says(args); assert!(!ok, "{said}"); said };
    assert!(no(&["build", "ios"]).contains("There is no .github/images/ios/Dockerfile"));
    for bad in [&["build"][..], &["list", "api"], &["delete"], &[]] { assert!(no(bad).contains("images build NAME | shell NAME | list | delete ID"), "{bad:?}") }
    assert!(no(&["shell", "ios"]).contains("There is no .github/images/ios/Dockerfile"));
    // On another system than this computer's jobs run on, and one of a day.
    w.put(".github/images/old/Dockerfile", "FROM superci/ubuntu-24.04\nRUN one\n");
    assert!(no(&["build", "old"]).contains("ubuntu-24.04"));
    w.put(".github/images/dated/Dockerfile", "FROM superci/ubuntu-26.04:20261213\nRUN one\n");
    let dated = no(&["build", "dated"]);
    assert!(dated.contains("This computer has the newest ubuntu-26.04 only, not the one of 20261213") && no(&["shell", "dated"]).contains("not the one of 20261213"), "{dated}");
    w.put(".github/images/win/Dockerfile", "FROM superci/windows-2025\nRUN one\n");
    for what in ["build", "shell"] { assert!(no(&[what, "win"]).contains("Windows images are made where their jobs run")) }
    // A file that is none, and one that wants what only a Mac has.
    w.put(".github/images/odd/Dockerfile", "FROM superci/ubuntu-26.04\nEXPOSE 80\n");
    assert!(no(&["build", "odd"]).contains(".github/images/odd/Dockerfile, line 2: "));
    w.put(".github/images/app/Dockerfile", "FROM superci/ubuntu-26.04\nCOPY --from=mac Xcode_27.3.app /opt/Xcode_27.3.app\n");
    let app = no(&["build", "app"]);
    assert!(app.contains("Xcode 27.3 is copied from a Mac, and this computer is none"), "{app}");
    // One of SuperCI's own names, and SuperCI's own as it is.
    w.put(".github/images/ubuntu-26.04/Dockerfile", API);
    let own = no(&["build", "./.github/images/ubuntu-26.04"]);
    assert!(own.contains("An image's name is 2 to 32 lowercase letters"), "{own}");
    assert!(no(&["build", "ubuntu-26.04"]).contains("ubuntu-26.04 is no image of one's own"));
    // In a folder that is there no more.
    let gone = w.top.join("gone");
    let mut c = Command::new("/bin/sh");
    c.args(["-c", "mkdir \"$1\" && cd \"$1\" && rmdir \"$1\" && exec \"$2\" images build api --folder=\"$3\"", "sh"]).args([&gone, Path::new(env!("CARGO_BIN_EXE_superci-host")), &w.folder]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let (ok, nowhere) = said(c.spawn().unwrap());
    assert!(!ok && nowhere.contains("this folder is gone"), "{nowhere}");
    // (Outside a job, though this test runs in one.)
    let (_, here) = said(w.images(&["here", "api"]).env_clear().spawn().unwrap());
    assert!(here.contains("images here NAME: only as a step of a job"), "{here}");
    // (As a step of one: read, and refused by its name.)
    let step = [("GITHUB_ACTIONS", "true"), ("GITHUB_SERVER_URL", "http://127.0.0.1:9"), ("GITHUB_REPOSITORY", "acme/app"), ("GITHUB_SHA", "0f1e"), ("RUNNER_TEMP", "/tmp"), ("GITHUB_ENV", "/dev/null")];
    let (ok, step) = said(w.images(&["here", "a b"]).envs(step).spawn().unwrap());
    assert!(!ok && step.contains("“a b” is not an image's name"), "{step}");
    let (_, list) = said(Command::new(env!("CARGO_BIN_EXE_superci-host")).args(["images", "list"]).env_remove("HOME").env_remove("SUPERCI_HOME").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap());
    assert!(list.contains("--folder"), "{list}");
    assert!(w.list().is_empty());
    // In several CIs, whose is said; and one it is not in.
    let of = |n: u32| json!({ "plane": format!("https://ci{n}.example.com"), "host": format!("h{n}"), "key": "k", "runner": "computers" });
    std::fs::write(w.folder.join("host.json"), json!({ "joins": [of(1), of(2)] }).to_string()).unwrap();
    for what in [&["build", "api"][..], &["shell", "api"], &["list"], &["delete", "api"]] { assert!(no(what).contains("Say which: --plane=https://ci1.example.com or --plane=https://ci2.example.com"), "{what:?}") }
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
    // A line of SuperCI's own that breaks: a shell shows that one, though it was asked for the folder's on it.
    std::fs::write(w.at("breaks"), "-downloadPlatform iOS").unwrap();
    let (ok, broke) = w.says(&["build", "ios"]);
    assert!(!ok && broke.contains("The image superci/xcode-27: "), "{broke}");
    let (ok, looked) = w.says(&["shell", "ios"]);
    assert!(ok && looked.contains("superci/xcode-27 as line ") && looked.contains(" left it when it failed") && looked.contains(".make/own"), "{looked}");
    std::fs::remove_file(w.at("breaks")).unwrap();
    // SuperCI's own is made first, once for all who build on it, on from that line; then the folder's.
    let (ok, made) = w.says(&["build", "ios"]);
    assert!(ok && broke.contains("Xcode 27.3: 200 true\n") && !made.contains("Xcode 27.3: ") && made.contains("ios 1/1  RUN brew install xcbeautify\n") && made.contains("ios is there (made in "), "{made}");
    let all = w.list();
    assert!(all.len() == 3 && all.iter().any(|i| i["name"] == "ios") && all.iter().any(|i| i["xcodes"] == json!(["27.3"])), "{all:?}");
    // (Its user is signed in once: what goes on from there has that done.)
    let signs = std::fs::read_to_string(w.at("signs")).unwrap();
    assert!(signs.starts_with("true\n") && signs.ends_with("false\n"), "{signs}");
    let own = std::fs::read_dir(w.folder.join("images/superci")).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "img")).unwrap().path();
    assert!(std::fs::read_to_string(own.join("disk.img")).unwrap().starts_with("macOS\n1 of ") && std::fs::read_to_string(w.mac().join("disk.img")).unwrap() == "macOS\n");
    let (ok, ready) = w.says(&["build", "xcode-27.3"]);
    assert!(ok && ready.contains("xcode-27.3 is there (made before"), "{ready}");
    let (ok, looked) = w.says(&["shell", "ios"]);
    assert!(ok && looked.contains(".img") && looked.contains(" as vt100\r\n"), "{looked}");
    // A line of the folder's broke once: made again, though SuperCI's own is to be made first again.
    w.put(".github/images/ios/Dockerfile", "FROM superci/xcode-27\nRUN brew install another\n");
    std::fs::write(w.at("breaks"), "install another").unwrap();
    let (ok, broke) = w.says(&["build", "ios"]);
    assert!(!ok && broke.contains("it ended with 1"), "{broke}");
    std::fs::remove_file(w.at("breaks")).unwrap();
    std::fs::remove_dir_all(w.folder.join("images/superci")).unwrap();
    let (ok, made) = w.says(&["build", "ios"]);
    assert!(ok && made.contains("ios is there (made in "), "{made}");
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
struct There { at: String, repo: PathBuf, sha: String, may: String, given: bool, cancelled: bool, asked: Vec<(String, Value)>, event: Value, gitlab: Value, log: String, next: Option<Value>, again: Vec<(u16, Value)> }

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
            // (GitLab, whose job is one of its own: given once too.)
            "/api/v4/jobs/request" if t.given || t.gitlab.is_null() => (204, vec![]),
            "/api/v4/jobs/request" => { t.given = true; (201, t.gitlab.to_string().into_bytes()) }
            "/api/v4/jobs/5/trace" => { t.log.push_str(&String::from_utf8_lossy(body)); (202, vec![]) }
            p if p.contains("/binaries/gitlab-runner-") => (200, b"GitLab's runner".to_vec()),
            // (The control plane, as a computer asks it: its next word, given once.)
            "/hosts/xcodes/again" => { let (status, v) = t.again.pop().unwrap(); (status, v.to_string().into_bytes()) }
            "/hosts/hello" => ok(t.next.take().unwrap_or_else(|| json!({}))),
            _ => ok(json!({ "ok": true })),
        }
    }

    /// A job of GitLab's instead, of the same commit: its runner's registration.
    fn gitlab(&self) -> String {
        let (at, sha) = { let t = self.0.lock().unwrap(); (t.at.clone(), t.sha.clone()) };
        let own = json!({ "CI_PROJECT_PATH": "acme/app", "CI_PROJECT_VISIBILITY": "private", "CI_SERVER_URL": at, "CI_JOB_TOKEN": "job-token", "CI_PIPELINE_ID": "9" });
        let variables: Vec<Value> = own.as_object().unwrap().iter().map(|(k, v)| json!({ "key": k, "value": v })).collect();
        self.set(|t| t.gitlab = json!({ "id": 5, "token": "job-key", "job_info": { "name": "test" }, "git_info": { "sha": sha, "ref_type": "branch" }, "variables": variables, "steps": [{ "name": "script", "script": ["true"] }] }));
        superci_core::gitlab_job::ticket(&at, "glrt-1")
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
    fn job(&self, site: &Site, name: &str, image: &str, macos: bool) -> Child { self.job_with(site, name, image, macos, &|_| {}) }
    /// The same, what it is given changed by `but`.
    fn job_with(&self, site: &Site, name: &str, image: &str, macos: bool, but: &dyn Fn(&mut Value)) -> Child { self.job_command(site, name, image, macos, but).spawn().unwrap() }
    fn job_command(&self, site: &Site, name: &str, image: &str, macos: bool, but: &dyn Fn(&mut Value)) -> Command {
        let dir = self.folder.join("jobs").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        site.set(|t| (t.given, t.asked) = (false, vec![]));
        let at = site.0.lock().unwrap().at.clone();
        let status: Value = serde_json::from_slice(&std::fs::read(self.folder.join("status.json")).unwrap()).unwrap();
        let bases = status["makes"][if macos { "macos" } else { "linux" }]["bases"].clone();
        let own = json!({ "word": image, "jit": site.jit(), "check": format!("{at}/may"), "xcodes": { "27": "27.3" }, "store": self.folder.join("images/h1"), "folder": self.folder, "places": 1, "most_gb": 1, "bases": bases });
        let mut job = json!({ "name": name, "cpu": 2, "memory_mb": 2048, "disk_gb": 1, "max_minutes": 5, "disk": self.folder.join("ubuntu.ext4"), "image": self.mac(), "script": "#!/bin/bash\necho its script\n", "plane": "http://127.0.0.1:9", "cache": self.folder.join("cache"), "cache_gb": 1, "registry": self.folder.join("registry"), "own": own });
        if macos { job["os"] = json!("macos") }
        but(&mut job);
        std::fs::write(dir.join("job.json"), job.to_string()).unwrap();
        self.command(&["job", &format!("--dir={}", dir.display())])
    }
    /// The computer's service, in the CI whose control plane is there, its lines written to a file.
    fn serve(&self, site: &Site, mac: bool) -> Child { self.serve_as(site, if mac { Some(1) } else { cfg!(target_os = "macos").then_some(0) }) }
    /// (`macos_jobs`: a Mac's, on whatever system this is.)
    fn serve_as(&self, site: &Site, macos_jobs: Option<u32>) -> Child {
        let at = site.0.lock().unwrap().at.clone();
        std::fs::write(self.folder.join("host.json"), json!({ "joins": [{ "plane": at, "host": "h1", "runner": "computers", "key": "superci_host_x" }] }).to_string()).unwrap();
        let mut c = self.command(&["serve", &format!("--folder={}", self.folder.display()), "--jobs=2", "--cpus=1", "--memory-gb=1", "--disk-gb=1", "--total-disk-gb=300"]);
        // (A computer with room for jobs of both systems, whatever this one has.)
        if !self.at("free").exists() { std::fs::write(self.at("free"), "400").unwrap() }
        c.args(macos_jobs.map(|n| format!("--macos-jobs={n}"))).env("SUPERCI_HOST_FREE", self.at("free")).env("SUPERCI_HOST_MACOS_IMAGE", self.mac()).env("SUPERCI_HOST_EVERY_MS", "50").env("SUPERCI_HOST_KIT", "/nowhere").env("SUPERCI_HOST_KVM", "/").env("SUPERCI_HOST_DISK", self.folder.join("ubuntu.ext4"));
        if macos_jobs.is_none() { c.env_remove("SUPERCI_HOST_OS"); }
        let log = std::fs::File::create(self.at("serve")).unwrap();
        c.stdout(log.try_clone().unwrap()).stderr(log).spawn().unwrap()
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
    // (GitHub is told the runner's version its control plane gave, else the one this program knows.)
    let whole = |s: &Site| s.0.lock().unwrap().asked.iter().map(|(a, b)| format!("{a} {b}\n")).collect::<String>();
    assert!(whole(&site).contains(superci_core::route::RUNNER_VERSION), "{}", whole(&site));
    let (ok, newer) = said(w.job_with(&site, "newer", "api", false, &|job| job["own"]["runner"] = json!("9.9.9")));
    assert!(ok && whole(&site).contains("9.9.9") && !whole(&site).contains(superci_core::route::RUNNER_VERSION), "{newer} {}", whole(&site));
    let (ok, second) = said(w.job(&site, "two", "api", false));
    assert!(ok && second.contains("api is there.") && w.state("two")["progress"]["line"] == 0, "{second} {}", w.state("two"));

    // A machine that went off before its job was done, and one whose worker never began: GitHub is told why.
    w.ends("");
    let (_, off) = said(w.job(&site, "three", "api", false));
    assert!(!first.contains("said last") && !off.contains("said last"), "it said nothing: {off}");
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
    // (What there was of it goes: nobody looks into a job's.)
    let left: Vec<_> = std::fs::read_dir(w.folder.join("images/h1")).unwrap().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "make")).flat_map(|e| std::fs::read_dir(e.path()).unwrap().flatten().map(|f| f.file_name().into_string().unwrap())).collect();
    assert!(!left.is_empty() && !left.iter().any(|f| f.starts_with("own")), "{left:?}");
    // One on a Mac's system: another machine's, and nothing this one lacks.
    w.put(".github/images/mac/Dockerfile", "FROM superci/macos-27-base\nRUN one\n");
    let sha = w.commit();
    site.set(|t| t.sha = sha);
    let (_, mac) = said(w.job(&site, "mac", "mac", false));
    assert!(mac.contains("macos-27") && !mac.contains("This Mac"), "{mac}");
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
    let log = std::fs::read_dir(w.folder.join(&forks[0])).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "log")).map(|e| std::fs::read_to_string(e.path()).unwrap()).unwrap();
    assert!(log.contains("2 of \"api\"") && !log.contains("1 of \"api\""), "the line the others made is not made again: {log}");
}

#[test]
fn a_macs_job_waits_for_the_xcode_its_image_is_made_with_or_says_which_is_missing() {
    let w = World::new("job-mac", &[(".github/images/ios/Dockerfile", "FROM superci/xcode-27\nRUN brew install xcbeautify\n")]);
    let site = Site::new(&w);
    let (_, lacks) = said(w.job(&site, "one", "ios", true));
    let told = site.told("completejob");
    assert!(w.state("one")["xcode"] == "27" && told.contains("This Mac has no Xcode 27. Get it: https://superci.dev/xcode/27") && lacks.contains("no Xcode 27"), "{told} {lacks}");
    // One it would be made with elsewhere is not here: with the one this Mac has.
    w.xcode("27.3");
    w.ends("100");
    let (ok, ran) = said(w.job_with(&site, "two", "ios", true, &|job| job["own"]["xcodes"] = json!({ "27": "27.9" })));
    assert!(ok && ran.contains("ios is there.") && ran.contains("The job's VM ended."), "{ran}");
    if !cfg!(target_os = "macos") { return }
    let given: Value = serde_json::from_slice(&std::fs::read(w.folder.join("jobs/two/given.json")).unwrap()).unwrap();
    assert!(given["disks"][0].as_str().unwrap().contains("/images/h1/") && given["given"].as_str().unwrap().contains("export SUPERCI_JOB=http://169.254.169.254:84/"), "{given}");
}

/// The service whole: a job its control plane gives has its image made, how far that is is told as it goes, the image
/// is said to be there; and it is taken away when its people ask for that.
#[test]
fn a_computer_tells_its_ci_how_far_its_jobs_images_are_and_which_it_has() {
    let w = World::new("told", &[(".github/images/api/Dockerfile", "FROM superci/ubuntu-26.04\nRUN one\nRUN two\n"), (".github/images/bad/Dockerfile", "FROM superci/ubuntu-26.04\nRUN one\nRUN breaks\n")]);
    let site = Site::new(&w);
    // (What a CI it left has here goes; SuperCI's own and what was made by hand stay.)
    let there = |name: &str| w.folder.join("images").join(name).join("notes");
    for name in ["gone", "superci", "here"] { std::fs::create_dir_all(there(name).parent().unwrap()).unwrap(); std::fs::write(there(name), "").unwrap() }
    // (Two made by hand, small beside the room there is: both stay.)
    let by_hand = ["one", "two"].map(|n| w.folder.join("images/here").join(format!("{n}.img")));
    for p in &by_hand {
        std::fs::write(p, "x").unwrap();
        std::fs::write(p.with_extension("json"), json!({ "name": "ios", "repo": "acme/app", "commit": "c", "made_ms": 1, "seconds": 1, "base": w.folder.join("ubuntu.ext4"), "xcodes": [], "has": {}, "lines": [] }).to_string()).unwrap();
    }
    let mut service = w.serve(&site, false);
    let hellos = || site.0.lock().unwrap().asked.iter().filter(|(a, _)| a == "/hosts/hello").map(|(_, v)| v.clone()).collect::<Vec<_>>();
    let log = || std::fs::read_to_string(w.at("serve")).unwrap_or_default();
    waits("no room said", || hellos().last().is_some_and(|h| h["room"]["jobs"] == 2));
    waits("what the CI it left had is there", || !there("gone").exists());
    assert!(there("superci").exists() && there("here").exists());
    let give = |name: &str, image: &str| {
        let jit = site.jit();
        let at = site.0.lock().unwrap().at.clone();
        let work = json!({ "os": "linux", "script": "#!/bin/bash\necho its script\n", "max_minutes": 5, "repo": "acme/app", "title": "test", "image": image, "jit": jit, "check": format!("{at}/may") });
        site.set(|t| { t.given = false; t.next = Some(json!({ "work": [{ "name": name, "cpu": 1, "ram_gb": 1, "disk_gb": 1, "work": work }] })) });
    };
    w.ends("100");
    give("superci-1", "api");
    waits("its job did not end", || log().contains("Job superci-1 ended."));
    // (Its image may have what is free, no more.)
    let order: Value = serde_json::from_slice(&std::fs::read(w.at("order")).unwrap()).unwrap();
    assert!(order["most_gb"].as_u64().is_some_and(|gb| (1..400).contains(&gb)), "{order}");
    let said = |of: &str| hellos().iter().flat_map(|h| h["said"].as_array().cloned().unwrap_or_default()).filter(|s| s["name"] == of).collect::<Vec<_>>();
    waits("its image is not said", || hellos().last().is_some_and(|h| h["images"].is_array()));
    // (Its last word comes with the ask after the job ended.)
    waits("its image is not said to be there", || said("superci-1").last().is_some_and(|s| s["over"] == true));
    let (one, last) = (said("superci-1"), said("superci-1").pop().unwrap());
    assert!(one.iter().any(|s| s["over"] == false && s["line"] == 1 && s["of"] == 2 && s["said"] == "RUN one") && last["over"] == true && last["log"].as_str().is_some_and(|l| l.contains("2 of \"api\"")), "{one:?} {}", log());
    // (What it runs and makes takes of the memory it has for jobs, till it is over.)
    let memory: Vec<u64> = hellos().iter().filter_map(|h| h["room"]["memory_mb"].as_u64()).collect();
    assert!(memory.iter().any(|m| m + 1024 <= memory[0]), "{memory:?}");
    let cpus: Vec<u64> = hellos().iter().filter_map(|h| h["room"]["cpus"].as_u64()).collect();
    assert!(cpus.iter().any(|c| c + 1 == cpus[0]), "{cpus:?}");
    // (No Mac: nothing of macOS, with however much room.)
    assert!(hellos().iter().all(|h| !h["room"]["own_images"].to_string().contains("macos")), "{:?}", hellos().last());
    // (There is room for images: none waits for some.)
    assert!(hellos().last().unwrap()["room"]["images_wait"].is_null(), "{:?}", hellos().last());
    let kept = hellos().pop().unwrap()["images"][0].clone();
    assert!(kept["name"] == "api" && kept["repo"] == "acme/app", "{kept}");
    // One that breaks: at which line, and why.
    give("superci-2", "bad");
    waits("its job did not end", || log().contains("Job superci-2 ended."));
    waits("why is not said", || said("superci-2").last().is_some_and(|s| s["over"] == true));
    let bad = said("superci-2").pop().unwrap();
    assert!(bad["line"] == 2 && bad["log"].as_str().is_some_and(|l| l.ends_with("no such thing\nit ended with 1\n")), "{bad}");
    // One whose making never began, on another system than this computer's: why, and no log.
    w.put(".github/images/old/Dockerfile", "FROM superci/ubuntu-24.04\nRUN one\n");
    let sha = w.commit();
    site.set(|t| t.sha = sha);
    give("superci-3", "old");
    waits("why is not said", || said("superci-3").last().is_some_and(|s| s["over"] == true));
    let old = said("superci-3").pop().unwrap();
    assert!(old["image"] == "old" && old["log"].as_str().is_some_and(|l| l.contains("ubuntu-24.04")), "{old}");
    // Asked to be taken away while a job runs on it, with one that is gone and what is no image's id: it goes once the
    // job is done, and is said no more.
    let held = std::fs::File::open(w.folder.join("images/h1").join(format!("{}.json", kept["id"].as_str().unwrap()))).unwrap();
    held.lock_shared().unwrap();
    let asked = hellos().len();
    std::fs::write(w.folder.join("images/superci/notes.img"), "").unwrap();
    site.set(|t| t.next = Some(json!({ "drop_images": ["", "../superci/notes", "0a1b", kept["id"]] })));
    waits("it asks no more", || hellos().len() > asked + 3);
    assert!(hellos().last().is_some_and(|h| h["images"][0]["id"] == kept["id"]) && there("superci").exists());
    drop(held);
    waits("it is there still", || hellos().last().is_some_and(|h| h["images"].is_null()));
    assert!(w.folder.join("images/superci/notes.img").exists(), "no name leads out of the CI's own folder");
    assert!(by_hand.iter().all(|p| p.exists()));
    let _ = service.kill();
    let _ = service.wait();
}

/// A computer with little room left keeps the image used last, and none before it.
/// GitHub's small image: made when a job first asks for it, and found by the next; one of a repository's folder is made
/// on it; and it goes when nothing used it for long, or for room.
#[test]
fn githubs_small_image_is_made_when_a_job_first_asks_for_it() {
    let w = World::new("small", &[(".github/images/tiny/Dockerfile", "FROM superci/ubuntu-slim\nRUN make tools\n"), api()[0], api()[1]]);
    let site = Site::new(&w);
    let at = w.slim();
    w.ends("100");
    let disks = |name: &str| serde_json::from_slice::<Value>(&std::fs::read(w.folder.join("jobs").join(name).join("given.json")).unwrap()).unwrap()["disks"].clone();
    let own = |name: &str| w.folder.join("jobs").join(name).join("own.raw");
    let (ok, first) = said(w.job(&site, "one", "ubuntu-slim", false));
    assert!(ok && first.contains("its image is ubuntu-slim") && first.contains("ubuntu-slim is there.") && first.contains("The job's VM ended."), "{first}");
    assert_eq!(disks("one"), json!([at.join("disk.img"), own("one")]), "its VM starts from it, and from nothing of this computer's own");
    let made = || at.join("ready").metadata().unwrap().modified().unwrap();
    let when = made();
    assert_eq!(std::fs::read_to_string(at.join("disk.img")).unwrap(), "the small one");
    let beside = || { let mut all: Vec<String> = std::fs::read_dir(at.parent().unwrap()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| !n.ends_with(".lock") && !n.ends_with(".make")).collect(); all.sort(); all };
    let name = at.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(beside(), [name.clone(), format!("{name}.json")], "what it was made of is gone");
    let (ok, next) = said(w.job(&site, "three", "ubuntu-slim", false));
    assert!(ok && next.contains("ubuntu-slim is there.") && made() == when, "{next}");

    // One of the repository's own, on it; and one on this computer's own Ubuntu, as ever.
    let (ok, tiny) = said(w.job(&site, "four", "tiny", false));
    assert!(ok && tiny.contains("tiny is there."), "{tiny}");
    let on = disks("four");
    assert!(on[0] == json!(at.join("disk.img")) && on[2].as_str().unwrap().contains("/images/h1/"), "{on}");
    let (ok, api) = said(w.job(&site, "five", "api", false));
    assert!(ok && disks("five")[0] == json!(w.folder.join("ubuntu.ext4")), "{api}");
    // (Taken away under the other: made again first.)
    std::fs::remove_dir_all(&at).unwrap();
    std::fs::remove_file(at.with_extension("json")).unwrap();
    let (ok, again) = said(w.job(&site, "six", "tiny", false));
    assert!(ok && again.contains("tiny is there.") && at.join("ready").is_file() && disks("six") == json!([at.join("disk.img"), own("six"), on[2]]), "{again}");
    // A GitLab job whose tag names it; and one that names no image has this computer's own Ubuntu.
    std::fs::write(w.at("site"), site.0.lock().unwrap().at.clone()).unwrap();
    w.ends("0");
    for (name, image, disk) in [("seven", "ubuntu-slim", at.join("disk.img")), ("eight", "", w.folder.join("ubuntu.ext4"))] {
        let ticket = site.gitlab();
        let (ok, ran) = said(w.job_with(&site, name, image, false, &|job| job["own"]["jit"] = json!(ticket)));
        assert!(ok && disks(name)[0] == json!(disk), "{name}: {ran} {}", disks(name));
    }
    // It could not be fetched: the job is told, and the next has it.
    std::fs::remove_dir_all(&at).unwrap();
    std::fs::remove_file(at.with_extension("json")).unwrap();
    std::fs::remove_file(w.at("slim")).unwrap();
    let (_, not) = said(w.job(&site, "nine", "ubuntu-slim", false));
    assert!(not.contains("This computer could not make ubuntu-slim: ") && site.told("completejob").contains("could not make ubuntu-slim"), "{not} {}", site.told("completejob"));
    std::fs::write(w.at("free"), "9").unwrap();
    let (_, full) = said(w.job_command(&site, "ten", "ubuntu-slim", false, &|_| {}).env("SUPERCI_HOST_FREE", w.at("free")).spawn().unwrap());
    assert!(full.contains("ubuntu-slim needs about 10 GB while it is made, and 9 GB is free here"), "{full}");
    w.slim();
    w.ends("100");
    assert!(said(w.job(&site, "eleven", "ubuntu-slim", false)).1.contains("ubuntu-slim is there."));

    // Its service says jobs can have it, unless there is no room for it; and takes away one that nothing used for a month, with
    // what a try that failed left.
    std::fs::write(w.at("free"), "400").unwrap();
    let left = at.with_file_name("layers-x64");
    std::fs::create_dir_all(&left).unwrap();
    let long = std::time::SystemTime::now() - Duration::from_secs(40 * 86_400);
    let ago = |p: &Path| std::fs::File::open(p).unwrap().set_modified(long).unwrap();
    let hellos = || site.0.lock().unwrap().asked.iter().filter(|(a, _)| a == "/hosts/hello").map(|(_, v)| v.clone()).collect::<Vec<_>>();
    ago(&left);
    let mut service = w.serve(&site, false);
    waits("it is not said", || hellos().last().is_some_and(|h| h["room"]["own_images"].as_array().is_some_and(|o| o.contains(&json!("ubuntu-slim")))));
    assert!(hellos().last().unwrap()["room"]["images_wait"]["ubuntu-slim"].is_null() && at.exists() && !left.exists(), "{:?}", hellos().last());
    let _ = service.kill();
    let _ = service.wait();
    for e in std::fs::read_dir(w.folder.join("images/h1")).unwrap().flatten().filter(|e| e.path().is_file()) { ago(&e.path()) }
    ago(&at);
    let mut service = w.serve(&site, false);
    waits("it stays", || !at.exists() && !at.with_extension("json").exists());
    std::fs::write(w.at("free"), "17").unwrap();
    waits("the room it needs is not said", || hellos().last().is_some_and(|h| h["room"]["images_wait"]["ubuntu-slim"].as_u64().is_some_and(|gb| gb > 0)));
    let _ = service.kill();
    let _ = service.wait();
}

#[test]
fn a_computer_short_of_room_keeps_the_image_used_last() {
    let w = World::new("short", &api());
    w.put(".github/images/web/Dockerfile", API);
    w.put(".github/images/web/tool.sh", "echo web\n  set in");
    // (All that its lines say is shown, set in or not.)
    for (name, says) in [("api", "tool.sh: 200 echo tool\n"), ("web", "tool.sh: 200 echo web\n  set in\n")] { let (ok, made) = w.says(&["build", name]); assert!(ok && made.contains(says), "{made}"); }
    let site = Site::new(&w);
    // (Made by hand, they are in no CI's own folder.)
    let left = || {
        let kept = std::fs::read_dir(w.folder.join("images/here")).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json") && p.with_extension("img").exists());
        let mut names: Vec<String> = kept.map(|p| serde_json::from_slice::<Value>(&std::fs::read(p).unwrap()).unwrap()["name"].as_str().unwrap().into()).collect();
        names.sort();
        names
    };
    let hellos = || site.0.lock().unwrap().asked.iter().filter(|(a, _)| a == "/hosts/hello").count();
    for (free, stays) in [("400", vec!["api", "web"]), ("20", vec!["web"])] {
        std::fs::write(w.at("free"), free).unwrap();
        let before = hellos();
        let mut service = w.serve(&site, false);
        waits("it does not ask", || hellos() > before + 2);
        let _ = service.kill();
        let _ = service.wait();
        assert_eq!(left(), stays, "{free}");
    }
}

/// A Mac's service: which images it can make, on which macOS, with the Xcodes it has; a macOS job's is made there; and
/// a Mac with too little room says so, and takes none.
#[test]
fn a_mac_tells_its_ci_what_its_images_can_be_made_on_and_makes_a_macos_jobs() {
    let w = World::new("mac-told", &[(".github/images/ios/Dockerfile", "FROM superci/macos-27-base\nRUN one\n")]);
    w.app(&w.top.join("Applications/Xcode.app"), "27.3");
    let site = Site::new(&w);
    // (While its macOS is itself being made: its images wait for that, and it takes no macOS job.)
    let later = w.mac().with_extension("later");
    std::fs::write(&later, "").unwrap();
    let mut service = w.serve(&site, true);
    let hellos = || site.0.lock().unwrap().asked.iter().filter(|(a, _)| a == "/hosts/hello").map(|(_, v)| v.clone()).collect::<Vec<_>>();
    let log = || std::fs::read_to_string(w.at("serve")).unwrap_or_default();
    waits("its images do not wait for its macOS", || hellos().last().is_some_and(|h| h["room"]["images_wait"]["macos-27"] == 0 && h["room"]["own_images"].as_array().is_some_and(|o| o.iter().any(|n| n == "macos-27")) && h["room"]["macos_jobs"] == 0));
    std::fs::remove_file(&later).unwrap();
    waits("its macOS is not said", || hellos().last().is_some_and(|h| h["room"]["own_images"].as_array().is_some_and(|o| o.iter().any(|n| n == "macos-26")) && h["room"]["macos_jobs"] == 1));
    let room = hellos().pop().unwrap()["room"].clone();
    assert!(room["xcodes"] == json!(["27.3"]) && room["own_images"].as_array().unwrap().contains(&json!("macos-27")) && room["on_machine"] == true, "{room}");
    // With too little room for a macOS image: it waits, saying how much is missing, and a small one of Linux does not.
    let no_macos = || hellos().last().is_some_and(|h| h["room"]["notes"].as_array().is_some_and(|n| n.iter().any(|n| n.as_str().unwrap().starts_with("No macOS jobs: the disk of one can grow to 100 GB"))));
    assert!(!no_macos());
    std::fs::write(w.at("free"), "105").unwrap();
    waits("it does not say why it takes no macOS job", no_macos);
    waits("its macOS images do not wait for room", || hellos().last().is_some_and(|h| h["room"]["images_wait"]["macos-27"].as_u64().is_some_and(|gb| gb > 0) && h["room"]["images_wait"].as_object().unwrap().keys().all(|k| k.starts_with("macos"))));
    std::fs::write(w.at("free"), "400").unwrap();
    waits("they wait on", || hellos().last().is_some_and(|h| h["room"]["images_wait"]["macos-27"].is_null()));
    // An image being made that no job waits for any more has its share of the Mac.
    let made = w.folder.join("images/h1/zz.make");
    std::fs::create_dir_all(&made).unwrap();
    let making = std::fs::File::create(made.join("lock")).unwrap();
    making.lock().unwrap();
    std::fs::write(made.join("order.json"), json!({ "folders": [], "keys": [], "base": w.mac(), "to": w.mac(), "repo": "acme/app", "cpu": 1, "memory_mb": 1024, "kit": null, "x64": false, "macos": true, "most_gb": 1, "places": 1, "folder": w.folder, "job": "gone" }).to_string()).unwrap();
    waits("its share is not taken", || hellos().last().is_some_and(|h| h["room"]["macos_jobs"] == 0));
    std::fs::remove_dir_all(&made).unwrap();
    drop(making);
    waits("its share is not given back", || hellos().last().is_some_and(|h| h["room"]["macos_jobs"] == 1));
    // Which Xcodes jobs wait for is asked once a minute, and at once when they were changed here by hand, or a job
    // ended for want of one.
    let asks = || hellos().iter().filter(|h| h["xcodes"] == true).count();
    waits("it does not stop asking", || hellos().last().is_some_and(|h| h["xcodes"].is_null()));
    let before = asks();
    assert!(said(w.command(&["xcodes", "skip", "26.1", &format!("--folder={}", w.folder.display())]).spawn().unwrap()).0);
    waits("it does not ask at once", || asks() > before && !w.folder.join("xcodes-changed").exists());
    w.put(".github/images/exact/Dockerfile", "FROM superci/xcode-26.2\nRUN one\n");
    let sha = w.commit();
    site.set(|t| t.sha = sha);
    let (jit, at) = (site.jit(), site.0.lock().unwrap().at.clone());
    let work = json!({ "os": "macos", "script": "#!/bin/bash\necho its script\n", "max_minutes": 5, "repo": "acme/app", "title": "ios", "image": "exact", "jit": jit, "check": format!("{at}/may"), "xcodes": ["27.3"] });
    let before = asks();
    site.set(|t| { t.given = false; t.next = Some(json!({ "work": [{ "name": "superci-0", "cpu": 1, "ram_gb": 1, "disk_gb": 1, "work": work }] })) });
    waits("it does not ask for the Xcode a job ended without", || asks() > before && hellos().iter().any(|h| h["xcodes"] == true && h["said"][0]["xcode"] == "26.2"));
    waits("its job did not end", || log().contains("Job superci-0 ended."));
    w.ends("0");
    let (jit, at) = (site.jit(), site.0.lock().unwrap().at.clone());
    let work = json!({ "os": "macos", "script": "#!/bin/bash\necho its script\n", "max_minutes": 5, "repo": "acme/app", "title": "ios", "image": "ios", "jit": jit, "check": format!("{at}/may"), "xcodes": ["27.3"] });
    site.set(|t| { t.given = false; t.next = Some(json!({ "work": [{ "name": "superci-1", "cpu": 1, "ram_gb": 1, "disk_gb": 1, "work": work }] })) });
    waits("its job did not end", || log().contains("Job superci-1 ended."));
    waits("its image is not said", || hellos().last().is_some_and(|h| h["images"][0]["name"] == "ios"));
    // Room for no macOS job any more: said, while Linux jobs go on.
    std::fs::write(w.at("free"), "100").unwrap();
    waits("the lack of room is not said", || hellos().last().is_some_and(|h| h["room"]["notes"].to_string().contains("No macOS jobs: the disk of one can grow to 100 GB")));
    // A Mac short of memory takes none until it is not.
    if cfg!(target_os = "macos") {
        std::fs::write(w.at("free"), "400 short").unwrap();
        waits("the lack of memory is not said", || hellos().last().is_some_and(|h| h["room"]["jobs"] == 0 && h["room"]["notes"].to_string().contains("No further jobs while this Mac is short of memory.")));
        std::fs::write(w.at("free"), "400").unwrap();
        waits("its room is not said again", || hellos().last().is_some_and(|h| h["room"]["jobs"] == 2));
    }
    let _ = service.kill();
    let _ = service.wait();
}

/// GitLab's jobs: one whose tag names a system alone has the computer's own disk; GitLab's own runner is fetched once,
/// and kept for the next.
#[test]
fn a_gitlab_job_runs_on_its_computers_disk_with_gitlabs_own_runner() {
    let w = World::new("gitlab", &[(".gitlab/images/api/Dockerfile", API), (".gitlab/images/api/tool.sh", "echo tool")]);
    let site = Site::new(&w);
    let of_gitlab_on = |name: &str, image: &str, macos: bool| {
        let ticket = site.gitlab();
        said(w.job_with(&site, name, image, macos, &|job| job["own"]["jit"] = json!(ticket)))
    };
    let of_gitlab = |name: &str, image: &str| of_gitlab_on(name, image, false);
    w.ends("0");
    // (Every address outside is the test's own.)
    let at = site.0.lock().unwrap().at.clone();
    std::fs::write(w.at("site"), at).unwrap();
    std::fs::write(w.at("sum"), "another").unwrap();
    let (ok, plain) = of_gitlab("one", "ubuntu-26.04");
    let given: Value = serde_json::from_slice(&std::fs::read(w.folder.join("jobs/one/given.json")).unwrap()).unwrap();
    assert!(ok && plain.contains("The job's VM ended.") && given["disks"][2] == json!(w.folder.join("ubuntu.ext4")), "{plain} {given}");
    // (What came is not GitLab's runner, which its machine is told; then it is, fetched once for all jobs.)
    let runner = || std::fs::read_to_string(w.at("runner")).unwrap();
    assert_eq!(runner(), "404 GitLab's runner came other than it should be");
    std::fs::remove_file(w.at("sum")).unwrap();
    // (The version before it goes then; one being put there by another job, and what is not GitLab's, stay.)
    let tools = w.folder.join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    let its = format!("gitlab-runner-linux-{}-", if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" });
    for f in [format!("{its}17.0.0"), format!("{its}9.part"), "notes".to_string()] { std::fs::write(tools.join(f), "").unwrap() }
    let fetched = || site.0.lock().unwrap().asked.iter().filter(|(a, _)| a.contains("/binaries/gitlab-runner-")).count();
    let (ok, own) = of_gitlab("two", "api");
    assert!(ok && own.contains("api is there.") && runner() == "200 GitLab's runner" && fetched() == 1, "{own} {} {}", runner(), fetched());
    // Its image's making is in the job's log at GitLab, each line with its time.
    let log = site.0.lock().unwrap().log.clone();
    assert!(log.lines().any(|l| l.starts_with("20") && l.contains("Z 00O ") && l.contains("api 1/2")), "{log}");
    assert_eq!(log.matches("api 1/2  COPY tool.sh /opt/tool.sh").count(), 1, "each once: {log}");
    assert!(log.contains("api 1/2  COPY tool.sh /opt/tool.sh") && log.contains("api is there.") && !log.contains("made first"), "{log}");
    let (ok, again) = of_gitlab("three", "api");
    assert!(ok && runner() == "200 GitLab's runner" && fetched() == 0, "{again} {} {}", runner(), fetched());
    // One made on another of the repository's that is made first: what each says is there.
    w.put(".gitlab/images/api/Dockerfile", &format!("{API}RUN more\n"));
    w.put(".gitlab/images/top/Dockerfile", "FROM api\nRUN on it\n");
    let sha = w.commit();
    site.set(|t| { t.sha = sha; t.log.clear() });
    let (ok, top) = of_gitlab("four", "top");
    let log = site.0.lock().unwrap().log.clone();
    assert!(ok && log.contains("3 of \"api\"") && log.contains("1 of \"top\""), "{top} {log}");
    for line in ["api 3/3  RUN more", "top 1/1  RUN on it"] { assert_eq!(log.matches(line).count(), 1, "{line}: {log}") }
    let left = |f: String| tools.join(f).exists();
    assert_eq!((left(format!("{its}17.0.0")), left(format!("{its}9.part")), left("notes".into())), (false, true, true));
    // A Mac without the Xcode an image is of: its own lack, not the job's, so GitLab may try elsewhere.
    w.put(".gitlab/images/ios/Dockerfile", "FROM superci/xcode-26.1\nRUN one\n");
    let sha = w.commit();
    site.set(|t| t.sha = sha);
    let (_, lacks) = of_gitlab_on("six", "ios", true);
    assert!(lacks.contains("no Xcode 26.1") && site.told("jobs/5").contains("runner_system_failure"), "{lacks} {}", site.told("jobs/5"));
    // A tag with no image: the computer's own, a Mac's too.
    for (name, macos, has) in [("four", false, w.folder.join("ubuntu.ext4")), ("five", true, w.mac())] {
        let (ok, plain) = of_gitlab_on(name, "", macos);
        let given = std::fs::read_to_string(w.folder.join("jobs").join(name).join("given.json")).unwrap();
        assert!(ok && plain.contains("Job test of acme/app is taken.\n") && !plain.contains("is there") && given.contains(&*has.to_string_lossy()), "{plain} {given}");
    }
}

/// A Mac's Xcodes by hand: put in Applications from Apple's file or an app, once it is as Apple signed it; one done
/// without; the jobs stopped for want of one run again. (macOS's own `xip`, `codesign` and `cp` are stood in for.)
#[test]
fn an_xcode_is_put_in_applications_and_the_jobs_that_waited_for_it_run_again() {
    let w = World::new("xcodes", &api());
    let tools = w.tools();
    let apps = w.top.join("Applications");
    std::fs::create_dir_all(&apps).unwrap();
    let xcodes = |args: &[&str]| { let mut c = w.command(&[&["xcodes"], args, &[&format!("--folder={}", w.folder.display())]].concat()); said(c.env("SUPERCI_HOST_TOOLS", &tools).spawn().unwrap()) };
    let path = |name: &str| w.top.join(name).display().to_string();
    let (ok, none) = xcodes(&["list"]);
    assert!(ok && none.contains("No Xcode in Applications. macOS jobs run without one"), "{none}");

    // From Apple's file: unpacked, checked, named by its version; a beta by its file's name.
    w.app(&w.top.join("in/Xcode.app"), "26.3");
    std::fs::write(w.top.join("Xcode_26.3.xip"), path("in/Xcode.app")).unwrap();
    let (ok, added) = xcodes(&["add", &path("Xcode_26.3.xip")]);
    assert!(ok && added.contains("Xcode 26.3 is in Applications. This Mac takes the jobs that need it from now on.") && apps.join("Xcode_26.3.app/Contents/version.plist").is_file(), "{added}");
    assert!(w.folder.join("xcodes-changed").exists() && std::fs::read_dir(w.folder.join("xcodes")).unwrap().count() == 0, "nothing of its unpacking is left");
    let (ok, there) = xcodes(&["add", &path("Xcode_26.3.xip")]);
    assert!(!ok && there.contains("Xcode 26.3 is on this Mac already"), "{there}");
    w.app(&w.top.join("in/Xcode-beta.app"), "27.4");
    std::fs::create_dir_all(w.top.join("in/Xcode-beta.app/Contents/Resources")).unwrap();
    std::fs::write(w.top.join("in/Xcode-beta.app/Contents/Resources/LicenseInfo.plist"), "<plist><dict><key>licenseType</key><string>Beta</string></dict></plist>").unwrap();
    std::fs::write(w.top.join("Xcode_27.4_beta_2_Apple_silicon.xip"), path("in/Xcode-beta.app")).unwrap();
    assert!(xcodes(&["add", &path("Xcode_27.4_beta_2_Apple_silicon.xip")]).1.contains("Xcode 27.4_beta_2 is in Applications."));
    // (An app by a name that says more than a version can.)
    w.app(&w.top.join("in/Xcode-beta-202612150000.app"), "27.4");
    std::fs::create_dir_all(w.top.join("in/Xcode-beta-202612150000.app/Contents/Resources")).unwrap();
    std::fs::copy(w.top.join("in/Xcode-beta.app/Contents/Resources/LicenseInfo.plist"), w.top.join("in/Xcode-beta-202612150000.app/Contents/Resources/LicenseInfo.plist")).unwrap();
    assert!(xcodes(&["add", &path("in/Xcode-beta-202612150000.app")]).1.contains("is not a whole Xcode"));
    // One whose lists are in Apple's short form, which its own program reads.
    w.app(&w.top.join("in/Xcode-short.app"), "26.2");
    let list = w.top.join("in/Xcode-short.app/Contents/version.plist");
    std::fs::rename(&list, list.with_extension("plist.xml")).unwrap();
    std::fs::write(&list, b"bplist00").unwrap();
    std::fs::write(tools.join("plutil"), "#!/bin/sh\nexec /bin/cat \"$5.xml\"\n").unwrap();
    std::fs::set_permissions(tools.join("plutil"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // (Said before to be done without, as another: from now on it is not.)
    for v in ["26.2", "26.9"] { assert!(xcodes(&["skip", v]).0) }
    assert!(xcodes(&["add", &path("in/Xcode-short.app")]).1.contains("Xcode 26.2 is in Applications."));
    assert_eq!(std::fs::read_to_string(w.folder.join("xcodes-skipped")).unwrap(), "26.9\n");
    assert!(xcodes(&["unskip", "26.9"]).0);
    // A list with no version in it, one that is no text, and one that says too much: no Xcode.
    for says in ["<plist><dict></dict></plist>", "<key>CFBundleShortVersionString</key>", "<key>CFBundleShortVersionString</key><integer>1</integer><string>26.2</string>", "<key>CFBundleShortVersionString</key><string>26.2.1.1.1.1.1.1</string>", "<key>CFBundleShortVersionString</key><string>.2</string>"] {
        std::fs::write(&list, says).unwrap();
        assert!(xcodes(&["add", &path("in/Xcode-short.app")]).1.contains("is not a whole Xcode"), "{says}");
    }
    // One that needs a newer macOS than this Mac's.
    let list = |name: &str, v: &str| format!("<plist><dict><key>{name}</key><string>{v}</string></dict></plist>");
    std::fs::write(tools.join("SystemVersion.plist"), list("ProductVersion", "26.2")).unwrap();
    w.app(&w.top.join("in/Xcode-newer.app"), "28.1");
    std::fs::write(w.top.join("in/Xcode-newer.app/Contents/Info.plist"), list("LSMinimumSystemVersion", "26.4")).unwrap();
    let (ok, newer) = xcodes(&["add", &path("in/Xcode-newer.app")]);
    assert!(!ok && newer.contains("Xcode 28.1 needs macOS 26.4 or newer, and this Mac has 26.2. Update it first"), "{newer}");
    // (One that needs just this one is taken.)
    w.app(&w.top.join("in/Xcode-same.app"), "26.9");
    std::fs::write(w.top.join("in/Xcode-same.app/Contents/Info.plist"), list("LSMinimumSystemVersion", "26.2")).unwrap();
    let (ok, same) = xcodes(&["add", &path("in/Xcode-same.app")]);
    assert!(ok, "{same}");
    std::fs::remove_dir_all(apps.join("Xcode_26.9.app")).unwrap();
    // Files of the right name that are none.
    std::fs::create_dir_all(w.top.join("folder.xip")).unwrap();
    std::fs::write(w.top.join("in/file.app"), "").unwrap();
    for none in ["folder.xip", "in/file.app"] { assert!(xcodes(&["add", &path(none)]).1.contains("is no Xcode: it is the file from Apple"), "{none}") }
    // Its room: five times the file, as it is unpacked beside it.
    std::fs::File::create(w.top.join("Xcode_26.9.xip")).unwrap().set_len(1 << 30).unwrap();
    std::fs::write(w.top.join("free"), "3").unwrap();
    let mut full = w.command(&["xcodes", "add", &path("Xcode_26.9.xip"), &format!("--folder={}", w.folder.display())]);
    let (ok, full) = said(full.env("SUPERCI_HOST_TOOLS", &tools).env("SUPERCI_HOST_FREE", w.top.join("free")).spawn().unwrap());
    assert!(!ok && full.contains("this Mac has 3 GB free, and unpacking it takes 5. Make room first"), "{full}");
    // From an app, copied; and what is not one, not signed, or has no room.
    w.app(&w.top.join("in/Xcode-27.app"), "27.3");
    std::fs::write(tools.join("cp.full"), "").unwrap();
    let (ok, full) = xcodes(&["add", &path("in/Xcode-27.app")]);
    assert!(!ok && full.contains("no space left") && !apps.join("Xcode_27.3.app").exists(), "{full}");
    std::fs::remove_file(tools.join("cp.full")).unwrap();
    assert!(xcodes(&["add", &path("in/Xcode-27.app")]).1.contains("Xcode 27.3 is in Applications."));
    w.app(&w.top.join("in/unsigned.app"), "27.2");
    let (ok, unsigned) = xcodes(&["add", &path("in/unsigned.app")]);
    assert!(!ok && unsigned.contains("is not as Apple signed it (code object is not signed at all): install it again"), "{unsigned}");
    std::fs::write(w.top.join("Xcode_27.1.xip"), "").unwrap();
    let (ok, broken) = xcodes(&["add", &path("Xcode_27.1.xip")]);
    assert!(!ok && broken.contains("Xcode_27.1.xip could not be unpacked: not an archive. Download it again"), "{broken}");
    std::fs::create_dir_all(w.top.join("in/none")).unwrap();
    std::fs::write(w.top.join("Xcode_27.0.xip"), path("in/none")).unwrap();
    let (ok, empty) = xcodes(&["add", &path("Xcode_27.0.xip")]);
    assert!(!ok && empty.contains("Xcode_27.0.xip holds no Xcode"), "{empty}");
    std::fs::create_dir_all(apps.join("Xcode_25.4.app")).unwrap();
    w.app(&w.top.join("in/Xcode-25.app"), "25.4");
    let (ok, odd) = xcodes(&["add", &path("in/Xcode-25.app")]);
    assert!(!ok && odd.contains("is there already, and is no whole Xcode 25.4: move it away first"), "{odd}");

    // Those it has, and those jobs wait for; one done without is asked for no more.
    let mut status: Value = serde_json::from_slice(&std::fs::read(w.folder.join("status.json")).unwrap()).unwrap();
    status["xcodes"] = json!({ "wanted": [{ "version": "26.1", "waiting": [{}], "stopped": [], "went_week": 0 }, { "version": "26.3", "waiting": [{}] }, { "version": "27", "stopped": [{}] }, { "version": "../x", "waiting": [{}] }], "behind": [{ "version": "27.5", "on": ["studio"], "stays": "27.3" }] });
    std::fs::write(w.folder.join("status.json"), status.to_string()).unwrap();
    let (ok, all) = xcodes(&["list"]);
    let of = |v: &str| all.lines().find(|l| l.starts_with(v)).unwrap_or_default();
    assert!(ok && of("26.1").contains("missing: 1 job waiting. Get it: https://superci.dev/xcode/26.1") && of("26.3").ends_with("Xcode_26.3.app") && all.contains("27.5") && !all.contains("../x"), "{all}");
    // (A name with no number is there with any of its own: 27.3 is.)
    assert_eq!(all.matches("missing").count(), 1, "{all}");
    // (No folder of its own: none said, or a file in its place.)
    let (ok, none) = said(w.command(&["xcodes", "list"]).env_remove("HOME").env_remove("SUPERCI_HOME").spawn().unwrap());
    assert!(!ok && none.contains("Say the folder"), "{none}");
    let (ok, none) = said(w.command(&["xcodes", "skip", "26.1", &format!("--folder={}", w.top.join("free").display())]).spawn().unwrap());
    assert!(!ok && none.contains(&format!("{}: ", w.top.join("free").display())), "{none}");
    let (ok, skip) = xcodes(&["skip", "26.1"]);
    assert!(ok && skip.contains("This Mac does without Xcode 26.1") && std::fs::read_to_string(w.folder.join("xcodes-skipped")).unwrap() == "26.1\n", "{skip}");
    assert!(xcodes(&["unskip", "26.1"]).1.contains("Xcode 26.1 is asked for on this Mac again") && std::fs::read_to_string(w.folder.join("xcodes-skipped")).unwrap().is_empty());
    for bad in [&["skip", "../x"][..], &["add"], &["retry", "x;y"], &[]] { let (ok, usage) = xcodes(bad); assert!(!ok && usage.contains("xcodes list | add FILE | retry VERSION | skip VERSION | unskip VERSION"), "{usage}") }

    // Its CIs are asked to run again what it stopped for want of one.
    let (ok, no) = xcodes(&["retry", "26.3"]);
    assert!(!ok && no.contains("This Mac is in no CI."), "{no}");
    let site = Site::new(&w);
    let at = site.0.lock().unwrap().at.clone();
    let of = |plane: &str| json!({ "plane": plane, "host": "h1", "runner": "computers", "key": "superci_host_x" });
    std::fs::write(w.folder.join("host.json"), json!({ "joins": [of(&at)] }).to_string()).unwrap();
    for (status, answer, well, says) in [
        (200, json!({ "again": 0 }), true, "No job this Mac stopped for want of Xcode 26.3 is left to run."), (200, json!({ "again": 1 }), true, "1 job runs again."), (200, json!({ "again": 3 }), true, "3 jobs run again."),
        (200, json!({ "again": 1, "refused": [{ "why": "the run is a month old" }] }), false, "1 run again; 1 not: the run is a month old"), (500, json!({ "error": "no store" }), false, "Not run again: the control plane at"),
    ] {
        site.set(|t| t.again = vec![(status, answer)]);
        let (ok, again) = xcodes(&["retry", "26.3"]);
        assert!(ok == well && again.contains(says), "{again}");
    }
    std::fs::write(w.folder.join("host.json"), json!({ "joins": [of("http://127.0.0.1:9")] }).to_string()).unwrap();
    assert!(xcodes(&["retry", "26.3"]).1.contains("did not answer"));
    // A computer that is no Mac has none.
    let mut linux = w.command(&["xcodes", "list", &format!("--folder={}", w.folder.display())]);
    linux.env_remove("SUPERCI_HOST_OS");
    if !cfg!(target_os = "macos") { let (ok, no) = said(linux.spawn().unwrap()); assert!(!ok && no.contains("Xcodes are for Macs"), "{no}") }

    // An image is made with this Mac's own copy of one in Applications, taken once.
    w.put(".github/images/ios/Dockerfile", "FROM superci/macos-27-base\nCOPY --from=mac Xcode_27.3.app /Applications/Xcode_27.3.app\n");
    let build = || said(w.images(&["build", "ios"]).env("SUPERCI_HOST_TOOLS", &tools).spawn().unwrap());
    // (No room for its copy, and one that changed since it was put there: said, and nothing half done stays.)
    let copies = w.folder.join("xcodes");
    std::fs::write(tools.join("cp.full"), "").unwrap();
    let (ok, full) = build();
    assert!(!ok && full.contains("Xcode 27.3 could not be copied: no space left"), "{full}");
    std::fs::remove_file(tools.join("cp.full")).unwrap();
    std::fs::rename(tools.join("cp"), tools.join("cp.good")).unwrap();
    std::fs::write(tools.join("cp"), "#!/bin/sh\n/bin/mkdir \"$5\"\n").unwrap();
    std::fs::set_permissions(tools.join("cp"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let (ok, half) = build();
    assert!(!ok && half.contains("Xcode 27.3 could not be copied: it changed meanwhile") && std::fs::read_dir(&copies).unwrap().count() == 0, "{half}");
    std::fs::rename(tools.join("cp.good"), tools.join("cp")).unwrap();
    // (Something else in the copy's place.)
    std::fs::write(copies.join("Xcode_27.3.app"), "").unwrap();
    let (ok, odd) = build();
    assert!(!ok && odd.contains("Xcode 27.3 could not be copied: ") && odd.contains("Xcode_27.3.app: ") && !copies.join("27.3.copy").exists(), "{odd}");
    std::fs::remove_file(copies.join("Xcode_27.3.app")).unwrap();
    // (A whole one there under that name, which this Mac did not take for its own copy: the same, so that is it.)
    std::os::unix::fs::symlink(apps.join("Xcode_27.3.app"), copies.join("Xcode_27.3.app")).unwrap();
    let (ok, linked) = build();
    assert!(ok && linked.contains("Xcode 27.3: 200 ") && !copies.join("27.3.copy").exists(), "{linked}");
    std::fs::remove_file(copies.join("Xcode_27.3.app")).unwrap();
    assert!(w.says(&["delete", "ios"]).0);
    // (A link beside it, as GitHub's Xcode.app is, is no other one.)
    std::os::unix::fs::symlink(apps.join("Xcode_27.3.app"), apps.join("Xcode.app")).unwrap();
    std::fs::create_dir_all(apps.join("Safari.app")).unwrap();
    let (ok, made) = build();
    assert!(ok && made.contains("Xcode 27.3: 200 true") && copies.join("Xcode_27.3.app/Contents/version.plist").is_file(), "{made}");
    // (Its age counts from its last use, not from Apple's own date.)
    assert!(copies.join("Xcode_27.3.app").metadata().unwrap().modified().unwrap().elapsed().unwrap() < Duration::from_secs(600));
    let (_, all) = xcodes(&["list"]);
    assert!(all.lines().filter(|l| l.starts_with("27.3")).count() == 1 && all.contains(&copies.join("Xcode_27.3.app").display().to_string()) && !all.contains("Safari"), "{all}");
}

/// Where no service runs, what images are made on is made first, as the service would.
#[test]
fn an_image_is_made_by_hand_on_a_computer_whose_service_never_ran() {
    let w = World::new("alone", &api());
    std::fs::remove_file(w.folder.join("status.json")).unwrap();
    let build = |disk: &Path| said(w.images(&["build", "api", "--kit=/nowhere"]).env("SUPERCI_HOST_DISK", disk).spawn().unwrap());
    let (ok, made) = build(&w.folder.join("ubuntu.ext4"));
    // (With half of this computer: nothing said how much of it.)
    let order: Value = serde_json::from_slice(&std::fs::read(w.at("order")).unwrap()).unwrap();
    let mb = if cfg!(target_os = "macos") { String::from_utf8(Command::new("sysctl").args(["-n", "hw.memsize"]).output().unwrap().stdout).unwrap().trim().parse::<u64>().unwrap() >> 20 } else { std::fs::read_to_string("/proc/meminfo").unwrap().split_whitespace().nth(1).unwrap().parse::<u64>().unwrap() >> 10 };
    assert!((1..=8).contains(&order["cpu"].as_u64().unwrap()) && order["memory_mb"].as_u64().unwrap() == (mb / 2).clamp(2048, 16 << 10), "{order} of {mb}");
    assert_eq!(order["cpu"].as_u64().unwrap() as usize, (std::thread::available_parallelism().unwrap().get() / 2).clamp(1, 8));
    assert!(ok && made.contains("What images are made on is not on this computer yet: made first, once.") && made.contains("api is there"), "{made}");
    let (ok, none) = build(Path::new(""));
    assert!(!ok && none.contains("It could not be made."), "{none}");
    let (ok, away) = w.says(&["build", "api", "--image=127.0.0.1:9/none/image:1"]);
    assert!(!ok && away.contains("It could not be made."), "{away}");
    // (On a Mac it would be made: macOS, from Apple.)
    if cfg!(target_os = "macos") { return }
    w.put(".github/images/ios/Dockerfile", "FROM superci/macos-27-base\nRUN one\n");
    let (ok, no) = w.says(&["build", "ios"]);
    assert!(!ok && no.contains("macOS images are made on a Mac. `superci runs create` runs the workflow"), "{no}");
}

/// A Mac that takes no macOS jobs makes no macOS images, though it could.
#[test]
fn a_mac_that_takes_no_macos_jobs_says_it_makes_no_macos_images() {
    let w = World::new("none", &[]);
    let site = Site::new(&w);
    let mut service = w.serve_as(&site, Some(0));
    let room = || site.0.lock().unwrap().asked.iter().rev().find(|(a, _)| a == "/hosts/hello").map(|(_, v)| v["room"].clone()).unwrap_or_default();
    waits("no room said", || room()["own_images"].is_array());
    let _ = (service.kill(), service.wait());
    assert!(room()["own_images"].as_array().unwrap().iter().all(|i| i.as_str().unwrap().starts_with("ubuntu")), "{}", room());
    // Nor one whose own macOS could not be made. And what was kept for a CI it is in no more goes: what a making of its
    // left as its number, long over, is another program's by now, and that goes on.
    let gone = w.folder.join("images/h9/0a.make");
    std::fs::create_dir_all(&gone).unwrap();
    let mut another = std::os::unix::process::CommandExt::process_group(Command::new("sleep").arg("60"), 0).spawn().unwrap();
    std::fs::write(gone.join("pid"), another.id().to_string()).unwrap();
    std::fs::write(w.at("free"), "50").unwrap();
    site.set(|t| t.asked.clear());
    let mut service = w.serve_as(&site, Some(1));
    waits("its macOS is not said to have failed", || room()["notes"].to_string().contains("macOS"));
    let there = (gone.exists(), another.try_wait().unwrap().is_none());
    let _ = (service.kill(), service.wait(), another.kill(), another.wait());
    assert_eq!(there, (false, true));
    assert!(room()["own_images"].as_array().unwrap().iter().all(|i| i.as_str().unwrap().starts_with("ubuntu")), "{}", room());
}

/// What a making cannot do by itself, each said: the program that makes one, asked without its order.
#[test]
fn the_making_of_an_image_needs_its_order() {
    let w = World::new("no-order", &[]);
    let make = |args: &[&str]| said(w.command(&[&["image"], args].concat()).spawn().unwrap());
    assert!(make(&[]).1.contains("image --dir=DIR"));
    let (ok, none) = make(&[&format!("--dir={}", w.top.display())]);
    assert!(!ok && none.contains("no order.json"), "{none}");
}

/// What is kept of an image and of its lines: those of an image it is made on found again; one that lost its word is made
/// anew; a line done at once is not kept; what a line says beyond 20 MB is left out of its log; and one that never ends is
/// ended.
#[test]
fn an_image_is_made_on_another_of_ones_own_and_what_is_worth_it_is_kept() {
    let w = World::new("kept", &[api()[0], api()[1], (".github/images/top/Dockerfile", "FROM api\nRUN on it\n")]);
    let build = |name: &str, envs: &[(&str, &str)]| said(w.images(&["build", name]).envs(envs.iter().copied()).spawn().unwrap());
    let kept = |ends: &str| std::fs::read_dir(w.folder.join("images/here")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ends)).collect::<Vec<_>>();
    let lines = || std::fs::read_dir(w.folder.join("images/here/lines")).into_iter().flatten().count();
    // (Each of its lines is done in no time.)
    let (ok, quick) = said(w.images(&["build", "api"]).env_remove("SUPERCI_HOST_WORTH_MS").spawn().unwrap());
    assert!(ok && kept("img").len() == 1 && lines() == 0, "{quick}");
    let (ok, top) = build("top", &[]);
    assert!(ok && top.contains("top 1/1  RUN on it\n") && !top.contains("api 1/2") && kept("img").len() == 2 && lines() == 1, "{top}");
    // Without the word beside it, it is none: that is written again, and none of its lines done.
    kept("json").iter().for_each(|p| std::fs::remove_file(p).unwrap());
    // (What made the last ends a moment after it is there: being made, as long as it is not.)
    waits("what made it did not end", || w.list().is_empty());
    let (ok, anew) = build("api", &[]);
    assert!(ok && w.list().len() == 1 && kept("log").len() == 2, "{anew}");
    let much = |line: &str| w.put(".github/images/much/Dockerfile", &format!("FROM superci/ubuntu-26.04\nRUN {line}\n"));
    much("talks much");
    let (ok, _) = build("much", &[]);
    let log = w.list().iter().find(|i| i["name"] == "much").map(|i| w.folder.join(format!("images/here/{}.log", i["id"].as_str().unwrap()))).unwrap();
    let long = log.metadata().unwrap().len();
    assert!(ok && (19 << 20..=20 << 20).contains(&long), "{long}");
    let at = w.at("never");
    much(&format!("waits {}", at.display()));
    let (ok, over) = build("much", &[("SUPERCI_HOST_LONGEST_MS", "3000")]);
    assert!(!ok && at.exists() && over.contains("line 2: it was not done after two hours"), "{over}");
    // One it is made on that is not there yet is made as part of it, and not kept by itself.
    for (name, on) in [("low", "superci/ubuntu-26.04"), ("high", "low")] { w.put(&format!(".github/images/{name}/Dockerfile"), &format!("FROM {on}\nRUN {name} line\n")) }
    let (ok, high) = build("high", &[]);
    let names: Vec<_> = w.list().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect();
    assert!(ok && high.contains("low 1/1") && names.contains(&"high".into()) && !names.contains(&"low".into()), "{high} {names:?}");
    // On a disk whose Ubuntu starts as it does by itself, so does each of its machines.
    let disk = w.folder.join("ubuntu.systemd.ext4");
    std::fs::write(&disk, "").unwrap();
    std::fs::write(w.folder.join("status.json"), json!({ "makes": { "linux": { "bases": { "ubuntu-26.04": disk }, "cpu": 2, "memory_mb": 2048 } } }).to_string()).unwrap();
    std::fs::remove_file(w.at("boots")).unwrap();
    let (ok, looked) = w.says(&["shell", "api"]);
    assert!(ok && std::fs::read_to_string(w.at("boots")).unwrap() == "\"systemd\"\n\"systemd\"\n", "{looked}");
    // (An image is looked into on its own processor.)
    assert_eq!(std::fs::read_to_string(w.at("rosetta")).unwrap(), "false");
}

/// A job this computer cannot do: what it lacks is said at GitHub, and nothing is made.
#[test]
fn a_job_is_told_what_its_computer_cannot_give_it() {
    let file = |name: &'static str, text: &'static str| (name, text);
    let w = World::new("job-lacks", &[api()[0], api()[1], file(".github/images/newer/Dockerfile", "FROM superci/macos-27-base\nRUN one\n"), file(".github/images/dated/Dockerfile", "FROM superci/macos-27-base:20261213\nRUN one\n"),
        file(".github/images/exact/Dockerfile", "FROM superci/xcode-27.2\nRUN one\n"), file(".github/images/copied/Dockerfile", "FROM superci/macos-27-base\nCOPY --from=mac Xcode_26.1.app /Applications/Xcode_26.1.app\n")]);
    w.xcode("27.3");
    let site = Site::new(&w);
    let told = |name: &str, image: &str, macos: bool, but: &dyn Fn(&mut Value)| { let (_, all) = said(w.job_with(&site, name, image, macos, but)); (site.told("completejob"), all) };
    let as_is = |_: &mut Value| {};
    let older = |job: &mut Value| job["own"]["bases"] = json!({ "macos-26": w.mac() });
    for (n, (image, but, says)) in [("newer", &older as &dyn Fn(&mut Value), "the job's machine is macos-26. This Mac is to be updated for it"), ("api", &as_is, "ubuntu-26.04"), ("dated", &as_is, "Leave :20261213 out"), ("exact", &as_is, "This Mac has no Xcode 27.2 (it has 27.3)"), ("copied", &as_is, "This Mac has no Xcode 26.1 (it has 27.3)")].into_iter().enumerate() {
        let (at_github, all) = told(&format!("mac-{n}"), image, true, but);
        assert!(at_github.contains(says) && w.state(&format!("mac-{n}"))["state"] == "stopped", "{image}: {at_github} {all}");
    }
    // One that names no image has the computer's own disk, where there is one.
    for (n, (bases, says)) in [(json!({}), "this computer has no system for it"), (json!({ "ubuntu-26.04": "/nowhere/ubuntu.ext4" }), "this computer has no ubuntu-26.04")].into_iter().enumerate() {
        let (at_github, all) = told(&format!("none-{n}"), "", false, &|job| job["own"]["bases"] = bases.clone());
        assert!(at_github.contains(says), "{at_github} {all}");
    }
    site.set(|t| t.may = "the repository is not in this CI".into());
    let (at_github, all) = told("refused", "", false, &as_is);
    assert!(at_github.contains("the repository is not in this CI") && w.state("refused")["state"] != "stopped", "{at_github} {all}");
    site.set(|t| t.may = "ok".into());
    // No machine comes up; none was given in its time; and no runner's registration at all.
    let (at_github, all) = { site.set(|t| t.given = false); let mut c = w.job_command(&site, "no-machine", "api", false, &as_is); let (_, all) = said(c.env("SUPERCI_HOST_BOOT", "/nowhere/vm").spawn().unwrap()); (site.told("completejob"), all) };
    assert!(at_github.contains("This computer could not make api"), "{at_github} {all}");
    w.ends("100");
    assert!(told("made", "api", false, &as_is).1.contains("api is there."));
    let mut c = w.job_command(&site, "no-machine", "api", false, &as_is);
    let (ok, all) = said(c.env("SUPERCI_HOST_BOOT", "/nowhere/vm").spawn().unwrap());
    assert!(!ok && site.told("completejob").contains("The job's machine did not start: "), "{} {all}", site.told("completejob"));
    let (_, late) = told("late", "api", false, &|job| { site.set(|t| t.given = true); job["max_minutes"] = json!(0) });
    assert!(late.contains("there was no job for it any more"), "{late}");
    let (_, odd) = told("odd", "api", false, &|job| job["own"]["jit"] = json!("?"));
    assert!(!odd.contains("is taken"), "{odd}");
    // Its own longest time over.
    w.ends("waits");
    let (_, over) = told("over", "api", false, &|job| job["max_minutes"] = json!(0));
    assert!(over.contains("its longest time passed"), "{over}");
}

/// A job for x64 has an image of its own, whichever this computer is; and on a disk whose Ubuntu starts as it does by
/// itself, its machine does.
#[test]
fn a_jobs_image_is_for_its_processor_and_its_machine_starts_as_its_disk_does() {
    let w = World::new("job-x64", &api());
    let site = Site::new(&w);
    w.ends("100");
    let kept = || std::fs::read_dir(w.folder.join("images/h1")).into_iter().flatten().flatten().filter(|e| e.path().extension().is_some_and(|x| x == "img")).count();
    let rosetta = || std::fs::read_to_string(w.at("rosetta")).unwrap();
    assert!(said(w.job(&site, "one", "api", false)).1.contains("api is there.") && rosetta() == "false");
    let (_, x64) = said(w.job_with(&site, "two", "api", false, &|job| job["x64"] = json!(true)));
    assert!(x64.contains("api is there.") && kept() == if cfg!(target_arch = "x86_64") { 1 } else { 2 }, "{x64}");
    // (On another processor than its own, by Rosetta.)
    assert_eq!(rosetta(), (!cfg!(target_arch = "x86_64")).to_string());
    let disk = w.folder.join("ubuntu.systemd.ext4");
    std::fs::write(&disk, "").unwrap();
    std::fs::remove_file(w.at("boots")).unwrap();
    let (_, systemd) = said(w.job_with(&site, "three", "api", false, &|job| (job["disk"], job["own"]["bases"]) = (json!(disk), json!({ "ubuntu-26.04": disk }))));
    let boots = std::fs::read_to_string(w.at("boots")).unwrap();
    assert!(systemd.contains("api is there.") && boots.lines().count() == 2 && boots.lines().all(|b| b == "\"systemd\""), "{boots} {systemd}");
}

/// A Mac's job whose image is on an older macOS: that is made first, its steps said, and then the image on it.
#[test]
fn a_macs_job_waits_for_the_older_macos_its_image_is_on() {
    let w = World::new("job-older", &[(".gitlab/images/old/Dockerfile", "FROM superci/macos-26-base\nRUN one\n")]);
    let site = Site::new(&w);
    let base = w.folder.join("macos/macos-26/25G83-2");
    let made = base.with_extension("make");
    std::fs::create_dir_all(&made).unwrap();
    let held = std::fs::File::create(made.join("lock")).unwrap();
    held.lock().unwrap();
    w.ends("0");
    let ticket = site.gitlab();
    let child = w.job_with(&site, "one", "old", true, &|job| job["own"]["jit"] = json!(ticket));
    for (log, step) in [("Installing macOS: 10%.\n", "Installing macOS: 10%."), ("Installing macOS: 10%.\nSetting macOS up.\n  screen: Country\n", "Setting macOS up."), ("Setting macOS up.\nPutting GitHub's tools in.\n", "Putting GitHub's tools in.")] {
        std::fs::write(made.join("make.log"), log).unwrap();
        waits(step, || w.state("one")["progress"]["said"] == step);
        assert_eq!((w.state("one")["state"].as_str(), w.state("one")["progress"]["image"].as_str()), (Some("making"), Some("macos-26")));
    }
    // It is there: one that is not the newest macOS is on the disk as that is.
    std::fs::create_dir_all(&base).unwrap();
    for f in std::fs::read_dir(w.mac()).unwrap().flatten() { if f.file_name() != "ready" { std::fs::copy(f.path(), base.join(f.file_name())).unwrap(); } }
    std::fs::write(base.join("ready"), "").unwrap();
    std::fs::remove_dir_all(&made).unwrap();
    drop(held);
    let (ok, ran) = said(child);
    assert!(ok && ran.contains("old is there."), "{ran}");
    // (In its log at GitLab, said once, however many steps there were.)
    let log = site.0.lock().unwrap().log.clone();
    assert_eq!(log.matches("macos-26 is being made first").count(), 1, "{log}");
    // One nobody knows how to make.
    std::fs::write(w.folder.join("status.json"), json!({ "makes": { "macos": { "bases": { "macos-26": w.folder.join("macos/macos-26/odd"), "macos-27": w.mac() }, "cpu": 2, "memory_mb": 4096, "places": 1 } } }).to_string()).unwrap();
    let (ok, odd) = w.says(&["build", "old"]);
    assert!(!ok && odd.contains("This computer could not make macos-26: ") && odd.contains("it is no macOS SuperCI knows"), "{odd}");
    // And a Mac's image whose files are not all there, once what was made on it is gone.
    std::fs::remove_dir_all(w.folder.join("images/superci")).unwrap();
    std::fs::write(w.folder.join("status.json"), json!({ "makes": { "macos": { "bases": { "macos-26": base }, "cpu": 2, "memory_mb": 4096, "places": 1 } } }).to_string()).unwrap();
    std::fs::remove_file(base.join("aux.img")).unwrap();
    let (ok, half) = w.says(&["build", "old"]);
    assert!(!ok && half.contains("This computer could not make ") && half.contains(": its disk: "), "{half}");
}

/// On a computer that is no Mac, with nothing standing in for one, a Mac's image is neither made nor looked into.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_macs_image_is_made_and_looked_into_on_a_mac_alone() {
    let w = World::new("no-mac", &[(".github/images/ios/Dockerfile", "FROM superci/macos-27-base\nRUN one\n")]);
    let bare = |what: &str| said(w.images(&[what, "ios"]).env("SUPERCI_HOST_BOOT", "").spawn().unwrap());
    let (ok, no) = bare("build");
    assert!(!ok && no.contains("macOS images are made on a Mac"), "{no}");
    assert!(w.says(&["build", "ios"]).0);
    let (ok, no) = bare("shell");
    assert!(!ok && no.contains("macOS images are looked into on a Mac"), "{no}");
}

/// Two that find none being made at the same moment: the second waits for the first's, or takes what is there by then.
#[test]
fn one_of_two_that_ask_at_the_same_moment_makes_the_image() {
    let w = World::new("two", &api());
    assert!(w.says(&["build", "api"]).0);
    let image = std::fs::read_dir(w.folder.join("images/here")).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "img")).unwrap();
    let (lock, about, aside) = (image.with_extension("lock"), image.with_extension("json"), w.top.join("aside"));
    let which = || std::os::unix::fs::MetadataExt::ino(&image.metadata().unwrap());
    let first = which();
    // Another holds the lock beside it: one that builds waits there. (It opens it anew, which its date says.)
    let second = || {
        let held = std::fs::File::create(&lock).unwrap();
        held.lock().unwrap();
        held.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
        let child = w.images(&["build", "api"]).spawn().unwrap();
        waits("it does not ask for the lock", || lock.metadata().unwrap().modified().unwrap().elapsed().is_ok_and(|a| a < Duration::from_secs(600)));
        std::thread::sleep(Duration::from_millis(100));
        (held, child)
    };
    std::fs::rename(&about, &aside).unwrap();
    let (held, child) = second();
    std::fs::rename(&aside, &about).unwrap();
    drop(held);
    let (ok, there) = said(child);
    assert!(ok && there.contains("api is there") && which() == first, "{there}");
    // The other is at it by then, and ends without having made it: then this one does.
    assert!(w.says(&["delete", "api"]).0);
    let (held, mut child) = second();
    let made = image.with_extension("make");
    let _ = std::fs::remove_dir_all(&made);
    std::fs::create_dir_all(&made).unwrap();
    let its = std::fs::File::create(made.join("lock")).unwrap();
    its.lock().unwrap();
    drop(held);
    std::thread::sleep(Duration::from_secs(1));
    assert!(child.try_wait().unwrap().is_none() && !made.join("order.json").exists());
    drop(its);
    let (ok, anew) = said(child);
    assert!(ok && anew.contains("api 1/2") && anew.contains("api is there"), "{anew}");
}

/// Every step of an image's making that can fail (see the program's `faults`), failing in turn, each on a computer of its
/// own: what failed is said, nothing panics, and the
/// next build has the image whole.
#[test]
fn every_step_of_an_images_making_failing_is_said_and_the_next_build_has_it() {
    type Faults<'a> = &'a [(&'a str, &'a str)];
    // On Linux, with a shell in it after.
    let linux = |faults: Faults| {
        let w = World::new("fails", &api());
        let mut all = String::new();
        // (What it is made on not there yet, by a service: made first.)
        std::fs::remove_file(w.folder.join("status.json")).unwrap();
        let (disk, faults) = (w.folder.join("ubuntu.ext4").display().to_string(), faults.to_vec());
        let faults = [faults, vec![("SUPERCI_HOST_DISK", disk.as_str())]].concat();
        for args in [&["build", "api"][..], &["shell", "api"], &["build", "api"]] { all += &said(w.images(args).envs(faults.iter().copied()).spawn().unwrap()).1 }
        let (ok, whole) = said(w.images(&["build", "api"]).env("SUPERCI_HOST_DISK", &disk).spawn().unwrap());
        assert!(ok && w.list().iter().any(|i| i["name"] == "api"), "{faults:?}: {whole}\nbefore: {all}");
        all
    };
    // On a Mac, with an Xcode from Apple's file and from an app.
    let mac = |faults: Faults| {
        let w = World::new("fails-mac", &[(".github/images/ios/Dockerfile", "FROM superci/macos-27-base\nCOPY --from=mac Xcode_27.3.app /Applications/Xcode_27.3.app\nRUN one\n")]);
        let tools = w.tools();
        std::fs::create_dir_all(w.top.join("Applications")).unwrap();
        for (at, v) in [("in/Xcode.app", "27.3"), ("in/Xcode-26.app", "26.3")] { w.app(&w.top.join(at), v) }
        std::fs::write(w.top.join("Xcode_27.3.xip"), w.top.join("in/Xcode.app").display().to_string()).unwrap();
        let run = |mut c: Command, faults: Faults| said(c.env("SUPERCI_HOST_TOOLS", &tools).envs(faults.iter().copied()).spawn().unwrap());
        let add = |from: &str, faults: Faults| run(w.command(&["xcodes", "add", &w.top.join(from).display().to_string(), &format!("--folder={}", w.folder.display())]), faults);
        let mut all = String::new();
        for from in ["Xcode_27.3.xip", "in/Xcode-26.app"] {
            all += &add(from, faults).1;
            let (ok, there) = add(from, &[]);
            assert!(ok || there.contains("is on this Mac already"), "{faults:?}: {there}\nbefore: {all}");
        }
        all += &run(w.images(&["build", "ios"]), faults).1;
        let (ok, whole) = run(w.images(&["build", "ios"]), &[]);
        assert!(ok && w.list().iter().any(|i| i["name"] == "ios" && i["xcodes"] == json!(["27.3"])), "{faults:?}: {whole}\nbefore: {all}");
        all
    };
    // Two jobs given by their sites, GitHub's with an image of its own and GitLab's on its computer's disk: each job's
    // process ends, and the next job of the same image is done.
    let jobs = |faults: Faults| {
        let w = World::new("fails-jobs", &api());
        let site = Site::new(&w);
        let at = site.0.lock().unwrap().at.clone();
        std::fs::write(w.at("site"), at).unwrap();
        w.ends("100");
        let run = |mut c: Command, faults: Faults| said(c.envs(faults.iter().copied()).spawn().unwrap()).1;
        let mut all = run(w.job_command(&site, "one", "api", false, &|_| {}), faults);
        let ticket = site.gitlab();
        w.ends("0");
        all += &run(w.job_command(&site, "two", "ubuntu-26.04", false, &|job| job["own"]["jit"] = json!(ticket)), faults);
        w.ends("100");
        w.slim();
        all += &run(w.job_command(&site, "small", "ubuntu-slim", false, &|_| {}), faults);
        assert!(run(w.job_command(&site, "small-again", "ubuntu-slim", false, &|_| {}), &[]).contains("ubuntu-slim is there."), "{faults:?}: {all}");
        let next = run(w.job_command(&site, "three", "api", false, &|_| {}), &[]);
        assert!(next.contains("api is there.") && next.contains("The job's VM ended."), "{faults:?}: {next}\nbefore: {all}");
        all
    };
    let dir = std::env::temp_dir().join(format!("superci-host-steps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let flows: [&(dyn Fn(Faults) -> String + Sync); 3] = [&linux, &mac, &jobs];
    let mut steps: Vec<(usize, String)> = vec![];
    for (n, flow) in flows.iter().enumerate() {
        let list = dir.join(format!("steps-{n}"));
        flow(&[("SUPERCI_HOST_FAULTS", list.to_str().unwrap())]);
        for step in std::fs::read_to_string(&list).unwrap().lines() { if !steps.iter().any(|(_, s)| s == step) { steps.push((n, step.to_string())) } }
    }
    assert!(["images.rs", "xcodes.rs", "by_hand.rs"].iter().all(|f| steps.iter().any(|(_, s)| s.contains(f))), "{steps:?}");
    let next = Mutex::new(steps.iter());
    std::thread::scope(|s| for _ in 0..6 {
        s.spawn(|| loop {
            let Some((n, step)) = next.lock().unwrap().next() else { break };
            let file = dir.join(superci_core::crypto::random_id(8));
            let said = flows[*n](&[("SUPERCI_HOST_FAULTS", file.to_str().unwrap()), ("SUPERCI_HOST_FAULT", step)]);
            assert!(std::fs::read_to_string(&file).unwrap().lines().any(|l| l == format!("failed {step}")), "{step} did not fail: {said}");
            assert!(!said.contains("panicked"), "{step}: {said}");
            // (Said why; or made all the same; or an Xcode whose bytes ended early, which its VM says, and the one here goes off at.)
            assert!(said.contains("as the test asked") || said.matches("api is there").count() == [3, 0, 1][*n] || said.contains("went off at this line (COPY --from=mac"), "{step} is not said: {said}");
        });
    });
    std::fs::remove_dir_all(&dir).unwrap();
}
