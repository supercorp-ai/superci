//! A job's image: pulled from its registry (plain registry HTTP, each layer checked by its digest), then made into
//! one ext4 disk inside a builder VM (its layers unpacked as root there: owners, devices and setuid as the image has
//! them, nothing done as root here), kept once per image and the runner it carries, read-only under each job's own.
use crate::faults::Step;
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MANIFESTS: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";
/// A layer read over the job's network, from the computer: the metadata address's port for it.
const LAYERS_PORT: u16 = 81;

/// GitHub's architecture names for this computer's, as registries say them.
#[cfg(target_arch = "aarch64")] const NATIVE: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))] const NATIVE: &str = "amd64";
/// The architecture this process pulls images of: this computer's, or amd64 where it makes a Mac's x64 jobs' disk
/// (`disk --arch=x64`, run by Rosetta).
static ARCH: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
/// Pull amd64 images from here on (a process making a Mac's x64 jobs' disk).
pub fn amd64() { let _ = ARCH.set("amd64"); }
fn arch() -> &'static str { ARCH.get().copied().unwrap_or(NATIVE) }
/// Whether this process makes a Mac's x64 jobs' disk (`amd64` was called): its build VM runs the image's tools by Rosetta.
fn rosetta() -> bool { ARCH.get().is_some() }

/// An image's layers to unpack: each one's digest, and the folder taken from it alone (empty: all of it).
#[derive(Clone, Debug)]
/// (`into`: the folder its files go under, none: the root; `touch`: empty files made once it is unpacked.)
pub struct Layers { pub digest: String, pub layers: Vec<String>, pub only: String, pub into: String, pub touch: Vec<String>, pub boot: bool }

/// Where a registry is asked: `https://HOST`, or in a debug build `SUPERCI_HOST_REGISTRY` (a test's own registry, for
/// every name).
#[cfg(debug_assertions)]
fn registry(host: &str) -> String { std::env::var("SUPERCI_HOST_REGISTRY").ok().filter(|r| !r.is_empty()).unwrap_or_else(|| format!("https://{host}")) }
#[cfg(not(debug_assertions))]
fn registry(host: &str) -> String { format!("https://{host}") }

pub(crate) struct Registry { agent: ureq::Agent, base: String, repo: String, bearer: Option<String> }

