//! What the control plane keeps: one SQLite file (`plane.db`), with its records and its settings. Whatever may open
//! something is sealed in it (`seal`): such a value is bytes there, a plain one text.
//!
//! The server and a command run beside it (`docker compose exec`) may have it open at once: SQLite sees to it that each
//! write is whole, and that what one wrote the other reads. A write is on the disk before it is answered.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use rusqlite::types::Value as Kept;
use rusqlite::{params, Connection, OptionalExtension};
use superci_core::io::{self, Clock};
use superci_core::keeps::Keeps;

use crate::seal::{is_open, Seal};
use crate::{files, Now, Result};

pub const FILE: &str = "plane.db";
/// How its tables are laid out. One with a higher number is from a newer SuperCI, and is not touched.
const LAYOUT: i64 = 1;
/// How long one waits for another that writes.
const WAITS: Duration = Duration::from_secs(10);
const TABLES: &str = "CREATE TABLE records (key TEXT PRIMARY KEY, value TEXT NOT NULL, until INTEGER) WITHOUT ROWID;
CREATE INDEX ends ON records (until) WHERE until IS NOT NULL;
CREATE TABLE settings (name TEXT PRIMARY KEY, value TEXT NOT NULL, set_ms INTEGER NOT NULL) WITHOUT ROWID;
CREATE TABLE about (name TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;
PRAGMA user_version = 1;";
/// The end of every key that begins with something: no key has this character.
const LAST: char = '\u{10FFFF}';
/// The tables whose values are sealed, each value for its own.
const RECORDS: &str = "records";
const SETTINGS: &str = "settings";
/// What is said of a key that is not the one in use.
pub const OTHER_KEY: &str = "the key is not the one this control plane's keys are sealed with";
/// Something sealed with the key in use, by which another key is told from it (in `about`).
const SEALED: &str = "sealed";

/// Its records and settings. Reads go side by side, each on a connection of its own; writes one after the other.
pub struct Records { at: PathBuf, seal: Seal, writes: Mutex<Connection>, reads: Mutex<Vec<Connection>> }

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(PoisonError::into_inner) }

fn said(e: rusqlite::Error) -> String { format!("the control plane's database: {e}") }

/// What is said of a file that lost part of what was in it, or never was one.
pub const DAMAGED: &str = " is damaged: ";
fn unopened(at: &Path, e: rusqlite::Error) -> String {
    let damaged = matches!(e.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase));
    format!("{}{}{e}", at.display(), if damaged { DAMAGED } else { " cannot be opened: " })
}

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
/// What there is of them, a row each.
fn rows<T>(c: &Connection, sql: &str, with: impl rusqlite::Params) -> rusqlite::Result<Vec<T>> where T: for<'r> TryFrom<&'r rusqlite::Row<'r>, Error = rusqlite::Error> { c.prepare_cached(sql)?.query_map(with, |r| T::try_from(r))?.collect() }
/// Does several things to them: all of it, or none.
fn whole<T>(c: &Connection, does: impl FnOnce(&rusqlite::Transaction) -> rusqlite::Result<T>) -> rusqlite::Result<T> { c.unchecked_transaction().and_then(|t| does(&t).and_then(|done| t.commit().map(|()| done))) }

impl Records {
    /// Whether there is a control plane in this folder.
    pub fn are_in(dir: &Path) -> bool { dir.join(FILE).is_file() }

    /// A new one in this folder, sealed with this key. (What is there already is not touched.)
    pub fn make(dir: &Path, seal: Seal) -> Result<Records> {
        let at = dir.join(FILE);
        // (Another that comes to it in the same moment made it: that one is as good.)
        if !at.exists() { files::new(&at).map(|_| ()).or_else(|e| if at.exists() { Ok(()) } else { Err(e) })? }
        Records::open(dir, seal)
    }

    /// The folder's, as they are. (SQLite gives what it keeps beside the file the file's own permissions.)
    pub fn open(dir: &Path, seal: Seal) -> Result<Records> { Records::opens(dir, seal).and_then(Records::with_its_key) }

