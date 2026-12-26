//! macOS jobs on a Mac, each in a macOS VM of its own (two at most: Apple's limit for a Mac).
//!
//! Their image is made on the Mac from Apple's own restore image (nothing of Apple's is published by SuperCI): the
//! newest the Mac supports, downloaded (about 25 GB, deleted after), installed into a disk of its own; then Setup
//! Assistant is gone through as a person would, read from the VM's screen (Vision) and answered with its keyboard
//! and mouse: English, no Apple Account, a `runner` account with a password made here and kept in the image's folder,
//! nothing shared with Apple. Then, in its Terminal, the setup script this program hands it at the metadata address:
//! the runner's sudo without a password, GitHub's runner, a LaunchDaemon that runs each job's script, no sleep. Each
//! job runs on APFS clones of that image's disk and auxiliary storage, on SuperCI's network (the internet and nothing
//! else), and reads its script at the metadata address: resumed from a saved state of its size (booted once, saved
//! while it asks for a script; one per job at once) in about 4 s, else booted, with a machine identifier of its own,
//! in about 10.
use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEvent, NSEventModifierFlags, NSEventType, NSWindow, NSWindowStyleMask};
use objc2_foundation::{NSArray, NSData, NSDate, NSDictionary, NSError, NSPoint, NSRect, NSRunLoop, NSSize, NSString, NSURL};
use objc2_virtualization::*;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// GitHub's runner the image carries (it updates itself when GitHub asks for a newer one), and its SHA-256.
const RUNNER: (&str, &str) = ("2.338.2", "25a065af409ffa317ab4d5a3b614dd15fc9c40f2172bc1b35a1b1258e919a388");
/// The image's disk: macOS and its tools take about 25 GB of it; the rest is the jobs' (sparse, cloned per job).
const DISK_GB: u64 = crate::MACOS_DISK_GB;
/// What making the image takes on the disk at most: Apple's download (deleted after) and the installed disk beside it.
const MAKING_GB: u64 = 60;
/// The size the image is made at (Setup Assistant's own minimum is lower).
const SETUP_CPUS: usize = 4;
const SETUP_MEMORY_MB: u64 = 8192;
/// The VM's screen, in pixels (what Vision reads; the window shows it at this size).
const SCREEN: (f64, f64) = (1440.0, 900.0);
/// The most Setup Assistant may take, and one screen with nothing to do.
const SETUP_MOST: Duration = Duration::from_secs(20 * 60);
const STUCK: Duration = Duration::from_secs(120);
/// A saved state's network address (each job resumed from it has it: each on a network of its own).
const SAVED_MAC: &str = "02:5c:00:00:00:10";
/// How long a VM saved for jobs runs first: booted, its LaunchDaemon asking for a job's script.
const SAVED_AFTER: Duration = Duration::from_secs(30);

use crate::MACOS_SETUP as SETUP;

/// The image's folder in a computer's folder: `macos/<build>-<setup>` with `disk.img`, `aux.img`, `hardware` and
/// `ready`.
pub fn dir(folder: &Path, build: &str) -> PathBuf { folder.join("macos").join(format!("{build}-{SETUP}")) }

/// The image the newest supported macOS makes, made in the folder where it is not yet (or found made); its folder.
/// What it does is said on stderr, line by line (as `disk` does).
pub fn image(folder: &Path) -> Result<PathBuf, String> {
    let (url, build) = latest()?;
    let at = dir(folder, &build);
    base(&url, &at)?;
    Ok(at)
}

/// The image of the macOS at `url`, made at `at` (`<folder>/<build>-<setup>`) where it is not yet; the others beside it
/// go then.
pub fn base(url: &str, at: &Path) -> Result<(), String> {
    let mtm = MainThreadMarker::new().ok_or("not on the program's first thread")?;
    if at.join("ready").is_file() { return Ok(()) }
    let (all, name) = (at.parent().unwrap_or(at), at.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let build = name.split('-').next().unwrap_or_default();
    // (A half-made image is made again from its start, or from its setup once installed; the restore image is kept
    // until the install is done.)
    let making = all.join(format!("{name}.making"));
    if !making.join("installed").is_file() {
        let _ = std::fs::remove_dir_all(&making);
        std::fs::create_dir_all(&making).map_err(|e| format!("{}: {e}", making.display()))?;
        let restore = all.join(format!("{build}.ipsw"));
        // (Room for Apple's download and the disk beside it, besides what is kept free: else none is started.)
        let free = crate::free_gb(&making).unwrap_or(u64::MAX);
        if free < MAKING_GB + crate::DISK_KEPT_GB && !restore.exists() {
            let _ = std::fs::remove_dir_all(&making);
            return Err(format!("their image needs about {MAKING_GB} GB here while it is made, with {} GB kept free, and {free} GB is free. Free some room, or --macos-jobs=0", crate::DISK_KEPT_GB))
        }
        download(url, &restore)?;
        install(&restore, &making)?;
        std::fs::write(making.join("installed"), "").map_err(|e| e.to_string())?;
        // (Its disk as installed, for a setup tried again: an APFS clone, no room taken until they differ.)
        clone(&making.join("disk.img"), &making.join("installed.img"))?;
        clone(&making.join("aux.img"), &making.join("installed-aux.img"))?;
        let _ = std::fs::remove_file(&restore);
    } else {
        clone(&making.join("installed.img"), &making.join("disk.img"))?;
        clone(&making.join("installed-aux.img"), &making.join("aux.img"))?;
    }
    eprintln!("Setting macOS up (Setup Assistant, then the runner).");
    setup(mtm, &making)?;
    for f in ["installed", "installed.img", "installed-aux.img"] { let _ = std::fs::remove_file(making.join(f)); }
    std::fs::write(making.join("ready"), "").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(at);
    std::fs::rename(&making, at).map_err(|e| e.to_string())?;
    // (Images of older builds go once no job uses them: a job's clones are its own. What makes this one stays: `images`.)
    for e in std::fs::read_dir(all).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p != at && !p.extension().is_some_and(|e| e == "make" || e == "lock")) {
        let _ = if e.is_dir() { std::fs::remove_dir_all(&e) } else { std::fs::remove_file(&e) };
    }
    Ok(())
}

/// The newest restore image Apple's framework supports on this Mac: its address and build.
fn latest() -> Result<(String, String), String> {
    let got: Rc<RefCell<Option<Result<(String, String), String>>>> = Default::default();
    let to = got.clone();
    unsafe {
        VZMacOSRestoreImage::fetchLatestSupportedWithCompletionHandler(&block2::RcBlock::new(move |image: *mut VZMacOSRestoreImage, e: *mut NSError| {
            *to.borrow_mut() = Some(match (image.as_ref(), e.as_ref()) {
                (Some(i), _) => Ok((i.URL().absoluteString().map(|s| s.to_string()).unwrap_or_default(), i.buildVersion().to_string())),
                (None, e) => Err(format!("Apple's list of macOS restore images: {}", e.map_or("no answer".into(), |e| e.localizedDescription().to_string()))),
            });
        }));
    }
    wait_for(&got, Duration::from_secs(60)).ok_or("Apple's list of macOS restore images did not answer")?
}

/// Runs the main run loop until `slot` is filled (or `most` passes).
fn wait_for<T>(slot: &Rc<RefCell<Option<T>>>, most: Duration) -> Option<T> {
    let until = Instant::now() + most;
    while slot.borrow().is_none() && Instant::now() < until { NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.1)); }
    slot.borrow_mut().take()
}

/// A framework call's completion: done, or its error (none in `most`: an error too).
fn finished(most: Duration, call: impl FnOnce(&block2::DynBlock<dyn Fn(*mut NSError)>)) -> Result<(), String> {
    let got: Rc<RefCell<Option<Result<(), String>>>> = Default::default();
    let to = got.clone();
    call(&block2::RcBlock::new(move |e: *mut NSError| {
        *to.borrow_mut() = Some(unsafe { e.as_ref() }.map_or(Ok(()), |e| Err(why(e))))
    }));
    wait_for(&got, most).unwrap_or_else(|| Err("no answer".into()))
}

