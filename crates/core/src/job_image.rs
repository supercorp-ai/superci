//! The image a job runs in, by its name: after `image=` in a label (`superci/os=macos/image=ios`), and after `FROM` in
//! an image's own file. One of SuperCI's, named as GitHub names its machines (`ubuntu-26.04`, `macos-26`, `xcode-27`)
//! or by its Xcode (`xcode-26.3`); a folder of the job's own repository (`ios`: `.github/images/ios`); or one shared by
//! another repository, named as an action is, with its version (`acme/images/ios@v2`). Only names are read here: what is
//! in an image is its file's to say, and that is read where the job runs, never by the control plane.
use serde::{Deserialize, Serialize};

use crate::ways::{way, To};

/// An image by what its name says.
#[derive(Clone, Debug, PartialEq)]
pub enum Named {
    Ready(Ready),
    /// A folder of the job's repository, or an image the control plane was given a registry's address for (its name
    /// there comes first: see `plane::Routing::image_of`).
    Own(String),
    Shared(Shared),
}

/// One of SuperCI's own images.
#[derive(Clone, Debug, PartialEq)]
pub struct Ready {
    pub name: String,
    /// "linux", "windows" or "macos".
    pub os: &'static str,
    /// Its system's version: "26.04", "24.04", "26", "27", "2025"; "slim" for GitHub's small Ubuntu.
    pub version: &'static str,
    pub xcode: Xcode,
}

impl Ready {
    /// The system it is, by the name computers say theirs by (`BASES`): "macos-27" for `xcode-27` and `macos-27-base`.
    pub fn system(&self) -> String { if self.os == "macos" { format!("macos-{}", self.version) } else { self.name.clone() } }
}

/// The Xcode in one of SuperCI's macOS images.
#[derive(Clone, Debug, PartialEq)]
pub enum Xcode {
    None,
    /// The newest of its major version that all the Macs have.
    Newest(u32),
    /// That one alone ("26.3"): jobs that name it go to the Macs that have it.
    Exact(String),
}

/// An image another repository shares, at one of its tags, branches or commits.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Shared {
    /// `acme/images/ios`, as written: on GitHub an owner, a repository and a folder in it. GitLab's projects can be
    /// deeper (`acme/mobile/images`), so there the job's machine finds where the project ends.
    pub path: String,
    pub at: String,
}

impl Shared {
    /// On GitHub: the owner, the repository, and the folder in it (empty: the repository's top).
    pub fn github(&self) -> (&str, &str, &str) {
        let (owner, rest) = self.path.split_once('/').unwrap_or((&self.path, ""));
        let (repo, folder) = rest.split_once('/').unwrap_or((rest, ""));
        (owner, repo, folder)
    }

    /// The repositories it may be in, each with the folder in it: one at GitHub, where a name is always two words; at
    /// GitLab, whose projects can be in groups of groups, each length there is, the shortest first.
    pub fn places(&self, github: bool) -> Vec<(String, String)> {
        let words: Vec<&str> = self.path.split('/').collect();
        (2..=if github { 2 } else { words.len() }).map(|n| (words[..n.min(words.len())].join("/"), words.get(n..).unwrap_or_default().join("/"))).collect()
    }
}

/// The words SuperCI's own images begin with, now and to come: no image of one's own is given such a name.
const OURS: [&str; 4] = ["ubuntu", "macos", "xcode", "windows"];

/// The macOS versions there are images of, each with its Xcode's major version: Apple numbers them alike since 26.
const MACS: [(u32, &str); 2] = [(26, "26"), (27, "27")];

/// GitHub's small Ubuntu, by its name. A job has it by that name alone: one that names none means the whole machine.
pub const SLIM: &str = "ubuntu-slim";

/// What images of one's own are made on where jobs run, by SuperCI's names: a system, whatever else its images have.
pub const BASES: [&str; 6] = ["ubuntu-26.04", "ubuntu-24.04", SLIM, "macos-26", "macos-27", "windows-2025"];

