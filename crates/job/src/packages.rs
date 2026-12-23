//! Ubuntu's packages as they were on the day of what an image is made on, while its lines run. The packages that are on
//! a machine are of one day; a newer one brings newer libraries with it, or does not go with them at all; and the same
//! file made on two machines a week apart would be two images. Ubuntu keeps each day of its archive for two years
//! (<https://snapshot.ubuntu.com>), and its `apt` takes one from there. The job's own steps have today's, as ever.
use std::path::{Path, PathBuf};

/// apt's setting, there while this is held; and where apt keeps its lists.
pub struct AsOf(PathBuf, PathBuf);

const AT: &str = "/etc/apt/apt.conf.d";
const LISTS: &str = "/var/lib/apt/lists";

impl AsOf {
    /// `day`: as `20261217`. None where there is no such day yet to ask for (it is not over), or no apt.
    pub fn day(day: &str) -> Option<AsOf> { AsOf::at(Path::new(AT), Path::new(LISTS), day, &crate::time::now()) }

    fn at(dir: &Path, lists: &Path, day: &str, now: &str) -> Option<AsOf> {
        // (The day's end: what a machine was made with that day is not newer.)
        let today: String = now.chars().filter(char::is_ascii_digit).take(8).collect();
        if day.len() != 8 || !day.bytes().all(|b| b.is_ascii_digit()) || day >= today.as_str() || !dir.is_dir() { return None }
        let to = dir.join("99superci-day");
        std::fs::write(&to, format!("// While SuperCI makes an image: packages as of the day its base is of.\nAPT::Snapshot \"{day}T235959Z\";\n// (The machine's own lists stay, for the job's steps.)\nAPT::Get::List-Cleanup \"false\";\n")).ok().map(|()| AsOf(to, lists.into()))
    }
}

impl Drop for AsOf {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        // (That day's lists, a hundred megabytes, are of no use to anyone else.)
        for e in std::fs::read_dir(&self.1).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("snapshot.")) { let _ = std::fs::remove_file(e.path()); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// apt is told the end of the day the base is of, once that day is over, and nothing after the lines.
    #[test]
    fn packages_are_of_the_bases_day_while_the_lines_run() {
        let dir = std::env::temp_dir().join(format!("superci-apt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lists = dir.join("lists");
        std::fs::create_dir_all(&lists).unwrap();
        for l in ["snapshot.ubuntu.com_ubuntu_20261217T235959Z_dists_resolute_InRelease", "archive.ubuntu.com_ubuntu_dists_resolute_InRelease"] { std::fs::write(lists.join(l), "").unwrap() }
        let held = AsOf::at(&dir, &lists, "20261217", "2026-12-23 10:00:00Z").unwrap();
        assert!(std::fs::read_to_string(dir.join("99superci-day")).unwrap().contains("APT::Snapshot \"20261217T235959Z\";"));
        drop(held);
        assert_eq!((std::fs::read_dir(&dir).unwrap().count(), std::fs::read_dir(&lists).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect::<Vec<_>>()), (1, vec!["archive.ubuntu.com_ubuntu_dists_resolute_InRelease".to_string()]));
        for (day, now) in [("20261223", "2026-12-23 10:00:00Z"), ("20270101", "2026-12-23 10:00:00Z"), ("", "2026-12-23"), ("2026121x", "2026-12-23")] { assert!(AsOf::at(&dir, &lists, day, now).is_none(), "{day}") }
        assert!(AsOf::at(&dir.join("none"), &lists, "20261217", "2026-12-23").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