/// Why the framework refused: its words, or `TWO_RUN` (said by its error, or by the one under it).
fn why(e: &NSError) -> String {
    let limit = |e: &NSError| e.code() == VZErrorCode::VirtualMachineLimitExceeded.0 && unsafe { VZErrorDomain }.is_some_and(|d| *e.domain() == *d);
    if limit(e) || e.underlyingErrors().iter().any(|e| limit(&e)) { TWO_RUN.into() } else { e.localizedDescription().to_string() }
}

/// What a VM is refused with while two of macOS run on the Mac, whoever runs them.
const TWO_RUN: &str = "this Mac runs two macOS VMs already, the most Apple allows at once";
/// How long a job waits for one of them to end (one saved for jobs takes about a minute; its control plane gives a
/// machine three to begin its job), and how long what makes the
/// jobs' image does (jobs may be running: the Mac offers one place fewer meanwhile, so the next to end is its).
const JOB_WAITS: Duration = Duration::from_secs(2 * 60);
const IMAGE_WAITS: Duration = Duration::from_secs(6 * 3600);

/// A framework call that starts a VM (`finished`), asked again each second for up to `waits` while two run already.
fn placed(waits: Duration, most: Duration, call: impl Fn(&block2::DynBlock<dyn Fn(*mut NSError)>)) -> Result<(), String> {
    waited(waits, || finished(most, &call))
}

/// What starts a VM, tried again each second for up to `waits` while two run already.
fn waited(waits: Duration, try_it: impl Fn() -> Result<(), String>) -> Result<(), String> {
    let until = Instant::now() + waits;
    let mut said = false;
    loop {
        match try_it() {
            Err(e) if e == TWO_RUN && Instant::now() < until => {
                if !std::mem::replace(&mut said, true) { eprintln!("  Waiting: {TWO_RUN}.") }
                pump(Duration::from_secs(1));
            }
            went => return went,
        }
    }
}

/// How long a download goes on trying while nothing comes: a network away for some minutes ends no image, nor the jobs
/// that wait for it.
const AWAY: Duration = Duration::from_secs(600);

/// Apple's restore image, downloaded to `to` (where a download stopped, it goes on).
fn download(url: &str, to: &Path) -> Result<(), String> {
    if !url.starts_with("https://") { return Err(format!("{url} is not an https address")) }
    fetch(url, to, AWAY, Duration::from_secs(5))
}

/// `url` fetched to `to`, a part at a time, each within the body's time: a connection that went silent is let go of,
/// with what it brought kept. Asked again every `pause` until nothing came for `away`; an answer that will not change
/// (a 404) is not.
fn fetch(url: &str, to: &Path, away: Duration, pause: Duration) -> Result<(), String> {
    use std::io::{Read, Write};
    const PART: u64 = 64 << 20;
    let part = to.with_extension("ipsw.part");
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(10))).timeout_recv_body(Some(Duration::from_secs(300))).timeout_recv_response(Some(Duration::from_secs(30))).build().into();
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    // (When something last came, and whether it was said since that nothing does.)
    let (mut came, mut said) = (Instant::now(), false);
    let mut again = |why: String, came: Instant| {
        if came.elapsed() >= away { return Err(format!("{url}: {why}")) }
        if !std::mem::replace(&mut said, true) { eprintln!("  {why}; going on."); }
        std::thread::sleep(pause);
        Ok(())
    };
    let passing = |s: ureq::http::StatusCode| s.is_server_error() || s == 429 || s == 408;
    let whole = loop {
        match agent.head(url).call() {
            Ok(r) if r.status() == 200 => break r.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse::<u64>().ok()).ok_or_else(|| format!("{url}: no size"))?,
            Ok(r) if !passing(r.status()) => return Err(format!("{url}: {}", r.status())),
            Ok(r) => again(r.status().to_string(), came)?,
            Err(e) => again(e.to_string(), came)?,
        }
    };
    if size(to) == whole { return Ok(()) }
    let gb = whole.div_ceil(1 << 30);
    let mut percent = size(&part) * 100 / whole;
    eprintln!("Downloading macOS from Apple: {percent}% of {gb} GB.");
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let from = size(&part);
        if from >= whole { break }
        let mut r = match agent.get(url).header("range", &format!("bytes={from}-{}", (from + PART).min(whole) - 1)).call() {
            Ok(r) if r.status() == 206 => r,
            Ok(r) if !passing(r.status()) => return Err(format!("{url}: {}", r.status())),
            Ok(r) => { again(r.status().to_string(), came)?; continue }
            Err(e) => { again(e.to_string(), came)?; continue }
        };
        let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&part).map_err(|e| e.to_string())?;
        let mut body = r.body_mut().with_config().limit(u64::MAX).reader();
        let mut done = from;
        let why = loop {
            match body.read(&mut buf) {
                Ok(0) => break "nothing came".to_string(),
                Ok(n) => { out.write_all(&buf[..n]).map_err(|e| format!("{}: {e}", part.display()))?; done += n as u64; came = Instant::now(); }
                Err(e) => break e.to_string(),
            }
            if done * 100 / whole > percent { percent = done * 100 / whole; eprintln!("Downloading macOS from Apple: {percent}% of {gb} GB."); }
        };
        if done == from { again(why, came)?; }
    }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// What a macOS VM is made of, kept in its image's folder: its hardware model and auxiliary storage, its disk.
/// A machine: its hardware model, auxiliary storage and disk; a saved state's own machine identifier (else each boot
/// is a machine of its own).
struct Machine { hardware: Retained<VZMacHardwareModel>, aux: PathBuf, disk: PathBuf, identity: Option<Vec<u8>> }

impl Machine {
    /// A VM configuration of it: its size, its machine identifier (a new one where it has none), a screen, keyboard
    /// and mouse, and its network the socket `link` (with a fixed address where it has an identifier: a saved state
    /// resumes only on the machine it was saved on).
    fn config(&self, cpus: usize, memory_mb: u64, link: Option<&std::os::unix::net::UnixDatagram>) -> Result<Retained<VZVirtualMachineConfiguration>, String> {
        use std::os::fd::AsRawFd;
        let url = |p: &Path| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
        unsafe {
            let platform = VZMacPlatformConfiguration::new();
            platform.setHardwareModel(&self.hardware);
            let identifier = match &self.identity {
                Some(bytes) => VZMacMachineIdentifier::initWithDataRepresentation(VZMacMachineIdentifier::alloc(), &NSData::with_bytes(bytes)).ok_or("its machine identifier is not one this Mac reads")?,
                None => VZMacMachineIdentifier::new(),
            };
            platform.setMachineIdentifier(&identifier);
            platform.setAuxiliaryStorage(Some(&VZMacAuxiliaryStorage::initWithURL(VZMacAuxiliaryStorage::alloc(), &url(&self.aux))));
            let config = VZVirtualMachineConfiguration::new();
            config.setPlatform(&platform);
            config.setBootLoader(Some(&VZMacOSBootLoader::new()));
            config.setCPUCount(cpus);
            config.setMemorySize(memory_mb << 20);
            let display = VZMacGraphicsDisplayConfiguration::initWithWidthInPixels_heightInPixels_pixelsPerInch(VZMacGraphicsDisplayConfiguration::alloc(), SCREEN.0 as isize, SCREEN.1 as isize, 80);
            let graphics = VZMacGraphicsDeviceConfiguration::new();
            graphics.setDisplays(&NSArray::from_slice(&[&*display]));
            config.setGraphicsDevices(&NSArray::from_slice(&[&**graphics]));
            config.setKeyboards(&NSArray::from_slice(&[&**VZUSBKeyboardConfiguration::new()]));
            config.setPointingDevices(&NSArray::from_slice(&[&**VZUSBScreenCoordinatePointingDeviceConfiguration::new()]));
            let disk = VZDiskImageStorageDeviceAttachment::initWithURL_readOnly_error(VZDiskImageStorageDeviceAttachment::alloc(), &url(&self.disk), false).map_err(|e| format!("{}: {}", self.disk.display(), e.localizedDescription()))?;
            config.setStorageDevices(&NSArray::from_slice(&[&**VZVirtioBlockDeviceConfiguration::initWithAttachment(VZVirtioBlockDeviceConfiguration::alloc(), &disk)]));
            if let Some(link) = link {
                let nic = VZVirtioNetworkDeviceConfiguration::new();
                let handle = objc2_foundation::NSFileHandle::initWithFileDescriptor_closeOnDealloc(objc2_foundation::NSFileHandle::alloc(), link.as_raw_fd(), false);
                nic.setAttachment(Some(&VZFileHandleNetworkDeviceAttachment::initWithFileHandle(VZFileHandleNetworkDeviceAttachment::alloc(), &handle)));
                let mac = match self.identity { Some(_) => VZMACAddress::initWithString(VZMACAddress::alloc(), &NSString::from_str(SAVED_MAC)), None => None };
                nic.setMACAddress(&mac.unwrap_or_else(|| VZMACAddress::randomLocallyAdministeredAddress()));
                config.setNetworkDevices(&NSArray::from_slice(&[&**nic]));
            }
            config.setEntropyDevices(&NSArray::from_slice(&[&**VZVirtioEntropyDeviceConfiguration::new()]));
            config.validateWithError().map_err(|e| format!("its configuration: {}", e.localizedDescription()))?;
            Ok(config)
        }
    }