impl Registry {
    /// `host/repo[:tag|@digest]` (Docker Hub's short names as `docker.io/library/…`).
    pub(crate) fn of(reference: &str) -> (Registry, String) {
        let (name, at) = match reference.rsplit_once('@') { Some((n, d)) => (n, d.to_string()), None => match reference.rsplit_once(':').filter(|(_, t)| !t.contains('/')) { Some((n, t)) => (n, t.to_string()), None => (reference, "latest".to_string()) } };
        let (host, repo) = name.split_once('/').filter(|(h, _)| h.contains('.') || h.contains(':')).unwrap_or(("docker.io", name));
        let repo = if host == "docker.io" && !repo.contains('/') { format!("library/{repo}") } else { repo.to_string() };
        let host = if host == "docker.io" { "registry-1.docker.io" } else { host };
        let agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(300))).build().into();
        (Registry { agent, base: format!("{}/v2/{repo}", registry(host)), repo, bearer: None }, at)
    }

    pub(crate) fn get(&mut self, path: &str, accept: &str) -> Result<ureq::http::Response<ureq::Body>, String> { self.get_part(path, accept, None) }

    /// As `get`, for the bytes `range` names (`bytes=FROM-TO`), where it names some.
    pub(crate) fn get_part(&mut self, path: &str, accept: &str, range: Option<&str>) -> Result<ureq::http::Response<ureq::Body>, String> {
        let call = |me: &Self| {
            let once = || {
                let mut req = me.agent.get(&format!("{}/{path}", me.base)).header("accept", accept);
                if let Some(r) = range { req = req.header("range", r) }
                if let Some(t) = &me.bearer { req = req.header("authorization", &format!("Bearer {t}")) }
                req.call()
            };
            // (A connection the registry drops or resets, asked again twice, a second apart: it answers by its status.)
            let mut r = once();
            for _ in 0..2 {
                if r.is_ok() { break }
                std::thread::sleep(Duration::from_secs(1));
                r = once();
            }
            r.map_err(|e| format!("{}: {e}", me.repo))
        };
        let r = call(self).step()?;
        // (Asked for a token first: one taken, then asked again with it; what it answers then, given on.)
        if r.status() != 401 || self.bearer.is_some() { return Ok(r) }
        let challenge = r.headers().get("www-authenticate").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
        self.bearer = Some(self.token(&challenge).step()?);
        call(self).step()
    }

    /// A token from the realm the registry's challenge names (anonymous: public images).
    fn token(&self, challenge: &str) -> Result<String, String> {
        let params = challenge.strip_prefix("Bearer ").ok_or_else(|| format!("{}: asks for a sign-in", self.repo)).step()?;
        let field = |k: &str| params.split(',').find_map(|p| p.trim().strip_prefix(&format!("{k}=")).map(|v| v.trim_matches('"').to_string())).unwrap_or_default();
        let url = format!("{}?service={}&scope={}", field("realm"), field("service"), field("scope"));
        let v: serde_json::Value = self.agent.get(&url).call().step().map_err(|e| e.to_string())?.body_mut().read_json().step().map_err(|e| e.to_string())?;
        v["token"].as_str().or(v["access_token"].as_str()).map(str::to_string).ok_or_else(|| format!("{}: no token", self.repo))
    }

    fn manifest(&mut self, at: &str) -> Result<serde_json::Value, String> {
        let mut r = self.get(&format!("manifests/{at}"), MANIFESTS).step()?;
        if r.status() != 200 { return Err(format!("{}:{at}: {}", self.repo, r.status())) }
        r.body_mut().read_json().map_err(|e| e.to_string())
    }
}

/// An image's manifest for this computer's architecture (an index's one for it, where its registry has an index), and
/// its digest.
fn manifest(reference: &str) -> Result<(Registry, String, serde_json::Value), String> {
    let (mut reg, at) = Registry::of(reference);
    let m = reg.manifest(&at).step()?;
    let Some(list) = m["manifests"].as_array() else { return Ok((reg, at, m)) };
    let one = list.iter().find(|d| d["platform"]["os"] == "linux" && d["platform"]["architecture"] == arch()).ok_or_else(|| format!("{reference} has no linux/{} image", arch()))?;
    let digest = one["digest"].as_str().unwrap_or_default().to_string();
    let m = reg.manifest(&digest).step()?;
    Ok((reg, digest, m))
}

/// An image as its registry says it (this computer's architecture), without fetching a layer.
pub struct Sized {
    /// Its digest, as `pull` keeps it.
    pub digest: String,
    /// Its layers' size: what pulling it fetches.
    pub bytes: u64,
    /// Whether its jobs boot with its own systemd (`boots`).
    pub boots: bool,
    /// The kernel it says its runner booted (`dev.superci.kernel`, SuperCI's copy of GitHub's image says it: see
    /// `kernel::Pin::said`).
    pub kernel: Option<String>,
    /// The CodeQL bundle it says GitHub's image has (`dev.superci.codeql`, `version/arch`).
    pub codeql: Option<String>,
}

pub fn size(reference: &str) -> Result<Sized, String> {
    let (_, digest, m) = manifest(reference)?;
    let said = |k: &str| m["annotations"][k].as_str().filter(|c| !c.is_empty()).map(str::to_string);
    Ok(Sized { bytes: m["layers"].as_array().into_iter().flatten().filter_map(|l| l["size"].as_u64()).sum(), boots: boots(&m), kernel: said("dev.superci.kernel"), codeql: said("dev.superci.codeql"), digest })
}

