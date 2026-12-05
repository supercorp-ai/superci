//! `superci-host`: this computer as a runner of a SuperCI CI. Small and on its own (no dashboard, no control planes
//! inside), so it fits small machines. It joins by a code a signed-in person approves, keeps the host key it is given
//! (and nothing else: no cloud or GitHub sign-in), and from then on only asks the control plane, over outgoing
//! connections. Computers are managed from `superci hosts …`.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

const HELP: &str = "superci-host — runs a SuperCI CI's jobs on this computer, each in a fresh VM of its own.

  superci-host serve [--plane=URL] [--name=NAME] [--folder=DIR]

serve   Shows a code, waits for its approval (on the dashboard: Providers → Your own computer, or
        `superci hosts approve CODE`), then runs jobs. It keeps only its own key, in --folder (else
        ~/.superci/host): no cloud or GitHub sign-in.

  --version  This program's version.

Status: 0 done · 1 failed · 2 not a command";

/// How it ended: not a whole command (2), or failed (1).
#[derive(Debug, PartialEq)]
enum Fail { Usage(String), Failed(String) }

type Result<T> = std::result::Result<T, Fail>;

/// The words and `--flag=value`s it was given.
struct Args { words: Vec<String>, flags: HashMap<String, String> }

impl Args {
    fn of(given: impl IntoIterator<Item = String>) -> Args {
        let (mut words, mut flags) = (vec![], HashMap::new());
        for a in given {
            match a.strip_prefix("--") {
                Some(f) => { let (k, v) = f.split_once('=').unwrap_or((f, "")); flags.insert(k.to_string(), v.to_string()); }
                None => words.push(a),
            }
        }
        Args { words, flags }
    }
    fn get(&self, flag: &str) -> Option<&str> { self.flags.get(flag).map(String::as_str).filter(|v| !v.is_empty()) }
}

/// What this computer keeps once joined, in `host.json` in its folder (only its owner may read it).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Kept { plane: String, host: String, runner: String, key: String }

/// The folder this computer's runner keeps its things in: `--folder`, else `host` in SuperCI's folder.
fn folder(args: &Args) -> Option<PathBuf> {
    let var = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    args.get("folder").map(PathBuf::from).or_else(|| var("SUPERCI_HOME").or_else(|| var("HOME").map(|h| h.join(".superci"))).map(|r| r.join("host")))
}

/// What was kept, if this computer joined.
fn kept(folder: &Path) -> Option<Kept> { std::fs::read_to_string(folder.join("host.json")).ok().and_then(|t| serde_json::from_str(&t).ok()) }

fn keep(folder: &Path, k: &Kept) -> Result<()> {
    let failed = |e: std::io::Error| Fail::Failed(format!("{}: {e}", folder.display()));
    std::fs::create_dir_all(folder).map_err(failed)?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)] std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(folder.join("host.json")).map_err(failed)?, serde_json::to_string(k).unwrap_or_default().as_bytes()).map_err(failed)
}

/// How long to wait between two asks (`SUPERCI_HOST_EVERY_MS` in tests), else `default_s`.
fn every(default_s: u64) -> Duration { Duration::from_millis(std::env::var("SUPERCI_HOST_EVERY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(default_s * 1000)) }

/// This computer's system and architecture, as the control plane says them.
#[cfg(target_os = "macos")] const OS: &str = "macos";
#[cfg(not(target_os = "macos"))] const OS: &str = "linux";
#[cfg(target_arch = "aarch64")] const ARCH: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))] const ARCH: &str = "x64";

/// What this computer is: its name (`--name`, else its host name), system, CPUs and memory, and this program's version.
fn machine(name: Option<&str>) -> Value {
    let host = name.map_or_else(hostname, str::to_string);
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    json!({ "name": host.chars().take(64).collect::<String>(), "os": OS, "arch": ARCH, "cpus": cpus, "memory_mb": memory_mb(), "version": env!("CARGO_PKG_VERSION") })
}

/// The computer's host name (none when it cannot be read: the control plane then refuses to take it, saying so).
fn hostname() -> String { std::process::Command::new("hostname").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default() }

/// The computer's memory in MB.
#[cfg(target_os = "macos")]
fn memory_mb() -> u64 {
    std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()).unwrap_or(1 << 30) >> 20
}
#[cfg(not(target_os = "macos"))]
fn memory_mb() -> u64 {
    // (Its first line: `MemTotal:  16384 kB`.)
    std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| m.split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok())).unwrap_or(1 << 20) >> 10
}

