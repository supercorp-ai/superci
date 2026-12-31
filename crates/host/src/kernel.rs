//! The kernel a job's VM boots: GitHub's own, the one GitHub's hosted runners boot (Ubuntu's linux-azure build for the
//! image's Ubuntu release), from Ubuntu's archive, each of its two packages pinned by its SHA-256. Both packages are
//! layers of the image's disk too (the kernel in /boot, its modules under /usr/lib/modules, as GitHub's runner has
//! them); the kernel itself and the modules superci-init loads before the image's root is up (overlayfs) are kept
//! beside the disk, for its VMs.
use crate::faults::Step;
use crate::image::Layers;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A kernel GitHub's runners boot: Ubuntu's build `build` (its packages' version) of `version`, and the SHA-256s of
/// its two packages (the kernel unsigned, as a VM boots it; its modules).
#[derive(Clone, Debug, PartialEq)]
pub struct Pin { pub version: String, pub build: String, pub image: String, pub modules: String }

#[cfg(target_arch = "x86_64")]
const ARCH: &str = "amd64";
#[cfg(target_arch = "aarch64")]
const ARCH: &str = "arm64";

/// By Ubuntu release, the kernel GitHub's runners of it boot (`uname -r` and its packages, seen on them 2026-12-15):
/// `(release, version, build, kernel's SHA-256, modules' SHA-256)`. The first is the newest's.
#[cfg(target_arch = "x86_64")]
const PINS: [(u32, &str, &str, &str, &str); 2] = [
    (26, "7.0.0-1020-azure", "7.0.0-1020.21", "92cf027b04f49ab436836eb1ca1b4ee1dcf943ca48a4bdf1bd7582e979a062e3", "7482d6b61397b66f436c641d79ea2e05b246bae0171303bc0ab743eb634d0d97"),
    (24, "7.0.0-1020-azure", "7.0.0-1020.21~24.04.2", "7c78e590eaaa598f245e50b2b94d499238f0e0d85497cd1b63e852a7fa337598", "767f572167838188751425d38469e28cdf3aa56ea317d82d62d10aab9ed7cb6b"),
];
#[cfg(target_arch = "aarch64")]
const PINS: [(u32, &str, &str, &str, &str); 2] = [
    (26, "7.0.0-1024-azure", "7.0.0-1024.25", "ba45ea7c94a8d17aee27abd042230bc5e14b47443e3ba5006be1d85a38fdafc3", "d6585f24d4edb1e5def36d4d9b3b3723414248c849ed8fe2ad2ca112ceb97824"),
    (24, "7.0.0-1020-azure", "7.0.0-1020.21~24.04.2", "72270d13e4b1e6bf281bf3302a2009db75e9439f5ee3bfbc13720ca6cd404680", "081d926f507fb8519cdd59322a2e35efc988ca89e77c8617ee430f10422f1da3"),
];

/// The modules superci-init loads before the image's root is up, where its kernel's modules are: overlayfs, and on arm
/// the VM's clock (PL031: Apple's framework and Cloud Hypervisor give an arm VM one; the kernel sets the time from it as
/// it comes up, so a VM does not start in 1970, where apt takes Ubuntu's indexes as not valid yet).
#[cfg(target_arch = "x86_64")]
const FIRST: &[&str] = &["kernel/fs/overlayfs/overlay.ko.zst"];
#[cfg(target_arch = "aarch64")]
const FIRST: &[&str] = &["kernel/fs/overlayfs/overlay.ko.zst", "kernel/drivers/rtc/rtc-pl031.ko.zst"];
/// Modules taken too where the kernel has them as modules (else built in): binfmt_misc and virtiofs, for Rosetta (a
/// Mac's x64 jobs), a virtiofs share registered for x64 programs (on x64, the host tests' stand-in for it). Which were
/// taken, kept beside them (`OPTIONAL_FILE`).
const OPTIONAL: &[&str] = &["kernel/fs/binfmt_misc.ko.zst", "kernel/fs/fuse/virtiofs.ko.zst"];
const OPTIONAL_FILE: &str = "optional";
/// On Windows, the modules its VMs' network is carried by (vsock, and Hyper-V's sockets: its computer gives no network
/// device), kept under `modules/link/`, where superci-init loads them in its order (see its `link`).
/// (A debug build takes them on any system when `SUPERCI_HOST_LINK=1`, for its tests.)
fn link() -> &'static [&'static str] {
    const MODULES: &[&str] = &["kernel/net/vmw_vsock/vsock.ko.zst", "kernel/net/vmw_vsock/hv_sock.ko.zst"];
    #[cfg(debug_assertions)]
    if std::env::var("SUPERCI_HOST_LINK").is_ok_and(|v| v == "1") { return MODULES }
    #[cfg(windows)]
    { MODULES }
    #[cfg(not(windows))]
    { &[] }
}
/// Where a module is kept in the kernel's folder: its file's name, under `link/` for one of `link()`.
fn kept_as(m: &str) -> PathBuf {
    let name = m.rsplit('/').next().unwrap_or(m);
    if link().contains(&m) { Path::new("link").join(name) } else { PathBuf::from(name) }
}

