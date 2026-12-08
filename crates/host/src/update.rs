//! This program moved to its control plane's version (newer or older): the release's file for this computer, checked
//! by the SHA-256 the release gives beside it, put in this program's place. `serve` then starts it in its own place
//! (the same process), which takes on the jobs still running: each job's VM runs on in its own process, on the
//! version it started with.
use crate::faults::Step;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;

/// Where the releases' files are (a debug build may be pointed elsewhere, for its tests).
const RELEASES: &str = "https://github.com/supercorp-ai/superci/releases/download";
#[cfg(debug_assertions)]
fn releases() -> String { std::env::var("SUPERCI_HOST_RELEASES").ok().filter(|r| !r.is_empty()).unwrap_or(RELEASES.into()) }
#[cfg(not(debug_assertions))]
fn releases() -> String { RELEASES.into() }

#[cfg(target_os = "macos")]
const OS: &str = "darwin";
#[cfg(not(target_os = "macos"))]
const OS: &str = "linux";
#[cfg(target_arch = "aarch64")]
const CPU: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))]
const CPU: &str = "x64";

/// The release file's name for this computer: `superci-host-<system>-<cpu>`, as npm's packages name them.
pub fn file() -> String { format!("superci-host-{OS}-{CPU}") }

/// Puts `version`'s program in `exe`'s place; why not, when it was not.
pub fn fetch(version: &str, exe: &Path) -> Result<(), String> {
    if version.is_empty() || !version.chars().all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c)) { return Err(format!("{version:?} is not a version")) }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(120))).build().into();
    let url = format!("{}/v{version}/{}", releases(), file());
    let get = |url: &str, most: u64| -> Result<Vec<u8>, String> {
        let mut r = agent.get(url).call().step().map_err(|e| format!("{url}: {e}"))?;
        r.body_mut().with_config().limit(most).read_to_vec().step().map_err(|e| format!("{url}: {e}"))
    };
    let sum = String::from_utf8_lossy(&get(&format!("{url}.sha256"), 4096).step()?).split_whitespace().next().unwrap_or_default().to_ascii_lowercase();
    let body = get(&url, 256 << 20).step()?;
    if format!("{:x}", Sha256::digest(&body)) != sum { return Err(format!("{url} is not the file its checksum names")) }
    let new = exe.with_extension("new");
    std::fs::write(&new, &body).step().map_err(|e| format!("{}: {e}", new.display()))?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).step().map_err(|e| e.to_string())?;
    // (A rename: a job's process running the old file keeps it.)
    std::fs::rename(&new, exe).step().map_err(|e| format!("{}: {e}", exe.display()))
}
