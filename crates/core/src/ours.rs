//! SuperCI's own images that are made where jobs run, from files as anyone's: a Mac's with Xcode, as Apple's terms let
//! nobody hand out a disk with macOS and Xcode in it. The file is carried in this program, and one image is made on
//! the other: an `ios` that says `FROM superci/xcode-27` is made on what this file makes.
use crate::dockerfile;
use crate::git::{self, Entry, Kind, Repo};
use crate::job_image::{ready, Ready, Xcode};
use crate::listener::{Given, Part, Recipe};

/// The build of GitHub's small image (its `ubuntu-slim`) jobs in containers start from, the same for each until a
/// release moves it: as SuperCI's workflow builds it from GitHub's files, with GitHub's runner in it.
pub const SLIM_BUILD: &str = "20261213.83";
const LINUX_IMAGES: &str = "supercorp-ai/superci-image";

/// It in a registry, as Modal's sandboxes start from it.
pub fn slim() -> String { format!("ghcr.io/{LINUX_IMAGES}:ubuntu-slim-{SLIM_BUILD}") }
/// It for a computer of one's own, whose VMs start from it: of `arch` ("x64", "arm64"). GitHub has it for x64 alone; the
/// other is built from the same files (see the workflow).
pub fn slim_on(arch: &str) -> String { if arch == "arm64" { format!("{}-arm64", slim()) } else { slim() } }
/// It as Cloudflare's containers read it, a piece at a time (see `docker`).
pub fn slim_in_pieces() -> String { format!("https://ghcr.io/v2/{LINUX_IMAGES}/manifests/full-ubuntu-slim-{SLIM_BUILD}") }

/// The Ubuntu of the full image at an address Cloudflare's containers read it from, by the name SuperCI publishes it
/// under. None: one of somebody else's, which says nothing of what it is.
pub fn full_at(address: &str) -> Option<&'static str> {
    let tag = address.rsplit_once("/manifests/full-").map(|(_, t)| t)?;
    ["ubuntu26", "ubuntu24"].into_iter().find(|u| tag == *u || tag.strip_prefix(u).is_some_and(|rest| rest.starts_with('-')))
}

const MACOS: &str = include_str!("ours/macos/Dockerfile");
const XCODE: &str = include_str!("ours/xcode/Dockerfile");

/// The file of one of SuperCI's macOS images: a system alone (`macos-27-base`), or on it the Xcode it has here
/// ("27.3"). None for Linux and Windows, whose machines have theirs, and for one with an Xcode where none is said.
pub fn file(image: &Ready, xcode: Option<&str>) -> Option<String> {
    if image.os != "macos" { return None }
    match (&image.xcode, xcode) {
        (Xcode::None, _) => Some(MACOS.replace("MACOS", image.version)),
        (_, Some(xcode)) => Some(XCODE.replace("Xcode_XCODE", &format!("Xcode_{xcode}")).replace("MACOS", image.version)),
        _ => None,
    }
}

/// A folder of SuperCI's own.
fn part(image: &Ready, text: String) -> Part {
    let entries = vec![Entry { path: "Dockerfile".into(), kind: Kind::File, id: git::blob(text.as_bytes()) }];
    // (The lowest is on the system itself, which no file can name.)
    let file = dockerfile::read(&text.replace("FROM scratch", &format!("FROM superci/{}", image.name))).expect("SuperCI's own file");
    let path = format!("superci/{}", image.name);
    Part { name: path.clone(), repo: Repo { url: String::new(), auth: None }, commit: format!("v{}", env!("CARGO_PKG_VERSION")), path, own: false, tree: git::tree(&entries), entries, file, given: Some(Given::Text(text)) }
}

impl Recipe {
    /// What the image is made of from the system up: a Mac's with SuperCI's own parts under it put in, with the Xcode
    /// this place has for it, where it needs one. One for Linux or Windows is as it was.
    pub fn whole(mut self, xcode: Option<&str>) -> Recipe {
        if self.base.os != "macos" { return self }
        let system = ready(&format!("macos-{}-base", self.base.version)).expect("one of SuperCI's");
        let ours = [Some(&system), Some(&self.base).filter(|b| b.xcode != Xcode::None)].into_iter().flatten().filter_map(|i| Some(part(i, file(i, xcode)?))).collect::<Vec<_>>();
        self.parts.splice(0..0, ours);
        self.base = system;
        self
    }

    /// The Xcodes its files name, each once.
    pub fn xcodes(&self) -> Vec<String> {
        let mut all: Vec<String> = self.parts.iter().flat_map(|p| p.file.xcodes()).collect();
        all.sort();
        all.dedup();
        all
    }
}

impl dockerfile::File {
    /// The Xcodes it copies from the Mac it is made on.
    pub fn xcodes(&self) -> Vec<String> {
        self.lines.iter().flat_map(|l| match &l.does { dockerfile::Does::Copy { what, .. } => what.as_slice(), _ => &[] })
            .filter_map(|w| match w { dockerfile::What::Xcode(v) => Some(v.clone()), _ => None }).collect()
    }
}

