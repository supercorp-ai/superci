//! `superci hosts serve`: this computer as a runner of the CI. It joins by a code a signed-in person approves, keeps
//! the host key it is given (and nothing else: no cloud or GitHub sign-in), and from then on only asks the control
//! plane, over outgoing connections.
use crate::commands::{Args, Done, Fail};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

type Result<T> = std::result::Result<T, Fail>;

/// What this computer keeps once joined, in `host.json` in its folder (only its owner may read it).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Kept { pub plane: String, pub host: String, pub runner: String, pub key: String }

/// The folder a computer's runner keeps its things in: `--folder`, else `host` in SuperCI's folder.
pub fn folder(args: &Args) -> Option<PathBuf> { args.get("folder").map(PathBuf::from).or_else(|| crate::store::root().map(|r| r.join("host"))) }

/// What was kept, if this computer joined.
pub fn kept(folder: &Path) -> Option<Kept> { std::fs::read_to_string(folder.join("host.json")).ok().and_then(|t| serde_json::from_str(&t).ok()) }

fn keep(folder: &Path, k: &Kept) -> Result<()> {
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let file = folder.join("host.json");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)] std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    std::io::Write::write_all(&mut o.open(&file).map_err(|e| format!("{}: {e}", file.display()))?, serde_json::to_string(k).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
    Ok(())
}

/// How long to wait between two asks (`SUPERCI_HOST_EVERY_MS` in tests), else `default_s`.
fn every(default_s: u64) -> Duration { Duration::from_millis(std::env::var("SUPERCI_HOST_EVERY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(default_s * 1000)) }

/// What this computer is: its name, system, CPUs and memory, and this SuperCI's version.
pub fn machine(name: Option<&str>) -> Value {
    let host = name.map(str::to_string).or_else(|| std::process::Command::new("hostname").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())).filter(|n| !n.is_empty()).unwrap_or_else(|| "computer".into());
    let os = if cfg!(target_os = "macos") { "macos" } else { "linux" };
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    json!({ "name": host.chars().take(64).collect::<String>(), "os": os, "arch": arch, "cpus": cpus, "memory_mb": memory_mb(), "version": env!("CARGO_PKG_VERSION") })
}

/// The computer's memory in MB.
fn memory_mb() -> u64 {
    if cfg!(target_os = "macos") {
        return std::process::Command::new("sysctl").args(["-n", "hw.memsize"]).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()).map_or(1024, |b| b >> 20)
    }
    std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| m.lines().find_map(|l| l.strip_prefix("MemTotal:").and_then(|r| r.trim().trim_end_matches("kB").trim().parse::<u64>().ok()))).map_or(1024, |kb| kb >> 10)
}

fn agent() -> ureq::Agent { ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(10))).build().into() }

/// A request to the control plane: its status and JSON (none when it is not).
fn ask(plane: &str, path: &str, key: Option<&str>, body: &Value) -> std::result::Result<(u16, Value), String> {
    let mut r = agent().post(&format!("{plane}{path}")).header("content-type", "application/json");
    if let Some(k) = key { r = r.header("authorization", &format!("Bearer {k}")) }
    let mut r = r.send(body.to_string()).map_err(|e| e.to_string())?;
    let status = r.status().as_u16();
    Ok((status, serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default()))
}

/// Joins: asks for a code, says it, and waits (ten minutes at most) for a person to approve it.
fn join(plane: &str, name: Option<&str>, say: &mut dyn FnMut(&str)) -> Result<Kept> {
    let (status, got) = ask(plane, "/hosts/join", None, &machine(name)).map_err(|e| format!("The control plane at {plane} did not answer: {e}"))?;
    if status != 200 { return Err(Fail::Failed(got["error"].as_str().map_or_else(|| format!("The control plane at {plane} answered {status}: is it a SuperCI control plane of this version?"), str::to_string))) }
    let (code, device) = (got["code"].as_str().unwrap_or_default().to_string(), got["device"].as_str().unwrap_or_default().to_string());
    say(&format!("Approve this computer with the code {code}: on the dashboard (Providers → Your own computer), or `superci hosts approve {code}`."));
    loop {
        std::thread::sleep(every(got["poll_s"].as_u64().unwrap_or(5)));
        match ask(plane, "/hosts/join/poll", None, &json!({ "code": code, "device": device })) {
            Ok((200, k)) => return Ok(Kept { plane: plane.to_string(), host: k["host"].as_str().unwrap_or_default().into(), runner: k["runner"].as_str().unwrap_or_default().into(), key: k["key"].as_str().unwrap_or_default().into() }),
            Ok((202, _)) | Err(_) => {}
            Ok((_, e)) => return Err(Fail::Failed(format!("{}. Run `superci hosts serve` again for a new code.", e["error"].as_str().unwrap_or("The code is not waiting any more").trim_end_matches('.')))),
        }
    }
}

/// `superci hosts serve [--plane=URL] [--name=NAME] [--folder=DIR]`: joins once, then stays: says it is there,
/// until it is removed from the CI.
pub fn serve(args: &Args, say: &mut dyn FnMut(&str)) -> Result<Done> {
    let Some(folder) = folder(args) else { return Err(Fail::Failed("No folder to keep this computer's key in: set --folder or SUPERCI_HOME.".into())) };
    let given = args.get("plane").map(|p| p.trim_end_matches('/').to_string());
    if given.as_deref().is_some_and(|p| !(p.starts_with("https://") || p.starts_with("http://127.0.0.1") || p.starts_with("http://localhost"))) { return Err(Fail::Usage("--plane is the control plane's address: https://….".into())) }
    let k = match kept(&folder) {
        Some(k) if given.as_ref().is_none_or(|g| *g == k.plane) => k,
        Some(k) => return Err(Fail::Failed(format!("This computer runs jobs for {} already. `superci hosts delete {} --confirm` there first, or another --folder.", k.plane, k.host))),
        None => {
            let Some(plane) = given else { return Err(Fail::Usage("Say which control plane: `superci hosts serve --plane=https://…` (the command on its dashboard page, Providers → Your own computer).".into())) };
            let k = join(&plane, args.get("name"), say)?;
            keep(&folder, &k)?;
            k
        }
    };
    say(&format!("This computer is {} in {}, at {}.", k.host, k.runner, k.plane));
    let mut down = false;
    loop {
        match ask(&k.plane, "/hosts/hello", Some(&k.key), &json!({})) {
            Ok((200, _)) => down = false,
            Ok((401, _)) => {
                let _ = std::fs::remove_file(folder.join("host.json"));
                return Err(Fail::Failed("This computer was removed from the CI: its key is forgotten here. `superci hosts serve --plane=…` joins it again.".into()))
            }
            // (Not reached: said once, and asked again.)
            Ok((status, _)) => { if !down { say(&format!("The control plane answered {status}; asking again.")) } down = true }
            Err(e) => { if !down { say(&format!("The control plane did not answer ({e}); asking again.")) } down = true }
        }
        std::thread::sleep(every(30));
    }
}
