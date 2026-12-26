//! The Xcodes a Mac has, for its jobs' images: those a person installed in Applications (from the App Store, or Apple's
//! site), and SuperCI's own copy of each an image was made with (`xcodes/Xcode_27.3.app` in its folder), as the App
//! Store puts a new one in the old one's place. Named by version as GitHub names its own ("26.3", "27.4_beta_2").
//! Nothing here is asked of Apple.
use crate::faults::Step;
use serde_json::{json, Value};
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

/// One of macOS's own programs (in a debug build, a test's in its place: that name in `SUPERCI_HOST_TOOLS`).
fn tool(at: &str) -> PathBuf {
    #[cfg(debug_assertions)]
    let own = std::env::var_os("SUPERCI_HOST_TOOLS").map(|d| Path::new(&d).join(Path::new(at).file_name().unwrap_or_default())).filter(|p| p.exists());
    #[cfg(not(debug_assertions))]
    let own = None;
    own.unwrap_or(at.into())
}

/// A text a property list has under a name (Apple's own reader makes one kept in its short form readable).
fn said(list: &Path, name: &str) -> Option<String> {
    let mut text = std::fs::read(list).ok()?;
    if text.starts_with(b"bplist") { text = std::process::Command::new(tool("/usr/bin/plutil")).args(["-convert", "xml1", "-o", "-"]).arg(list).output().map(|o| o.stdout).unwrap_or_default() }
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
    Some(number + &beta(app, &['.', '_', '-', ' ']))
}

/// Which beta a file's name says it is, as GitHub names one: "Xcode-27.4.0-Beta.2.app" and Apple's own
/// "Xcode_27.4_beta_2_Apple_silicon.xip" are "_beta_2", the first is "_beta". `apart`: what stands before its number.
fn beta(file: &Path, apart: &[char]) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let n: String = name.split_once("beta").map(|(_, after)| after.trim_start_matches(apart).chars().take_while(char::is_ascii_digit).collect()).unwrap_or_default();
    if n.is_empty() || n == "1" { "_beta".into() } else { format!("_beta_{n}") }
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

static KNOWN: std::sync::Mutex<Option<(Instant, Vec<String>)>> = std::sync::Mutex::new(None);

/// Their versions, looked up anew every half a minute at most, and at once where one was put there by `xcodes add`.
pub fn versions(folder: &Path) -> Vec<String> {
    let mut known = KNOWN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if folder.join(CHANGED).exists() { *known = None }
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
    let all = here(folder);
    let app = all.iter().find(|a| a.version == version).ok_or_else(|| missing(version, &all.iter().map(|a| a.version.clone()).collect::<Vec<_>>()))?;
    let to = copies(folder).join(format!("Xcode_{version}.app"));
    if app.at == to { crate::images::used(&to); return Ok(to) }
    signed(&app.at).step()?;
    let part = copies(folder).join(format!("{version}.copy"));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(copies(folder)).step().map_err(|e| e.to_string())?;
    let copied = std::process::Command::new(tool("/bin/cp")).args(["-c", "-R", "-p"]).arg(&app.at).arg(&part).output().step().map_err(|e| format!("cp: {e}"))?;
    if !copied.status.success() || self::version(&part).is_none() { let _ = std::fs::remove_dir_all(&part); return Err(format!("Xcode {version} could not be copied: {}", String::from_utf8_lossy(&copied.stderr).trim().lines().next().unwrap_or("it changed meanwhile"))) }
    // (Its date is Apple's: from now on when it was last used, which `tidy` goes by.)
    crate::images::used(&part);
    // (Another image's making may have put one there meanwhile: the same.)
    if let Err(e) = std::fs::rename(&part, &to) {
        let _ = std::fs::remove_dir_all(&part);
        if self::version(&to).is_none() { return Err(format!("Xcode {version} could not be copied: {}: {e}", to.display())) }
    }
    Ok(to)
}