    /// The machine kept in an image's folder.
    fn kept(dir: &Path) -> Result<Machine, String> {
        let bytes = std::fs::read(dir.join("hardware")).map_err(|e| format!("{}: {e}", dir.join("hardware").display()))?;
        let hardware = unsafe { VZMacHardwareModel::initWithDataRepresentation(VZMacHardwareModel::alloc(), &NSData::with_bytes(&bytes)) }.ok_or("its hardware model is not one this Mac reads")?;
        if !unsafe { hardware.isSupported() } { return Err("this Mac does not run its macOS".into()) }
        Ok(Machine { hardware, aux: dir.join("aux.img"), disk: dir.join("disk.img"), identity: std::fs::read(dir.join("identifier")).ok() })
    }
}

/// macOS installed from the restore image into a new machine in `dir`.
fn install(restore: &Path, dir: &Path) -> Result<(), String> {
    let url = |p: &Path| NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
    let loaded: Rc<RefCell<Option<Result<Retained<VZMacOSRestoreImage>, String>>>> = Default::default();
    let to = loaded.clone();
    unsafe {
        VZMacOSRestoreImage::loadFileURL_completionHandler(&url(restore), &block2::RcBlock::new(move |i: *mut VZMacOSRestoreImage, e: *mut NSError| {
            *to.borrow_mut() = Some(match Retained::retain(i) { Some(i) => Ok(i), None => Err(e.as_ref().map_or("not read".into(), |e| e.localizedDescription().to_string())) });
        }));
    }
    let image = wait_for(&loaded, Duration::from_secs(120)).ok_or("the restore image was not read")?.map_err(|e| format!("the restore image: {e}"))?;
    let needs = unsafe { image.mostFeaturefulSupportedConfiguration() }.ok_or("this Mac runs none of the restore image's configurations")?;
    let hardware = unsafe { needs.hardwareModel() };
    if !unsafe { hardware.isSupported() } { return Err("this Mac does not run the restore image's macOS".into()) }
    let data = unsafe { hardware.dataRepresentation() };
    std::fs::write(dir.join("hardware"), data.to_vec()).map_err(|e| e.to_string())?;
    unsafe { VZMacAuxiliaryStorage::initCreatingStorageAtURL_hardwareModel_options_error(VZMacAuxiliaryStorage::alloc(), &url(&dir.join("aux.img")), &hardware, VZMacAuxiliaryStorageInitializationOptions::empty()) }.map_err(|e| format!("its auxiliary storage: {}", e.localizedDescription()))?;
    std::fs::File::create(dir.join("disk.img")).and_then(|f| f.set_len(DISK_GB << 30)).map_err(|e| format!("its disk: {e}"))?;
    let machine = Machine { hardware, aux: dir.join("aux.img"), disk: dir.join("disk.img"), identity: None };
    let cpus = SETUP_CPUS.max(unsafe { needs.minimumSupportedCPUCount() });
    let memory = SETUP_MEMORY_MB.max(unsafe { needs.minimumSupportedMemorySize() } >> 20);
    // (No network: Apple's installer reaches Apple through its own way; a network card here takes the guest's
    // requests and the install fails at its security update, "failed to install splat".)
    eprintln!("Installing macOS: 0%.");
    waited(IMAGE_WAITS, || {
        let config = machine.config(cpus, memory, None)?;
        let done: Rc<RefCell<Option<Result<(), String>>>> = Default::default();
        let to = done.clone();
        let vm = unsafe { VZVirtualMachine::initWithConfiguration(VZVirtualMachine::alloc(), &config) };
        let installer = unsafe { VZMacOSInstaller::initWithVirtualMachine_restoreImageURL(VZMacOSInstaller::alloc(), &vm, &url(restore)) };
        unsafe { installer.installWithCompletionHandler(&block2::RcBlock::new(move |e: *mut NSError| { *to.borrow_mut() = Some(e.as_ref().map_or(Ok(()), |e| Err(why(e)))) })) };
        let (until, mut said) = (Instant::now() + Duration::from_secs(60 * 60), 0);
        while done.borrow().is_none() && Instant::now() < until {
            NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(0.5));
            let part = (unsafe { installer.progress().fractionCompleted() } * 100.0) as u32;
            if part > said { said = part; eprintln!("Installing macOS: {part}%."); }
        }
        let got = done.borrow_mut().take();
        got.unwrap_or_else(|| Err("it took more than an hour".into()))
    }).map_err(|e| format!("the install: {e}"))
}

/// The setup script the image's VM is handed at the metadata address, run with its own sudo: the runner's sudo
/// without a password, no sleep, no indexing, no updates installed by themselves, Xcode's Command Line Tools (git,
/// clang, make: as GitHub's Macs have), GitHub's runner (checked by its SHA-256), and the LaunchDaemon that runs each
/// job's script; then the VM powers off.
fn setup_script() -> String {
    let (version, sha) = RUNNER;
    format!(r#"#!/bin/bash
set -euo pipefail
echo 'runner ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/runner && chmod 440 /etc/sudoers.d/runner
pmset -a sleep 0 displaysleep 0 disksleep 0 powernap 0 || true
systemsetup -setcomputersleep Never >/dev/null 2>&1 || true
mdutil -a -i off >/dev/null 2>&1 || true
softwareupdate --schedule off >/dev/null 2>&1 || true
defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticallyInstallMacOSUpdates -bool false
defaults write /Library/Preferences/com.apple.SoftwareUpdate AutomaticDownload -bool false
defaults write /Library/Preferences/com.apple.commerce AutoUpdate -bool false
# Xcode's Command Line Tools, the newest Apple's software update offers (it lists them while this file is there).
touch /tmp/.com.apple.dt.CommandLineTools.installondemand.in-progress
tools=$(softwareupdate -l 2>/dev/null | sed -n 's/^\* Label: \(Command Line Tools.*\)$/\1/p' | sort -V | tail -1)
[ -n "$tools" ] || {{ echo "Apple's software update offers no Command Line Tools" >&2; exit 1; }}
softwareupdate -i "$tools"
rm -f /tmp/.com.apple.dt.CommandLineTools.installondemand.in-progress
xcode-select -p && git --version && clang --version | head -1
curl -fsSL --retry 5 -o /tmp/runner.tgz https://github.com/actions/runner/releases/download/v{version}/actions-runner-osx-arm64-{version}.tar.gz
echo "{sha}  /tmp/runner.tgz" | shasum -a 256 -c -
mkdir -p /Users/runner/actions-runner && tar -xzf /tmp/runner.tgz -C /Users/runner/actions-runner && rm /tmp/runner.tgz
chown -R runner:staff /Users/runner/actions-runner
mkdir -p /usr/local/bin
cat > /usr/local/bin/superci-job <<'EOF'
#!/bin/bash
# A job's script, read once from SuperCI's metadata address, run as root; none in 2 minutes or more: power off.
# (Asked briefly and often: a VM resumed from a saved state, its ask then cut off, has its script in a moment.)
for i in $(seq 600); do
  if curl -sf --max-time 1 -o /var/root/superci-job.sh http://169.254.169.254/superci/config; then exec /bin/bash /var/root/superci-job.sh; fi
  sleep 0.2
done
shutdown -h now
EOF
chmod 755 /usr/local/bin/superci-job
cat > /Library/LaunchDaemons/dev.superci.job.plist <<'EOF'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>dev.superci.job</string>
  <key>ProgramArguments</key><array><string>/usr/local/bin/superci-job</string></array>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>/var/log/superci-job.log</string>
  <key>StandardErrorPath</key><string>/var/log/superci-job.log</string>
</dict></plist>
EOF
chmod 644 /Library/LaunchDaemons/dev.superci.job.plist
rm -f /Users/runner/.zsh_history /Users/runner/.bash_history
echo superci-setup-done
shutdown -h +0
"#)
}

/// A password for the image's `runner` account: 20 letters and digits (kept in its folder, owner-only).
fn password() -> String {
    use std::io::Read;
    let mut b = [0u8; 20];
    let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b));
    const ABC: &[u8] = b"abcdefghijkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    b.iter().map(|x| ABC[*x as usize % ABC.len()] as char).collect()
}

