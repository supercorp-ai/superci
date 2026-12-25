//! What 0.29.0 gave people to write and kept for them, about images of their own, which every later version still takes
//! as it did: a repository's files and labels are changed by nobody when SuperCI is updated. A line here is never
//! changed or taken out to make a test pass; what a later version adds gets lines of its own.
use superci_core::dockerfile::{fingerprint, read, Base};
use superci_core::job_image::{named, own_name_refused, Named, Xcode};
use superci_core::kept_images::About;
use superci_core::snapshots::Snapshot;
use superci_core::spec::Spec;

#[test]
fn a_name_goes_on_meaning_what_it_meant() {
    let ours = |name: &str| match named(name) { Ok(Named::Ready(r)) => (r.os.to_string(), r.version.to_string(), r.xcode), other => panic!("{name}: {other:?}") };
    let is = |os: &str, version: &str, xcode| (os.to_string(), version.to_string(), xcode);
    for (name, what) in [
        ("ubuntu-26.04", is("linux", "26.04", Xcode::None)), ("ubuntu-24.04", is("linux", "24.04", Xcode::None)), ("ubuntu-slim", is("linux", "slim", Xcode::None)),
        ("windows-2025", is("windows", "2025", Xcode::None)),
        ("macos-26", is("macos", "26", Xcode::Newest(26))), ("xcode-27", is("macos", "27", Xcode::Newest(27))),
        ("macos-26-xcode-26", is("macos", "26", Xcode::Newest(26))), ("macos-27-xcode-27", is("macos", "27", Xcode::Newest(27))),
        ("macos-26-base", is("macos", "26", Xcode::None)), ("macos-27-base", is("macos", "27", Xcode::None)),
        ("xcode-26.3", is("macos", "26", Xcode::Exact("26.3".into()))), ("xcode-27.0.1", is("macos", "27", Xcode::Exact("27.0.1".into()))),
    ] { assert_eq!(ours(name), what, "{name}") }
    // A folder of the repository's: every name but those that begin as SuperCI's own do, which is what lets it add some.
    for name in ["ios", "api", "rust-ci", "node22", "debian-13", "linux", "android", "mac26", "superci"] {
        assert!(matches!(named(name), Ok(Named::Own(n)) if n == name) && own_name_refused(name).is_none(), "{name}");
    }
    for name in ["ubuntu-tools", "windows-2028", "macos-28", "xcode-tools"] { assert!(own_name_refused(name).is_some(), "{name}") }
    let Ok(Named::Shared(s)) = named("acme/images/ios@v2") else { panic!() };
    assert_eq!((s.github(), s.at.as_str()), (("acme", "images", "ios"), "v2"));
}

#[test]
fn a_label_goes_on_naming_the_same_job() {
    for (label, os, image, base, cpu) in [
        ("superci/os=macos/image=ios", "macos", "ios", None, None),
        ("superci/image=xcode-26.3", "macos", "xcode-26.3", None, None),
        ("superci/image=api", "linux", "api", None, None),
        ("superci/os=ubuntu-24.04/image=api/cpu=8", "linux", "api", Some("ubuntu-24.04"), Some(8)),
        ("superci/os=ubuntu-slim/image=api", "linux", "api", Some("ubuntu-slim"), None),
        ("superci/os=windows/image=desktop", "windows", "desktop", None, None),
        ("superci/image=acme/images/api@v2/cpu=4", "linux", "acme/images/api@v2", None, Some(4)),
        ("superci/image=acme/images/api@release/2.1/cpu=4", "linux", "acme/images/api@release/2.1", None, Some(4)),
    ] {
        let s = Spec::parse(label, "superci").unwrap().unwrap_or_else(|e| panic!("{label}: {e}"));
        assert_eq!((s.os(), s.image.as_deref(), s.base.as_deref(), s.cpu), (os, Some(image), base, cpu), "{label}");
    }
}

/// A file with one of everything a file could have in 0.29.0.
const FILE: &str = r#"# syntax=docker/dockerfile:1
# The API's.
FROM superci/ubuntu-26.04:20261215
ENV LANG=en_US.UTF-8 TOOLS=/opt/tools
ENV PATH=${TOOLS}/bin:$PATH
WORKDIR /opt/app
COPY tools/ /opt/tools/
COPY --chmod=755 *.sh /usr/local/bin/
COPY <<EOF /etc/app.conf
home = $TOOLS
EOF
RUN sudo apt-get update && \
    sudo apt-get install -y jq
RUN <<EOF
#!/usr/bin/env python3
print("made")
EOF
"#;