/// A request to the control plane: its status and JSON (none when it is not).
fn ask(plane: &str, path: &str, key: Option<&str>, body: &Value) -> std::result::Result<(u16, Value), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(10))).build().into();
    let mut r = agent.post(&format!("{plane}{path}")).header("content-type", "application/json");
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    let mut r = r.send(body.to_string()).map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    Ok((status, serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default()))
}

/// Joins: asks for a code, says it, and waits (ten minutes at most) for a person to approve it.
fn join(plane: &str, name: Option<&str>) -> Result<Kept> {
    let (status, got) = ask(plane, "/hosts/join", None, &machine(name)).map_err(|e| Fail::Failed(format!("The control plane at {plane} did not answer: {e}")))?;
    if status != 200 { return Err(Fail::Failed(got["error"].as_str().map_or_else(|| format!("The control plane at {plane} answered {status}: is it a SuperCI control plane of this version?"), str::to_string))) }
    let (code, device) = (got["code"].as_str().unwrap_or_default().to_string(), got["device"].as_str().unwrap_or_default().to_string());
    println!("Approve this computer with the code {code}: on the dashboard (Providers → Your own computer), or `superci hosts approve {code}`.");
    loop {
        std::thread::sleep(every(got["poll_s"].as_u64().unwrap_or(5)));
        match ask(plane, "/hosts/join/poll", None, &json!({ "code": code, "device": device })) {
            Ok((200, k)) => return Ok(Kept { plane: plane.to_string(), host: k["host"].as_str().unwrap_or_default().into(), runner: k["runner"].as_str().unwrap_or_default().into(), key: k["key"].as_str().unwrap_or_default().into() }),
            Ok((202, _)) | Err(_) => {}
            Ok((_, e)) => return Err(Fail::Failed(format!("{}. Run `superci-host serve` again for a new code.", e["error"].as_str().unwrap_or("The code is not waiting any more").trim_end_matches('.')))),
        }
    }
}

/// `serve`: joins once, then stays: says it is there, until it is removed from the CI.
fn serve(args: &Args) -> Result<()> {
    let Some(folder) = folder(args) else { return Err(Fail::Failed("No folder to keep this computer's key in: set --folder or SUPERCI_HOME.".into())) };
    let given = args.get("plane").map(|p| p.trim_end_matches('/').to_string());
    if given.as_deref().is_some_and(|p| !(p.starts_with("https://") || p.starts_with("http://127.0.0.1") || p.starts_with("http://localhost"))) { return Err(Fail::Usage("--plane is the control plane's address: https://….".into())) }
    let k = match kept(&folder) {
        Some(k) if given.as_ref().is_none_or(|g| *g == k.plane) => k,
        Some(k) => return Err(Fail::Failed(format!("This computer runs jobs for {} already. `superci hosts delete {} --confirm` there first, or another --folder.", k.plane, k.host))),
        None => {
            let Some(plane) = given else { return Err(Fail::Usage("Say which control plane: `superci-host serve --plane=https://…` (the command on its dashboard page, Providers → Your own computer).".into())) };
            let k = join(&plane, args.get("name"))?;
            keep(&folder, &k)?;
            k
        }
    };
    println!("This computer is {} in {}, at {}.", k.host, k.runner, k.plane);
    let mut down = false;
    loop {
        match ask(&k.plane, "/hosts/hello", Some(&k.key), &json!({})) {
            Ok((200, _)) => down = false,
            Ok((401, _)) => {
                let _ = std::fs::remove_file(folder.join("host.json"));
                return Err(Fail::Failed("This computer was removed from the CI: its key is forgotten here. `superci-host serve --plane=…` joins it again.".into()))
            }
            // (Not reached: said once, and asked again.)
            Ok((status, _)) => { if !down { println!("The control plane answered {status}; asking again.") } down = true }
            Err(e) => { if !down { println!("The control plane did not answer ({e}); asking again.") } down = true }
        }
        std::thread::sleep(every(30));
    }
}

fn run(args: &Args) -> Result<()> {
    if args.flags.contains_key("version") { println!("superci-host {}", env!("CARGO_PKG_VERSION")); return Ok(()) }
    match args.words.first().map(String::as_str) {
        Some("serve") => serve(args),
        Some("help") | None => { println!("{HELP}"); Ok(()) }
        Some(other) => Err(Fail::Usage(format!("No command {other}.\n\n{HELP}"))),
    }
}

fn main() {
    match run(&Args::of(std::env::args().skip(1))) {
        Ok(()) => {}
        Err(Fail::Usage(e)) => { eprintln!("{e}"); std::process::exit(2) }
        Err(Fail::Failed(e)) => { eprintln!("{e}"); std::process::exit(1) }
    }
}
