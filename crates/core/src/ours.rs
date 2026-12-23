//! SuperCI's own images that are made where jobs run, from files as anyone's: a Mac's with Xcode, as Apple's terms let
//! nobody hand out a disk with macOS and Xcode in it. The file is carried in this program, and one image is made on
//! the other: an `ios` that says `FROM superci/xcode-27` is made on what this file makes.
use crate::dockerfile;
use crate::git::{Entry, Kind, Repo};
use crate::job_image::{ready, Ready, Xcode};
use crate::listener::{Part, Recipe};

const XCODE: &str = include_str!("ours/xcode/Dockerfile");

/// The file of one of SuperCI's macOS images, with the Xcode in it ("27.3"); none for a system alone (`macos-27-base`),
/// nor for Linux and Windows, whose machines have theirs.
pub fn file(image: &Ready, xcode: &str) -> Option<String> {
    (image.os == "macos" && image.xcode != Xcode::None).then(|| XCODE.replace("Xcode_XCODE", &format!("Xcode_{xcode}")).replace("MACOS", image.version))
}

/// Git's own hash of what a file or a folder holds.
fn hash(word: &str, data: &[u8]) -> [u8; 20] {
    use sha1::{Digest, Sha1};
    Sha1::new().chain_update(format!("{word} {}\0", data.len())).chain_update(data).finalize().into()
}

/// The images that need an Xcode of a major version, named by it: which one that is, is the place's to say.
impl Recipe {
    /// What the image is made of from the system up: SuperCI's own part under it put in, with the Xcode this place has
    /// for it. One made on a system alone is as it was.
    pub fn whole(mut self, xcode: &str) -> Recipe {
        let Some(text) = file(&self.base, xcode) else { return self };
        let id = hash("blob", text.as_bytes());
        let tree = crate::crypto::hex(&hash("tree", &[b"100644 Dockerfile\0".as_slice(), &id].concat()));
        let file = dockerfile::read(&text).expect("SuperCI's own file");
        let path = format!("superci/{}", self.base.name);
        let part = Part { name: path.clone(), repo: Repo { url: String::new(), auth: None }, commit: format!("v{}", env!("CARGO_PKG_VERSION")), path, own: false, tree, entries: vec![Entry { path: "Dockerfile".into(), kind: Kind::File, id: crate::crypto::hex(&id) }], file, given: Some(text) };
        self.parts.insert(0, part);
        self.base = ready(&format!("macos-{}-base", self.base.version)).expect("one of SuperCI's");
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
        (n, beta.is_none(), beta.and_then(|b| b.rsplit('_').next()?.parse::<u32>().ok()).unwrap_or(0))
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
    fn a_macs_image_is_made_from_the_system_up_with_the_xcode_there_is() {
        let of = |name: &str, xcode: &str| Recipe { base: ready(name).unwrap(), day: None, parts: vec![] }.whole(xcode);
        let r = of("xcode-27", "27.3");
        assert_eq!((r.base.name.as_str(), r.parts.len(), r.parts[0].name.as_str(), r.xcodes()), ("macos-27-base", 1, "superci/xcode-27", vec!["27.3".to_string()]));
        let text = r.parts[0].given.as_deref().unwrap();
        assert!(text.contains("\nFROM superci/macos-27-base\n") && text.contains("\nCOPY --from=mac Xcode_27.3.app /Applications/Xcode_27.3.app\n") && !text.contains("XCODE") && !text.contains("MACOS"), "{text}");
        // The same Xcode under either name is the same image; another one is another.
        let print = |r: &Recipe| r.fingerprints("26C62-2", "arm64");
        assert_eq!(print(&r), print(&of("xcode-27.3", "27.3")));
        assert_ne!(print(&r), print(&of("xcode-27", "27.2")));
        // A system alone, and Linux: nothing is put under.
        for name in ["macos-26-base", "ubuntu-26.04"] { assert_eq!(of(name, "27.3").parts, vec![], "{name}") }
        // (As `git hash-object` and `git mktree` say it.)
        assert_eq!(crate::crypto::hex(&hash("blob", b"hello\n")), "ce013625030ba8dba906f756967f9e9ca394464a");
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
}
