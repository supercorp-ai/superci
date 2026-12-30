//! What SuperCI sends a cloud to run there, started here from the very bytes sent, before the cloud's recorded answer is
//! given. A recording says how the cloud answered once, not whether it would take what is sent now: a control plane's
//! script that declared one name twice was answered as uploaded in every test, and refused by Cloudflare itself
//! (0.29.0 to 0.32.0). So a Worker's script is loaded by Cloudflare's own runtime, a Lambda package is unpacked and its
//! program started as Lambda starts it, and what a Modal sandbox is given is taken in by the sandbox's own command.
//! Each says why it is refused, or nothing. A program for another kind of machine than this one is not started, only
//! held to being for the machine it is sent to.
use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::Value;

use crate::worker::WRANGLER;

/// The machines programs are sent to, as an ELF file names them.
const X64: u8 = 62;
const ARM64: u8 = 183;
/// This one, where Linux's programs run.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
const HERE: Option<u8> = Some(X64);
#[cfg(all(target_os = "linux", target_arch = "aarch64"))]
const HERE: Option<u8> = Some(ARM64);
#[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
const HERE: Option<u8> = None;

/// How long what was sent may take to start.
const TIME: Duration = Duration::from_secs(30);

/// A folder of its own for one check, gone after it.
struct Folder(PathBuf);
impl Folder {
    fn new() -> Folder {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("superci-upload-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }
    fn says(&self, file: &str) -> String { String::from_utf8_lossy(&std::fs::read(self.0.join(file)).unwrap_or_default()).into_owned() }
}
impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// The same bytes are checked once in a program: a sweep sends them hundreds of times.
fn once(sent: Vec<u8>, check: impl FnOnce() -> Option<String>) -> Option<String> {
    static CHECKED: Mutex<Vec<(Vec<u8>, Option<String>)>> = Mutex::new(Vec::new());
    let mut checked = CHECKED.lock().unwrap();
    if let Some((_, said)) = checked.iter().find(|(s, _)| *s == sent) { return said.clone() }
    let said = check();
    checked.push((sent, said.clone()));
    said
}

/// `c` started, what it writes kept in the folder (`out`, `err`), until `holds` or its end, then stopped: whether it held.
fn started(c: &mut Command, dir: &Folder, time: Duration, mut holds: impl FnMut() -> bool) -> bool {
    let to = |file: &str| File::create(dir.0.join(file)).unwrap();
    let Ok(mut child) = c.stdout(to("out")).stderr(to("err")).spawn().map_err(|e| std::fs::write(dir.0.join("err"), e.to_string())) else { return false };
    let mut held = false;
    crate::within(time, || { let ended = matches!(child.try_wait(), Ok(Some(_))); held = holds(); held || ended });
    let _ = child.kill();
    let _ = child.wait();
    held
}

/// Whether a program runs on this machine; refused when it is none for `machine`.
fn runs_here(program: &Path, machine: u8) -> Result<bool, String> {
    let name = program.file_name().unwrap().to_string_lossy().into_owned();
    let bytes = std::fs::read(program).map_err(|_| format!("there is no {name} in it"))?;
    if bytes.starts_with(b"#!") { return Ok(true) }
    if !bytes.starts_with(b"\x7fELF") || bytes.get(18) != Some(&machine) { return Err(format!("{name} is no program for the machine it is sent to")) }
    Ok(HERE == Some(machine))
}

/// One part of an uploaded script: a module's name, its type, and what it is.
pub struct Part { pub name: String, pub kind: String, pub bytes: Vec<u8> }

/// The parts of an upload (`multipart/form-data`), as they were sent.
pub fn parts(content_type: &str, body: &[u8]) -> Vec<Part> {
    let mark = format!("\r\n--{}", content_type.split_once("boundary=").map_or("", |(_, b)| b)).into_bytes();
    let body = [b"\r\n", body].concat();
    let marks: Vec<usize> = (0..body.len()).filter(|i| body[*i] == b'\r' && body[*i..].starts_with(&mark)).collect();
    marks.windows(2).filter_map(|w| {
        let part = &body[w[0] + mark.len()..w[1]];
        let at = part.windows(4).position(|w| w == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&part[..at]).into_owned();
        let kind = head.lines().find_map(|l| l.strip_prefix("Content-Type: ")).unwrap_or_default().to_string();
        Some(Part { name: head.split_once("name=\"")?.1.split('"').next().unwrap_or_default().to_string(), kind, bytes: part[at + 4..].to_vec() })
    }).collect()
}

/// What an upload says of its script (its `metadata`), and its modules, the one it starts with first.
pub fn modules(content_type: &str, body: &[u8]) -> (Value, Vec<Part>) {
    let (metadata, mut modules): (Vec<Part>, Vec<Part>) = parts(content_type, body).into_iter().partition(|p| p.name == "metadata");
    let metadata: Value = metadata.first().and_then(|m| serde_json::from_slice(&m.bytes).ok()).unwrap_or_default();
    modules.sort_by_key(|m| metadata["main_module"] != m.name.as_str());
    (metadata, modules)
}

/// Prints where the runtime (workerd) of the wrangler on PATH is.
const FIND: &str = "const fs = require('fs'), path = require('path');
for (const d of process.env.PATH.split(path.delimiter)) {
  try { console.log(require('module').createRequire(fs.realpathSync(path.join(d, 'wrangler')))('workerd').default); break } catch {}
}";

/// Cloudflare's runtime: the one the test kit's wrangler has, fetched by `npx` where it is not here yet (by one test at
/// a time: they share npx's folder), and where it is written down in `kept` for the tests after.
fn runtime(npx: &str, kept: &Path) -> Option<PathBuf> {
    let lock = File::create(format!("{}.lock", kept.display())).unwrap();
    lock.lock().unwrap();
    let was = std::fs::read_to_string(kept).ok().map(PathBuf::from).filter(|p| p.exists());
    if was.is_some() { return was }
    let o = Command::new(npx).args(["-y", "-p", WRANGLER, "node", "-e", FIND]).stdin(Stdio::null()).output().ok()?;
    let found = String::from_utf8_lossy(&o.stdout).lines().last().map(PathBuf::from).filter(|p| p.exists())?;
    std::fs::write(kept, found.to_str().unwrap()).unwrap();
    Some(found)
}

/// Why Cloudflare would not take a Worker's script as it is uploaded. (Not looked at where there is no Node; a run that
/// skips nothing fails there.)
pub fn script(content_type: &str, body: &[u8]) -> Option<String> {
    here().and_then(|workerd| script_in(&workerd, content_type, body))
}

/// Cloudflare's runtime on this computer, looked for once in a program.
fn here() -> Option<PathBuf> {
    static RUNTIME: OnceLock<Option<PathBuf>> = OnceLock::new();
    let found = RUNTIME.get_or_init(|| runtime("npx", &std::env::temp_dir().join(format!("superci-workerd-{WRANGLER}")))).clone();
    crate::needed(found, "Cloudflare's runtime (Node's npx gets it)", crate::skips())
}

/// The same, in this runtime: every module as the upload names and types it, the one it starts with first (loading it
/// runs what is at its top, the WebAssembly's start with it), and the Durable Objects it binds, each of which the script
/// must have.
fn script_in(workerd: &Path, content_type: &str, body: &[u8]) -> Option<String> {
    let (metadata, modules) = modules(content_type, body);
    let Some(main) = modules.first().filter(|m| metadata["main_module"] == m.name.as_str()) else { return Some(format!("No such module: {}", metadata["main_module"])) };
    let classes: Vec<(&str, &str)> = metadata["bindings"].as_array().into_iter().flatten().filter_map(|b| b["class_name"].as_str().map(|class| (b["name"].as_str().unwrap_or_default(), class))).collect();
    let mut sent = format!("{classes:?} {} {}", metadata["compatibility_date"], main.name).into_bytes();
    modules.iter().for_each(|m| { sent.extend(format!("\n{} {} {}\n", m.name, m.kind, m.bytes.len()).bytes()); sent.extend(&m.bytes) });
    once(sent, || {
        let dir = Folder::new();
        let listed: Result<Vec<String>, String> = modules.iter().enumerate().map(|(i, m)| {
            let kind = match m.kind.as_str() { "application/javascript+module" => "esModule", "application/wasm" => "wasm", "application/octet-stream" => "data", other => return Err(format!("{} is no module: its type is {other:?}", m.name)) };
            std::fs::write(dir.0.join(format!("m{i}")), &m.bytes).unwrap();
            Ok(format!("(name = {:?}, {kind} = embed \"m{i}\")", m.name))
        }).collect();
        let listed = match listed { Ok(listed) => listed, Err(why) => return Some(why) };
        let bound: Vec<String> = classes.iter().map(|(name, class)| format!("(name = {name:?}, durableObjectNamespace = {class:?})")).collect();
        let objects: Vec<String> = classes.iter().map(|(name, class)| format!("(className = {class:?}, uniqueKey = {name:?}, enableSql = true)")).collect();
        std::fs::write(dir.0.join("config.capnp"), format!("using Workerd = import \"/workerd/workerd.capnp\";
const config :Workerd.Config = (services = [(name = \"main\", worker = .uploaded)], sockets = [(name = \"http\", address = \"127.0.0.1:0\", http = (), service = \"main\")]);
const uploaded :Workerd.Worker = (compatibilityDate = {}, modules = [{}], bindings = [{}], durableObjectNamespaces = [{}], durableObjectStorage = (inMemory = void));
", metadata["compatibility_date"], listed.join(", "), bound.join(", "), objects.join(", "))).unwrap();
        // (It says so once it listens, which is after the script loaded; a class that is not there it only warns of, and
        // Cloudflare refuses.)
        let up = started(Command::new(workerd).args(["serve", "config.capnp", "--control-fd=1"]).current_dir(&dir.0).stdin(Stdio::null()), &dir, TIME, || dir.says("out").contains("\"listen\""));
        let said = dir.says("err");
        let missing = said.lines().find(|l| l.contains("no such Durable Object class"));
        if up { missing.map(str::to_string) } else { Some(said.trim().trim_start_matches("service main: ").to_string()) }
    })
}

/// Why Lambda would not run a function's package (a ZIP file, for arm64, on `provided.al2023`): it unpacks, each program
/// in it is one for that machine, and its `bootstrap` may be run and asks Lambda for its first request. (Lambda itself
/// takes a package whose program does not start, and fails each request: refused here at once.)
pub fn package(zip: &[u8]) -> Option<String> { once(zip.to_vec(), || package_in(zip, TIME).err()) }

fn package_in(zip: &[u8], time: Duration) -> Result<(), String> {
    let dir = Folder::new();
    let task = dir.0.join("task");
    std::fs::write(dir.0.join("package.zip"), zip).unwrap();
    let unpacked = Command::new("unzip").args(["-q", "-o", "package.zip", "-d", "task"]).current_dir(&dir.0).output().expect("unzip is here (./build.sh needs zip)");
    if !unpacked.status.success() { return Err("Could not unzip uploaded file. Please check your file, then try to upload again.".into()) }
    let bootstrap = task.join("bootstrap");
    let here = runs_here(&bootstrap, ARM64)?;
    std::fs::read_dir(&task).unwrap().map(|f| f.unwrap().path()).try_for_each(|file| -> Result<(), String> {
        let program = std::fs::read(&file).unwrap().starts_with(b"\x7fELF");
        if program { runs_here(&file, ARM64)?; }
        if (program || file == bootstrap) && std::fs::metadata(&file).unwrap().permissions().mode() & 0o555 != 0o555 { return Err(format!("{} may not be run", file.file_name().unwrap().to_string_lossy())) }
        Ok(())
    })?;
    if !here { return Ok(()) }
    let runtime = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    runtime.set_nonblocking(true).unwrap();
    let mut asked = String::new();
    let up = started(Command::new(&bootstrap).current_dir(&task).env("AWS_LAMBDA_RUNTIME_API", runtime.local_addr().unwrap().to_string()).env("LAMBDA_TASK_ROOT", &task).env("AWS_REGION", "us-east-1").stdin(Stdio::null()), &dir, time, || {
        use std::io::BufRead;
        let Ok((stream, _)) = runtime.accept() else { return false };
        stream.set_nonblocking(false).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = std::io::BufReader::new(stream).read_line(&mut asked);
        asked.contains("/2018-06-01/runtime/invocation/next")
    });
    if up { Ok(()) } else { Err(format!("bootstrap did not ask Lambda for a request: {}", dir.says("err").trim())) }
}

/// Modal's own command in a sandbox, as far as what it is given goes: a script to deploy is one Python reads, with
/// nothing left in it that SuperCI fills in (`__NAME__`).
const MODAL: &str = r#"modal() {
  [ "$1" = deploy ] || return 0
  for script; do :; done
  python3 -I -c 'import re, sys
said = open(sys.argv[1]).read()
compile(said, sys.argv[1], "exec")
left = re.search("__[A-Z][A-Z_]*__", said)
if left: sys.exit(left[0] + " was not filled in")' "$script"
}
"#;

/// Why what a Modal sandbox is given would not run there: its own command (`sh -c COMMAND`) takes its input apart and
/// deploys, `modal` answered by `MODAL` above; the control plane's program that comes beside the script starts and
/// answers in the way plane.py speaks with it.
pub fn sandbox(command: &str, input: &[u8]) -> Option<String> { sandbox_in(command, input, TIME).err() }

fn sandbox_in(command: &str, input: &[u8], time: Duration) -> Result<(), String> {
    let dir = Folder::new();
    std::fs::write(dir.0.join("input"), input).unwrap();
    std::fs::create_dir(dir.0.join("tmp")).unwrap();
    let tmp = dir.0.join("tmp");
    // (No sign-in of this computer's is in reach of a `python3` that has Modal's client.)
    let o = Command::new("sh").args(["-c", &format!("{MODAL}{}", command.replace("/tmp", tmp.to_str().unwrap()))]).current_dir(&dir.0).env("HOME", &dir.0).env_remove("MODAL_TOKEN_ID").env_remove("MODAL_TOKEN_SECRET")
        .stdin(File::open(dir.0.join("input")).unwrap()).output().unwrap();
    if !o.status.success() { return Err(String::from_utf8_lossy(&o.stderr).trim().to_string()) }
    let beside = |name: &str| Some(tmp.join(name)).filter(|p| p.exists());
    if let Some(job) = beside("superci-job") { runs_here(&job, X64)?; }
    let Some(plane) = beside("superci-plane") else { return Ok(()) };
    if !runs_here(&plane, X64)? { return Ok(()) }
    // (Its image makes it one that may be run.)
    std::fs::set_permissions(&plane, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.0.join("request"), "{\"kind\":\"request\",\"method\":\"GET\",\"url\":\"https://plane.example/health\",\"headers\":{},\"body\":\"\",\"secrets\":{}}\n").unwrap();
    let up = started(Command::new(&plane).current_dir(&dir.0).env("PLANE_ID", "uploaded").stdin(File::open(dir.0.join("request")).unwrap()), &dir, time,
        || dir.says("out").lines().next().and_then(|l| serde_json::from_str::<Value>(l).ok()).is_some_and(|said| said["type"].is_string()));
    if up { Ok(()) } else { Err(format!("superci-plane did not answer: {}", dir.says("err").trim())) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde_json::json;

    const SHORT: Duration = Duration::from_secs(3);

    /// An upload as the CLI makes one.
    fn upload(metadata: Value, modules: &[(&str, &str, &[u8])]) -> (String, Vec<u8>) {
        let mut body = format!("--b0\r\nContent-Disposition: form-data; name=\"metadata\"\r\nContent-Type: application/json\r\n\r\n{metadata}\r\n").into_bytes();
        for (name, kind, bytes) in modules {
            body.extend(format!("--b0\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{name}\"\r\nContent-Type: {kind}\r\n\r\n").bytes());
            body.extend(*bytes);
            body.extend(b"\r\n");
        }
        body.extend(b"--b0--\r\n");
        ("multipart/form-data; boundary=b0".into(), body)
    }

    const JS: &str = "application/javascript+module";
    const DATA: &str = "application/octet-stream";

    /// A script as the control plane's: a Durable Object of its own, and a file beside it.
    fn asked(script: &str, more: &[(&str, &str, &[u8])]) -> (String, Vec<u8>) {
        let mut modules = more.to_vec();
        modules.push(("index.js", JS, script.as_bytes()));
        upload(json!({ "main_module": "index.js", "compatibility_date": "2026-09-01", "bindings": [{ "type": "durable_object_namespace", "name": "PLANE", "class_name": "PlaneObject" }, { "type": "plain_text", "name": "LABEL", "text": "superci" }] }), &modules)
    }
    const OBJECT: &str = "import { DurableObject } from \"cloudflare:workers\"; export class PlaneObject extends DurableObject {} export default { fetch() { return new Response(\"ok\") } };";

    #[test]
    fn an_uploads_parts_are_read_as_they_were_sent() {
        // (What is in a part may look like the end of a line, or of its head.)
        let file = b"\r\n\r\n--b\r\n\x00\xff";
        let (kind, body) = asked("let a", &[("job.bin", DATA, file)]);
        let (metadata, modules) = modules(&kind, &body);
        assert_eq!(metadata["main_module"], "index.js");
        assert_eq!(modules.iter().map(|m| (m.name.as_str(), m.kind.as_str(), m.bytes.as_slice())).collect::<Vec<_>>(), [("index.js", JS, &b"let a"[..]), ("job.bin", DATA, &file[..])]);
        // What is none: no parts.
        assert!(parts("application/json", b"{}").is_empty() && parts(&kind, b"").is_empty());
        assert!(parts(&kind, b"--b0\r\nno end of its head\r\n--b0\r\nContent-Type: x\r\n\r\nno name\r\n--b0--\r\n").is_empty());
    }

    /// A script Cloudflare takes, and each kind it does not: a name declared twice (0.29.0 to 0.32.0), a file it imports
    /// that did not come with it, a Durable Object it does not have, a part of no known type, no script at all.
    #[test]
    fn a_script_is_refused_where_cloudflares_runtime_does_not_load_it() {
        let Some(at) = here() else { return };
        let said = |(kind, body): (String, Vec<u8>)| script_in(&at, &kind, &body);
        let job: (&str, &str, &[u8]) = ("job.bin", DATA, b"\x7fELF");
        let with = |name: &str| format!("import {name} from \"./job.bin\"; globalThis.JOB = {name}; let j = 1; {OBJECT}");
        assert_eq!(said(asked(OBJECT, &[])), None);
        assert_eq!(said(asked(&with("program"), &[job])), None);
        let refused = |upload, why: &str| { let said = said(upload).unwrap_or_default(); assert!(said.contains(why), "{why}: {said}") };
        refused(asked(&with("j"), &[job]), "Identifier 'j' has already been declared");
        refused(asked(&with("program"), &[]), "No such module \"job.bin\"");
        refused(asked("export default {}", &[]), "PlaneObject");
        refused(asked(OBJECT, &[("notes", "text/csv", b"a,b")]), "notes is no module");
        refused(upload(json!({ "main_module": "index.js" }), &[job]), "No such module: \"index.js\"");
        // (Through what the stand-in asks, the same.)
        let (kind, body) = asked(&with("j"), &[job]);
        assert!(script(&kind, &body).unwrap().contains("already been declared"));
    }

    #[test]
    fn the_runtime_is_found_once_for_every_test_and_none_is_none() {
        let dir = Folder::new();
        let kept = dir.0.join("kept");
        for npx in ["no-such-npx", "false", "echo"] { assert_eq!(runtime(npx, &kept), None, "{npx}") }
        // (Written down, but gone since: looked for again.)
        std::fs::write(&kept, "/no/such/workerd").unwrap();
        assert_eq!(runtime("false", &kept), None);
        std::fs::write(&kept, "/bin/sh").unwrap();
        assert_eq!(runtime("no-such-npx", &kept), Some("/bin/sh".into()));
    }

    /// A package of these files (whether each may be run).
    fn zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let dir = Folder::new();
        for (name, bytes, runs) in files {
            std::fs::write(dir.0.join(name), bytes).unwrap();
            std::fs::set_permissions(dir.0.join(name), std::fs::Permissions::from_mode(if *runs { 0o755 } else { 0o644 })).unwrap();
        }
        assert!(Command::new("zip").args(["-q", "p.zip"]).args(files.iter().map(|f| f.0)).current_dir(&dir.0).status().unwrap().success());
        std::fs::read(dir.0.join("p.zip")).unwrap()
    }

    #[test]
    fn a_package_is_refused_where_lambda_would_not_run_it() {
        let asks = |path: &str| format!("#!/bin/sh\ncurl -q -s http://$AWS_LAMBDA_RUNTIME_API{path}\n");
        let next = asks("/2018-06-01/runtime/invocation/next");
        let notes: (&str, &[u8], bool) = ("LICENSES", b"notes", false);
        let elf = |machine: u8| { let mut b = b"\x7fELF".to_vec(); b.resize(64, 0); b[18] = machine; b };
        assert_eq!(package_in(&zip(&[("bootstrap", next.as_bytes(), true), notes, ("mkfs.erofs", &elf(ARM64), true)]), SHORT), Ok(()));
        let refused = |zip: Vec<u8>, why: &str| { let said = package_in(&zip, SHORT).unwrap_err(); assert!(said.contains(why), "{why}: {said}") };
        refused(b"no zip".to_vec(), "Could not unzip");
        refused(zip(&[notes]), "there is no bootstrap");
        refused(zip(&[("bootstrap", next.as_bytes(), false)]), "bootstrap may not be run");
        refused(zip(&[("bootstrap", &elf(X64), true)]), "bootstrap is no program for the machine");
        refused(zip(&[("bootstrap", b"\x7fELF", true)]), "bootstrap is no program for the machine");
        refused(zip(&[("bootstrap", b"words", true)]), "bootstrap is no program for the machine");
        refused(zip(&[("bootstrap", next.as_bytes(), true), ("mkfs.erofs", &elf(X64), true)]), "mkfs.erofs is no program for the machine");
        refused(zip(&[("bootstrap", next.as_bytes(), true), ("mkfs.erofs", &elf(ARM64), false)]), "mkfs.erofs may not be run");
        // Started: ended at once, saying why; asked for something else; not one the system can start.
        refused(zip(&[("bootstrap", b"#!/bin/sh\necho 'no table' >&2\n", true)]), "did not ask Lambda for a request: no table");
        refused(zip(&[("bootstrap", asks("/health").as_bytes(), true)]), "did not ask Lambda for a request");
        refused(zip(&[("bootstrap", b"#!/no/such/shell\n", true)]), "did not ask Lambda for a request: ");
        assert!(package(b"no zip").unwrap().contains("Could not unzip"));
    }

    /// What `modal_run` gives a sandbox: its command, and its input (the script, then the files).
    fn given(script: &str, files: &[(&str, &[u8])], command: &str) -> (String, Vec<u8>) {
        let (mut takes, mut at) = (String::new(), 1);
        for (name, bytes) in files { takes += &format!("tail -c +{at} /tmp/files | head -c {} > /tmp/{name} && ", bytes.len()); at += bytes.len(); }
        let takes = if files.is_empty() { takes } else { format!("base64 -d > /tmp/files && {takes}") };
        let all: Vec<u8> = files.iter().flat_map(|(_, b)| b.iter().copied()).collect();
        (format!("IFS= read -r script && printf %s \"$script\" | base64 -d > /tmp/app.py && {takes}cd /tmp && {command}"), format!("{}\n{}", STANDARD.encode(script), STANDARD.encode(all)).into_bytes())
    }

    #[test]
    fn what_a_sandbox_is_given_is_refused_where_it_would_not_run() {
        let run = |(command, input): (String, Vec<u8>)| sandbox_in(&command, &input, SHORT);
        let deploy = "modal deploy --strategy=recreate app.py";
        let plane: &[u8] = b"#!/bin/sh\nread -r asked\necho '{\"type\":\"ask\"}'\n";
        assert_eq!(run(given("x = 1", &[], deploy)), Ok(()));
        assert_eq!(run(given("x = 1", &[("superci-plane", plane), ("superci-job", b"#!/bin/sh\n")], deploy)), Ok(()));
        // (Nothing deployed: its script is nobody's to read.)
        assert_eq!(run(given("__NAME__ = = 1", &[], "modal app stop --yes superci-plane-x || true")), Ok(()));
        let refused = |given, why: &str| { let said = run(given).unwrap_err(); assert!(said.contains(why), "{why}: {said}") };
        refused(given("x = = 1", &[], deploy), "SyntaxError");
        refused(given("NAME = \"__NAME__\"", &[], deploy), "__NAME__ was not filled in");
        refused(given("x = 1", &[("superci-job", b"words")], deploy), "superci-job is no program for the machine");
        refused(given("x = 1", &[("superci-plane", b"words")], deploy), "superci-plane is no program for the machine");
        refused(given("x = 1", &[("superci-plane", b"#!/bin/sh\necho 'no Dict' >&2\necho words\n")], deploy), "superci-plane did not answer: no Dict");
        refused(given("x = 1", &[("superci-plane", b"#!/bin/sh\necho '{}'\n")], deploy), "superci-plane did not answer");
        let (command, input) = given("x = = 1", &[], deploy);
        assert!(sandbox(&command, &input).unwrap().contains("SyntaxError"));
    }
}
