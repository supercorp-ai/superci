//! What an image says of itself, in a file in it: its `ENV` lines (a machine has no other place for them than the
//! programs started on it), the folder its next line runs in, and what was done to make it, for the job's log. Written
//! after each line, so a build that stopped goes on from the line after the last good one.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::faults::Step;

pub const FILE: &str = if cfg!(windows) { r"C:\ProgramData\SuperCI\image.json" } else if cfg!(target_os = "macos") { "/var/db/superci/image.json" } else { "/var/lib/superci/image.json" };

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Image {
    /// Each `ENV`, in the order first set.
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// `WORKDIR`; none: the user's own folder.
    #[serde(default)]
    pub dir: Option<PathBuf>,
    /// What it has the machine start by itself, besides what the machine does without it (see `services`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub starts: Vec<String>,
    /// What it is made of, the lowest first.
    #[serde(default)]
    pub parts: Vec<Made>,
    /// What its lines installed, besides what the system had (see `installed`).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub installed: crate::installed::List,
}

/// A folder of what an image is made of, and how far it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub name: String,
    pub commit: String,
    pub fingerprint: String,
    pub from: String,
    /// The folder's own files, as one hash: the same wherever it is made.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub files: String,
    pub lines: Vec<Ran>,
}

/// A line that was done, and in how many seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ran { pub said: String, pub seconds: f32 }

impl Image {
    /// The image this machine started from (nothing kept: one of SuperCI's own).
    pub fn read(file: &Path) -> Image { std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

    /// Written whole or not at all: a machine that stops meanwhile has the one before.
    pub fn write(&self, file: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(file.parent().unwrap_or(file)).step()?;
        let new = file.with_extension("new");
        let mut f = std::fs::File::create(&new).step()?;
        std::io::Write::write_all(&mut f, serde_json::to_string(self).expect("plain JSON").as_bytes()).step()?;
        f.sync_all().step()?;
        std::fs::rename(&new, file)
    }

    /// What it has, as the control plane is told: of which files it is, and what its lines installed.
    pub fn has(&self) -> superci_core::kept_images::Has {
        let files: String = self.parts.iter().map(|p| format!("{}\n", p.files)).collect();
        superci_core::kept_images::Has::new(&superci_core::crypto::sha256_hex(files.as_bytes()), &self.installed)
    }

    pub fn set(&mut self, name: &str, value: String) {
        match self.env.iter_mut().find(|(n, _)| same(n, name)) { Some((_, v)) => *v = value, None => self.env.push((name.into(), value)) }
    }

    /// What was done to make it, as the job's "Set up job" shows it (GitHub's runner reads such groups of lines from
    /// a file beside it).
    pub fn setup_info(&self) -> serde_json::Value {
        let detail = |p: &Made| std::iter::once(format!("FROM {}", p.from)).chain(p.lines.iter().map(|l| format!("{}  ({})", l.said, took(l.seconds)))).enumerate().map(|(n, l)| format!("{:>3}  {l}", n + 1)).collect::<Vec<_>>().join("\n");
        self.parts.iter().map(|p| serde_json::json!({ "group": format!("SuperCI image {} ({})", p.name, superci_core::job_image::short(&p.commit)), "detail": detail(p) })).collect()
    }
}

/// Whether two names are of one variable: Windows has them in any case.
#[cfg(windows)]
pub fn same(a: &str, b: &str) -> bool { a.eq_ignore_ascii_case(b) }
#[cfg(not(windows))]
pub fn same(a: &str, b: &str) -> bool { a == b }

/// A time as a person says it.
pub fn took(seconds: f32) -> String {
    if seconds < 10.0 { return format!("{seconds:.1} s") }
    if seconds < 60.0 { return format!("{seconds:.0} s") }
    format!("{} min {} s", seconds as u32 / 60, seconds as u32 % 60)
}

#[test]
fn a_time_is_said_as_a_person_says_it() { assert_eq!([took(1.24), took(10.0), took(59.0), took(60.0), took(75.0)], ["1.2 s", "10 s", "59 s", "1 min 0 s", "1 min 15 s"]) }