/// The VM's screen in a window of this program's own: what it shows, read; keys and clicks, sent.
struct Screen { window: Retained<NSWindow>, view: Retained<VZVirtualMachineView> }

/// A piece of text on the screen and where (its middle, in the window's points).
#[derive(Debug, Clone)]
struct Text { text: String, at: NSPoint }

impl Screen {
    fn new(mtm: MainThreadMarker, vm: &VZVirtualMachine) -> Screen {
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(SCREEN.0, SCREEN.1));
        let window = unsafe { NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), frame, NSWindowStyleMask::Titled | NSWindowStyleMask::Miniaturizable, NSBackingStoreType::Buffered, false) };
        unsafe { window.setReleasedWhenClosed(false) };
        window.setTitle(&NSString::from_str("SuperCI: setting up macOS for jobs"));
        let view = unsafe { VZVirtualMachineView::initWithFrame(VZVirtualMachineView::alloc(mtm), frame) };
        unsafe { view.setVirtualMachine(Some(vm)); view.setCapturesSystemKeys(true); }
        window.setContentView(Some(&view));
        window.makeKeyAndOrderFront(None);
        let _ = window.makeFirstResponder(Some(&view));
        Screen { window, view }
    }

    /// The text on the screen now, as Vision reads it.
    fn read(&self) -> Vec<Text> {
        use objc2_vision::*;
        let bounds = self.view.bounds();
        let Some(rep) = self.view.bitmapImageRepForCachingDisplayInRect(bounds) else { return vec![] };
        self.view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        let Some(image) = rep.CGImage() else { return vec![] };
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(false);
        let handler = unsafe { VNImageRequestHandler::initWithCGImage_options(VNImageRequestHandler::alloc(), &image, &NSDictionary::new()) };
        if handler.performRequests_error(&NSArray::from_slice(&[&***request as &VNRequest])).is_err() { return vec![] }
        let Some(found) = request.results() else { return vec![] };
        found.iter().filter_map(|o| {
            let text = o.topCandidates(1).firstObject()?.string().to_string();
            let b = unsafe { o.boundingBox() };
            Some(Text { text, at: NSPoint::new((b.origin.x + b.size.width / 2.0) * bounds.size.width, (b.origin.y + b.size.height / 2.0) * bounds.size.height) })
        }).collect()
    }

    /// A point on the screen, by its share of the width and of the height from the bottom.
    fn at(&self, x: f64, y: f64) -> NSPoint { let b = self.view.bounds(); NSPoint::new(x * b.size.width, y * b.size.height) }

    /// The screen's pixels as a PNG (what it showed when it stopped).
    fn png(&self) -> Vec<u8> {
        let bounds = self.view.bounds();
        let Some(rep) = self.view.bitmapImageRepForCachingDisplayInRect(bounds) else { return vec![] };
        self.view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
        unsafe { rep.representationUsingType_properties(objc2_app_kit::NSBitmapImageFileType::PNG, &NSDictionary::new()) }.map_or(vec![], |d| d.to_vec())
    }

    fn event(&self, kind: NSEventType, at: NSPoint, flags: NSEventModifierFlags) -> Option<Retained<NSEvent>> {
        NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(kind, at, flags, 0.0, self.window.windowNumber(), None, 0, 1, 1.0)
    }

    fn click(&self, at: NSPoint) {
        for (kind, pressure) in [(NSEventType::LeftMouseDown, ()), (NSEventType::LeftMouseUp, ())] {
            let _ = pressure;
            let Some(e) = self.event(kind, at, NSEventModifierFlags::empty()) else { continue };
            if kind == NSEventType::LeftMouseDown { self.view.mouseDown(&e) } else { self.view.mouseUp(&e) }
            pump(Duration::from_millis(80));
        }
    }

    /// The pointer brought there, as a menu wants it before one of its lines is pressed.
    fn point(&self, at: NSPoint) {
        for x in [-12.0, 0.0] {
            if let Some(e) = self.event(NSEventType::MouseMoved, NSPoint::new(at.x + x, at.y), NSEventModifierFlags::empty()) { self.view.mouseMoved(&e) }
            pump(Duration::from_millis(150));
        }
    }

    /// One key (a virtual key code), with Shift or Command held. (The device's own modifier bits as well as the
    /// general ones: without them the VM sees no Shift.)
    fn key(&self, code: u16, chars: &str, shift: bool, command: bool) {
        let mut flags = NSEventModifierFlags::empty();
        if shift { flags |= NSEventModifierFlags::Shift | NSEventModifierFlags::from_bits_retain(0x2) }
        if command { flags |= NSEventModifierFlags::Command | NSEventModifierFlags::from_bits_retain(0x8) }
        let at = NSPoint::new(0.0, 0.0);
        let held = |code: u16, f: NSEventModifierFlags| {
            if let Some(e) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(NSEventType::FlagsChanged, at, f, 0.0, self.window.windowNumber(), None, &NSString::new(), &NSString::new(), false, code) { self.view.flagsChanged(&e) }
        };
        if shift { held(56, flags) }
        if command { held(55, flags) }
        let s = NSString::from_str(chars);
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            if let Some(e) = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(kind, at, flags, 0.0, self.window.windowNumber(), None, &s, &s, false, code) {
                if kind == NSEventType::KeyDown { self.view.keyDown(&e) } else { self.view.keyUp(&e) }
            }
            pump(Duration::from_millis(15));
        }
        if command { held(55, NSEventModifierFlags::empty()) }
        if shift { held(56, NSEventModifierFlags::empty()) }
        pump(Duration::from_millis(15));
    }

    /// Text typed on a US keyboard.
    fn typed(&self, text: &str) {
        for c in text.chars() {
            if let Some((code, shift)) = key_of(c) { self.key(code, &c.to_string(), shift, false) }
        }
    }
    fn enter(&self) { self.key(36, "\r", false, false) }
    fn tab(&self) { self.key(48, "\t", false, false) }
}

/// The main run loop, run for a while (the VM and its window are run by it).
fn pump(d: Duration) { NSRunLoop::currentRunLoop().runUntilDate(&NSDate::dateWithTimeIntervalSinceNow(d.as_secs_f64())); }

/// A character's virtual key on a US keyboard, and whether Shift makes it.
fn key_of(c: char) -> Option<(u16, bool)> {
    const PLAIN: &str = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.";
    const SHIFTED: &str = "ASDFHGZXCV\0BQWERYT!@#$^%+(&_*)}OU{IP\0LJ\"K:|<?NM>";
    match c {
        ' ' => return Some((49, false)),
        '`' => return Some((50, false)),
        '~' => return Some((50, true)),
        '\n' => return Some((36, false)),
        _ => {}
    }
    PLAIN.chars().position(|p| p == c).map(|i| (i as u16, false)).or_else(|| SHIFTED.chars().position(|p| p == c).map(|i| (i as u16, true)))
}

/// The buttons Setup Assistant's screens are answered with, first found first: what shares nothing, skips, or goes on.
const BUTTONS: &[&str] = &["Not Now", "Set Up Later", "Sign in Later in Settings", "Skip", "Don't Use", "Only Download Automatically", "Agree", "Continue", "Get Started", "Adult"];
/// Choices left off (each is a checkbox's words): what would share with Apple or turn on what jobs do not need.
const UNCHECKED: &[&str] = &["Share Mac Analytics with Apple", "Enable Location Services", "Enable Ask Siri", "Share crash and usage data with app developers", "Improve Siri & Dictation"];

