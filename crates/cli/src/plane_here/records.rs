//! What a control plane on this server keeps: one SQLite file in its workspace's folder (`plane.db`), with its records
//! and its settings, the keys among them. The file is its owner's alone, as the sign-ins beside it are.
//!
//! The server and a command run beside it (`docker exec`) may have it open at once: SQLite sees to it that each write is
//! whole, and that what one wrote the other reads. A write is on the disk before it is answered.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use rusqlite::{params, Connection, OptionalExtension};
use superci_core::io;

use crate::dashboard::lock;
use crate::Result;

pub const FILE: &str = "plane.db";
/// How its tables are laid out. One with a higher number is from a newer SuperCI, and is not touched.
const LAYOUT: i64 = 1;
/// How long one waits for another that writes.
const WAITS: Duration = Duration::from_secs(10);
const TABLES: &str = "CREATE TABLE records (key TEXT PRIMARY KEY, value TEXT NOT NULL, until INTEGER) WITHOUT ROWID;
CREATE INDEX ends ON records (until) WHERE until IS NOT NULL;
CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
CREATE TABLE about (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
PRAGMA user_version = 1;";
/// The end of every key that begins with something: no key has this character.
const LAST: char = '\u{10FFFF}';

/// Its records and settings. Reads go side by side, each on a connection of its own; writes one after the other.
pub struct Records { at: PathBuf, writes: Mutex<Connection>, reads: Mutex<Vec<Connection>> }

fn said(e: rusqlite::Error) -> String { format!("the control plane's database: {e}") }

fn layout(c: &Connection) -> rusqlite::Result<i64> { c.query_row("PRAGMA user_version", [], |r| r.get(0)) }

/// A connection to it. (Two that open a new one in the same moment: SQLite tells one at once that it is locked, whatever
/// time it was given to wait, while the other turns WAL on. So it is asked again.)
fn opened(at: &Path) -> rusqlite::Result<Connection> {
    let until = std::time::Instant::now() + WAITS;
    loop {
        match opened_now(at) {
            Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) && std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            done => return done,
        }
    }
}

fn opened_now(at: &Path) -> rusqlite::Result<Connection> {
    // (Never made by opening it: one that was taken away stays away.)
    let c = Connection::open_with_flags(at, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    // (Closing it writes nothing into the file: one that turns out not to be ours to read stays as it was.)
    let is = c.busy_timeout(WAITS).and_then(|()| c.set_db_config(rusqlite::config::DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)).and_then(|_| layout(&c))?;
    if is > LAYOUT { return Ok(c) }
    // (WAL: whoever reads and whoever writes do not wait for each other. FULL: a power cut takes back nothing answered.)
    c.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())).and_then(|()| c.execute_batch("PRAGMA synchronous = FULL;"))?;
    Ok(c)
}

/// Does one thing to them, its statement kept ready for the next time. How many it changed.
fn does(c: &Connection, sql: &str, with: impl rusqlite::Params) -> rusqlite::Result<usize> { c.prepare_cached(sql)?.execute(with) }
/// Names and values, as many as there are.
fn pairs(c: &Connection, sql: &str, with: impl rusqlite::Params) -> rusqlite::Result<Vec<(String, String)>> { c.prepare_cached(sql)?.query_map(with, |r| r.try_into())?.collect() }

impl Records {
    /// Whether there is a control plane in this folder.
    pub fn are_in(dir: &Path) -> bool { dir.join(FILE).is_file() }

    /// Which file it is: another one in its place is another number, or from another moment (a number is given again).
    pub fn which(dir: &Path) -> Option<(u64, Option<std::time::SystemTime>)> {
        let m = std::fs::metadata(dir.join(FILE)).ok()?;
        #[cfg(unix)]
        let number = std::os::unix::fs::MetadataExt::ino(&m);
        #[cfg(not(unix))]
        let number = 0;
        Some((number, m.created().ok()))
    }

    /// The folder's, made where there are none.
    pub fn make(dir: &Path) -> Result<Records> {
        let at = dir.join(FILE);
        #[allow(unused_mut)]
        let mut how = std::fs::OpenOptions::new();
        how.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        how.open(&at).map_err(|e| format!("{} cannot be written: {e}", at.display()))?;
        Records::open(dir)
    }