/// The kernel an image of this Ubuntu release boots (one not known: the newest's, as `ubuntu-latest`). (A debug build
/// may be given another, for its tests: `SUPERCI_HOST_KERNEL`, `version build sha256 sha256`.)
pub fn pin(release: Option<u32>) -> Pin {
    #[cfg(debug_assertions)]
    if let Some(said) = std::env::var("SUPERCI_HOST_KERNEL").ok().filter(|k| !k.is_empty()) {
        let mut w = said.split_whitespace().map(str::to_string);
        let mut next = || w.next().unwrap_or_default();
        return Pin { version: next(), build: next(), image: next(), modules: next() };
    }
    let (_, version, build, image, modules) = PINS.iter().find(|p| Some(p.0) == release).unwrap_or(&PINS[0]);
    Pin { version: version.to_string(), build: build.to_string(), image: image.to_string(), modules: modules.to_string() }
}

/// Where Ubuntu keeps this architecture's packages: its archive (its mirrors, everywhere) and its ports' for arm.
#[cfg(target_arch = "x86_64")]
const POOL: &str = "http://archive.ubuntu.com/ubuntu/pool/main/l";
#[cfg(target_arch = "aarch64")]
const POOL: &str = "http://ports.ubuntu.com/ubuntu-ports/pool/main/l";

/// Where a pinned kernel's packages' files are, in the order asked: Launchpad's, which keeps every build and is quick
/// from clouds (Ubuntu's archive took over 6 minutes for 150 MB from a GitHub runner), then Ubuntu's archive (its
/// source's folder: a backport, `~24.04.2`, is `linux-azure-7.0`'s). Each file is checked by its SHA-256, so any of
/// them will do. (A debug build may be given its own, a space between
/// each: `SUPERCI_HOST_UBUNTU`.)
fn archives(pin: &Pin) -> Vec<String> {
    #[cfg(debug_assertions)]
    if let Some(at) = std::env::var("SUPERCI_HOST_UBUNTU").ok().filter(|a| !a.is_empty()) { return at.split_whitespace().map(str::to_string).collect() }
    let source = match pin.build.contains('~') {
        true => format!("linux-azure-{}", pin.version.split('.').take(2).collect::<Vec<_>>().join(".")),
        false => "linux-azure".into(),
    };
    vec!["https://launchpad.net/ubuntu/+archive/primary/+files".into(), format!("{POOL}/{source}")]
}

impl Pin {
    /// One as an image says its runner booted it (`dev.superci.kernel`: `version build sha256 sha256`, as `pin` is
    /// given); none if it says it otherwise.
    pub fn said(text: &str) -> Option<Pin> {
        let w: Vec<&str> = text.split_whitespace().collect();
        // (Each word one at least a byte long: split so.)
        let name = |s: &str| s.bytes().all(|b| b.is_ascii_alphanumeric() || b".~+-".contains(&b));
        let sha = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        match w[..] {
            [version, build, image, modules] if name(version) && name(build) && sha(image) && sha(modules) => Some(Pin { version: version.into(), build: build.into(), image: image.into(), modules: modules.into() }),
            _ => None,
        }
    }

    /// Its packages' files, each with its SHA-256: the kernel's, its modules'.
    fn files(&self) -> [(String, &str); 2] {
        let (v, b) = (&self.version, &self.build);
        [(format!("linux-image-unsigned-{v}_{b}_{ARCH}.deb"), &self.image), (format!("linux-modules-{v}_{b}_{ARCH}.deb"), &self.modules)]
    }
}