/// Whether an image's jobs boot it with its own systemd, as GitHub's runner boots (SuperCI's copy of GitHub's image
/// says so: `dev.superci.boot=systemd`); others are run by superci-init alone.
fn boots(m: &serde_json::Value) -> bool { m["annotations"]["dev.superci.boot"] == "systemd" }

/// Whether a disk's jobs boot with its image's systemd: its name says (`disk_name`).
pub fn boots_systemd(disk: &str) -> bool { disk.ends_with(".systemd.ext4")
}

/// How a disk is made (GitHub's runner account added where an image has none, since 2): a disk made otherwise is made
/// again.
const DISK_SETUP: u32 = 2;

/// The name of the disk of these images (each one's digest and the folder taken from it), as `disk` keeps it; one whose
/// jobs boot with the image's systemd says so (`.systemd.ext4`), for the jobs started on it.
pub fn disk_name(images: &[(&str, &str)], packages: &[&str], boot: bool) -> String {
    let mut setup = format!("{DISK_SETUP} {}", images.iter().map(|(d, only)| format!("{d}:{only}")).collect::<Vec<_>>().join(" "));
    if !packages.is_empty() {
        setup.push_str(" apt:");
        setup.push_str(&packages.join(","));
    }
    format!("{:x}{}.ext4", Sha256::digest(setup), if boot { ".systemd" } else { "" })
}

/// An image's layers (this computer's architecture), each kept in `blobs` (checked by its digest; one kept already
/// is not fetched again). The digest of its manifest.
pub fn pull(reference: &str, only: &str, blobs: &Path) -> Result<Layers, String> {
    let (mut reg, digest, m) = manifest(reference).step()?;
    std::fs::create_dir_all(blobs).step().map_err(|e| e.to_string())?;
    let all = m["layers"].as_array().map_or(0, Vec::len);
    let layers = m["layers"].as_array().into_iter().flatten().enumerate().map(|(i, l)| {
        let d = l["digest"].as_str().unwrap_or_default().to_string();
        let kind = l["mediaType"].as_str().unwrap_or_default();
        if !kind.contains("gzip") { return Err(format!("{reference}: a layer of {kind}, not gzip")) }
        let file = blobs.join(d.replace(':', "-"));
        if !file.exists() {
            let says = format!("Pulling {reference}: layer {} of {all}", i + 1);
            eprintln!("{says} ({} MB).", l["size"].as_u64().unwrap_or(0).div_ceil(1 << 20));
            fetch(&mut reg, reference, &says, &d, l["size"].as_u64().unwrap_or(0), &file)?;
        }
        Ok(d)
    }).collect::<Result<Vec<_>, String>>()?;
    Ok(Layers { digest, layers, only: only.to_string(), into: String::new(), touch: vec![], boot: boots(&m) })
}

#[cfg(debug_assertions)]
fn github_api() -> String { std::env::var("SUPERCI_HOST_GITHUB").unwrap_or(String::from("https://api.github.com")) }
#[cfg(not(debug_assertions))]
fn github_api() -> String { "https://api.github.com".into() }

/// GitHub's CodeQL bundle as an image says it (`version/arch`): its version, its arch, an agent to fetch it with, its
/// digest as GitHub says it, and where it is.
pub struct Bundle { version: String, arch: String, agent: ureq::Agent, digest: String, url: String }