/// macOS in `dir` set up for jobs: Setup Assistant gone through, then the setup script run in its Terminal. The
/// VM powers itself off when done.
fn setup(mtm: MainThreadMarker, dir: &Path) -> Result<(), String> {
    use superci_net::{pair, Settings, Stack};
    let machine = Machine::kept(dir)?;
    let (vm_end, stack_end) = pair().map_err(|e| e.to_string())?;
    let stack = Stack::start(stack_end, Settings::new(setup_script().into_bytes()));
    let config = machine.config(SETUP_CPUS, SETUP_MEMORY_MB, Some(&vm_end))?;
    let vm = unsafe { VZVirtualMachine::initWithConfiguration(VZVirtualMachine::alloc(), &config) };
    placed(IMAGE_WAITS, Duration::from_secs(60), |b| unsafe { vm.startWithCompletionHandler(b) }).map_err(|e| format!("its VM did not start: {e}"))?;
    let screen = Screen::new(mtm, &vm);
    let secret = password();
    crate::os::private_file(&dir.join("password"), secret.as_bytes()).map_err(|e| e.to_string())?;
    let went = assistant(&screen, &vm, &secret);
    let went = went.and_then(|()| terminal(&screen, &vm, &secret));
    if let Err(e) = &went {
        let shot = dir.with_extension("stuck.png");
        let _ = std::fs::write(&shot, screen.png());
        let _ = unsafe { vm.stopWithCompletionHandler(&block2::RcBlock::new(|_: *mut NSError| {})) };
        pump(Duration::from_secs(2));
        stack.stop();
        return Err(format!("{e} (its screen then: {})", shot.display()))
    }
    screen.window.orderOut(None);
    stack.stop();
    Ok(())
}

/// Whether a text on the screen is these words, alone or with the picture before them, which is read as a letter or
/// a sign ("© Sign in Later in Settings", in macOS 26's menu).
fn says(text: &str, words: &str) -> bool {
    let text = text.trim();
    text == words || text.strip_suffix(words).is_some_and(|before| before.ends_with(' ') && before.trim().chars().count() == 1)
}

/// Setup Assistant, screen by screen, until the desktop (its menu bar's Finder) shows.
fn assistant(screen: &Screen, vm: &VZVirtualMachine, secret: &str) -> Result<(), String> {
    let (until, mut last, mut since, mut account) = (Instant::now() + SETUP_MOST, String::new(), Instant::now(), false);
    let (mut last_enter, mut country, mut started, mut later) = (Instant::now(), false, false, 0);
    loop {
        if Instant::now() > until { return Err("Setup Assistant took more than 20 minutes".into()) }
        if unsafe { vm.state() } != VZVirtualMachineState::Running { return Err("its VM stopped during Setup Assistant".into()) }
        pump(Duration::from_secs(2));
        let texts = screen.read();
        // (The menu bar's clock left out: a screen that stays is the same screen.)
        let seen: String = texts.iter().map(|t| t.text.as_str()).filter(|t| !t.as_bytes().windows(3).any(|w| w[0].is_ascii_digit() && w[1] == b':' && w[2].is_ascii_digit())).collect::<Vec<_>>().join(" | ");
        if seen != last { eprintln!("  screen: {}", seen); last = seen.clone(); since = Instant::now() }
        if since.elapsed() > STUCK { return Err(format!("Setup Assistant stayed on one screen ({})", last.chars().take(120).collect::<String>())) }
        let has = |s: &str| texts.iter().any(|t| t.text.contains(s));
        let exactly = |s: &str| texts.iter().find(|t| says(&t.text, s)).cloned();
        // The desktop: Finder's menu bar, and no assistant window.
        if exactly("Finder").is_some() && !has("Continue") && texts.iter().any(|t| t.text.trim() == "Go") { return Ok(()) }
        // Or the welcome's Get Started answered, its screen gone (the menu bar comes later at times).
        if started && exactly("Get Started").is_none() { pump(Duration::from_secs(5)); return Ok(()) }
        // The language list (chosen by the greeting it was left on): English, then on.
        // Some releases list regional English variants before German, pushing Deutsch below the fold.
        if has("English (UK)") && (has("Deutsch") || exactly("Language").is_some()) {
            // English chosen once the list's own title says so; then its arrow, at the window's bottom right
            // (Return would take the greeting's language).
            if exactly("Language").is_some() { screen.click(screen.at(0.754, 0.20)); pump(Duration::from_secs(5)) }
            else if let Some(e) = exactly("English") { screen.click(e.at) }
            continue
        }
        // A screen in another language (the language went by too soon): back to the list.
        let words: Vec<&str> = texts.iter().map(|t| t.text.as_str()).filter(|t| t.chars().filter(|c| c.is_alphabetic()).count() > 3).collect();
        if words.len() >= 5 && words.iter().filter(|t| t.chars().any(|c| c.is_alphabetic() && !c.is_ascii())).count() * 2 > words.len() {
            screen.click(screen.at(0.248, 0.792));
            continue
        }
        // The country: the United States (its keyboard is the one typed with here).
        if has("Select Your Country or Region") && !country {
            let Some(first) = texts.iter().find(|t| t.text.contains("Select Your Country")).cloned() else { continue };
            screen.click(NSPoint::new(first.at.x, first.at.y - 60.0));
            screen.typed("United States");
            pump(Duration::from_secs(1));
            country = true;
            continue
        }
        if (has("Create a Mac Account") || has("Full Name")) && !account {
            let Some(name) = texts.iter().find(|t| t.text.contains("Full Name")).cloned() else { continue };
            screen.click(name.at);
            screen.typed("runner");
            screen.tab();
            // (The account's name is made from the full name: left as it is.)
            screen.tab();
            screen.typed(secret);
            screen.tab();
            screen.typed(secret);
            pump(Duration::from_millis(500));
            account = true;
            if let Some(b) = exactly("Continue") { screen.click(b.at) }
            continue
        }
        if let Some(t) = UNCHECKED.iter().find_map(|c| texts.iter().find(|t| t.text.ends_with(c)).cloned()) {
            // (Each once: a second click would turn it on again; the screen changes after Continue.)
            if !last.contains("[unchecked]") { screen.click(NSPoint::new(t.at.x - (t.text.len() as f64 * 3.5) - 14.0, t.at.y)); last.push_str(" [unchecked]"); }
        }
        // The Apple Account: its other options' menu (read with its chevron), then signing in later.
        if has("Sign In to Your Apple Account") && exactly("Skip").is_none() {
            let line = exactly("Sign in Later in Settings");
            let menu = texts.iter().find(|t| t.text.starts_with("Other Sign-In Options"));
            match (line, menu) {
                // (macOS 26's menu closes at times with nothing chosen: then its line is typed.)
                (Some(l), Some(_)) if later % 2 == 1 => { eprintln!("  typed: {}", l.text); screen.typed("Sign in L"); pump(Duration::from_millis(300)); screen.enter(); later += 1 }
                (Some(l), _) => { eprintln!("  pressed: {}", l.text); screen.point(l.at); screen.click(l.at); later += 1 }
                (None, Some(o)) => { eprintln!("  pressed: {}", o.text); screen.click(o.at); pump(Duration::from_secs(1)) }
                (None, None) => {}
            }
            continue
        }
        // A confirmation over the screen: its own answer (the screen's buttons still show behind it).
        if has("Are you sure") {
            if let Some(b) = ["Skip", "Don't Use", "Continue"].iter().find_map(|b| exactly(b)) { screen.click(b.at); continue }
        }
        if let Some(b) = BUTTONS.iter().find_map(|b| exactly(b)) { started |= b.text.trim() == "Get Started"; screen.click(b.at); continue }
        // The first screen, its greeting in one language after another: Return goes on in any (the language is
        // chosen on the next). (Any other screen with nothing to answer: Return, at most every 10 s.)
        if texts.len() <= 3 && last_enter.elapsed() > Duration::from_secs(10) { screen.enter(); last_enter = Instant::now() }
    }
}