/// In this computer's folder: that its Xcodes, or those it does without, were changed by hand just now.
pub const CHANGED: &str = "xcodes-changed";
/// Those this Mac is to do without (`xcodes skip`), a version a line.
const SKIPPED: &str = "xcodes-skipped";

/// The page of one: how to get it.
fn page(version: &str) -> String { superci_core::xcodes::page(version) }

fn skipped(folder: &Path) -> Vec<String> { std::fs::read_to_string(folder.join(SKIPPED)).unwrap_or_default().lines().map(str::to_string).filter(|v| superci_core::xcodes::valid(v)).collect() }

/// The Xcodes of this Mac for its app and `xcodes list`: those it has, and those it lacks that jobs wait for (`wanted`:
/// each CI's runner here, its control plane, and what that said), without the ones it is to do without; and those other
/// Macs there have already, which jobs wait for this one with (`behind`).
pub fn status(folder: &Path, wanted: &[(String, String, Value)]) -> Value {
    let skipped = skipped(folder);
    let of = |what: &str| -> Vec<Value> {
        wanted.iter().flat_map(|(runner, plane, w)| w[what].as_array().into_iter().flatten().map(move |x| (runner, plane, x)))
            .filter(|(_, _, x)| !skipped.iter().any(|s| x["version"] == s.as_str()))
            .map(|(runner, plane, x)| { let mut x = x.clone(); (x["runner"], x["plane"]) = (json!(runner), json!(plane)); x }).collect()
    };
    json!({ "here": here(folder).iter().map(|a| json!({ "version": a.version, "at": a.at })).collect::<Vec<_>>(), "wanted": of("wanted"), "behind": of("behind"), "skipped": skipped })
}

/// `superci-host xcodes …`.
pub fn run(args: &crate::Args) -> crate::Result<()> {
    use crate::Fail;
    let folder = crate::folder(args).ok_or_else(|| Fail::Failed("Say the folder: --folder=…".into()))?;
    let word = |n: usize| args.words.get(n).map(String::as_str);
    let usage = || Fail::Usage("xcodes list | add FILE | retry VERSION | skip VERSION | unskip VERSION".into());
    if crate::os() != "macos" { return Err(Fail::Failed("Xcodes are for Macs: this computer runs no macOS jobs.".into())) }
    match (word(1), word(2)) {
        (Some("list"), None) => { list(&folder); Ok(()) }
        (Some("add"), Some(file)) => {
            let v = add(&folder, &applications(), Path::new(file), &mut |s| println!("{s}")).map_err(Fail::Failed)?;
            println!("Xcode {v} is in Applications. This Mac takes the jobs that need it from now on.");
            Ok(())
        }
        (Some(w @ ("skip" | "unskip")), Some(v)) if superci_core::xcodes::valid(v) => {
            let mut all = skipped(&folder);
            all.retain(|s| s != v);
            if w == "skip" { all.push(v.to_string()) }
            std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(folder.join(SKIPPED), all.iter().map(|v| format!("{v}\n")).collect::<String>())).and_then(|()| std::fs::write(folder.join(CHANGED), "")).map_err(|e| Fail::Failed(format!("{}: {e}", folder.display())))?;
            println!("{}", if w == "skip" { format!("This Mac does without Xcode {v}: it is asked for here no more. Its jobs go to a Mac that has it.") } else { format!("Xcode {v} is asked for on this Mac again, where jobs need it.") });
            Ok(())
        }
        (Some("retry"), Some(v)) if superci_core::xcodes::valid(v) => {
            let joined = crate::joins(&folder);
            if joined.is_empty() { return Err(Fail::Failed("This Mac is in no CI.".into())) }
            let (mut again, mut refused) = (0, vec![]);
            joined.iter().for_each(|k| {
                match crate::ask(&k.plane, "/hosts/xcodes/again", Some(&k.key), &json!({ "version": v })) {
                    Ok((200, got)) => {
                        again += got["again"].as_u64().unwrap_or(0);
                        refused.extend(got["refused"].as_array().into_iter().flatten().map(|r| r["why"].as_str().unwrap_or_default().to_string()));
                    }
                    Ok((status, got)) => refused.push(format!("the control plane at {} answered {status}{}", k.plane, got["error"].as_str().map(|e| format!(": {e}")).unwrap_or_default())),
                    Err(e) => refused.push(format!("the control plane at {} did not answer: {e}", k.plane)),
                }
            });
            let _ = std::fs::write(folder.join(CHANGED), "");
            if !refused.is_empty() { return Err(Fail::Failed(format!("{}: {}", if again > 0 { format!("{again} run again; {} not", refused.len()) } else { "Not run again".into() }, refused.join("; ")))) }
            println!("{}", match again { 0 => format!("No job this Mac stopped for want of Xcode {v} is left to run."), 1 => "1 job runs again.".into(), n => format!("{n} jobs run again.") });
            Ok(())
        }
        _ => Err(usage()),
    }
}