    /// The folder's, as they are. (SQLite gives what it keeps beside the file the file's own permissions.)
    pub fn open(dir: &Path) -> Result<Records> {
        let at = dir.join(FILE);
        let not = |e: rusqlite::Error| format!("{} cannot be opened: {e}", at.display());
        let mut c = opened(&at).map_err(not)?;
        // (Two that come to an empty one at once: the second finds it made.)
        let laid = |t: rusqlite::Transaction| layout(&t).and_then(|is| if is == 0 { t.execute_batch(TABLES).and_then(|()| t.commit()).map(|()| LAYOUT) } else { Ok(is) });
        let is = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).and_then(laid).map_err(not)?;
        if is > LAYOUT { return Err(format!("{} is from a newer SuperCI than this one ({}). Start that one again, or a newer one.", at.display(), env!("CARGO_PKG_VERSION"))) }
        Ok(Records { at, writes: Mutex::new(c), reads: Mutex::default() })
    }

    /// What is wrong with the file, if anything (a disk that lost part of it).
    pub fn broken(&self) -> Option<String> {
        let found = self.read(|c| c.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)));
        match found { Ok(ok) if ok == "ok" => None, Ok(what) | Err(what) => Some(format!("{} is damaged: {what}", self.at.display())) }
    }

    /// Everything written so far is put into the one file, so that the file alone is all of it once the server has stopped.
    pub fn settles(&self) -> Result<()> { self.write(|c| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))) }

    /// A whole copy of it as it is now, while it goes on being used. Only where there is nothing yet.
    pub fn copy_to(&self, to: &Path) -> Result<()> {
        let not = |e: &dyn std::fmt::Display| format!("{} could not be written: {e}", to.display());
        let name = to.to_str().ok_or_else(|| not(&"its name is not text"))?;
        // (Made first, so that it is its owner's alone from its first byte; SQLite writes into an empty one.)
        let mut how = std::fs::OpenOptions::new();
        how.create_new(true).write(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        how.open(to).map_err(|e| not(&e))?;
        self.read(|c| c.execute("VACUUM INTO ?1", [name]).map(|_| ())).map_err(|e| { let _ = std::fs::remove_file(to); not(&e) })
    }

    fn read<T>(&self, asks: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let free = lock(&self.reads).pop();
        let c = match free { Some(c) => c, None => opened(&self.at).map_err(said)? };
        let got = asks(&c);
        lock(&self.reads).push(c);
        got.map_err(said)
    }
    pub(super) fn write<T>(&self, does: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> { does(&lock(&self.writes)).map_err(said) }

    // ---- Settings: each by the name it has as a secret in a cloud (`GITHUB_APP`, `DEVICE_KEY_…`)

    pub fn settings(&self) -> Result<Vec<(String, String)>> {
        self.read(|c| pairs(c, "SELECT name, value FROM settings ORDER BY name", []))
    }
    /// One written, or (none) taken away.
    pub fn set(&self, name: &str, value: Option<&str>) -> Result<()> {
        self.write(|c| match value {
            Some(v) => c.execute("INSERT INTO settings (name, value) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = ?2", [name, v]),
            None => c.execute("DELETE FROM settings WHERE name = ?1", [name]),
        }).map(|_| ())
    }

    // ---- What the server itself notes of it

    pub fn about(&self, name: &str) -> Result<Option<String>> { self.read(|c| c.query_row("SELECT value FROM about WHERE name = ?1", [name], |r| r.get(0)).optional()) }
    pub fn note(&self, name: &str, value: &str) -> Result<()> {
        self.write(|c| c.execute("INSERT INTO about (name, value) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = ?2", [name, value])).map(|_| ())
    }
}

/// A record written whatever was there.
const PUT: &str = "INSERT INTO records (key, value, until) VALUES (?1, ?2, ?3) ON CONFLICT (key) DO UPDATE SET value = ?2, until = ?3";

#[async_trait(?Send)]
impl io::Store for Records {
    async fn get(&self, key: &str) -> io::Result<Option<String>> {
        self.read(|c| c.prepare_cached("SELECT value FROM records WHERE key = ?1").and_then(|mut s| s.query_row([key], |r| r.get(0)).optional()))
    }
    async fn put(&self, key: &str, value: String) -> io::Result<()> { self.write(|c| does(c, PUT, params![key, value, None::<u64>])).map(|_| ()) }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> io::Result<()> { self.write(|c| does(c, PUT, params![key, value, until_ms])).map(|_| ()) }
    async fn put_if_absent(&self, key: &str, value: String) -> io::Result<bool> {
        self.write(|c| does(c, "INSERT INTO records (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO NOTHING", [key, &value])).map(|n| n == 1)
    }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> io::Result<bool> { self.swap_until(key, was, value, None).await }
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> io::Result<bool> {
        self.write(|c| match was {
            Some(was) => does(c, "UPDATE records SET value = ?2, until = ?3 WHERE key = ?1 AND value = ?4", params![key, value, until_ms, was]),
            None => does(c, "INSERT INTO records (key, value, until) VALUES (?1, ?2, ?3) ON CONFLICT (key) DO NOTHING", params![key, value, until_ms]),
        }).map(|n| n == 1)
    }
    /// (All of them, or none.)
    async fn put_many(&self, records: Vec<(String, String, Option<u64>)>) -> io::Result<()> {
        self.write(|c| c.unchecked_transaction().and_then(|t| records.iter().try_for_each(|(key, value, until)| does(&t, PUT, params![key, value, until]).map(|_| ())).and_then(|()| t.commit())))
    }
    async fn delete(&self, key: &str) -> io::Result<()> { self.write(|c| does(c, "DELETE FROM records WHERE key = ?1", [key])).map(|_| ()) }
    async fn list(&self, prefix: &str) -> io::Result<Vec<(String, String)>> {
        self.read(|c| pairs(c, "SELECT key, value FROM records WHERE key >= ?1 AND key < ?2 ORDER BY key", [prefix, &format!("{prefix}{LAST}")]))
    }
    async fn list_last(&self, prefix: &str, n: usize) -> io::Result<Vec<(String, String)>> {
        let mut last: Vec<(String, String)> = self.read(|c| pairs(c, "SELECT key, value FROM records WHERE key >= ?1 AND key < ?2 ORDER BY key DESC LIMIT ?3", params![prefix, format!("{prefix}{LAST}"), n]))?;
        last.reverse();
        Ok(last)
    }
    async fn expire(&self, now_ms: u64) -> io::Result<usize> { self.write(|c| does(c, "DELETE FROM records WHERE until <= ?1", [now_ms])) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use io::Store;

    /// A folder of a test's own, gone with it.
    struct Folder(PathBuf);
    impl Folder { fn new() -> Folder { let at = std::env::temp_dir().join(format!("superci-records-{}", superci_core::crypto::random_id(12))); std::fs::create_dir_all(&at).unwrap(); Folder(at) } }
    impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }
    fn kv(all: &[(&str, &str)]) -> Vec<(String, String)> { all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }

    #[test]
    fn records_are_kept_as_every_store_promises() {
        let f = Folder::new();
        let s = Records::make(&f.0).unwrap();
        block_on(async {
            s.put("job:2", "b".into()).await.unwrap();
            s.put_many(vec![("job:1".into(), "a".into(), None), ("job:3".into(), "c".into(), Some(50)), ("jobs".into(), "no job".into(), None)]).await.unwrap();
            assert_eq!(s.list("job:").await.unwrap(), kv(&[("job:1", "a"), ("job:2", "b"), ("job:3", "c")]));
            assert_eq!(s.list_last("job:", 2).await.unwrap(), kv(&[("job:2", "b"), ("job:3", "c")]));
            assert_eq!(s.list("").await.unwrap().len(), 4);
            assert_eq!(s.get_many(&["job:1".into(), "job:9".into()]).await.unwrap(), [Some("a".to_string()), None]);
            // Claimed once; written over only what was read.
            assert!(s.put_if_absent("gone:1", "x".into()).await.unwrap() && !s.put_if_absent("gone:1", "y".into()).await.unwrap());
            assert!(!s.swap("gone:1", Some("y"), "z".into()).await.unwrap() && !s.swap("gone:1", None, "z".into()).await.unwrap() && !s.swap("gone:2", Some("x"), "z".into()).await.unwrap());
            assert!(s.swap("gone:1", Some("x"), "z".into()).await.unwrap() && s.swap_until("gone:2", None, "w".into(), Some(70)).await.unwrap());
            assert_eq!((s.get("gone:1").await.unwrap().as_deref(), s.get("gone:2").await.unwrap().as_deref()), (Some("z"), Some("w")));
            // What has an end goes at it; written again without one, it stays.
            s.put_until("job:2", "b".into(), 60).await.unwrap();
            s.put("job:3", "c".into()).await.unwrap();
            assert_eq!((s.expire(59).await.unwrap(), s.expire(60).await.unwrap(), s.expire(1_000).await.unwrap()), (0, 1, 1));
            assert_eq!(s.list("job:").await.unwrap(), kv(&[("job:1", "a"), ("job:3", "c")]));
            s.delete("job:1").await.unwrap();
            assert_eq!(s.get("job:1").await.unwrap(), None);
        });
        // Opened again, by another program too, everything is there; settings beside it.
        s.set("NAME", Some("Acme")).unwrap();
        s.set("NAME", Some("AcmeCI")).unwrap();
        s.set("LABELS", Some("ci")).unwrap();
        s.set("LABELS", None).unwrap();
        s.note("version", "0.1.0").unwrap();
        let beside = Records::open(&f.0).unwrap();
        assert_eq!((beside.settings().unwrap(), beside.about("version").unwrap().as_deref(), beside.about("none").unwrap()), (kv(&[("NAME", "AcmeCI")]), Some("0.1.0"), None));
        assert_eq!(block_on(beside.get("job:3")).unwrap().as_deref(), Some("c"));
        assert_eq!(beside.broken(), None);
    }

    /// Many at once want the same job: one has it. And of counts read and written over each other, none is lost.
    #[test]
    fn side_by_side_a_job_is_claimed_once_and_no_count_is_lost() {
        let f = Folder::new();
        let (one, other) = (Records::make(&f.0).unwrap(), Records::open(&f.0).unwrap());
        block_on(one.put("count", "0".into())).unwrap();
        let claimed: usize = std::thread::scope(|s| (0..16).map(|i| { let r = if i % 2 == 0 { &one } else { &other }; s.spawn(move || block_on(async {
            let mine = r.put_if_absent("claim", i.to_string()).await.unwrap();
            for _ in 0..10 { loop { let was = r.get("count").await.unwrap().unwrap(); if r.swap("count", Some(&was), (was.parse::<u32>().unwrap() + 1).to_string()).await.unwrap() { break } } }
            mine as usize
        })) }).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).sum());
        assert_eq!((claimed, block_on(one.get("count")).unwrap().as_deref()), (1, Some("160")));
    }

    /// The server and a command come to a new one in the same moment: each has it.
    #[test]
    fn many_that_open_a_new_one_at_once_all_have_it() {
        for _ in 0..20 {
            let f = Folder::new();
            let begin = std::sync::Barrier::new(8);
            std::thread::scope(|s| for i in 0..8 { let (f, begin) = (&f, &begin); s.spawn(move || { begin.wait(); let r = Records::make(&f.0).unwrap(); r.note(&format!("n{i}"), "1").unwrap(); assert_eq!(r.broken(), None); }); });
            let r = Records::open(&f.0).unwrap();
            assert!((0..8).all(|i| r.about(&format!("n{i}")).unwrap().is_some()));
        }
    }

    /// One that somebody else holds for good is said, and not waited for without end.
    #[test]
    fn one_held_by_another_is_said() {
        let f = Folder::new();
        std::fs::write(f.0.join(FILE), "").unwrap();
        let other = Connection::open(f.0.join(FILE)).unwrap();
        other.execute_batch("BEGIN EXCLUSIVE; CREATE TABLE x (y);").unwrap();
        assert!(Records::open(&f.0).err().unwrap().contains("database is locked"));
    }

    #[test]
    fn a_newer_ones_or_a_damaged_file_is_said_and_left_as_it_is() {
        let f = Folder::new();
        drop(Records::make(&f.0).unwrap());
        Connection::open(f.0.join(FILE)).unwrap().execute_batch("PRAGMA user_version = 2;").unwrap();
        assert!(Records::open(&f.0).err().unwrap().contains("is from a newer SuperCI than this one"));
        let g = Folder::new();
        std::fs::write(g.0.join(FILE), "not a database, and longer than its first page's head would be: ".repeat(40)).unwrap();
        assert!(Records::open(&g.0).err().unwrap().contains("cannot be opened"));
        // One whose pages were lost in part opens, and says so.
        let h = Folder::new();
        let s = Records::make(&h.0).unwrap();
        block_on(s.put_many((0..3_000).map(|i| (format!("job:{i:06}"), "x".repeat(200), None)).collect())).unwrap();
        s.settles().unwrap();
        drop(s);
        let mut bytes = std::fs::read(h.0.join(FILE)).unwrap();
        let half = bytes.len() / 2;
        bytes[half..half + 20_000].fill(0xAA);
        std::fs::write(h.0.join(FILE), bytes).unwrap();
        let damaged = Records::open(&h.0).unwrap();
        assert!(damaged.broken().is_some_and(|b| b.contains("is damaged: ")));
        // (No copy is made of it that would pass for a whole one.)
        let to = h.0.join("copy.db");
        assert!(damaged.copy_to(&to).unwrap_err().contains("could not be written") && !to.exists());
        assert!(Records::make(&f.0.join("no-folder")).err().unwrap().contains("cannot be written"));
    }

    /// Stopped, the one file is all of it; and one that is refused is not written into, whatever waits beside it.
    #[test]
    fn a_stop_leaves_one_whole_file_and_a_refusal_changes_none() {
        let f = Folder::new();
        let (file, wal) = (f.0.join(FILE), f.0.join("plane.db-wal"));
        let s = Records::make(&f.0).unwrap();
        block_on(s.put("job:1", "a".into())).unwrap();
        s.settles().unwrap();
        assert_eq!(std::fs::metadata(&wal).map_or(0, |m| m.len()), 0);
        let g = Folder::new();
        std::fs::copy(&file, g.0.join(FILE)).unwrap();
        assert_eq!(block_on(Records::open(&g.0).unwrap().list("")).unwrap(), kv(&[("job:1", "a")]));
        // (A newer one that ended without a word: what it wrote last is beside the file still.)
        block_on(s.put("job:2", "b".into())).unwrap();
        s.write(|c| c.execute_batch("PRAGMA user_version = 2;")).unwrap();
        drop(s);
        let was = (std::fs::read(&file).unwrap(), std::fs::read(&wal).unwrap());
        assert!(!was.1.is_empty() && Records::open(&f.0).err().unwrap().contains("is from a newer SuperCI than this one"));
        assert!((std::fs::read(&file).unwrap(), std::fs::read(&wal).unwrap()) == was);
    }

    /// Whatever its file does not do is said, of each thing asked of it, and nothing of a whole is left done in part.
    #[test]
    fn what_its_file_does_not_do_is_said() {
        let f = Folder::new();
        let s = Records::make(&f.0).unwrap();
        block_on(s.put("job:1", "a".into())).unwrap();
        s.write(|c| c.execute_batch("CREATE TRIGGER no BEFORE INSERT ON records WHEN NEW.key = 'job:3' BEGIN SELECT RAISE(ABORT, 'not this one'); END;")).unwrap();
        assert!(block_on(s.put_many(vec![("job:2".into(), "b".into(), None), ("job:3".into(), "c".into(), None)])).unwrap_err().contains("not this one"));
        assert_eq!(block_on(s.list("")).unwrap(), kv(&[("job:1", "a")]));
        // (Asked with more than it has room for.)
        assert!(s.read(|c| pairs(c, "SELECT key, value FROM records WHERE key = ?1", ["a", "b"])).is_err());
        s.write(|c| c.execute_batch("DROP TABLE records; DROP TABLE settings;")).unwrap();
        let no = |said: Result<()>| assert!(said.as_ref().is_err_and(|e| e.starts_with("the control plane's database: ")), "{said:?}");
        block_on(async {
            no(s.get("a").await.map(|_| ()));
            no(s.put("a", "b".into()).await);
            no(s.put_if_absent("a", "b".into()).await.map(|_| ()));
            no(s.list("").await.map(|_| ()));
            no(s.list_last("", 1).await.map(|_| ()));
            no(s.expire(1).await.map(|_| ()));
        });
        no(s.settings().map(|_| ()));
        // Another program's database under its name is not made ours.
        let g = Folder::new();
        Connection::open(g.0.join(FILE)).unwrap().execute_batch("CREATE TABLE records (x);").unwrap();
        assert!(Records::open(&g.0).err().unwrap().contains("already exists"));
        // Gone altogether: it is not made again by asking.
        let s = Records::make(&Folder::new().0).unwrap();
        no(s.about("a").map(|_| ()));
        assert!(!s.at.exists());
    }

    #[test]
    fn a_copy_is_whole_its_owners_alone_and_never_over_another() {
        let f = Folder::new();
        let s = Records::make(&f.0).unwrap();
        block_on(s.put("job:1", "a".into())).unwrap();
        let to = f.0.join("copy.db");
        s.copy_to(&to).unwrap();
        block_on(s.put("job:2", "b".into())).unwrap();
        let g = Folder::new();
        std::fs::copy(&to, g.0.join(FILE)).unwrap();
        assert_eq!(block_on(Records::open(&g.0).unwrap().list("")).unwrap(), kv(&[("job:1", "a")]));
        assert!(s.copy_to(&to).unwrap_err().contains("could not be written"));
        #[cfg(unix)]
        assert!(s.copy_to(&f.0.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff.db"))).unwrap_err().contains("its name is not text"));
        #[cfg(unix)]
        for file in [&to, &f.0.join(FILE), &f.0.join("plane.db-wal")] { assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(file).unwrap().permissions()) & 0o777, 0o600, "{}", file.display()) }
    }
}