/// In the VM's Terminal, the setup script from the metadata address run with sudo; done when the VM powers off.
fn terminal(screen: &Screen, vm: &VZVirtualMachine, secret: &str) -> Result<(), String> {
    // Finder's Utilities folder, Terminal in it (Spotlight finds nothing yet on a first start: still indexing).
    // Again every 30 s while no prompt shows (Finder can be slow to answer at first).
    let until = Instant::now() + Duration::from_secs(120);
    'open: loop {
        screen.click(screen.at(0.5, 0.45));
        pump(Duration::from_secs(1));
        screen.key(32, "U", true, true);
        pump(Duration::from_secs(3));
        screen.typed("Terminal");
        pump(Duration::from_secs(1));
        screen.key(31, "o", false, true);
        let again = Instant::now() + Duration::from_secs(30);
        while Instant::now() < again {
            pump(Duration::from_secs(1));
            if screen.read().iter().any(|t| t.text.contains("runner@") || t.text.ends_with(" %")) { break 'open }
        }
        if Instant::now() > until { return Err("its Terminal did not open".into()) }
    }
    screen.typed("curl -sf http://169.254.169.254/superci/config -o /tmp/setup.sh && sudo bash /tmp/setup.sh");
    screen.enter();
    // sudo's password, once it asks.
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        pump(Duration::from_secs(1));
        let texts = screen.read();
        if texts.iter().any(|t| t.text.contains("Password")) { break }
        if Instant::now() > until {
            return Err(format!("its setup script did not ask for the password ({})", texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" | ")))
        }
    }
    screen.typed(secret);
    screen.enter();
    let until = Instant::now() + Duration::from_secs(20 * 60);
    while unsafe { vm.state() } != VZVirtualMachineState::Stopped {
        if Instant::now() > until {
            return Err(format!("its setup script took more than 20 minutes ({})", screen.read().iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" | ")))
        }
        pump(Duration::from_secs(1));
    }
    Ok(())
}

/// What a macOS job needs: the image's folder, its folder, its size, its script, the ports forwarded to the
/// computer, and how long it may run.
pub struct Boot { pub image: PathBuf, pub dir: PathBuf, pub cpus: u32, pub memory_mb: u64, pub script: Vec<u8>, pub forward: Vec<(u16, std::net::SocketAddr)>, pub most: Duration }

/// Where saved states for jobs of a size are kept in an image's folder: `saved/<cpus>x<memory_mb>/<place>`, one per
/// macOS job this Mac runs at once (each a machine of its own: two VMs of one machine identifier do not run at once).
fn saved_dir(image: &Path, cpus: u32, memory_mb: u64) -> PathBuf { image.join("saved").join(format!("{cpus}x{memory_mb}")) }

/// Saved states for jobs of a size, one per place, made (or found made) in the image's folder. `first`: whether the
/// machine does what a job would wait for before it is saved (`FIRST`: an image of one's own).
pub fn save(image: &Path, cpus: u32, memory_mb: u64, places: u32, first: bool) -> Result<(), Unsaved> {
    (0..places.min(crate::MACOS_AT_ONCE)).try_for_each(|place| save_one(image, cpus, memory_mb, place, first).map(|_| ()))
}

/// Why a machine was not saved: it did not come up at all, or something about the saving (jobs boot it then).
#[derive(Debug)]
pub enum Unsaved { Silent, Other(String) }
impl From<String> for Unsaved { fn from(e: String) -> Self { Unsaved::Other(e) } }
impl From<&str> for Unsaved { fn from(e: &str) -> Self { Unsaved::Other(e.into()) } }
impl std::fmt::Display for Unsaved { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(match self { Unsaved::Silent => "it did not start again once it was made", Unsaved::Other(e) => e }) } }

/// The first thing a machine of an image of one's own does before it is saved, in place of a job's script: `runner` is
/// signed in, and Xcode's simulators are looked up once (the first look takes a minute or two, whoever takes it, and a
/// machine saved before it takes it in each job). Then it says so, and asks for a job's script as its LaunchDaemon does.
const FIRST: &str = r#"#!/bin/bash
u=$(id -u runner)
if defaults read /Library/Preferences/com.apple.loginwindow autoLoginUser >/dev/null 2>&1; then
  for i in $(seq 120); do launchctl print gui/$u >/dev/null 2>&1 && break; sleep 0.5; done
fi
sudo -u runner -H xcrun simctl list runtimes </dev/null >/dev/null 2>&1
curl -s --max-time 10 http://169.254.169.254:PORT/ready >/dev/null
for i in $(seq 600); do
  if curl -sf --max-time 1 -o /var/root/superci-next.sh http://169.254.169.254/superci/config; then exec /bin/bash /var/root/superci-next.sh; fi
  sleep 0.2
done
shutdown -h now
"#;
/// How long that may take.
const FIRST_MOST: Duration = Duration::from_secs(8 * 60);