    fn opens(dir: &Path, seal: Seal) -> Result<Records> {
        let at = dir.join(FILE);
        let not = |e| unopened(&at, e);
        let mut c = opened(&at).map_err(not)?;
        // (Two that come to an empty one at once: the second finds it made.)
        let laid = |t: rusqlite::Transaction| layout(&t).and_then(|is| if is == 0 { t.execute_batch(TABLES).and_then(|()| t.commit()).map(|()| LAYOUT) } else { Ok(is) });
        let is = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).and_then(laid).map_err(not)?;
        if is > LAYOUT { return Err(format!("{} is from a newer SuperCI than this one ({}). Start that one again, or a newer one.", at.display(), env!("CARGO_PKG_VERSION"))) }
        Ok(Records { at, seal, writes: Mutex::new(c), reads: Mutex::default() })
    }

    /// Whether the key is the one that sealed what is in it: found before anything is done with it.
    fn with_its_key(self) -> Result<Records> {
        let mine = self.seal.seals("about", SEALED, SEALED);
        // (Of two that come to a new one at once, one writes it and both go by that.)
        let its: Kept = {
            let c = lock(&self.writes);
            c.execute("INSERT INTO about (name, value) VALUES (?1, ?2) ON CONFLICT (name) DO NOTHING", params![SEALED, mine]).and_then(|_| c.query_row("SELECT value FROM about WHERE name = ?1", [SEALED], |r| r.get(0))).map_err(|e| unopened(&self.at, e))?
        };
        self.given("about", SEALED, its).map_err(|_| OTHER_KEY.to_string()).map(|_| self)
    }

    /// Goes on with another key: all that is sealed with one that is lost is taken away, and the rest stays. How many
    /// settings and records went.
    pub fn without_the_sealed(dir: &Path, seal: Seal) -> Result<(usize, usize)> {
        let r = Records::opens(dir, seal)?;
        let gone = r.write(|c| whole(c, |t| {
            let gone = (t.execute("DELETE FROM settings WHERE typeof(value) = 'blob'", [])?, t.execute("DELETE FROM records WHERE typeof(value) = 'blob'", [])?);
            t.execute("DELETE FROM about WHERE name = ?1", [SEALED]).map(|_| gone)
        }))?;
        r.with_its_key().map(|_| gone)
    }

    /// A value as it is kept in its place, and as it was given.
    fn kept(&self, key: &str, value: String) -> Kept { if is_open(key, &value) { Kept::Text(value) } else { Kept::Blob(self.seal.seals(RECORDS, key, &value)) } }
    fn given(&self, table: &str, name: &str, kept: Kept) -> Result<String> {
        match kept { Kept::Text(t) => Ok(t), Kept::Blob(b) => self.seal.opens(table, name, &b), _ => Err(format!("{}: a value that is neither text nor sealed", self.at.display())) }
    }
    fn raw(&self, key: &str) -> Result<Option<Kept>> { self.read(|c| c.prepare_cached("SELECT value FROM records WHERE key = ?1").and_then(|mut s| s.query_row([key], |r| r.get(0)).optional())) }
    fn all_given(&self, table: &str, all: Vec<(String, Kept)>) -> Result<Vec<(String, String)>> { all.into_iter().map(|(k, v)| self.given(table, &k, v).map(|v| (k, v))).collect() }

    /// What is wrong with the file, if anything (a disk that lost part of it).
    pub fn broken(&self) -> Option<String> {
        let found = self.read(|c| c.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0)));
        match found { Ok(ok) if ok == "ok" => None, Ok(what) | Err(what) => Some(format!("{}{DAMAGED}{what}", self.at.display())) }
    }

    /// Everything written so far is put into the one file, so that the file alone is all of it once the server has stopped.
    /// (Somebody else at it just then keeps that from being done, and SQLite says so in its answer alone.)
    pub fn settles(&self) -> Result<()> {
        match self.write(|c| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get::<_, i64>(0))) {
            Ok(0) => Ok(()),
            said => Err(format!("what was written last stays beside {} for now: {}", self.at.display(), said.err().unwrap_or_else(|| "another program is at it".into()))),
        }
    }

    /// A whole copy of it as it is now, while it goes on being used. Only where there is nothing yet.
    pub fn copy_to(&self, to: &Path) -> Result<()> {
        let not = |e: &dyn std::fmt::Display| format!("{} could not be written: {e}", to.display());
        let name = to.to_str().ok_or_else(|| not(&"its name is not text"))?;
        // (Made first, so that it is its owner's alone from its first byte; SQLite writes into an empty one.)
        files::new(to)?;
        self.read(|c| c.execute("VACUUM INTO ?1", [name]).map(|_| ())).map_err(|e| { let _ = std::fs::remove_file(to); not(&e) })
    }

    fn read<T>(&self, asks: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let free = lock(&self.reads).pop();
        let c = match free { Some(c) => c, None => opened(&self.at).map_err(said)? };
        let got = asks(&c);
        lock(&self.reads).push(c);
        got.map_err(said)
    }
    fn write<T>(&self, does: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> { does(&lock(&self.writes)).map_err(said) }

    // ---- Settings: each by the name it has as a secret in a cloud (`GITHUB_APP`, `DEVICE_KEY_…`)

    pub fn settings(&self) -> Result<Vec<(String, String, u64)>> {
        let all = self.read(|c| rows::<(String, Kept, u64)>(c, "SELECT name, value, set_ms FROM settings ORDER BY name", []))?;
        all.into_iter().map(|(name, v, at)| self.given(SETTINGS, &name, v).map(|v| (name, v, at))).collect()
    }
    /// Each of these written, or (none) taken away: all of them, or none.
    pub fn set(&self, changes: &[(String, Option<String>)]) -> Result<()> {
        let now = Now.now_ms();
        self.write(|c| whole(c, |t| changes.iter().try_for_each(|(name, value)| match value {
            Some(v) => t.execute("INSERT INTO settings (name, value, set_ms) VALUES (?1, ?2, ?3) ON CONFLICT (name) DO UPDATE SET value = ?2, set_ms = ?3", params![name, self.seal.seals(SETTINGS, name, v), now]),
            None => t.execute("DELETE FROM settings WHERE name = ?1", [name]),
        }.map(|_| ()))))
    }

    // ---- What the server itself notes of it

    pub fn about(&self, name: &str) -> Result<Option<String>> { self.read(|c| c.query_row("SELECT value FROM about WHERE name = ?1", [name], |r| r.get(0)).optional()) }
    pub fn note(&self, name: &str, value: &str) -> Result<()> {
        self.write(|c| c.execute("INSERT INTO about (name, value) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET value = ?2", [name, value])).map(|_| ())
    }
}

