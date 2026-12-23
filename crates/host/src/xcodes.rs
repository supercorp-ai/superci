//! The Xcodes a Mac has, for its jobs' images: those a person installed in Applications (from the App Store, or Apple's
//! site), and SuperCI's own copy of each an image was made with (`xcodes/Xcode_27.3.app` in its folder), as the App
//! Store puts a new one in the old one's place. Named by version as GitHub names its own ("26.3", "27.4_beta_2").
//! Nothing here is asked of Apple.
use crate::faults::Step;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct App { pub version: String, pub at: PathBuf }

/// What Apple signs an Xcode with: from its site, or from the App Store.
const APPLES: &str = r#"identifier "com.apple.dt.Xcode" and (anchor apple or (anchor apple generic and certificate leaf[field.1.2.840.113635.100.6.1.9]) or (anchor apple generic and certificate leaf[subject.OU] = "59GAB85EFG"))"#;

/// Where people install apps (in a debug build, `SUPERCI_HOST_APPLICATIONS` in its place).
fn applications() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(p) = std::env::var_os("SUPERCI_HOST_APPLICATIONS") { return p.into() }
    "/Applications".into()
}

/// A text a property list has under a name (Apple's own reader makes one kept in its short form readable).
fn said(list: &Path, name: &str) -> Option<String> {
    let mut text = std::fs::read(list).ok()?;
    if text.starts_with(b"bplist") { text = std::process::Command::new("/usr/bin/plutil").args(["-convert", "xml1", "-o", "-"]).arg(list).output().ok()?.stdout }
    let text = String::from_utf8_lossy(&text).into_owned();
    let after = text.split_once(&format!("<key>{name}</key>"))?.1;
    let (between, rest) = after.split_once("<string>")?;
    between.trim().is_empty().then(|| rest.split("</string>").next().unwrap_or_default().trim().to_string())
}

/// The version of the Xcode at `app`, as GitHub names it; none where it is no Xcode, or not whole. A beta's number is
/// in no file of it: it is known from the app's name, where that says it.
fn version(app: &Path) -> Option<String> {
    let inside = app.join("Contents");
    let number = said(&inside.join("version.plist"), "CFBundleShortVersionString").filter(|v| v.len() <= 12 && v.starts_with(|c: char| c.is_ascii_digit()) && v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))?;
    if !inside.join("Developer/usr/bin/xcodebuild").exists() { return None }
    if said(&inside.join("Resources/LicenseInfo.plist"), "licenseType").is_none_or(|t| t != "Beta") { return Some(number) }
    let name = app.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let n: String = name.split_once("beta").map(|(_, after)| after.trim_start_matches(['.', '_', '-', ' ']).chars().take_while(char::is_ascii_digit).collect()).unwrap_or_default();
    Some(if n.is_empty() || n == "1" { format!("{number}_beta") } else { format!("{number}_beta_{n}") })
}

/// SuperCI's own copies, in its folder.
fn copies(folder: &Path) -> PathBuf { folder.join("xcodes") }

fn apps(dir: &Path) -> Vec<PathBuf> { std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "app") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Xcode"))).collect() }

/// The Xcodes this Mac can make images with, the newest first, each version once (its own copy before the one in
/// Applications, which may be on its way to another version).
pub fn here(folder: &Path) -> Vec<App> {
    let mut all: Vec<App> = vec![];
    for at in apps(&copies(folder)).into_iter().chain(apps(&applications())) {
        // (A link to another, as GitHub's `Xcode.app` is.)
        if at.is_symlink() { continue }
        if let Some(v) = version(&at) { if !all.iter().any(|a| a.version == v) { all.push(App { version: v, at }) } }
    }
    all.sort_by(|a, b| superci_core::ours::newer(&b.version, &a.version));
    all
}

/// Their versions, looked up anew every half a minute at most.
pub fn versions(folder: &Path) -> Vec<String> {
    static KNOWN: std::sync::Mutex<Option<(Instant, Vec<String>)>> = std::sync::Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, v)) = known.as_ref().filter(|(at, _)| at.elapsed() < Duration::from_secs(30)) { let _ = at; return v.clone() }
    let v: Vec<String> = here(folder).into_iter().map(|a| a.version).collect();
    *known = Some((Instant::now(), v.clone()));
    v
}

/// What is said where a Mac has not the Xcode that is asked for ("26.3", or a major version alone).
pub fn missing(version: &str, has: &[String]) -> String {
    format!("This Mac has no Xcode {version}{}. Get it: https://superci.dev/xcode/{version}", if has.is_empty() { String::new() } else { format!(" (it has {})", has.join(", ")) })
}