/// Where a machine says that it is ready: heard once.
fn hears() -> Result<(std::net::SocketAddr, std::sync::Arc<std::sync::atomic::AtomicBool>), String> {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let (at, heard) = (l.local_addr().map_err(|e| e.to_string())?, std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let h = heard.clone();
    std::thread::spawn(move || if let Ok((mut c, _)) = l.accept() {
        let _ = c.read(&mut [0; 1024]);
        let _ = c.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        h.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    Ok((at, heard))
}

/// A saved state for jobs of a size: the image booted once at that size on a machine of its own, until its
/// LaunchDaemon asks for a job's script (none given), then paused and saved with clones of its disk and auxiliary
/// storage as they were. A job of that size resumes from it in about 4 s, where a boot takes about 10; its folder.
fn save_one(image: &Path, cpus: u32, memory_mb: u64, place: u32, first: bool) -> Result<PathBuf, Unsaved> {
    use superci_net::{pair, Settings, Stack};
    let at = saved_dir(image, cpus, memory_mb).join(place.to_string());
    if at.join("ready").is_file() { return Ok(at) }
    let making = at.with_extension("making");
    let _ = std::fs::remove_dir_all(&making);
    std::fs::create_dir_all(&making).map_err(|e| format!("{}: {e}", making.display()))?;
    let made = Machine::kept(image)?;
    clone(&made.disk, &making.join("disk.img"))?;
    clone(&made.aux, &making.join("aux.img"))?;
    std::fs::copy(image.join("hardware"), making.join("hardware")).map_err(|e| e.to_string())?;
    let identity = unsafe { VZMacMachineIdentifier::new().dataRepresentation() }.to_vec();
    std::fs::write(making.join("identifier"), &identity).map_err(|e| e.to_string())?;
    let machine = Machine::kept(&making)?;
    let (vm_end, stack_end) = pair().map_err(|e| e.to_string())?;
    // (No script at the metadata address: its LaunchDaemon goes on asking, and asks again once resumed.)
    let ready = if first { Some(hears()?) } else { None };
    let stack = match &ready {
        Some((at, _)) => Stack::start(stack_end, Settings { forward: vec![(crate::images::PORT, *at)], ..Settings::new(fresh(FIRST.replace("PORT", &crate::images::PORT.to_string()).as_bytes())) }),
        None => Stack::start(stack_end, Settings::new(vec![])),
    };
    let went = (|| {
        let config = machine.config(cpus as usize, memory_mb, Some(&vm_end))?;
        let vm = unsafe { VZVirtualMachine::initWithConfiguration(VZVirtualMachine::alloc(), &config) };
        placed(IMAGE_WAITS, Duration::from_secs(60), |b| unsafe { vm.startWithCompletionHandler(b) }).map_err(|e| format!("its VM did not start: {e}"))?;
        let running = || unsafe { vm.state() } == VZVirtualMachineState::Running;
        match &ready {
            None => pump(SAVED_AFTER),
            Some((_, heard)) => {
                let until = Instant::now() + FIRST_MOST;
                while !heard.load(std::sync::atomic::Ordering::Relaxed) && running() && Instant::now() < until { pump(Duration::from_millis(200)) }
                if !heard.load(std::sync::atomic::Ordering::Relaxed) { let _ = finished(Duration::from_secs(10), |b| unsafe { vm.stopWithCompletionHandler(b) }); return Err(Unsaved::Silent) }
                pump(Duration::from_secs(3));
            }
        }
        if !running() { return Err("its VM stopped before it was saved".into()) }
        finished(Duration::from_secs(30), |b| unsafe { vm.pauseWithCompletionHandler(b) }).map_err(|e| format!("its VM was not paused: {e}"))?;
        let state = NSURL::fileURLWithPath(&NSString::from_str(&making.join("state.vzvmsave").to_string_lossy()));
        finished(Duration::from_secs(120), |b| unsafe { vm.saveMachineStateToURL_completionHandler(&state, b) }).map_err(|e| format!("its state was not saved: {e}"))?;
        let _ = finished(Duration::from_secs(30), |b| unsafe { vm.stopWithCompletionHandler(b) });
        Ok(())
    })();
    stack.stop();
    drop(vm_end);
    went?;
    std::fs::write(making.join("ready"), "").map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&at);
    std::fs::rename(&making, &at).map_err(|e| e.to_string())?;
    Ok(at)
}

/// A job's script set to start with the computer's time and fresh randomness from it: a VM resumed from a saved state
/// wakes at the time it was saved (TLS and the runner need the time now), with the random pool every job from that
/// state shares; what is written to /dev/random is mixed into it. Nothing secret is made before the save: the image
/// has no SSH, and the runner's registration comes with the script.
fn fresh(script: &[u8]) -> Vec<u8> {
    let now = unsafe { libc::time(std::ptr::null_mut()) };
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::gmtime_r(&now, &mut t) };
    let mut seed = [0u8; 64];
    unsafe { libc::arc4random_buf(seed.as_mut_ptr().cast(), seed.len()) };
    let seed: String = seed.iter().map(|b| format!("{b:02x}")).collect();
    let line = format!("date -u {:02}{:02}{:02}{:02}{}.{:02} >/dev/null; echo {seed} >/dev/random\n", t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min, t.tm_year + 1900, t.tm_sec);
    match script.iter().position(|b| *b == b'\n').filter(|_| script.starts_with(b"#!")) {
        Some(i) => [&script[..=i], line.as_bytes(), &script[i + 1..]].concat(),
        None => [line.as_bytes(), script].concat(),
    }
}

/// Runs a macOS job's VM to its end, from clones of the image's disk and auxiliary storage (removed after): resumed
/// from its size's saved state where there is one, else booted, as also when macOS here resumes that state no more (one
/// saved before the Mac's own update). Its console: the script's own log is in the VM; here, what the VM did.
pub fn run(boot: Boot) -> Result<crate::vm::Ended, String> {
    if let Some(ended) = crate::vm::stood_in(&boot.dir, &boot.script, &[&boot.image], &boot.forward, boot.most, false) { return ended }
    // A saved state of its size no other job is resumed from now (held while it runs), else a boot.
    let held = (0..crate::MACOS_AT_ONCE).map(|p| saved_dir(&boot.image, boot.cpus, boot.memory_mb).join(p.to_string())).filter(|d| d.join("ready").is_file()).find_map(|d| {
        let lock = std::fs::File::open(d.join("ready")).ok()?;
        // SAFETY: an open file's descriptor.
        (unsafe { libc::flock(std::os::fd::AsRawFd::as_raw_fd(&lock), libc::LOCK_EX | libc::LOCK_NB) } == 0).then_some((d, lock))
    });
    let resume = held.is_some();
    let saved = held.as_ref().map_or_else(PathBuf::new, |(d, _)| d.clone());
    std::fs::create_dir_all(&boot.dir).map_err(|e| e.to_string())?;
    let (disk, aux, state) = (boot.dir.join("disk.img"), boot.dir.join("aux.img"), boot.dir.join("state.vzvmsave"));
    let own = |from: &Path| -> Result<Machine, String> {
        let from = Machine::kept(from)?;
        clone(&from.disk, &disk)?;
        clone(&from.aux, &aux)?;
        Ok(Machine { hardware: from.hardware, aux: aux.clone(), disk: disk.clone(), identity: from.identity })
    };
    let went = (|| {
        if resume {
            let machine = own(&saved)?;
            clone(&saved.join("state.vzvmsave"), &state)?;
            match turn(&machine, &boot, true, Some(&state))? { Turn::Ended(e) => return Ok(e), Turn::NotStarted(e) => println!("Its saved state is not resumed ({e}): it boots.") }
        }
        turn(&own(&boot.image)?, &boot, false, None).map(Turn::over)
    })();
    for f in [&disk, &aux, &state] { let _ = std::fs::remove_file(f); }
    went
}

/// Runs a VM on an image's folder itself, which keeps what it writes: what an image is made in.
pub fn make(boot: Boot) -> Result<crate::vm::Ended, String> { turn(&Machine::kept(&boot.image)?, &boot, true, None).map(Turn::over) }

/// How a VM's run went: whether it began at all.
enum Turn { Ended(crate::vm::Ended), NotStarted(String) }
impl Turn { fn over(self) -> crate::vm::Ended { match self { Turn::Ended(e) => e, Turn::NotStarted(e) => crate::vm::Ended { status: format!("did not start ({e})"), over: false, console: String::new() } } } }

/// A VM on a machine as it is, from its start (or from the saved `state`, which goes then) to its end. `clock`: its
/// script sets the time it is when the VM reads it (`fresh`).
fn turn(machine: &Machine, boot: &Boot, clock: bool, state: Option<&Path>) -> Result<Turn, String> {
    use superci_net::{pair, Settings, Stack};
    let (vm_end, stack_end) = pair().map_err(|e| e.to_string())?;
    let stack = Stack::start(stack_end, Settings { forward: boot.forward.clone(), as_read: clock.then_some(fresh as fn(&[u8]) -> Vec<u8>), ..Settings::new(boot.script.clone()) });
    let ended = (|| {
        let config = machine.config(boot.cpus as usize, boot.memory_mb, Some(&vm_end))?;
        let vm = unsafe { VZVirtualMachine::initWithConfiguration(VZVirtualMachine::alloc(), &config) };
        let asked = Instant::now();
        let went = match state {
            Some(state) => {
                let url = NSURL::fileURLWithPath(&NSString::from_str(&state.to_string_lossy()));
                placed(JOB_WAITS, Duration::from_secs(120), |b| unsafe { vm.restoreMachineStateFromURL_completionHandler(&url, b) })
                    .and_then(|()| placed(JOB_WAITS, Duration::from_secs(30), |b| unsafe { vm.resumeWithCompletionHandler(b) }))
            }
            // (A Mac busy with other work answers late: as long as a saved one gets.)
            None => placed(JOB_WAITS, Duration::from_secs(120), |b| unsafe { vm.startWithCompletionHandler(b) }),
        };
        if let Some(s) = state { let _ = std::fs::remove_file(s); }
        if let Err(e) = went { return Ok(Turn::NotStarted(e)) }
        println!("Its machine {} in {:.1} s.", if state.is_some() { "came back as it was saved" } else { "began" }, asked.elapsed().as_secs_f64());
        let started = Instant::now();
        let mut over = false;
        let status = loop {
            pump(Duration::from_millis(200));
            let state = unsafe { vm.state() };
            if state == VZVirtualMachineState::Stopped { break "ended".into() }
            if state == VZVirtualMachineState::Error { break "failed".into() }
            if !over && started.elapsed() >= boot.most {
                over = true;
                unsafe { vm.stopWithCompletionHandler(&block2::RcBlock::new(|_: *mut NSError| {})) };
            }
        };
        Ok::<_, String>(Turn::Ended(crate::vm::Ended { status, over, console: String::new() }))
    })();
    stack.stop();
    drop(vm_end);
    ended
}

/// An APFS clone of a file (its blocks shared until written).
fn clone(from: &Path, to: &Path) -> Result<(), String> {
    use std::os::unix::ffi::OsStrExt;
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let (f, t) = (c(from)?, c(to)?);
    let _ = std::fs::remove_file(to);
    // SAFETY: two valid C strings.
    if unsafe { libc::clonefile(f.as_ptr(), t.as_ptr(), 0) } != 0 { return Err(format!("{}: {}", to.display(), std::io::Error::last_os_error())) }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vm_refused_as_two_run_already_is_waited_for_and_one_refused_for_another_reason_is_not() {
        let error = |domain: &NSString, code: isize| NSError::new(code, domain);
        let (vz, other) = (unsafe { VZErrorDomain }.unwrap(), NSString::from_str("Other"));
        assert_eq!(why(&error(vz, 6)), TWO_RUN);
        for e in [error(vz, 1), error(&other, 6)] { assert_ne!(why(&e), TWO_RUN) }
        let asked = &std::cell::Cell::new(0);
        let two_then = |then: Result<(), String>| { asked.set(0); move || { asked.set(asked.get() + 1); if asked.get() < 3 { Err(TWO_RUN.to_string()) } else { then.clone() } } };
        assert_eq!((waited(Duration::from_secs(60), two_then(Ok(()))), asked.get()), (Ok(()), 3));
        assert_eq!((waited(Duration::from_secs(60), two_then(Err("no".into()))), asked.get()), (Err("no".into()), 3));
        assert_eq!((waited(Duration::ZERO, two_then(Ok(()))), asked.get()), (Err(TWO_RUN.into()), 1));
    }

    #[test]
    fn a_button_is_known_with_its_picture_read_as_a_letter_before_it() {
        for t in ["Sign in Later in Settings", " Sign in Later in Settings", "© Sign in Later in Settings", "D Sign in Later in Settings"] { assert!(says(t, "Sign in Later in Settings"), "{t}") }
        for t in ["Do not Sign in Later in Settings", "XSign in Later in Settings", "Sign in Later in Settings…"] { assert!(!says(t, "Sign in Later in Settings"), "{t}") }
        assert!(says("Continue", "Continue") && !says("You can Continue", "Continue") && !says("Customize Settings", "Settings"));
    }

    /// A server of one file, that does to each request in turn what `acts` says ("cut": half of what was asked, then
    /// gone; "empty": an answer with nothing in it; "drop": no answer; a status: that), and serves the ones after them.
    /// Its address, and what it was asked.
    fn serving(file: Vec<u8>, acts: &'static [&'static str]) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{BufRead, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let (url, asked) = (format!("http://{}/x.ipsw", server.local_addr().unwrap()), std::sync::Arc::new(std::sync::Mutex::new(vec![])));
        let all = asked.clone();
        std::thread::spawn(move || for c in server.incoming() {
            let mut c = c.unwrap();
            let lines: Vec<String> = std::io::BufReader::new(c.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()).collect();
            let head = lines[0].starts_with("HEAD");
            let range = lines.iter().find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string)).unwrap_or_default();
            let n = { let mut all = all.lock().unwrap(); all.push(if head { "HEAD".into() } else { range.clone() }); all.len() - 1 };
            let (from, to) = range.split_once('-').map_or((0, file.len() - 1), |(a, b)| (a.parse().unwrap(), b.parse().unwrap()));
            let part = if head { &[][..] } else { &file[from..=to] };
            let (status, long, given) = match acts.get(n).copied().unwrap_or("serve") {
                "drop" => continue,
                "serve" => (if head { "200 OK" } else { "206 Partial Content" }, to - from + 1, part),
                "cut" => ("206 Partial Content", part.len(), &part[..part.len() / 2]),
                "empty" => ("206 Partial Content", 0, &[][..]),
                s => (s, 0, &[][..]),
            };
            let _ = write!(c, "HTTP/1.1 {status}\r\ncontent-length: {long}\r\nconnection: close\r\n\r\n").and_then(|()| c.write_all(given));
        });
        (url, asked)
    }

    #[test]
    fn a_download_goes_on_where_it_stopped_when_the_network_was_away() {
        let dir = std::env::temp_dir().join(format!("superci-host-ipsw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file: Vec<u8> = (0..100_000u32).map(|n| (n % 251) as u8).collect();
        let (pause, long) = (Duration::from_millis(1), Duration::from_secs(60));
        // Its size not said at first, a part cut in the middle, then nothing in it, no answer and a busy server: whole
        // in the end, and never asked again for what it has.
        let (url, asked) = serving(file.clone(), &["drop", "503 Busy", "serve", "cut", "empty", "drop", "429 Slow down", "serve"]);
        let to = dir.join("a.ipsw");
        fetch(&url, &to, long, pause).unwrap();
        assert!(std::fs::read(&to).unwrap() == file && !dir.join("a.ipsw.part").exists());
        let asked = asked.lock().unwrap().clone();
        assert_eq!((&asked[..4], &asked[4..]), (&["HEAD", "HEAD", "HEAD", "0-99999"].map(String::from)[..], &["50000-99999"; 4].map(String::from)[..]));
        // There already: only its size is asked. One stopped before: gone on with.
        let (url, asked) = serving(file.clone(), &[]);
        fetch(&url, &to, long, pause).unwrap();
        assert_eq!(*asked.lock().unwrap(), ["HEAD"]);
        std::fs::write(dir.join("b.ipsw.part"), &file[..99_999]).unwrap();
        fetch(&url, &dir.join("b.ipsw"), long, pause).unwrap();
        assert!(std::fs::read(dir.join("b.ipsw")).unwrap() == file && asked.lock().unwrap().last().unwrap() == "99999-99999");
        // Nothing for too long, or an answer that will not change: said, and what came is kept.
        let to = dir.join("c.ipsw");
        assert!(fetch("http://127.0.0.1:1/x", &to, Duration::ZERO, pause).unwrap_err().starts_with("http://127.0.0.1:1/x: "));
        let (url, _) = serving(file.clone(), &["serve", "empty"]);
        assert_eq!(fetch(&url, &to, Duration::ZERO, pause).unwrap_err(), format!("{url}: nothing came"));
        let (url, _) = serving(file.clone(), &["404 Not Found", "serve", "cut", "403 Forbidden"]);
        assert_eq!(fetch(&url, &to, long, pause).unwrap_err(), format!("{url}: 404 Not Found"));
        assert_eq!(fetch(&url, &to, long, pause).unwrap_err(), format!("{url}: 403 Forbidden"));
        assert!(!to.exists() && std::fs::read(dir.join("c.ipsw.part")).unwrap() == file[..50_000]);
        assert_eq!(download("http://127.0.0.1:1/x", &to).unwrap_err(), "http://127.0.0.1:1/x is not an https address");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_us_keyboard_types_letters_digits_and_a_command_line() {
        assert_eq!((key_of('a'), key_of('A'), key_of('1'), key_of('!'), key_of(' ')), (Some((0, false)), Some((0, true)), Some((18, false)), Some((18, true)), Some((49, false))));
        assert_eq!((key_of('/'), key_of('&'), key_of('.'), key_of(':'), key_of('-')), (Some((44, false)), Some((26, true)), Some((47, false)), Some((41, true)), Some((27, false))));
        assert!("curl -sf http://169.254.169.254/superci/config -o /tmp/setup.sh && sudo bash /tmp/setup.sh".chars().all(|c| key_of(c).is_some()));
        assert!(password().chars().all(|c| key_of(c).is_some()) && password().len() == 20 && password() != password());
    }

    #[test]
    fn a_resumed_job_sets_the_time_and_reseeds_first() {
        let set = String::from_utf8(fresh(b"#!/bin/bash\necho hi\n")).unwrap();
        let (first, rest) = set.split_once('\n').unwrap();
        let (line, rest) = rest.split_once('\n').unwrap();
        assert_eq!((first, rest), ("#!/bin/bash", "echo hi\n"));
        let (date, seed) = line.split_once("; ").unwrap();
        assert!(date.starts_with("date -u ") && date.ends_with(" >/dev/null") && date[8..23].chars().filter(|c| c.is_ascii_digit()).count() == 14, "{line}");
        let seed = seed.strip_prefix("echo ").and_then(|s| s.strip_suffix(" >/dev/random")).unwrap();
        assert!(seed.len() == 128 && seed.chars().all(|c| c.is_ascii_hexdigit()), "{line}");
        assert_ne!(fresh(b"echo hi\n"), fresh(b"echo hi\n"), "each job its own seed");
        assert!(String::from_utf8(fresh(b"echo hi\n")).unwrap().starts_with("date -u "));
    }
}