/// How an image can be named, for one that is not understood.
pub const HOW: &str = "An image is one of SuperCI's (ubuntu-26.04, macos-26, xcode-27, xcode-26.3), a folder of your repository's images (ios), or one another repository shares, with its version (acme/images/ios@v2)";

/// What an image's files are of, where they are not as a commit has them (made on a person's own computer).
pub const NOT_COMMITTED: &str = "not committed";

/// A commit as it is said, its first seven letters; what is no commit, whole.
pub fn short(commit: &str) -> &str { if commit == NOT_COMMITTED { commit } else { commit.get(..7).unwrap_or(commit) } }

/// One of SuperCI's images, if `name` is one.
pub fn ready(name: &str) -> Option<Ready> {
    let of = |os, version, xcode| Some(Ready { name: name.to_string(), os, version, xcode });
    match name {
        "ubuntu-26.04" => return of("linux", "26.04", Xcode::None),
        "ubuntu-24.04" => return of("linux", "24.04", Xcode::None),
        SLIM => return of("linux", "slim", Xcode::None),
        "windows-2025" => return of("windows", "2025", Xcode::None),
        // GitHub's names: its macOS 26 is `macos-26`, its macOS 27 is `xcode-27`.
        "macos-26" => return of("macos", "26", Xcode::Newest(26)),
        "xcode-27" => return of("macos", "27", Xcode::Newest(27)),
        _ => {}
    }
    for (major, version) in MACS {
        // GitLab's names for the same.
        if name == format!("macos-{major}-xcode-{major}") { return of("macos", version, Xcode::Newest(major)) }
        if name == format!("macos-{major}-base") { return of("macos", version, Xcode::None) }
        if let Some(rest) = name.strip_prefix(&format!("xcode-{major}.")) {
            let parts: Vec<&str> = rest.split('.').collect();
            let number = |p: &&str| (1..=2).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
            if parts.len() <= 2 && parts.iter().all(number) { return of("macos", version, Xcode::Exact(name["xcode-".len()..].to_string())) }
        }
    }
    None
}

/// What to write in place of a name close to one of SuperCI's: for one that is found nowhere (an image given to a
/// control plane may be called so, since before these names were kept).
pub fn meant(name: &str) -> Option<&'static str> {
    Some(match name {
        "macos-27" => "GitHub's name for macOS 27 is xcode-27",
        "xcode-26" => "GitHub's name for macOS 26 with its newest Xcode is macos-26",
        "macos-latest" | "macos" => "say which: macos-26 or xcode-27",
        "ubuntu-latest" | "ubuntu" => "say which: ubuntu-26.04 or ubuntu-24.04",
        "windows-latest" | "windows" => "say which: windows-2025",
        _ => return None,
    })
}