#[test]
fn a_file_goes_on_being_read_the_same() {
    let f = read(FILE).unwrap_or_else(|e| panic!("{e:?}"));
    assert!(matches!(&f.from, Base::Ready(r, Some(day)) if r.name == "ubuntu-26.04" && day == "20261215"));
    assert_eq!(f.lines.iter().map(|l| format!("{} {:?}", l.at, l.does)).collect::<Vec<_>>(), LINES.lines().collect::<Vec<_>>());
    let from = |text: &str| read(text).unwrap().from;
    assert_eq!((from("FROM tools"), matches!(from("FROM acme/images/base@v1"), Base::Shared(_))), (Base::Folder("tools".into()), true));
    assert_eq!(read("FROM superci/macos-26-base\nCOPY --from=mac Xcode_26.3.app /Applications/Xcode_26.3.app\n").unwrap().xcodes(), ["26.3"]);
    // What Docker has and this does not is refused, not passed by: a later version can take it and change nobody's image.
    for line in ["ARG A=1", "USER root", "CMD true", "ENTRYPOINT x", "SHELL [\"sh\"]", "ADD a b", "VOLUME /x", "EXPOSE 80", "LABEL a=b", "HEALTHCHECK NONE", "ONBUILD RUN x", "STOPSIGNAL 9",
        "RUN --mount=type=cache,target=/x y", "RUN [\"a\"]", "COPY --from=other a b", "COPY --chown=a a b", "COPY ../a b", "FROM tools"] {
        assert!(read(&format!("FROM superci/ubuntu-26.04\n{line}\n")).is_err(), "{line}");
    }
    for from in ["FROM superci/ubuntu-26.04 AS a", "FROM --platform=x superci/ubuntu-26.04", "FROM ubuntu:26.04", "FROM superci/debian-13"] { assert!(read(&format!("{from}\n")).is_err(), "{from}") }
}

/// The lines of `FILE` as they are read.
const LINES: &str = r##"4 Env([("LANG", "en_US.UTF-8"), ("TOOLS", "/opt/tools")])
5 Env([("PATH", "${TOOLS}/bin:$PATH")])
6 Workdir("/opt/app")
7 Copy { what: [Path("tools/")], to: "/opt/tools/", mode: None }
8 Copy { what: [Path("*.sh")], to: "/usr/local/bin/", mode: Some(493) }
9 Copy { what: [Text { name: "EOF", text: "home = $TOOLS\n", expand: true }], to: "/etc/app.conf", mode: None }
12 Run("sudo apt-get update &&     sudo apt-get install -y jq")
14 Run("#!/usr/bin/env python3\nprint(\"made\")\n")"##;

#[test]
fn an_image_that_was_kept_is_found_again() {
    // Changed, every image anyone has is made again at the update: only when what is in one would be another.
    assert_eq!(fingerprint("ubuntu-26.04 1", "4b825dc642cb6eb9a060e54bf8d69288fbee4904", "x64"), "4c53f8cc4b78f09f342119553141bd3f32fc04b72656636d41e68a7e89b591d6");
    // Records as 0.29.0 wrote them.
    let s: Snapshot = serde_json::from_str(r#"{"id":"im-1","name":"api","repo":"acme/app","made":1766000000000,"used":1766000600000,"bytes":1503111957,"has":{"files":"61241e477a218897","installed":{"apt redis-server":"5:7.0.15"}}}"#).unwrap();
    assert_eq!((s.name.as_str(), s.bytes, s.has.installed["apt redis-server"].as_str()), ("api", 1_503_111_957, "5:7.0.15"));
    let a: About = serde_json::from_str(r#"{"image":"api","repo":"acme/app","on":["f0"],"has":{"files":"f1","installed":{"npm eslint":"10.1.0"}}}"#).unwrap();
    assert_eq!((a.image.as_str(), a.on.len(), a.has.files.as_str()), ("api", 1, "f1"));
    // One a later version wrote more in is read as well (a control plane and a computer are not updated at one moment).
    assert!(serde_json::from_str::<About>(r#"{"image":"api","repo":"acme/app","later":{"a":1}}"#).is_ok());
    let room = superci_core::hosts::Room::of(&serde_json::json!({ "jobs": 1, "job_cpus": 4, "job_memory_mb": 8192, "job_disk_gb": 60, "cpus": 4, "memory_mb": 8192, "on_machine": true, "own_images": ["macos-27", "macos-31"], "xcodes": ["27.3"], "later": true })).unwrap();
    assert_eq!((room.own_images, room.xcodes), (vec!["macos-27".to_string()], vec!["27.3".to_string()]));
}