fn codeql_bundle(at: &str) -> Result<Bundle, String> {
    let (version, arch) = at.split_once('/').filter(|(v, a)| *a == "x64" && !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-'))
        .ok_or_else(|| format!("no CodeQL bundle for {at}"))?;
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_connect(Some(Duration::from_secs(10))).timeout_recv_response(Some(Duration::from_secs(30))).timeout_recv_body(Some(Duration::from_secs(600))).build().into();
    let release: serde_json::Value = agent.get(&format!("{}/repos/github/codeql-action/releases/tags/codeql-bundle-v{version}", github_api())).header("accept", "application/vnd.github+json").call().step().map_err(|e| format!("CodeQL {version}: {e}"))?
        .body_mut().read_json().step().map_err(|e| format!("CodeQL {version}: {e}"))?;
    let asset = release["assets"].as_array().into_iter().flatten().find(|a| a["name"] == "codeql-bundle-linux64.tar.gz").ok_or_else(|| format!("CodeQL {version}: GitHub has no bundle for it"))?;
    let (d, url) = (asset["digest"].as_str().unwrap_or_default().to_string(), asset["browser_download_url"].as_str().unwrap_or_default().to_string());
    if !d.starts_with("sha256:") { return Err(format!("CodeQL {version}: GitHub says no digest for its bundle")) }
    Ok(Bundle { version: version.to_string(), arch: arch.to_string(), agent, digest: d, url })
}

/// Each part's digest and the folder taken from it.
pub type Parts = Vec<(String, String)>;

/// The parts a job image's disk is made of, as `disk` names it (each one's digest and the folder taken from it), known
/// without fetching a layer: the image; an x64 disk's twins, where its CI made them; GitHub's CodeQL, where the image
/// says GitHub's has it; the runner's folder; the kernel's packages. So that a disk made already is known to be (and
/// kept, and its room not counted as wanted again) before anything is fetched. (`sized` is the image as `size` said it,
/// `runner` the runner's digest: each fetched once.) With its CodeQL bundle, as GitHub said it, for `codeql`.
pub fn parts(image: &str, sized: &Sized, x64: bool, runner: Option<&str>, kernel: &str) -> Result<(Parts, Option<Bundle>), String> {
    let mut parts = vec![(sized.digest.clone(), String::new())];
    if x64 { if let Ok((_, twins, _)) = manifest(&twins_of(image, &sized.digest)) { parts.push((twins, String::new())) } }
    let bundle = sized.codeql.as_deref().map(codeql_bundle).transpose()?;
    if let Some(b) = &bundle { parts.push((b.digest.clone(), String::new())) }
    if let Some(r) = runner { parts.push((r.to_string(), "home/runner/".into())) }
    parts.push((kernel.to_string(), String::new()));
    Ok((parts, bundle))
}

/// Where an image's twins are, as its CI names them: by the image's digest, beside it.
pub fn twins_of(image: &str, digest: &str) -> String {
    let repo = image.rsplit_once(':').filter(|(_, t)| !t.contains('/')).map_or(image, |(r, _)| r);
    format!("{repo}:twins-{}", digest.trim_start_matches("sha256:"))
}

/// GitHub's CodeQL bundle (`version/arch` as an image says it; x64 alone has one), fetched from GitHub by this computer
/// (its terms allow no copies given on, so no image carries it), checked by the digest GitHub says, and put where
/// GitHub's image keeps it: its tool cache, with the files that say it is whole.
pub fn codeql(bundle: &Bundle, blobs: &Path) -> Result<Layers, String> {
    let Bundle { version, arch, agent, digest: d, url } = bundle;
    let (version, arch, d) = (version.as_str(), arch.as_str(), d.clone());
    // (Its image's layers pulled first: the folder is there.)
    let file = blobs.join(d.replace(':', "-"));
    if !file.exists() {
        eprintln!("Getting CodeQL {version} from GitHub.");
        let mut r = agent.get(url).call().step().map_err(|e| format!("CodeQL {version}: {e}"))?;
        if r.status() != 200 { return Err(format!("CodeQL {version}: {}", r.status())) }
        keep(r.body_mut().with_config().limit(u64::MAX).reader(), &format!("CodeQL {version}"), &d, &file)?;
    }
    let into = format!("opt/hostedtoolcache/CodeQL/{version}/{arch}");
    Ok(Layers { digest: d.clone(), layers: vec![d], only: String::new(), touch: vec![format!("{into}/pinned-version"), format!("{into}.complete")], into, boot: false })
}

/// A layer of `reference` fetched into `file`, checked by its digest `d`; how far it is said after each part, after
/// `says` (which layer of which image), for a big layer's minutes.
fn fetch(reg: &mut Registry, reference: &str, says: &str, d: &str, size: u64, file: &Path) -> Result<(), String> {
    let what = format!("{reference}: layer {d}");
    let part = file.with_extension("part");
    // (One writer at a time: a maker left running by a host that restarted goes on appending to the part, so this
    // one waits for it, and takes what it kept when it is done. Open to read as well: Windows locks no file opened only
    // to append.)
    let lock = std::fs::OpenOptions::new().create(true).append(true).read(true).open(file.with_extension("lock")).step().map_err(|e| e.to_string())?;
    lock.lock().step().map_err(|e| e.to_string())?;
    if file.exists() { return Ok(()) }
    // (Tries in a row that brought nothing: after the third, the layer is not got.)
    let mut failed = 0;
    loop {
        let have = std::fs::metadata(&part).map_or(0, |m| m.len());
        if size > 0 && have >= size { break }
        // (A layer of no size said: asked for whole.)
        let range = (size > 0).then(|| format!("bytes={have}-{}", (have + PART).min(size) - 1));
        let got = (|| {
            let mut r = reg.get_part(&format!("blobs/{d}"), "*/*", range.as_deref()).step()?;
            let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&part).step().map_err(|e| e.to_string())?;
            match r.status().as_u16() {
                206 => {}
                // (A registry that gives the whole layer, not the part: taken from its start.)
                200 => out.set_len(0).step().map_err(|e| e.to_string())?,
                s => return Err(format!("{what}: {s}")),
            }
            let whole = r.status() == 200;
            std::io::copy(&mut r.body_mut().with_config().limit(u64::MAX).reader(), &mut out).step().map_err(|e| format!("{what}: {e}"))?;
            Ok(whole)
        })();
        let now = std::fs::metadata(&part).map_or(0, |m| m.len());
        match got {
            Ok(true) => break,
            Ok(false) => { failed = 0; eprintln!("{says}, {} of {} MB.", now >> 20, size.div_ceil(1 << 20)) }
            Err(e) if now > have => { failed = 0; eprintln!("  ({e}: going on from {} MB)", now >> 20) }
            Err(e) => { failed += 1; if failed == 3 { return Err(e) } std::thread::sleep(std::time::Duration::from_secs(1)) }
        }
    }
    // (Checked whole by its digest: one that is not what was asked for, let go of, for the next pull to fetch anew.)
    let mut hash = Sha256::new();
    std::io::copy(&mut std::fs::File::open(&part).step().map_err(|e| e.to_string())?, &mut hash).step().map_err(|e| e.to_string())?;
    let got = format!("sha256:{:x}", hash.finalize());
    if got != d { let _ = std::fs::remove_file(&part); return Err(format!("{what} came as {got}")) }
    std::fs::rename(&part, file).step().map_err(|e| e.to_string())
}