/// Which of the Xcodes a place has is newer: by number, a beta before what it becomes ("27.4_beta_2" < "27.4").
pub fn newer(a: &str, b: &str) -> std::cmp::Ordering {
    let key = |v: &str| {
        let (number, beta) = v.split_once('_').map_or((v, None), |(n, b)| (n, Some(b)));
        let mut n: Vec<u32> = number.split('.').map(|p| p.parse().unwrap_or(0)).collect();
        n.resize(4, 0);
        (n, beta.is_none(), beta.and_then(|b| b.rsplit('_').next().unwrap_or_default().parse::<u32>().ok()).unwrap_or(0))
    };
    key(a).cmp(&key(b))
}

/// The Xcode one of SuperCI's images has, of those there are (`has`): the one it names, or the newest of its major
/// version that is no beta. None: there is none for it.
pub fn xcode(image: &Ready, has: &[String]) -> Option<String> {
    match &image.xcode {
        Xcode::None => None,
        Xcode::Exact(v) => has.iter().find(|h| *h == v).cloned(),
        Xcode::Newest(major) => has.iter().filter(|h| !h.contains('_') && h.split('.').next() == Some(&major.to_string())).max_by(|a, b| newer(a, b)).cloned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn githubs_small_image_is_named_by_its_processor() {
        assert_eq!((super::slim_on("x64"), super::slim_on("arm64")), (super::slim(), format!("{}-arm64", super::slim())));
    }

    #[test]
    fn a_macs_image_is_made_from_the_system_up_with_the_xcode_there_is() {
        let of = |name: &str, xcode: &str| Recipe { base: ready(name).unwrap(), day: None, parts: vec![] }.whole(Some(xcode));
        let r = of("xcode-27", "27.3");
        assert_eq!((r.base.name.as_str(), r.parts.len(), r.parts[0].name.as_str(), r.xcodes()), ("macos-27-base", 2, "superci/macos-27-base", vec!["27.3".to_string()]));
        let Some(Given::Text(text)) = &r.parts[1].given else { panic!() };
        assert!(text.contains("\nFROM superci/macos-27-base\n") && text.contains("\nCOPY --from=mac Xcode_27.3.app /Applications/Xcode_27.3.app\n") && !text.contains("XCODE") && !text.contains("MACOS"), "{text}");
        // The same Xcode under either name is the same image; another one is another.
        let print = |r: &Recipe| r.fingerprints("26C62-2", "arm64");
        assert_eq!(print(&r), print(&of("xcode-27.3", "27.3")));
        assert_ne!(print(&r), print(&of("xcode-27", "27.2")));
        // A system alone: what images are made with, on macOS itself. Linux: nothing is put under.
        let alone = of("macos-26-base", "27.3");
        let Some(Given::Text(text)) = &alone.parts[0].given else { panic!() };
        assert!(alone.parts.len() == 1 && alone.xcodes().is_empty() && text.contains("\nFROM scratch\n") && text.starts_with("# macOS 26 ") && !text.contains("MACOS"), "{text}");
        assert_eq!((alone.parts[0].file.from.clone(), of("ubuntu-26.04", "27.3").parts), (dockerfile::Base::Ready(ready("macos-26-base").unwrap(), None), vec![]));
        // (As `git hash-object` and `git mktree` say it.)
        assert_eq!(git::blob(b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a");
    }

    #[test]
    fn the_newest_xcode_of_a_version_is_taken_and_no_beta() {
        let has: Vec<String> = ["26.3", "26.4.1", "26.10", "27.3", "27.4_beta_2", "27.4_beta"].map(String::from).to_vec();
        let of = |name: &str| xcode(&ready(name).unwrap(), &has);
        assert_eq!((of("macos-26").as_deref(), of("xcode-27").as_deref(), of("xcode-26.3").as_deref(), of("xcode-26.5"), of("macos-27-base")), (Some("26.10"), Some("27.3"), Some("26.3"), None, None));
        let mut all = has.clone();
        all.push("27.4".into());
        all.sort_by(|a, b| newer(a, b));
        assert_eq!(all, ["26.3", "26.4.1", "26.10", "27.3", "27.4_beta", "27.4_beta_2", "27.4"]);
    }

    #[test]
    fn what_no_file_is_carried_for_is_none() {
        let of = |name: &str, xcode: Option<&str>| file(&ready(name).unwrap(), xcode).is_some();
        assert_eq!([of("ubuntu-26.04", Some("27.3")), of("windows-2025", None), of("xcode-27", None), of("macos-27-base", None), of("xcode-27", Some("27.3"))], [false, false, false, true, true]);
        // Without an Xcode here, the part it would be on is all there is: what makes it says which Xcode is missing.
        assert_eq!(Recipe { base: ready("xcode-27").unwrap(), day: None, parts: vec![] }.whole(None).parts.len(), 1);
        let named = |text: &str| dockerfile::read(text).unwrap().xcodes();
        assert_eq!((named("FROM superci/macos-27-base\nCOPY --from=mac Xcode_27.3.app /Applications/Xcode_27.3.app\nCOPY setup.sh /\nRUN make\n"), named("FROM superci/macos-27-base\nCOPY setup.sh /\n")), (vec!["27.3".to_string()], vec![]));
    }
}
