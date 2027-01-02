//! Copies of all it keeps, each one whole file: one a day, one before another version uses it, and those asked for. They
//! are sealed as the file itself is: without the key they give nobody GitHub's or a provider's.
use std::path::{Path, PathBuf};

use superci_core::plane::civil;

use crate::records::{self, Records};
use crate::seal::Seal;
use crate::{version, Result};

/// How many days' copies are kept.
const DAYS: usize = 7;
const DAILY: &str = "day-";
const BEFORE: &str = "before-";
/// The setting by which a CI leaves for another control plane. One from a copy is no use again.
pub const MOVE_TOKEN: &str = "MOVE_TOKEN";

pub fn folder(dir: &Path) -> PathBuf { dir.join("copies") }

fn makes_folder(dir: &Path) -> Result<PathBuf> { let at = folder(dir); std::fs::create_dir_all(&at).map(|()| at.clone()).map_err(|e| format!("{} could not be made: {e}", at.display())) }

/// A copy under its name only once it is whole.
fn makes(records: &Records, to: &Path) -> Result<()> {
    let part = to.with_extension("part");
    let _ = std::fs::remove_file(&part);
    records.copy_to(&part)?;
    std::fs::rename(&part, to).map_err(|e| { let _ = std::fs::remove_file(&part); format!("{} could not be written: {e}", to.display()) })
}

/// Of the copies whose names begin so, all but the last few by name are taken away.
fn keeps_last(at: &Path, begins: &str, n: usize) {
    let mut all: Vec<PathBuf> = std::fs::read_dir(at).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "db") && p.file_name().and_then(|f| f.to_str()).is_some_and(|f| f.starts_with(begins))).collect();
    all.sort();
    for old in all.iter().rev().skip(n) { let _ = std::fs::remove_file(old); }
}

fn day(ms: u64) -> String { let (y, m, d) = civil((ms / 86_400_000) as i64); format!("{y}-{m:02}-{d:02}") }

/// Today's copy, where there is none yet. (One that cannot be made is said, and stops nothing.)
pub fn each_day(dir: &Path, records: &Records, now: u64) {
    let name = format!("{DAILY}{}.db", day(now));
    if folder(dir).join(&name).exists() { return }
    match makes_folder(dir).and_then(|at| makes(records, &at.join(&name)).map(|()| at)) { Ok(at) => keeps_last(&at, DAILY, DAYS), Err(e) => eprintln!("No copy was made today of what the control plane keeps: {e}") }
}

/// Before another version writes into it for the first time it is copied as it is: whoever finds that the new version does
/// not work for them can go back.
pub fn before_another_version(dir: &Path, records: &Records) -> Result<()> {
    let was = records.about("version")?;
    if was.as_deref() == Some(version()) { return Ok(()) }
    if let Some(was) = was {
        let name = format!("{BEFORE}{}.db", version());
        match makes_folder(dir).and_then(|at| makes(records, &at.join(&name)).map(|()| at)) {
            Ok(at) => {
                for old in std::fs::read_dir(&at).into_iter().flatten().flatten().filter(|f| f.file_name().to_str().is_some_and(|n| n.starts_with(BEFORE) && n != name)) { let _ = std::fs::remove_file(old.path()); }
                println!("The control plane was {was} and is {} now. What it kept until now is copied to {}.", version(), at.join(&name).display());
            }
            Err(e) => eprintln!("No copy was made before this version uses what the control plane keeps: {e}"),
        }
    }
    records.note("version", version())
}

/// One asked for: to this file, or named by the moment beside the others. Where it is.
pub fn asked_for(dir: &Path, records: &Records, to: Option<&Path>, now: u64) -> Result<PathBuf> {
    let to = match to { Some(to) => to.to_path_buf(), None => makes_folder(dir)?.join(format!("asked-{}-{}.db", day(now), now % 86_400_000 / 1000)) };
    if to.exists() { return Err(format!("{} is there already.", to.display())) }
    makes(records, &to).map(|()| to)
}