fn list(folder: &Path) {
    let there = here(folder);
    if there.is_empty() { println!("No Xcode in Applications. macOS jobs run without one; those that need one go elsewhere, or wait.") }
    for a in &there { println!("{:<12} {}", a.version, a.at.display()) }
    let status: Value = std::fs::read(folder.join("status.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let has: Vec<String> = there.iter().map(|a| a.version.clone()).collect();
    // (As its service heard it a minute ago at most.)
    for w in status["xcodes"]["wanted"].as_array().into_iter().flatten() {
        let Some(v) = w["version"].as_str().filter(|v| superci_core::xcodes::valid(v) && !superci_core::xcodes::there(v, &has)) else { continue };
        println!("{v:<12} missing: {}. Get it: {}", superci_core::xcodes::held_up(w), page(v));
    }
    for b in status["xcodes"]["behind"].as_array().into_iter().flatten().filter(|b| !there.iter().any(|a| b["version"] == a.version.as_str())) { println!("{}", superci_core::xcodes::behind_said(b, "this Mac")) }
}

/// The major and minor numbers of a version, to compare.
fn numbers(v: &str) -> Vec<u32> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() }

/// Puts an Xcode where jobs' images find it: from the file Apple gives (unpacked by the system's own `xip`, which
/// refuses one that is not as Apple signed it) or an app; Apple's signature on the app itself checked. `say`: how far it is.
fn add(folder: &Path, apps: &Path, file: &Path, say: &mut dyn FnMut(&str)) -> Result<String, String> {
    let file = file.canonicalize().map_err(|_| format!("{} is not there", file.display()))?;
    let kind = file.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !(kind == "xip" && file.is_file() || kind == "app" && file.is_dir()) { return Err(format!("{} is no Xcode: it is the file from Apple, such as Xcode_26.3.xip, or an Xcode.app", file.display())) }
    let work = copies(folder).join(format!("adding-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).step().map_err(|e| format!("{}: {e}", work.display()))?;
    let done = (|| {
        let app = if kind == "xip" {
            // (An Xcode is some four times its file, unpacked beside it.)
            let size = file.metadata().map(|m| m.len()).unwrap_or(0);
            let needs = (size * 5) >> 30;
            if let Some(free) = crate::free_gb(&work).filter(|f| *f < needs) { return Err(format!("this Mac has {free} GB free, and unpacking it takes {needs}. Make room first")) }
            say("Checking that it is Apple's, and unpacking it. This takes some minutes…");
            let out = std::process::Command::new(tool("/usr/bin/xip")).arg("--expand").arg(&file).current_dir(&work).stdin(std::process::Stdio::null()).output().step().map_err(|e| format!("xip: {e}"))?;
            if !out.status.success() { return Err(format!("{} could not be unpacked: {}. Download it again", file.display(), String::from_utf8_lossy(&out.stderr).trim().lines().last().unwrap_or("no word from xip").trim_start_matches("xip: error: ").trim_end_matches('.'))) }
            self::apps(&work).into_iter().next().ok_or_else(|| format!("{} holds no Xcode", file.display()))?
        } else { file.clone() };
        // (A beta's number is in no file of it, and the app in Apple's file is called Xcode-beta.app whichever it is: the
        // file's name says it.)
        let v = version(&app).map(|v| match v.split_once("_beta") { Some((n, _)) if kind == "xip" => format!("{n}{}", beta(&file, &['_'])), _ => v });
        let v = v.filter(|v| superci_core::xcodes::valid(v)).ok_or_else(|| format!("{} is not a whole Xcode", app.display()))?;
        if here(folder).iter().any(|a| a.version == v) { return Err(format!("Xcode {v} is on this Mac already")) }
        // (A Mac makes images on no macOS newer than its own.)
        if let Some((min, own)) = said(&app.join("Contents/Info.plist"), "LSMinimumSystemVersion").zip(own_macos()).filter(|(min, own)| numbers(min) > numbers(own)) {
            return Err(format!("Xcode {v} needs macOS {min} or newer, and this Mac has {own}. Update it first"))
        }
        say("Checking Apple's signature on the app…");
        signed(&app).step()?;
        say("Putting it in Applications…");
        let to = apps.join(format!("Xcode_{v}.app"));
        if to.exists() { return Err(format!("{} is there already, and is no whole Xcode {v}: move it away first", to.display())) }
        if kind == "xip" { std::fs::rename(&app, &to).step().map_err(|e| format!("{}: {e}", to.display()))? }
        else {
            let copied = std::process::Command::new(tool("/bin/cp")).args(["-c", "-R", "-p"]).arg(&app).arg(&to).output().step().map_err(|e| format!("cp: {e}"))?;
            if !copied.status.success() { let _ = std::fs::remove_dir_all(&to); return Err(format!("{}: {}", to.display(), String::from_utf8_lossy(&copied.stderr).trim().lines().next().unwrap_or("not copied"))) }
        }
        Ok(v)
    })();
    let _ = std::fs::remove_dir_all(&work);
    if let Ok(v) = &done {
        let left: Vec<String> = skipped(folder).into_iter().filter(|s| s != v).collect();
        let _ = std::fs::write(folder.join(SKIPPED), left.iter().map(|v| format!("{v}\n")).collect::<String>());
        let _ = std::fs::write(folder.join(CHANGED), "");
    }
    done
}

/// This Mac's own macOS.
fn own_macos() -> Option<String> { said(&tool("/System/Library/CoreServices/SystemVersion.plist"), "ProductVersion") }

/// That an app is Apple's Xcode, as Apple signed it.
fn signed(app: &Path) -> Result<(), String> {
    let signed = std::process::Command::new(tool("/usr/bin/codesign")).arg("--verify").arg(format!("-R={APPLES}")).arg(app).output().step().map_err(|e| format!("codesign: {e}"))?;
    if signed.status.success() { return Ok(()) }
    Err(format!("{} is not as Apple signed it ({}): install it again", app.display(), String::from_utf8_lossy(&signed.stderr).trim().lines().next().unwrap_or("no word from codesign")))
}

/// Takes away the copies no image here was made with (`used`), once nothing was copied from them for a day: a build that
/// broke is tried again with the one it has, checked already.
pub fn tidy(folder: &Path, used: &[String]) {
    for at in std::fs::read_dir(copies(folder)).into_iter().flatten().flatten().map(|e| e.path()) {
        let old = at.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > Duration::from_secs(86_400));
        if old && !used.iter().any(|v| at.file_name().is_some_and(|n| n == format!("Xcode_{v}.app").as_str())) { let _ = std::fs::remove_dir_all(&at); }
    }
}

/// What is in an app, as the system's own `tar` says it, read as it is written; an end that is not a whole one is an
/// error, never an end.
struct Tar(std::process::Child, std::process::ChildStdout);

impl Read for Tar {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        let n = self.1.read(b).step()?;
        if n == 0 && !self.0.wait().is_ok_and(|e| e.success()) { return Err(std::io::Error::other("the app could not be read whole")) }
        Ok(n)
    }
}

impl Drop for Tar { fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); } }