/// Its packages kept in `blobs` (fetched from Ubuntu's archive where not kept yet, each checked by its SHA-256): the
/// layers of an image's disk.
pub fn layers(pin: &Pin, blobs: &Path) -> Result<Layers, String> {
    std::fs::create_dir_all(blobs).step().map_err(|e| e.to_string())?;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(300))).build().into();
    let layers = pin.files().into_iter().map(|(file, sha)| {
        let d = format!("sha256:{sha}");
        let at = blobs.join(d.replace(':', "-"));
        if !at.exists() {
            eprintln!("Getting GitHub's kernel: {file}.");
            // (Each archive asked in turn, all three times, 1 s and 2 s apart: one that resets, times out (5 minutes
            // for a file at most), is missing it or gives other bytes passed over. What each said the last time, when none gave it.)
            let mut said = vec![];
            for round in 0..3u64 {
                if round > 0 { std::thread::sleep(Duration::from_secs(round)) }
                said.clear();
                let got = archives(pin).iter().map(|a| format!("{a}/{file}")).find_map(|url| agent.get(&url).call().map_err(|e| format!("{url}: {e}"))
                    .and_then(|mut r| crate::image::keep(r.body_mut().with_config().limit(u64::MAX).reader(), &url, &d, &at)).map_err(|e| said.push(e)).ok());
                if got.is_some() { return Ok(d) }
            }
            return Err(said.join("; "));
        }
        Ok(d)
    }).collect::<Result<Vec<_>, String>>()?;
    Ok(Layers { digest: layers[1].clone(), layers, only: String::new(), into: String::new(), touch: vec![], boot: false })
}

/// Where a disk's VMs find their kernel: beside it, `<disk>.kernel`.
pub fn beside(disk: &Path) -> PathBuf {
    let mut at = disk.as_os_str().to_owned();
    at.push(".kernel");
    PathBuf::from(at)
}

/// The kernel and the modules superci-init loads first, from its packages in `blobs`, kept at `at` (made whole or not
/// at all; kept already, as it is): `vmlinuz`, as this computer's VMs boot it (an arm kernel uncompressed: Apple's
/// framework and Cloud Hypervisor boot it so), and `modules/`.
pub fn unpack(pin: &Pin, blobs: &Path, at: &Path) -> Result<(), String> {
    if whole(at) { return Ok(()) }
    let mut part = at.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let _ = std::fs::remove_dir_all(&part);
    // (Not made: nothing of it left.)
    let made = made(pin, blobs, &part);
    if made.is_err() { let _ = std::fs::remove_dir_all(&part); }
    made?;
    let _ = std::fs::remove_dir_all(at);
    std::fs::rename(&part, at).step().map_err(|e| e.to_string())
}

/// Whether a kernel is kept at `at` with every module taken now: one kept with fewer, as an earlier build took, is made
/// again.
pub fn whole(at: &Path) -> bool { at.join("vmlinuz").is_file() && at.join("modules").join(OPTIONAL_FILE).is_file() && FIRST.iter().chain(link()).all(|m| at.join("modules").join(kept_as(m)).is_file()) }

/// The kernel and its first modules unpacked into `part`.
fn made(pin: &Pin, blobs: &Path, part: &Path) -> Result<(), String> {
    // (`link/` only where there are such modules: on Windows.)
    std::fs::create_dir_all(part.join("modules").join(if link().is_empty() { "" } else { "link" })).step().map_err(|e| e.to_string())?;
    let [(image_file, image), (modules_file, modules)] = pin.files();
    let blob = |sha: &str| blobs.join(format!("sha256-{sha}"));
    let mut kernel = vec![];
    files(&blob(image), &image_file, |path, r| {
        if path != format!("boot/vmlinuz-{}", pin.version) { return Ok(false) }
        r.read_to_end(&mut kernel).step().map_err(|e| format!("{image_file}: {e}"))?;
        Ok(true)
    })?;
    if kernel.is_empty() { return Err(format!("{image_file} has no boot/vmlinuz-{}", pin.version)) }
    // (Gzipped, as an arm kernel is in its package: uncompressed.)
    if kernel.starts_with(&[0x1f, 0x8b]) {
        let mut plain = vec![];
        flate2::read::GzDecoder::new(&kernel[..]).read_to_end(&mut plain).step().map_err(|e| format!("{image_file}: its kernel: {e}"))?;
        kernel = plain;
    }
    std::fs::write(part.join("vmlinuz"), &kernel).step().map_err(|e| e.to_string())?;
    let mut found: Vec<&str> = vec![];
    // (Under /usr/lib/modules in 26.04's packages, /lib/modules in 24.04's.)
    let module_of = |path: &str| path.strip_prefix("usr/").unwrap_or(path).strip_prefix(&format!("lib/modules/{}/", pin.version)).map(str::to_string);
    files(&blob(modules), &modules_file, |path, r| {
        let Some(m) = module_of(path).and_then(|p| FIRST.iter().chain(OPTIONAL).chain(link()).find(|m| **m == p).copied()) else { return Ok(false) };
        let mut out = std::fs::File::create(part.join("modules").join(kept_as(m))).step().map_err(|e| e.to_string())?;
        std::io::copy(r, &mut out).step().map_err(|e| format!("{modules_file}: {e}"))?;
        found.push(m);
        Ok(found.len() == FIRST.len() + OPTIONAL.len() + link().len())
    })?;
    if !FIRST.iter().chain(link()).all(|m| found.contains(m)) { return Err(format!("{modules_file} has not all of {}", FIRST.iter().chain(link()).copied().collect::<Vec<_>>().join(", "))) }
    let taken: Vec<&str> = OPTIONAL.iter().filter(|m| found.contains(m)).map(|m| m.rsplit('/').next().unwrap_or(m)).collect();
    std::fs::write(part.join("modules").join(OPTIONAL_FILE), taken.join("\n")).step().map_err(|e| e.to_string())
}