/// Whether a word is shaped as an image of one's own can be named: two to thirty-two lowercase letters, digits and
/// dashes, a letter first, no dash last.
pub fn own_name(name: &str) -> bool {
    (2..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && name.as_bytes()[0].is_ascii_lowercase() && !name.ends_with('-')
}

/// Why no image of one's own can be called this from now on, if so.
pub fn own_name_refused(name: &str) -> Option<String> {
    if !own_name(name) { return Some("An image's name is 2 to 32 lowercase letters, digits and dashes, starting with a letter (rust-ci, node22).".into()) }
    OURS.iter().find(|w| name.starts_with(**w)).map(|w| format!("{name} begins with {w}, which SuperCI keeps for its own images: choose another."))
}

/// Whether git would take this as a tag's, a branch's or a commit's name (its own rules, `git check-ref-format`).
fn git_ref(at: &str) -> bool {
    (1..=200).contains(&at.len()) && at.bytes().all(|b| b.is_ascii_graphic() && !b"~^:?*[\\".contains(&b)) && !at.starts_with(['-', '/', '.'])
        && !at.ends_with(['/', '.']) && !["..", "//", "@{", "/."].iter().any(|bad| at.contains(bad)) && !at.split('/').any(|p| p.ends_with(".lock")) && at != "@"
}

/// A shared image's name read: `acme/images/ios@v2`.
fn shared(name: &str) -> Result<Shared, String> {
    // (A registry's address: a label names an image, it does not hold where one is.)
    if name.contains(':') || (!name.contains('@') && name.split('/').next().is_some_and(|host| host.contains('.'))) {
        return Err(format!("{name} is a registry's address, which a label does not take: run the job in it with container:, or give it a name ({})", way(To::NameImage { name: None, reference: Some(name) })))
    }
    let Some((path, at)) = name.split_once('@') else { return Err(format!("{name} is another repository's image, and says no version: name a tag, a branch or a commit after it ({name}@v2)")) };
    let part = |p: &str| (1..=100).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !p.starts_with('-') && !p.bytes().all(|b| b == b'.');
    let parts: Vec<&str> = path.split('/').collect();
    if !(2..=10).contains(&parts.len()) || !parts.iter().all(|p| part(p)) { return Err(format!("“{name}” is not a shared image's name. {HOW}")) }
    if !git_ref(at) { return Err(format!("“{at}” in {name} is no tag, branch or commit")) }
    Ok(Shared { path: path.into(), at: at.into() })
}

/// An image's name read, or why it is none.
pub fn named(name: &str) -> Result<Named, String> {
    if let Some(r) = ready(name) { return Ok(Named::Ready(r)) }
    if name.contains(['/', '@']) { return shared(name).map(Named::Shared) }
    // (No image of one's own ever began with ubuntu; one of the other words may have been given before they were kept.)
    if own_name(name) && !name.starts_with("ubuntu") { return Ok(Named::Own(name.into())) }
    if let Some(say) = meant(name) { return Err(format!("There is no image {name}: {say}")) }
    if OURS.iter().any(|w| name.starts_with(w)) { return Err(format!("SuperCI has no image {name}. {HOW}")) }
    Err(format!("“{name}” is not an image's name. {HOW}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn superci_s_images_are_named_as_github_and_gitlab_name_theirs_or_by_their_xcode() {
        let of = |n: &str| ready(n).map(|r| (r.os, r.version, r.xcode));
        assert_eq!(of("ubuntu-26.04"), Some(("linux", "26.04", Xcode::None)));
        assert_eq!(of("ubuntu-slim"), Some(("linux", "slim", Xcode::None)));
        assert_eq!(of("windows-2025"), Some(("windows", "2025", Xcode::None)));
        assert_eq!((of("macos-26"), of("macos-26-xcode-26")), (Some(("macos", "26", Xcode::Newest(26))), Some(("macos", "26", Xcode::Newest(26)))));
        assert_eq!((of("xcode-27"), of("macos-27-base")), (Some(("macos", "27", Xcode::Newest(27))), Some(("macos", "27", Xcode::None))));
        assert_eq!((of("xcode-26.3"), of("xcode-26.0.1")), (Some(("macos", "26", Xcode::Exact("26.3".into()))), Some(("macos", "26", Xcode::Exact("26.0.1".into())))));
        for none in ["xcode-25.1", "xcode-26.", "xcode-26.3.1.2", "xcode-26.x", "xcode-26.300", "macos-27", "macos-26-xcode-27", "ios"] { assert_eq!(ready(none), None, "{none}") }
    }

    #[test]
    fn an_image_of_ones_own_is_a_folder_and_another_repositorys_says_its_version() {
        assert_eq!(named("ios"), Ok(Named::Own("ios".into())));
        let Ok(Named::Shared(s)) = named("acme/images/mobile/ios@release/v2") else { panic!() };
        assert_eq!((s.github(), s.at.as_str()), (("acme", "images", "mobile/ios"), "release/v2"));
        let Ok(Named::Shared(s)) = named("Acme/ios-image@V2") else { panic!() };
        assert_eq!((s.github(), s.at.as_str()), (("Acme", "ios-image", ""), "V2"), "as written: a tag may have capitals");
        assert!(named("acme/images/ios").unwrap_err().contains("name a tag, a branch or a commit after it (acme/images/ios@v2)"));
        for bad in ["acme@v2", "/ios@v2", "acme//ios@v2", "acme/../ios@v2", "acme/-x@v2", "acme/images@", "acme/images@a..b", "acme/images@-x", "acme/images@a b", "acme/images@v2.lock", "acme/images@@{1}"] { assert!(named(bad).is_err(), "{bad}") }
        // A name of SuperCI's that is none, with the one that is meant.
        assert_eq!(named("ubuntu-latest").unwrap_err(), "There is no image ubuntu-latest: say which: ubuntu-26.04 or ubuntu-24.04");
        assert_eq!((named("macos-27"), meant("macos-27")), (Ok(Named::Own("macos-27".into())), Some("GitHub's name for macOS 27 is xcode-27")), "it may be one given before");
        for address in ["ghcr.io/acme/ci:1", "ghcr.io/acme/ci", "acme/ci@sha256:ab"] { assert!(named(address).unwrap_err().contains("is a registry's address, which a label does not take"), "{address}") }
        assert!(named("ubuntu-22.04").unwrap_err().starts_with("SuperCI has no image ubuntu-22.04."));
        assert!(named("My Image").unwrap_err().contains("is not an image's name"));
    }

    #[test]
    fn a_name_close_to_one_of_ours_and_one_git_would_not_take_say_so() {
        for (name, says) in [("xcode-26", "GitHub's name for macOS 26 with its newest Xcode is macos-26"), ("macos-latest", "say which: macos-26 or xcode-27"), ("macos", "say which: macos-26 or xcode-27"), ("windows-latest", "say which: windows-2025"), ("ubuntu", "say which: ubuntu-26.04 or ubuntu-24.04")] { assert_eq!(meant(name), Some(says)) }
        assert_eq!(meant("ios"), None);
        assert_eq!(["ubuntu-24.04", "xcode-27", "macos-26"].map(|n| ready(n).unwrap().system()), ["ubuntu-24.04", "macos-27", "macos-26"]);
        for at in ["v2", "release/v2", "a@b", &"a".repeat(200)] { assert!(git_ref(at), "{at}") }
        for at in ["", "@", "v2/", "v2.", "a~b", "a^b", "a?b", "a*b", "a[b", "a\\b", "a:b", "a\u{7}b", "é", "a/.b", "a//b", "x.lock/y", ".a", "/a", &"a".repeat(201)] { assert!(!git_ref(at), "{at}") }
        for name in ["ac me/x@v1", "acme/a;b@v1", "acme/x@v1/", &format!("acme/{}@v1", "a".repeat(101)), "a/b/c/d/e/f/g/h/i/j/k@v1"] { assert!(shared(name).is_err(), "{name}") }
        let s = Shared { path: "acme/mobile/images/ios".into(), at: "v1".into() };
        assert_eq!((s.places(true), s.places(false).len()), (vec![("acme/mobile".to_string(), "images/ios".to_string())], 3));
        assert_eq!(Shared { path: "acme".into(), at: "v1".into() }.github(), ("acme", "", ""));
    }

    #[test]
    fn a_name_superci_may_come_to_need_is_not_given_to_an_image_of_ones_own() {
        assert_eq!(own_name_refused("rust-ci"), None);
        for ours in ["ubuntu-ci", "macos-ci", "xcode-app", "windows-build"] { assert!(own_name_refused(ours).unwrap().contains("which SuperCI keeps for its own images"), "{ours}") }
        for bad in ["x", "-ci", "ci-", "Rust", "a_b", &"a".repeat(33)] { assert!(own_name_refused(bad).unwrap().starts_with("An image's name is 2 to 32"), "{bad}") }
    }
}