/// An Xcode of this computer's for whoever makes an image here (`mac`: none but a Mac has one).
pub fn gives(mac: bool, folder: &Path) -> Box<superci_job::serve::Xcode> {
    let folder = folder.to_path_buf();
    Box::new(move |v| if mac { kept(&folder, v).and_then(|a| tar(&a)) } else { Err(format!("Xcode {v} is copied from a Mac, and this computer is none")) })
}

/// (Without the marks macOS itself puts on each file of an app that came from Apple's site: no part of the Xcode, and
/// each a second, hidden file in what `tar` says: twice as many to put down.)
pub fn tar(app: &Path) -> Result<Box<dyn Read + Send>, String> {
    // (Options of the Mac's own `tar`; a stand-in for a Mac has GNU's.)
    const MARKS: &[&str] = if cfg!(target_os = "macos") { &["--no-mac-metadata", "--no-xattrs"] } else { &[] };
    let mut c = std::process::Command::new("/usr/bin/tar").arg("-c").args(MARKS).args(["-f", "-", "-C"]).arg(app).arg(".").stdout(std::process::Stdio::piped()).stdin(std::process::Stdio::null()).spawn().step().map_err(|e| format!("tar: {e}"))?;
    let says = c.stdout.take().expect("piped");
    Ok(Box::new(Tar(c, says)))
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

    /// Of what is in a folder of apps, the Xcodes: no other app, and nothing else that is named after one.
    #[test]
    fn the_xcodes_among_a_macs_apps_are_its_xcodes_alone() {
        let top = std::env::temp_dir().join(format!("superci-apps-{}", std::process::id()));
        for d in ["Xcode.app", "Xcode_26.3.app", "Safari.app", "Xcode notes", "XcodeKit.txt"] { std::fs::create_dir_all(top.join(d)).unwrap() }
        let mut found: Vec<String> = apps(&top).iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        found.sort();
        assert_eq!(found, ["Xcode.app", "Xcode_26.3.app"]);
        std::fs::remove_dir_all(&top).unwrap();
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

    /// One this Mac has not is said to be missing; and an app that cannot be read whole is never taken for one that ended.
    #[test]
    fn an_xcode_that_is_not_there_or_not_whole_is_an_error() {
        let folder = std::env::temp_dir().join(format!("superci-xcodes-none-{}", std::process::id()));
        assert!(kept(&folder, "99.9").unwrap_err().starts_with("This Mac has no Xcode 99.9"));
        app(&copies(&folder).join("Xcode_26.3.app"), "26.3", "GM");
        assert!(kept(&folder, "99.9").unwrap_err().contains("26.3") && kept(&folder, "26.3") == Ok(copies(&folder).join("Xcode_26.3.app")));
        std::fs::remove_dir_all(&folder).unwrap();
        let mut got = vec![];
        assert_eq!(tar(&folder).unwrap().read_to_end(&mut got).unwrap_err().to_string(), "the app could not be read whole");
        assert!(got.is_empty());
    }

    /// As Apple's file unpacks: read-only files, the same one under several names, and macOS's own mark on each.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_is_sent_with_its_links_and_rights_and_without_the_macs_marks() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let top = std::env::temp_dir().join(format!("superci-xcodes-tar-{}", std::process::id()));
        let (from, to) = (top.join("from"), top.join("to"));
        for d in [&from, &to] { std::fs::create_dir_all(d).unwrap() }
        std::fs::write(from.join("icon"), "one").unwrap();
        assert!(std::process::Command::new("/usr/bin/xattr").args(["-w", "com.example.mark", "x"]).arg(from.join("icon")).status().unwrap().success());
        std::fs::set_permissions(from.join("icon"), std::fs::Permissions::from_mode(0o444)).unwrap();
        std::fs::hard_link(from.join("icon"), from.join("same")).unwrap();
        let mut sent = vec![];
        super::tar(&from).unwrap().read_to_end(&mut sent).unwrap();
        let has = |what: &[u8]| sent.windows(what.len()).any(|w| w == what);
        assert!(has(b"./icon") && !has(b"._icon") && !has(b"com.example.mark"));
        std::fs::write(top.join("sent.tar"), &sent).unwrap();
        assert!(std::process::Command::new("/usr/bin/tar").args(["-x", "-p", "-f"]).arg(top.join("sent.tar")).arg("-C").arg(&to).status().unwrap().success());
        let is = |n: &str| { let m = to.join(n).metadata().unwrap(); (m.ino(), m.nlink(), m.mode() & 0o777) };
        assert!(is("icon") == is("same") && is("icon").1 == 2 && is("icon").2 == 0o444);
        // One that is not there: an error, no empty app.
        assert!(super::tar(&top.join("none")).unwrap().read_to_end(&mut vec![]).is_err());
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn what_is_no_xcode_of_apples_is_not_put_there_and_says_why() {
        let top = std::env::temp_dir().join(format!("superci-xcodes-add-{}", std::process::id()));
        let (folder, apps) = (top.join("host"), top.join("Applications"));
        for d in [&folder, &apps, &top.join("in")] { std::fs::create_dir_all(d).unwrap() }
        let add = |file: &Path| { let mut said = vec![]; let r = super::add(&folder, &apps, file, &mut |s| said.push(s.to_string())); (r.unwrap_err(), said.len()) };
        assert!(add(&top.join("in/none.xip")).0.ends_with("in/none.xip is not there"));
        std::fs::write(top.join("in/notes.txt"), "x").unwrap();
        assert!(add(&top.join("in/notes.txt")).0.contains("is no Xcode: it is the file from Apple, such as Xcode_26.3.xip"));
        std::fs::create_dir_all(top.join("in/Empty.app")).unwrap();
        assert!(add(&top.join("in/Empty.app")).0.ends_with("is not a whole Xcode"));
        // One whose macOS this Mac has not yet, and one that Apple did not sign.
        app(&top.join("in/Xcode-new.app"), "99.1", "GM");
        std::fs::write(top.join("in/Xcode-new.app/Contents/Info.plist"), "<plist><dict><key>LSMinimumSystemVersion</key>\n<string>99.0</string></dict></plist>").unwrap();
        if cfg!(target_os = "macos") {
            assert!(add(&top.join("in/Xcode-new.app")).0.starts_with("Xcode 99.1 needs macOS 99.0 or newer, and this Mac has "));
            app(&top.join("in/Xcode.app"), "98.1", "GM");
            assert!(add(&top.join("in/Xcode.app")).0.contains("is not as Apple signed it"));
            std::fs::write(top.join("in/Xcode_26.3.xip"), "not an archive").unwrap();
            let (why, said) = add(&top.join("in/Xcode_26.3.xip"));
            assert!(why.contains("Xcode_26.3.xip could not be unpacked: ") && why.ends_with(". Download it again") && said == 1, "{why}");
        }
        // Nothing left behind of any of them, and nothing said to have changed.
        assert_eq!((std::fs::read_dir(&apps).unwrap().count(), std::fs::read_dir(folder.join("xcodes")).unwrap().count(), folder.join(CHANGED).exists()), (0, 0, false));
        std::fs::remove_dir_all(&top).unwrap();
    }

    /// This Mac's own copies: those no image is made with go a day after they were last used, whatever else was left there
    /// too.
    #[test]
    fn a_copy_no_image_is_made_with_goes_after_a_day() {
        let folder = std::env::temp_dir().join(format!("superci-xcodes-tidy-{}", std::process::id()));
        for name in ["Xcode_26.3.app", "Xcode_27.3.app", "Xcode_27.4.app", "adding-1"] { std::fs::create_dir_all(folder.join("xcodes").join(name)).unwrap() }
        let left = || { let mut l: Vec<String> = std::fs::read_dir(folder.join("xcodes")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); l.sort(); l };
        tidy(&folder, &[]);
        assert_eq!(left().len(), 4, "all of them new");
        for name in ["Xcode_26.3.app", "Xcode_27.3.app", "Xcode_27.4.app", "adding-1"] { std::fs::File::open(folder.join("xcodes").join(name)).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(90_000)).unwrap() }
        crate::images::used(&folder.join("xcodes/Xcode_27.4.app"));
        tidy(&folder, &["27.3".into()]);
        assert_eq!(left(), ["Xcode_27.3.app", "Xcode_27.4.app"]);
        std::fs::remove_dir_all(&folder).unwrap();
        tidy(&folder, &[]);
    }

    #[test]
    fn a_betas_file_says_its_number_and_versions_compare_by_their_numbers() {
        // (Apple's files end in what they are for since Xcode 26, and a browser numbers a second download.)
        for (file, is) in [("/d/Xcode_27.4_beta_2.xip", "_beta_2"), ("Xcode_27.4_beta_1.xip", "_beta"), ("Xcode_27.4_beta_2_Apple_silicon.xip", "_beta_2"), ("Xcode_27_beta_Apple_silicon.xip", "_beta"), ("Xcode_27.4_beta_12_Universal.xip", "_beta_12"), ("Xcode_27.4_beta-2.xip", "_beta"), ("Xcode_27.4_beta_3 (1).xip", "_beta_3"), ("Xcode_27.4_beta (1).xip", "_beta"), ("x.xip", "_beta"), ("/", "_beta")] {
            assert_eq!(beta(Path::new(file), &['_']), is, "{file}");
        }
        assert!(numbers("27.2.1") > numbers("27.2") && numbers("26.6") < numbers("27.0") && numbers("26.10") > numbers("26.9"));
    }

    #[test]
    fn what_a_mac_lacks_is_said_with_what_it_holds_up_but_for_what_it_does_without() {
        let folder = std::env::temp_dir().join(format!("superci-xcodes-status-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let wanted = json!([{ "version": "26.3", "waiting": [{}, {}], "stopped": [{}], "went_week": 8 }, { "version": "26.1", "waiting": [], "stopped": [], "went_week": 1 }]);
        assert_eq!(wanted.as_array().unwrap().iter().map(superci_core::xcodes::held_up).collect::<Vec<_>>(), ["2 jobs waiting, 1 job stopped, 8 jobs ran elsewhere this week", "1 job ran elsewhere this week"]);
        let of = || status(&folder, &[("macs".into(), "https://plane".into(), json!({ "wanted": wanted, "behind": [{ "version": "27.4", "on": ["studio"], "stays": "27.3" }] })), ("other".into(), "https://else".into(), Value::Null)]);
        assert_eq!((of()["wanted"].as_array().unwrap().len(), of()["wanted"][0]["runner"].as_str(), of()["wanted"][0]["plane"].as_str()), (2, Some("macs"), Some("https://plane")));
        assert_eq!((of()["behind"].as_array().unwrap().len(), of()["behind"][0]["version"].as_str()), (1, Some("27.4")));
        std::fs::write(folder.join(SKIPPED), "26.3\n../x\n").unwrap();
        assert_eq!((of()["wanted"][0]["version"].as_str(), of()["wanted"].as_array().unwrap().len(), &of()["skipped"]), (Some("26.1"), 1, &json!(["26.3"])));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