/// Each file of a Debian package (its `data.tar`, plain as Ubuntu's kernel packages have it), by its path without the
/// leading `./`, given to `each` until it says it has all it wants.
fn files(deb: &Path, name: &str, mut each: impl FnMut(&str, &mut dyn Read) -> Result<bool, String>) -> Result<(), String> {
    let at = |e: std::io::Error| format!("{name}: {e}");
    let mut r = std::io::BufReader::new(std::fs::File::open(deb).step().map_err(at)?);
    let mut magic = [0u8; 8];
    r.read_exact(&mut magic).step().map_err(at)?;
    if &magic != b"!<arch>\n" { return Err(format!("{name}: not a Debian package")) }
    loop {
        // (Each member: a header of 60 bytes, its name the first 16, its size in decimal at 48; its bytes padded to an
        // even length.)
        let mut header = [0u8; 60];
        if r.read_exact(&mut header).is_err() { return Err(format!("{name}: no data.tar in it")) }
        let size: u64 = String::from_utf8_lossy(&header[48..58]).trim().parse().map_err(|_| format!("{name}: not whole"))?;
        if !header.starts_with(b"data.tar ") && !header.starts_with(b"data.tar/") {
            let skip = size + size % 2;
            if std::io::copy(&mut (&mut r).take(skip), &mut std::io::sink()).step().map_err(at)? < skip { return Err(format!("{name}: not whole")) }
            continue
        }
        let mut tar = tar::Archive::new((&mut r).take(size));
        for entry in tar.entries().step().map_err(at)? {
            let mut entry = entry.step().map_err(at)?;
            let path = entry.path().step().map_err(at)?.to_string_lossy().trim_start_matches("./").to_string();
            if each(&path, &mut entry)? { return Ok(()) }
        }
        return Ok(())
    }
}

#[test]
fn a_kernel_an_image_says_is_taken_only_as_names_and_sha256s() {
    let sha = "a".repeat(64);
    assert_eq!(Pin::said(&format!("7.0.0-1018-aws 7.0.0-1018.18~24.04.1 {sha} {sha}")).map(|p| p.build), Some("7.0.0-1018.18~24.04.1".into()));
    for bad in [format!("../x 1 {sha} {sha}"), format!("v b/c {sha} {sha}"), format!("v b {sha} abc"), format!("v b xyz{} {sha}", &sha[3..]), format!("v b {sha}"), String::new()] { assert_eq!(Pin::said(&bad), None, "{bad}") }
}

#[test]
fn a_kernels_packages_are_asked_of_launchpad_then_of_ubuntus_archive_in_its_sources_folder() {
    let pin = |build: &str| Pin { version: "7.0.0-1020-azure".into(), build: build.into(), image: String::new(), modules: String::new() };
    assert_eq!(archives(&pin("7.0.0-1020.21")), ["https://launchpad.net/ubuntu/+archive/primary/+files".into(), format!("{POOL}/linux-azure")]);
    assert_eq!(archives(&pin("7.0.0-1020.21~24.04.2"))[1], format!("{POOL}/linux-azure-7.0"));
}

#[test]
fn a_kernel_is_pinned_by_the_images_ubuntu_release_the_newest_for_any_other() {
    assert_eq!(pin(Some(24)).build, PINS[1].2);
    assert_eq!(pin(Some(26)), pin(None));
    assert_eq!(pin(Some(22)).build, PINS[0].2);
    assert_eq!(beside(Path::new("/d/abc.systemd.ext4")), Path::new("/d/abc.systemd.ext4.kernel"));
}