/// SuperCI's own copy of an Xcode, taken where there is none: Apple's signature on it checked first. It takes no room
/// while the one in Applications is the same (APFS keeps what both hold once).
pub fn kept(folder: &Path, version: &str) -> Result<PathBuf, String> {
    let app = here(folder).into_iter().find(|a| a.version == version).ok_or_else(|| missing(version, &here(folder).into_iter().map(|a| a.version).collect::<Vec<_>>()))?;
    let to = copies(folder).join(format!("Xcode_{version}.app"));
    if app.at == to { return Ok(to) }
    let signed = std::process::Command::new("/usr/bin/codesign").arg("--verify").arg(format!("-R={APPLES}")).arg(&app.at).output().map_err(|e| format!("codesign: {e}"))?;
    if !signed.status.success() { return Err(format!("{} is not as Apple signed it ({}): install it again", app.at.display(), String::from_utf8_lossy(&signed.stderr).trim().lines().next().unwrap_or("no word from codesign"))) }
    let part = copies(folder).join(format!("{version}.copy"));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(copies(folder)).step().map_err(|e| e.to_string())?;
    let copied = std::process::Command::new("/bin/cp").args(["-c", "-R", "-p"]).arg(&app.at).arg(&part).output().map_err(|e| format!("cp: {e}"))?;
    if !copied.status.success() || self::version(&part).is_none() { let _ = std::fs::remove_dir_all(&part); return Err(format!("Xcode {version} could not be copied: {}", String::from_utf8_lossy(&copied.stderr).trim().lines().next().unwrap_or("it changed meanwhile"))) }
    // (Another image's making may have put one there meanwhile: the same.)
    if std::fs::rename(&part, &to).is_err() { let _ = std::fs::remove_dir_all(&part); }
    Ok(to)
}

/// Takes away the copies no image here was made with (`used`), once they are a day old.
pub fn tidy(folder: &Path, used: &[String]) {
    for at in std::fs::read_dir(copies(folder)).into_iter().flatten().flatten().map(|e| e.path()) {
        let old = at.metadata().and_then(|m| m.created()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(86_400));
        if old && !used.iter().any(|v| at.file_name().is_some_and(|n| n == format!("Xcode_{v}.app").as_str())) { let _ = std::fs::remove_dir_all(&at); }
    }
}

/// What is in an app, as the system's own `tar` says it, read as it is written; an end that is not a whole one is an
/// error, never an end.
struct Tar(std::process::Child);

impl Read for Tar {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = match &mut self.0.stdout { Some(o) => o.read(b)?, None => 0 };
        if n == 0 && !b.is_empty() && !self.0.wait()?.success() { return Err(std::io::Error::other("the app could not be read whole")) }
        Ok(n)
    }
}

impl Drop for Tar { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

pub fn tar(app: &Path) -> Result<Box<dyn Read + Send>, String> {
    let c = std::process::Command::new("/usr/bin/tar").args(["-c", "-f", "-", "-C"]).arg(app).arg(".").stdout(std::process::Stdio::piped()).stdin(std::process::Stdio::null()).spawn().map_err(|e| format!("tar: {e}"))?;
    Ok(Box::new(Tar(c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Xcode's few files that say what it is.
    fn app(at: &Path, version: &str, kind: &str) {
        let list = |pairs: &[(&str, &str)]| format!("<?xml version=\"1.0\"?>\n<plist version=\"1.0\">\n<dict>\n{}</dict>\n</plist>\n", pairs.iter().map(|(k, v)| format!("\t<key>{k}</key>\n\t<string>{v}</string>\n")).collect::<String>());
        for d in ["Developer/usr/bin", "Resources"] { std::fs::create_dir_all(at.join("Contents").join(d)).unwrap() }
        std::fs::write(at.join("Contents/version.plist"), list(&[("BuildVersion", "2"), ("CFBundleShortVersionString", version), ("ProductBuildVersion", "27C47")])).unwrap();
        std::fs::write(at.join("Contents/Resources/LicenseInfo.plist"), list(&[("licenseID", "EA2002"), ("licenseType", kind)])).unwrap();
        std::fs::write(at.join("Contents/Developer/usr/bin/xcodebuild"), "").unwrap();
    }

    #[test]
    fn an_xcode_is_known_by_its_own_files_and_a_betas_number_by_its_name() {
        let top = std::env::temp_dir().join(format!("superci-xcodes-{}", std::process::id()));
        let of = |name: &str, version: &str, kind: &str| { let at = top.join(name); app(&at, version, kind); super::version(&at) };
        assert_eq!(of("Xcode.app", "27.3", "GM").as_deref(), Some("27.3"));
        assert_eq!(of("Xcode-26.3.0.app", "26.3", "GM").as_deref(), Some("26.3"));
        assert_eq!(of("Xcode-beta.app", "27.4", "Beta").as_deref(), Some("27.4_beta"));
        assert_eq!(of("Xcode-27.4.0-Beta.2.app", "27.4", "Beta").as_deref(), Some("27.4_beta_2"));
        assert_eq!(of("Xcode_27.4_beta_3.app", "27.4", "Beta").as_deref(), Some("27.4_beta_3"));
        assert_eq!(of("Xcode_odd.app", "27.4; rm", "GM"), None);
        // One on its way in, with not all of it there yet.
        std::fs::remove_file(top.join("Xcode.app/Contents/Developer/usr/bin/xcodebuild")).unwrap();
        assert_eq!(super::version(&top.join("Xcode.app")), None);
        std::fs::remove_dir_all(&top).unwrap();
    }
}