/// The most of a layer asked for at once: each part must come within the body's time (300 s, so 0.22 MB/s at least),
/// and one cut off midway goes on from where it stopped.
const PART: u64 = 64 << 20;

/// What `body` gives kept in `file`, when its digest is `d` (`what`: it, for what is said when not).
pub(crate) fn keep(mut body: impl Read, what: &str, d: &str, file: &Path) -> Result<(), String> {
    let part = file.with_extension("part");
    let mut out = std::fs::File::create(&part).step().map_err(|e| e.to_string())?;
    let (mut hash, mut b) = (Sha256::new(), vec![0; 1 << 20]);
    loop {
        let n = body.read(&mut b).step().map_err(|e| format!("{what}: {e}"))?;
        if n == 0 { break }
        hash.update(&b[..n]);
        out.write_all(&b[..n]).step().map_err(|e| e.to_string())?;
    }
    let got = format!("sha256:{:x}", hash.finalize());
    if got != d { let _ = std::fs::remove_file(&part); return Err(format!("{what} came as {got}")) }
    std::fs::rename(&part, file).step().map_err(|e| e.to_string())
}

/// The layers in `blobs` served on this computer (127.0.0.1, a port of its own) to a builder VM: `GET /<digest>`.
fn serve_blobs(blobs: PathBuf) -> std::io::Result<SocketAddr> {
    let l = TcpListener::bind("127.0.0.1:0").step()?;
    let at = l.local_addr().step()?;
    std::thread::spawn(move || l.incoming().flatten().for_each(|c| {
        let blobs = blobs.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(&c);
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            let name = line.split_whitespace().nth(1).unwrap_or_default().trim_start_matches('/').replace(':', "-");
            let mut c = &c;
            // (Only the layers it was given are asked for: anything else, not found.)
            let f = (!name.contains('/')).then(|| std::fs::File::open(blobs.join(&name))).and_then(Result::ok);
            let len = f.as_ref().map_or(0, |f| f.metadata().map_or(0, |m| m.len()));
            let _ = write!(c, "HTTP/1.1 {}\r\ncontent-length: {len}\r\nconnection: close\r\n\r\n", ["404 Not Found", "200 OK"][usize::from(f.is_some())]);
            f.into_iter().for_each(|mut f| { let _ = std::io::copy(&mut f, &mut c); });
        });
    }));
    Ok(at)
}

