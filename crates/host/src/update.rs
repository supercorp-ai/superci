//! This program moved to its control plane's version (newer or older): the release's file for this computer, checked
//! by the signature the release gives beside it (made with SuperCI's release key, which this program carries: a file
//! from anywhere else is never run), put in this program's place. `serve` then starts it in its own place
//! (the same process), which takes on the jobs still running: each job's VM runs on in its own process, on the
//! version it started with.
use crate::faults::Step;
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
#[cfg(windows)]
const OS: &str = "windows";
#[cfg(not(any(target_os = "macos", windows)))]
const OS: &str = "linux";
#[cfg(target_arch = "aarch64")]
const CPU: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))]
const CPU: &str = "x64";

/// The public half of the key SuperCI's releases of this program are signed with (P-256, SEC1), as the release
/// workflow signs them (`openssl dgst -sha256 -sign`, in base64 beside each file as `.sig`).
const SIGNED_BY: &str = "04905a809256d497a477fa82a4bf3e3364a5dacded3e7e04518d6948d9858ebe9d51ef5eb06b058b4a0b0e830ca434c8861129de73c2458e0ce3ca371bf1f15ad1";
#[cfg(debug_assertions)]
fn signed_by() -> String { std::env::var("SUPERCI_HOST_SIGNED_BY").ok().filter(|k| !k.is_empty()).unwrap_or(SIGNED_BY.into()) }
#[cfg(not(debug_assertions))]
fn signed_by() -> String { SIGNED_BY.into() }

/// Whether `body` is signed with SuperCI's release key: `sig`, a DER signature in base64.
fn signed(body: &[u8], sig: &[u8]) -> bool {
    use base64::Engine;
    use p256::ecdsa::signature::Verifier;
    let hex = signed_by();
    let key: Vec<u8> = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let (Ok(key), Ok(sig)) = (p256::ecdsa::VerifyingKey::from_sec1_bytes(&key), base64::engine::general_purpose::STANDARD.decode(String::from_utf8_lossy(sig).trim())) else { return false };
    // (OpenSSL's signatures as they are, or their low-S twin: the same signature.)
    p256::ecdsa::Signature::from_der(&sig).is_ok_and(|sig| key.verify(body, &sig.normalize_s().unwrap_or(sig)).is_ok())
}

/// The release file's name for this computer: `superci-host-<system>-<cpu>`, as npm's packages name them (`.exe` on
/// Windows).
pub fn file() -> String { format!("superci-host-{OS}-{CPU}{}", std::env::consts::EXE_SUFFIX) }

pub fn download(version: &str, asset: &str) -> Result<Vec<u8>, String> {
    if version.is_empty() || !version.chars().all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c)) { return Err(format!("{version:?} is not a version")) }
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(120)))
        // (A new connection for each of its two files: one the server closed after the first is never taken again.)
        .max_idle_connections(0).build().into();
    let url = format!("{}/v{version}/{}", releases(), asset);
    let get = |url: &str, most: u64| -> Result<Vec<u8>, String> {
        let mut r = agent.get(url).call().step().map_err(|e| format!("{url}: {e}"))?;
        r.body_mut().with_config().limit(most).read_to_vec().step().map_err(|e| format!("{url}: {e}"))
    };
    let sig = get(&format!("{url}.sig"), 4096).step()?;
    let body = get(&url, 256 << 20).step()?;
    if !signed(&body, &sig) { return Err(format!("{url} is not signed with SuperCI's release key")) }
    Ok(body)
}

/// Puts `version`'s program in `exe`'s place; why not, when it was not.
pub fn fetch(version: &str, exe: &Path) -> Result<(), String> {
    let body = download(version, &file())?;
    // Stage both files on this filesystem. Keep the executable at its normal path until the last rename,
    // including across a failed download, a full disk or a service restart during the update.
    let stage = exe.with_extension(format!("update-{}", std::process::id()));
    std::fs::create_dir(&stage).step().map_err(|e| format!("{}: {e}", stage.display()))?;
    let replace = || -> Result<(), String> {
        let new = stage.join("new");
        std::fs::write(&new, &body).step().map_err(|e| format!("{}: {e}", new.display()))?;
        crate::os::executable(&new).step().map_err(|e| e.to_string())?;
        // (The one running kept as the previous: a second name for it, then the new one over its own. On Windows a
        // running program's file cannot be replaced, only renamed: renamed away, the new one put in its place.)
        #[cfg(unix)]
        {
            let old = stage.join("old");
            std::fs::hard_link(exe, &old).step().map_err(|e| e.to_string())?;
            std::fs::rename(&old, exe.with_extension("previous")).step().map_err(|e| e.to_string())?;
        }
        #[cfg(windows)]
        {
            let previous = exe.with_extension("previous");
            let _ = std::fs::remove_file(&previous);
            std::fs::rename(exe, &previous).step().map_err(|e| e.to_string())?;
        }
        std::fs::rename(&new, exe).step().map_err(|e| format!("{}: {e}", exe.display()))
    };
    let result = replace();
    let _ = std::fs::remove_dir_all(stage);
    result
}