#[async_trait(?Send)]
impl Keeps for Records {
    async fn set(&self, changes: &[(String, Option<String>)]) -> io::Result<()> { Records::set(self, changes) }
    async fn names(&self) -> io::Result<Vec<(String, u64)>> { self.read(|c| rows(c, "SELECT name, set_ms FROM settings ORDER BY name", [])) }
}

/// A record written whatever was there.
const PUT: &str = "INSERT INTO records (key, value, until) VALUES (?1, ?2, ?3) ON CONFLICT (key) DO UPDATE SET value = ?2, until = ?3";

#[async_trait(?Send)]
impl io::Store for Records {
    async fn get(&self, key: &str) -> io::Result<Option<String>> { self.raw(key)?.map(|v| self.given(RECORDS, key, v)).transpose() }
    async fn put(&self, key: &str, value: String) -> io::Result<()> { let v = self.kept(key, value); self.write(|c| does(c, PUT, params![key, v, None::<u64>])).map(|_| ()) }
    async fn put_until(&self, key: &str, value: String, until_ms: u64) -> io::Result<()> { let v = self.kept(key, value); self.write(|c| does(c, PUT, params![key, v, until_ms])).map(|_| ()) }
    async fn put_if_absent(&self, key: &str, value: String) -> io::Result<bool> { self.swap_until(key, None, value, None).await }
    async fn swap(&self, key: &str, was: Option<&str>, value: String) -> io::Result<bool> { self.swap_until(key, was, value, None).await }
    async fn swap_until(&self, key: &str, was: Option<&str>, value: String, until_ms: Option<u64>) -> io::Result<bool> {
        let v = self.kept(key, value);
        let Some(was) = was else { return self.write(|c| does(c, "INSERT INTO records (key, value, until) VALUES (?1, ?2, ?3) ON CONFLICT (key) DO NOTHING", params![key, v, until_ms])).map(|n| n == 1) };
        // (The same sealed twice is not the same bytes: what is there is opened to be compared, and written over only as
        // long as it is still those bytes.)
        let Some(there) = self.raw(key)? else { return Ok(false) };
        if self.given(RECORDS, key, there.clone())? != was { return Ok(false) }
        self.write(|c| does(c, "UPDATE records SET value = ?2, until = ?3 WHERE key = ?1 AND value = ?4", params![key, v, until_ms, there])).map(|n| n == 1)
    }
    /// (All of them, or none.)
    async fn put_many(&self, records: Vec<(String, String, Option<u64>)>) -> io::Result<()> {
        self.write(|c| whole(c, |t| records.into_iter().try_for_each(|(key, value, until)| { let v = self.kept(&key, value); does(t, PUT, params![key, v, until]).map(|_| ()) })))
    }
    async fn delete(&self, key: &str) -> io::Result<()> { self.write(|c| does(c, "DELETE FROM records WHERE key = ?1", [key])).map(|_| ()) }
    async fn list(&self, prefix: &str) -> io::Result<Vec<(String, String)>> {
        self.all_given(RECORDS, self.read(|c| rows(c, "SELECT key, value FROM records WHERE key >= ?1 AND key < ?2 ORDER BY key", [prefix, &format!("{prefix}{LAST}")]))?)
    }
    async fn list_last(&self, prefix: &str, n: usize) -> io::Result<Vec<(String, String)>> {
        let mut last = self.read(|c| rows(c, "SELECT key, value FROM records WHERE key >= ?1 AND key < ?2 ORDER BY key DESC LIMIT ?3", params![prefix, format!("{prefix}{LAST}"), n]))?;
        last.reverse();
        self.all_given(RECORDS, last)
    }
    async fn expire(&self, now_ms: u64) -> io::Result<usize> { self.write(|c| does(c, "DELETE FROM records WHERE until <= ?1", [now_ms])) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::executor::block_on;
    use io::Store;

    use crate::files::tests::Folder;

    fn key() -> Seal { Seal::of(&"k".repeat(32)).unwrap() }
    fn make(f: &Folder) -> Records { Records::make(&f.0, key()).unwrap() }
    fn open(f: &Folder) -> Result<Records> { Records::open(&f.0, key()) }
    fn put(r: &Records, name: &str, value: Option<&str>) { r.set(&[(name.into(), value.map(str::to_string))]).unwrap() }
    fn said(r: &Records) -> Vec<(String, String)> { r.settings().unwrap().into_iter().map(|(n, v, _)| (n, v)).collect() }
    fn kv(all: &[(&str, &str)]) -> Vec<(String, String)> { all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }

    #[test]
    fn records_are_kept_as_every_store_promises() {
        let f = Folder::new();
        let s = make(&f);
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
        for (name, value) in [("NAME", Some("Acme")), ("NAME", Some("AcmeCI")), ("LABELS", Some("ci")), ("LABELS", None)] { put(&s, name, value) }
        s.note("version", "0.1.0").unwrap();
        let beside = open(&f).unwrap();
        assert_eq!((said(&beside), beside.about("version").unwrap().as_deref(), beside.about("none").unwrap()), (kv(&[("NAME", "AcmeCI")]), Some("0.1.0"), None));
        assert_eq!(block_on(beside.get("job:3")).unwrap().as_deref(), Some("c"));
        assert_eq!(beside.broken(), None);
    }

    /// One of this version's is opened as this version keeps it, however it was left (a copy put back by hand, say); one of a
    /// version to come is not changed by looking at it.
    #[test]
    fn a_database_is_set_as_this_version_keeps_it_and_a_later_ones_is_left_alone() {
        let f = Folder::new();
        drop(make(&f));
        let raw = || Connection::open(f.0.join(FILE)).unwrap();
        let mode = || raw().query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0)).unwrap();
        let left = |layout: i64| { let c = raw(); c.query_row("PRAGMA journal_mode = DELETE", [], |_| Ok(())).unwrap(); c.pragma_update(None, "user_version", layout).unwrap() };
        left(LAYOUT);
        assert_eq!(mode(), "delete");
        drop(open(&f).unwrap());
        assert_eq!(mode(), "wal");
        left(LAYOUT + 1);
        assert!(open(&f).is_err());
        assert_eq!(mode(), "delete");
    }

    /// Many at once want the same job: one has it. And of counts read and written over each other, none is lost.
    #[test]
    fn side_by_side_a_job_is_claimed_once_and_no_count_is_lost() {
        let f = Folder::new();
        let (one, other) = (make(&f), open(&f).unwrap());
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
            std::thread::scope(|s| for i in 0..8 { let (f, begin) = (&f, &begin); s.spawn(move || { begin.wait(); let r = make(&f); r.note(&format!("n{i}"), "1").unwrap(); assert_eq!(r.broken(), None); }); });
            let r = open(&f).unwrap();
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
        assert!(open(&f).err().unwrap().contains("database is locked"));
        // For a moment only: asked again, though SQLite says at once that it is locked.
        other.execute_batch("ROLLBACK; BEGIN IMMEDIATE;").unwrap();
        std::thread::scope(|s| {
            let opens = s.spawn(|| open(&f).map(|r| r.broken()));
            std::thread::sleep(Duration::from_millis(500));
            assert!(!opens.is_finished(), "it did not wait");
            other.execute_batch("ROLLBACK").unwrap();
            assert_eq!(opens.join().unwrap(), Ok(None));
        });
    }

    #[test]
    fn a_newer_ones_or_a_damaged_file_is_said_and_left_as_it_is() {
        let f = Folder::new();
        drop(make(&f));
        Connection::open(f.0.join(FILE)).unwrap().execute_batch("PRAGMA user_version = 2;").unwrap();
        assert!(open(&f).err().unwrap().contains("is from a newer SuperCI than this one"));
        let g = Folder::new();
        std::fs::write(g.0.join(FILE), "not a database, and longer than its first page's head would be: ".repeat(40)).unwrap();
        assert!(open(&g).err().unwrap().contains(DAMAGED));
        // One whose pages were lost in part opens, and says so.
        let h = Folder::new();
        let s = make(&h);
        block_on(s.put_many((0..3_000).map(|i| (format!("job:{i:06}"), "x".repeat(200), None)).collect())).unwrap();
        s.settles().unwrap();
        drop(s);
        let mut bytes = std::fs::read(h.0.join(FILE)).unwrap();
        let half = bytes.len() / 2;
        bytes[half..half + 20_000].fill(0xAA);
        std::fs::write(h.0.join(FILE), bytes).unwrap();
        let damaged = open(&h).unwrap();
        assert!(damaged.broken().is_some_and(|b| b.contains("is damaged: ")));
        // (No copy is made of it that would pass for a whole one.)
        let to = h.0.join("copy.db");
        assert!(damaged.copy_to(&to).unwrap_err().contains("could not be written") && !to.exists());
        assert!(Records::make(&f.0.join("no-folder"), key()).err().unwrap().contains("could not be written"));
    }

    /// Stopped, the one file is all of it; and one that is refused is not written into, whatever waits beside it.
    #[test]
    fn a_stop_leaves_one_whole_file_and_a_refusal_changes_none() {
        let f = Folder::new();
        let (file, wal) = (f.0.join(FILE), f.0.join("plane.db-wal"));
        let s = make(&f);
        block_on(s.put("job:1", "a".into())).unwrap();
        // (While somebody else writes, what was written last stays beside the file, and that is said.)
        let other = Connection::open(&file).unwrap();
        other.execute_batch("BEGIN IMMEDIATE").unwrap();
        assert!(s.settles().unwrap_err().contains("another program is at it"));
        other.execute_batch("ROLLBACK").unwrap();
        drop(other);
        s.settles().unwrap();
        assert_eq!(std::fs::metadata(&wal).map_or(0, |m| m.len()), 0);
        let g = Folder::new();
        std::fs::copy(&file, g.0.join(FILE)).unwrap();
        assert_eq!(block_on(open(&g).unwrap().list("")).unwrap(), kv(&[("job:1", "a")]));
        // (A newer one that ended without a word: what it wrote last is beside the file still.)
        block_on(s.put("job:2", "b".into())).unwrap();
        s.write(|c| c.execute_batch("PRAGMA user_version = 2;")).unwrap();
        drop(s);
        let was = (std::fs::read(&file).unwrap(), std::fs::read(&wal).unwrap());
        assert!(!was.1.is_empty() && open(&f).err().unwrap().contains("is from a newer SuperCI than this one"));
        assert!((std::fs::read(&file).unwrap(), std::fs::read(&wal).unwrap()) == was);
    }

    /// Whatever its file does not do is said, of each thing asked of it, and nothing of a whole is left done in part.
    #[test]
    fn what_its_file_does_not_do_is_said() {
        let f = Folder::new();
        let s = make(&f);
        block_on(s.put("job:1", "a".into())).unwrap();
        s.write(|c| c.execute_batch("CREATE TRIGGER no BEFORE INSERT ON records WHEN NEW.key = 'job:3' BEGIN SELECT RAISE(ABORT, 'not this one'); END;")).unwrap();
        assert!(block_on(s.put_many(vec![("job:2".into(), "b".into(), None), ("job:3".into(), "c".into(), None)])).unwrap_err().contains("not this one"));
        assert_eq!(block_on(s.list("")).unwrap(), kv(&[("job:1", "a")]));
        // (Asked with more than it has room for.)
        assert!(s.read(|c| rows::<(String, Kept)>(c, "SELECT key, value FROM records WHERE key = ?1", ["a", "b"])).is_err());
        s.write(|c| c.execute_batch("DROP TABLE records; DROP TABLE settings;")).unwrap();
        let no = |said: Result<()>| assert!(said.as_ref().is_err_and(|e| e.starts_with("the control plane's database: ")), "{said:?}");
        block_on(async {
            no(s.get("a").await.map(|_| ()));
            no(s.put("a", "b".into()).await);
            no(s.put_if_absent("a", "b".into()).await.map(|_| ()));
            no(s.swap("a", Some("b"), "c".into()).await.map(|_| ()));
            no(s.names().await.map(|_| ()));
            no(s.list("").await.map(|_| ()));
            no(s.list_last("", 1).await.map(|_| ()));
            no(s.expire(1).await.map(|_| ()));
        });
        no(s.settings().map(|_| ()));
        // Another program's database under its name is not made ours.
        let g = Folder::new();
        Connection::open(g.0.join(FILE)).unwrap().execute_batch("CREATE TABLE records (x);").unwrap();
        assert!(open(&g).err().unwrap().contains("already exists"));
        // Gone altogether: it is not made again by asking.
        // (A connection that has it open already goes on with it, as long as the program runs.)
        let s = make(&Folder::new());
        lock(&s.reads).clear();
        no(s.about("a").map(|_| ()));
        assert!(!s.at.exists());
    }

    #[test]
    fn a_copy_is_whole_its_owners_alone_and_never_over_another() {
        let f = Folder::new();
        let s = make(&f);
        block_on(s.put("job:1", "a".into())).unwrap();
        let to = f.0.join("copy.db");
        s.copy_to(&to).unwrap();
        block_on(s.put("job:2", "b".into())).unwrap();
        let g = Folder::new();
        std::fs::copy(&to, g.0.join(FILE)).unwrap();
        assert_eq!(block_on(open(&g).unwrap().list("")).unwrap(), kv(&[("job:1", "a")]));
        assert!(s.copy_to(&to).unwrap_err().contains("could not be written"));
        #[cfg(unix)]
        assert!(s.copy_to(&f.0.join(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"\xff.db"))).unwrap_err().contains("its name is not text"));
        #[cfg(unix)]
        for file in [&to, &f.0.join(FILE), &f.0.join("plane.db-wal")] { assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(file).unwrap().permissions()) & 0o777, 0o600, "{}", file.display()) }
    }

    /// What opens something is nowhere in the file as it is, nor in what SQLite keeps beside it; what does not is.
    #[test]
    fn what_opens_something_is_sealed_in_the_file() {
        let f = Folder::new();
        let s = make(&f);
        put(&s, "GITHUB_APP", Some("a-private-key"));
        block_on(async {
            s.put("run:1", "a-secret-of-a-run".into()).await.unwrap();
            s.put("job:1", r#"{"repo":"acme/shop"}"#.into()).await.unwrap();
            // (A sealed one is swapped as any other.)
            assert!(s.put_if_absent("identity", "signing-key-1".into()).await.unwrap() && !s.put_if_absent("identity", "signing-key-2".into()).await.unwrap());
            assert!(!s.swap("identity", Some("signing-key-2"), "x".into()).await.unwrap() && s.swap("identity", Some("signing-key-1"), "signing-key-3".into()).await.unwrap());
            assert_eq!((s.get("identity").await.unwrap().as_deref(), s.list("run:").await.unwrap()), (Some("signing-key-3"), kv(&[("run:1", "a-secret-of-a-run")])));
        });
        let all: Vec<u8> = ["plane.db", "plane.db-wal"].iter().flat_map(|n| std::fs::read(f.0.join(n)).unwrap()).collect();
        let has = |what: &str| all.windows(what.len()).any(|w| w == what.as_bytes());
        for hidden in ["a-private-key", "a-secret-of-a-run", "signing-key-"] { assert!(!has(hidden), "{hidden}") }
        assert!(has("acme/shop") && has("GITHUB_APP"));
        // A sealed one put in another's place does not pass for it.
        s.write(|c| c.execute_batch("UPDATE records SET value = (SELECT value FROM records WHERE key = 'run:1') WHERE key = 'identity'; INSERT INTO records (key, value) VALUES ('job:2', 5), ('job:3', x'00');")).unwrap();
        assert_eq!(block_on(s.get("identity")).unwrap_err(), "identity cannot be opened with this key");
        assert!(block_on(s.list("job:")).is_err() && block_on(s.swap("identity", Some("signing-key-3"), "x".into())).is_err());
        assert!(s.given(RECORDS, "job:2", Kept::Integer(5)).unwrap_err().contains("neither text nor sealed"));
    }

    /// Another key opens none of it, and that is said before anything is done; with the sealed taken away it goes on.
    #[test]
    fn with_its_key_lost_the_rest_goes_on() {
        let f = Folder::new();
        let s = make(&f);
        put(&s, "GITHUB_APP", Some("a-private-key"));
        block_on(s.put_many(vec![("identity".into(), "k".into(), None), ("job:1".into(), "{}".into(), None), ("person:gh:1".into(), "{}".into(), None)])).unwrap();
        drop(s);
        let other = || Seal::of(&"o".repeat(32)).unwrap();
        assert_eq!(Records::open(&f.0, other()).err().as_deref(), Some(OTHER_KEY));
        assert!(open(&f).is_ok(), "the wrong key changed something");
        // (All of it goes, or nothing: what its file does not let go keeps the rest too.)
        for table in ["records", "settings", "about"] {
            open(&f).unwrap().write(|c| c.execute_batch(&format!("CREATE TRIGGER no BEFORE DELETE ON {table} BEGIN SELECT RAISE(ABORT, 'nothing of {table}'); END;"))).unwrap();
            assert!(Records::without_the_sealed(&f.0, other()).unwrap_err().contains(&format!("nothing of {table}")));
            let s = open(&f).unwrap();
            assert!(said(&s).len() == 1 && block_on(s.get("identity")).unwrap().as_deref() == Some("k"));
            s.write(|c| c.execute_batch("DROP TRIGGER no")).unwrap();
        }
        assert!(Records::without_the_sealed(&f.0.join("none"), other()).unwrap_err().contains("cannot be opened"));
        assert_eq!(Records::without_the_sealed(&f.0, other()).unwrap(), (1, 1));
        let s = Records::open(&f.0, other()).unwrap();
        assert_eq!((said(&s), block_on(s.list("")).unwrap()), (vec![], kv(&[("job:1", "{}"), ("person:gh:1", "{}")])));
        assert_eq!(open(&f).err().as_deref(), Some(OTHER_KEY));
    }

    /// Settings said together are all put, or none; and of each, when it was put is said, and never what it is.
    #[test]
    fn settings_are_put_all_or_none_and_their_names_said() {
        let f = Folder::new();
        let s = make(&f);
        let before = Now.now_ms();
        block_on(Keeps::set(&s, &[("NAME".into(), Some("AcmeCI".into())), ("LABELS".into(), Some("ci".into()))])).unwrap();
        let names = block_on(s.names()).unwrap();
        assert!(names.iter().map(|(n, _)| n.as_str()).eq(["LABELS", "NAME"]) && names.iter().all(|(_, at)| (before..=Now.now_ms()).contains(at)));
        s.write(|c| c.execute_batch("CREATE TRIGGER no BEFORE INSERT ON settings WHEN NEW.name = 'MACHINE' BEGIN SELECT RAISE(ABORT, 'not this one'); END;")).unwrap();
        assert!(block_on(Keeps::set(&s, &[("NAME".into(), None), ("MACHINE".into(), Some("x".into()))])).unwrap_err().contains("not this one"));
        s.write(|c| c.execute_batch("CREATE TRIGGER stays BEFORE DELETE ON settings BEGIN SELECT RAISE(ABORT, 'it stays'); END;")).unwrap();
        assert!(block_on(Keeps::set(&s, &[("LABELS".into(), Some("x".into())), ("NAME".into(), None)])).unwrap_err().contains("it stays"));
        block_on(Keeps::set(&s, &[])).unwrap();
        assert_eq!(said(&s), kv(&[("LABELS", "ci"), ("NAME", "AcmeCI")]));
    }
}