/// The disk of `images` unpacked in order (the job's image, then the runner's folder from GitHub's runner image, then
/// GitHub's kernel, `kernel`'s packages, the last), kept in `disks` by their digests, its kernel beside it; one made
/// already is reused. Its path.
pub fn disk(kit: &crate::vm::Kit, images: &[Layers], blobs: &Path, disks: &Path, packages: &[&str], kernel: &crate::kernel::Pin) -> Result<PathBuf, String> {
    let name = disk_name(&images.iter().map(|i| (i.digest.as_str(), i.only.as_str())).collect::<Vec<_>>(), packages, images.first().is_some_and(|i| i.boot));
    let disk = disks.join(&name);
    // (The kernel its VMs boot, the builder's too: beside it.)
    std::fs::create_dir_all(disks).step().map_err(|e| e.to_string())?;
    // (One maker of disks at a time: another, its x64 one made again with a newer image while the last is still being
    // made, or one a host that restarted left running, waits for it, and takes the disk it made. Two builder VMs on one
    // part fail: its VM refuses a file another holds. The lock beside the folder, where tidying never takes it.)
    let lock = std::fs::OpenOptions::new().create(true).append(true).read(true).open(disks.with_extension("lock")).step().map_err(|e| e.to_string())?;
    lock.lock().step().map_err(|e| e.to_string())?;
    crate::kernel::unpack(kernel, blobs, &crate::kernel::beside(&disk))?;
    if disk.exists() { return Ok(disk) }
    // (Sparse, four times the layers' size and 4 GB at least: what is not written takes no room.)
    let size: u64 = images.iter().flat_map(|i| &i.layers).map(|d| std::fs::metadata(blobs.join(d.replace(':', "-"))).map_or(0, |m| m.len())).sum();
    let part = disk.with_extension("part");
    crate::os::sparse(&part, (size * 4).max(4 << 30).next_multiple_of(1 << 20)).step().map_err(|e| e.to_string())?;
    let at = serve_blobs(blobs.to_path_buf()).step().map_err(|e| e.to_string())?;
    let layers: Vec<serde_json::Value> = images.iter().flat_map(|i| i.layers.iter().map(|d| serde_json::json!({ "url": format!("http://169.254.169.254:{LAYERS_PORT}/{d}"), "only": i.only, "into": i.into, "touch": i.touch })).collect::<Vec<_>>()).collect();
    let device = crate::vm::disk_device(0);
    let config = serde_json::json!({ "build": { "disk": device, "layers": layers, "packages": packages } }).to_string().into_bytes();
    let dir = disks.join(format!("{name}.build"));
    let ended = crate::vm::run(kit, crate::vm::Boot { cpus: 2, memory_mb: 1024, kernel: crate::kernel::beside(&disk), disks: vec![(part.clone(), false)], config, forward: vec![(LAYERS_PORT, at)], dir: dir.clone(), most: Duration::from_secs(3600), rosetta: rosetta() }).step()?;
    let _ = std::fs::remove_dir_all(&dir);
    match ended.console.lines().find(|l| l.contains("build: ")) {
        Some(l) if l.contains(&format!("build: {device} made")) => { std::fs::rename(&part, &disk).step().map_err(|e| e.to_string())?; Ok(disk) }
        said => { let _ = std::fs::remove_file(&part); Err(format!("the image's disk was not made: {}", said.map(str::to_string).unwrap_or_else(|| format!("its VM {}: {}", ended.status, ended.console.lines().rev().take(20).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"))))) }
    }
}

/// The disks running jobs boot from, as each one's `job.json` names it (a job keeps its disk to its end, whatever
/// version of this program began it).
fn in_use(jobs: &Path) -> Vec<String> {
    std::fs::read_dir(jobs).into_iter().flatten().flatten()
        .filter_map(|e| std::fs::read_to_string(e.path().join("job.json")).ok())
        .filter_map(|t| serde_json::from_str::<serde_json::Value>(&t).ok().and_then(|v| v["disk"].as_str().map(str::to_string))).collect()
}

/// Disks this program cannot boot, removed (but those a running job boots from): each made before job VMs booted
/// GitHub's kernel, kept beside its disk, has none there. Left, one would hold the room its successor needs (a full
/// image's, tens of GB) and never be taken away, as `tidy` takes old disks only once a newer one is made.
pub fn unbootable(disks: &Path, jobs: &Path) {
    let used = in_use(jobs);
    std::fs::read_dir(disks).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "ext4") && !crate::kernel::beside(p).is_dir() && !used.iter().any(|u| Path::new(u) == p))
        .for_each(|p| { let _ = std::fs::remove_file(&p); });
}

/// The disks there (and their kernels), removed before a new one is made, run only when the one wanted is not there
/// (but those a running job boots from): no new job boots them, and kept, they would hold the room it needs, so it is
/// never made and they never go (`tidy` takes them only once it is). A computer short of room then has it for jobs of
/// the image it has, or says what it needs.
pub fn unwanted(disks: &Path, jobs: &Path) {
    let used = in_use(jobs);
    std::fs::read_dir(disks).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "ext4") && !used.iter().any(|u| Path::new(u) == p))
        .for_each(|p| { let _ = std::fs::remove_file(&p); let _ = std::fs::remove_dir_all(crate::kernel::beside(&p)); });
}

/// What an image's disk leaves behind once a newer one is made: the other disks and their kernels (but those a running
/// job boots from, named in its folder's `job.json`: it keeps its disk to its end), unfinished ones, and the layers of
/// no image in use.
pub fn tidy(disk: &Path, images: &[Layers], blobs: &Path, jobs: &Path) {
    let used = in_use(jobs);
    std::fs::read_dir(disk.parent().unwrap_or(disk)).into_iter().flatten().flatten().map(|e| e.path()).for_each(|p| {
        let kept = |d: &Path| p == d || p == crate::kernel::beside(d);
        if !kept(disk) && !used.iter().any(|u| kept(Path::new(u))) { let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) }; }
    });
    let keep: Vec<String> = images.iter().flat_map(|i| &i.layers).map(|d| d.replace(':', "-")).collect();
    std::fs::read_dir(blobs).into_iter().flatten().flatten().map(|e| e.path()).for_each(|p| {
        if !p.file_name().is_some_and(|n| keep.iter().any(|k| n.to_string_lossy() == *k)) { let _ = std::fs::remove_file(&p); }
    });
}