/// Puts a copy in the place of what is kept now, which stays beside the copies. The copy is looked at first: it has to be
/// whole, of a version this one knows, and sealed with the key in use. Where what was there is now, if something was.
/// (Nothing may have the file open: whoever calls this holds the folder.)
pub fn puts_back(dir: &Path, copy: &Path, seal: Seal) -> Result<Option<PathBuf>> {
    let not = |what: &Path| { let what = what.display().to_string(); move |e: std::io::Error| format!("{what}: {e}") };
    let tries = dir.join("restoring");
    let _ = std::fs::remove_dir_all(&tries);
    let looked = std::fs::create_dir(&tries).map_err(not(&tries)).and_then(|()| {
        let new = tries.join(records::FILE);
        std::fs::copy(copy, &new).map_err(not(copy))?;
        // (What was written last may be beside it still, where whoever wrote it ended without a word.)
        let beside = |p: &Path| PathBuf::from(format!("{}-wal", p.display()));
        if beside(copy).exists() { std::fs::copy(beside(copy), beside(&new)).map_err(not(copy))?; }
        let records = Records::open(&tries, seal)?;
        if let Some(broken) = records.broken() { return Err(broken) }
        if records.about("plane_id")?.is_none() { return Err(format!("{} is no copy of a control plane's.", copy.display())) }
        records.set(&[(MOVE_TOKEN.into(), None)])?;
        records.settles()
    });
    let done = looked.and_then(|()| {
        let at = dir.join(records::FILE);
        let was = at.exists().then(|| makes_folder(dir).map(|f| f.join("before-the-restore.db"))).transpose()?;
        // (With what SQLite keeps beside it, which belongs to that file alone. The file first: where it does not go, all of it
        // is still in its place.)
        for more in ["", "-wal", "-shm"] {
            let of = |p: &Path| PathBuf::from(format!("{}{more}", p.display()));
            if let Some(was) = &was { let _ = std::fs::remove_file(of(was)); if of(&at).exists() { std::fs::rename(of(&at), of(was)).map_err(not(&of(&at)))? } }
        }
        std::fs::rename(tries.join(records::FILE), &at).map_err(not(&at)).map(|()| was)
    });
    let _ = std::fs::remove_dir_all(&tries);
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::VERSION;
    use crate::files::tests::Folder;
    use futures::executor::block_on;
    use superci_core::io::Store;

    fn key() -> Seal { Seal::of(&"k".repeat(32)).unwrap() }
    fn make(f: &Folder) -> Records { let r = Records::make(&f.0, key()).unwrap(); r.note("plane_id", "abc").unwrap(); r }
    fn there(f: &Folder) -> Vec<String> { let mut all: Vec<String> = std::fs::read_dir(folder(&f.0)).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect(); all.sort(); all }
    const DAY_MS: u64 = 86_400_000;

    #[test]
    fn a_copy_is_made_each_day_and_seven_are_kept() {
        let f = Folder::new();
        let r = make(&f);
        for d in 20_450..20_460 { each_day(&f.0, &r, d * DAY_MS); each_day(&f.0, &r, d * DAY_MS + 5) }
        let all = there(&f);
        assert!(all.len() == 7 && all.iter().all(|n| n.starts_with("day-20") && n.ends_with(".db")), "{all:?}");
        // What is not one of the day's is nobody's to take away here.
        std::fs::write(folder(&f.0).join("day-mine.txt"), "").unwrap();
        let asked = asked_for(&f.0, &r, None, 20_461 * DAY_MS + 61_000).unwrap();
        assert!(asked.ends_with(format!("copies/asked-{}-61.db", day(20_461 * DAY_MS))) && asked_for(&f.0, &r, Some(&asked), 0).unwrap_err().contains("is there already"));
        each_day(&f.0, &r, 20_462 * DAY_MS);
        assert!(there(&f).len() == 9 && asked.exists());
        // Where none can be made, it is said and nothing stops.
        let g = Folder::new();
        std::fs::write(folder(&g.0), "a file").unwrap();
        let r = make(&g);
        each_day(&g.0, &r, 0);
        assert!(asked_for(&g.0, &r, None, 0).unwrap_err().contains("could not be made") && asked_for(&g.0, &r, Some(&g.0.join("none/a.db")), 0).unwrap_err().contains("could not be written"));
    }

    #[test]
    fn another_version_copies_what_was_there_once() {
        let f = Folder::new();
        let r = make(&f);
        before_another_version(&f.0, &r).unwrap();
        assert!(there(&f).is_empty(), "a new one has nothing to go back to");
        r.note("version", "0.0.1").unwrap();
        std::fs::create_dir(folder(&f.0)).unwrap();
        std::fs::write(folder(&f.0).join("before-0.0.1.db"), "").unwrap();
        for _ in 0..2 { before_another_version(&f.0, &r).unwrap() }
        assert_eq!(there(&f), [format!("before-{VERSION}.db")]);
        // It goes on all the same where no copy can be made.
        std::fs::remove_dir_all(folder(&f.0)).unwrap();
        std::fs::write(folder(&f.0), "a file").unwrap();
        r.note("version", "0.0.1").unwrap();
        before_another_version(&f.0, &r).unwrap();
        assert_eq!(r.about("version").unwrap().as_deref(), Some(VERSION));
        // Nor where something else has the copy's name; and nothing half made is left.
        std::fs::remove_file(folder(&f.0)).unwrap();
        std::fs::create_dir_all(folder(&f.0).join(format!("before-{VERSION}.db"))).unwrap();
        r.note("version", "0.0.1").unwrap();
        before_another_version(&f.0, &r).unwrap();
        assert!(r.about("version").unwrap().as_deref() == Some(VERSION) && there(&f) == [format!("before-{VERSION}.db")]);
        rusqlite::Connection::open(f.0.join(records::FILE)).unwrap().execute_batch("DROP TABLE about;").unwrap();
        assert!(before_another_version(&f.0, &r).is_err());
    }

    #[test]
    fn a_copy_put_back_is_looked_at_first_and_what_was_there_stays() {
        let f = Folder::new();
        let r = make(&f);
        r.set(&[("NAME".into(), Some("AcmeCI".into())), (MOVE_TOKEN.into(), Some("t".into()))]).unwrap();
        block_on(r.put("job:1", "a".into())).unwrap();
        let copy = asked_for(&f.0, &r, None, 0).unwrap();
        block_on(r.put("job:2", "b".into())).unwrap();
        drop(r);
        let other = Seal::of(&"o".repeat(32)).unwrap();
        assert_eq!(puts_back(&f.0, &copy, other).unwrap_err(), records::OTHER_KEY);
        let none = f.0.join("none.db");
        assert!(puts_back(&f.0, &none, key()).unwrap_err().contains("none.db"));
        std::fs::write(&none, "").unwrap();
        assert!(puts_back(&f.0, &none, key()).unwrap_err().contains("is no copy of a control plane's"));
        let jobs = |f: &Folder| block_on(Records::open(&f.0, key()).unwrap().list("job:")).unwrap().len();
        assert_eq!(jobs(&f), 2, "a refusal changed what was there");
        let was = puts_back(&f.0, &copy, key()).unwrap().unwrap();
        assert!(jobs(&f) == 1 && !f.0.join("restoring").exists());
        assert!(Records::open(&f.0, key()).unwrap().settings().unwrap().iter().map(|(n, ..)| n.as_str()).eq(["NAME"]));
        // (What was there is whole too: it goes back the same way, to a new folder as well.)
        let g = Folder::new();
        assert_eq!(puts_back(&g.0, &was, key()).unwrap(), None);
        assert_eq!(jobs(&g), 2, "what was written last is not in it");
    }

    /// A copy that is not whole, or cannot be read to its end, is not put in the place of what is there.
    #[test]
    fn a_copy_that_is_not_whole_changes_nothing() {
        let f = Folder::new();
        let r = make(&f);
        block_on(r.put_many((0..3_000).map(|i| (format!("job:{i:06}"), "x".repeat(200), None)).collect())).unwrap();
        r.set(&[(MOVE_TOKEN.into(), Some("t".into()))]).unwrap();
        let g = Folder::new();
        let good = asked_for(&f.0, &r, Some(&g.0.join("good.db")), 0).unwrap();
        let mine = |g: &Folder| { let to = g.0.join("its.db"); std::fs::copy(&good, &to).unwrap(); to };
        let no = |copy: &Path, why: &str| {
            let e = puts_back(&f.0, copy, key()).unwrap_err();
            assert!(e.contains(why), "{why}: {e}");
            assert!(block_on(Records::open(&f.0, key()).unwrap().list("job:")).unwrap().len() == 3_000 && !f.0.join("restoring").exists());
        };
        let its = mine(&g);
        let mut bytes = std::fs::read(&its).unwrap();
        let half = bytes.len() / 2;
        bytes[half..half + 20_000].fill(0xAA);
        std::fs::write(&its, bytes).unwrap();
        no(&its, records::DAMAGED);
        for (sql, why) in [("UPDATE about SET value = x'00' WHERE name = 'plane_id';", "the control plane's database"), ("DROP TABLE settings;", "no such table")] {
            let its = mine(&g);
            rusqlite::Connection::open(&its).unwrap().execute_batch(sql).unwrap();
            no(&its, why);
        }
        let its = mine(&g);
        std::fs::create_dir(g.0.join("its.db-wal")).unwrap();
        no(&its, "its.db");
        // Where what is there cannot be put aside, it stays as it is, with what was written last.
        block_on(r.delete("job:000000")).unwrap();
        block_on(r.put("job:last", "x".into())).unwrap();
        std::fs::create_dir_all(folder(&f.0).join("before-the-restore.db")).unwrap();
        no(&good, "plane.db");
        assert_eq!(block_on(Records::open(&f.0, key()).unwrap().get("job:last")).unwrap().as_deref(), Some("x"));
        std::fs::remove_dir_all(folder(&f.0)).unwrap();
        std::fs::write(folder(&f.0), "a file").unwrap();
        no(&good, "could not be made");
        // One whose program ended well has nothing beside it.
        std::fs::remove_file(folder(&f.0)).unwrap();
        r.settles().unwrap();
        drop(r);
        for more in ["-wal", "-shm"] { let _ = std::fs::remove_file(f.0.join(format!("plane.db{more}"))); }
        assert!(puts_back(&f.0, &good, key()).unwrap().is_some());
        assert_eq!(block_on(Records::open(&f.0, key()).unwrap().get("job:last")).unwrap(), None);
    }
}
