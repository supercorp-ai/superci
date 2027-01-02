//! What is kept sealed, and the key it is sealed with. Every setting is (GitHub's App, tokens, providers' keys, each
//! computer's own key), and every record that is not known to hold nothing of the kind (`is_open`). The key is in a file of
//! its own, so that the database alone, and a copy of it, opens nothing to whoever comes by it.
//!
//! Sealed with XChaCha20-Poly1305, each value with a nonce of its own, for the place it is in: one put into another's
//! place does not open there.
use std::path::{Path, PathBuf};

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use superci_core::crypto::{hex, random_bytes, sha256};

use crate::Result;

/// The key's file, unless another is said.
pub const FILE: &str = "key";
/// The fewest characters of a key: nobody can guess one of them.
const LEAST: usize = 32;
/// How a sealed value begins: sealed as this says. (Another way would have another number.)
const BEGINS: u8 = 1;
const NONCE: usize = 24;

#[derive(Clone)]
pub struct Seal(XChaCha20Poly1305);

/// Where a value is: its table, and its name there.
fn place(table: &str, name: &str) -> Vec<u8> { format!("{table}\0{name}").into_bytes() }

impl Seal {
    /// The key of a text: any of 32 characters or more, as whoever runs the server made it.
    pub fn of(text: &str) -> Option<Seal> {
        let text = Some(text.trim()).filter(|t| t.len() >= LEAST)?;
        XChaCha20Poly1305::new_from_slice(&sha256(format!("superci control plane\0{text}").as_bytes())).ok().map(Seal)
    }

    /// The key in this file. None: there is no such file.
    pub fn read(at: &Path) -> Result<Option<Seal>> {
        match std::fs::read_to_string(at) {
            Ok(text) => Seal::of(&text).map(Some).ok_or_else(|| format!("The key in {} is too short: {LEAST} characters at least (openssl rand -hex 32 makes one).", at.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{} cannot be read: {e}", at.display())),
        }
    }

    /// A new key, written to this file, where there is none yet.
    pub fn make(at: &Path) -> Result<Seal> {
        let text = hex(&random_bytes(32));
        crate::files::write_new(at, format!("{text}\n").as_bytes())?;
        Ok(Seal::of(&text).expect("64 characters are enough"))
    }

    pub fn seals(&self, table: &str, name: &str, value: &str) -> Vec<u8> {
        let nonce = random_bytes(NONCE);
        let sealed = self.0.encrypt(&nonce_of(&nonce), Payload { msg: value.as_bytes(), aad: &place(table, name) }).expect("a value is shorter than the 256 GB this seals");
        [&[BEGINS][..], &nonce, &sealed].concat()
    }

    pub fn opens(&self, table: &str, name: &str, sealed: &[u8]) -> Result<String> {
        let opened = sealed.split_first().filter(|(begins, _)| **begins == BEGINS).and_then(|(_, rest)| rest.split_at_checked(NONCE))
            .and_then(|(nonce, rest)| self.0.decrypt(&nonce_of(nonce), Payload { msg: rest, aad: &place(table, name) }).ok());
        opened.and_then(|o| String::from_utf8(o).ok()).ok_or_else(|| format!("{} cannot be opened with this key", shown(name)))
    }
}

/// (Of `NONCE` bytes, as both who call it have them.)
fn nonce_of(bytes: &[u8]) -> XNonce { let mut nonce = XNonce::default(); nonce.copy_from_slice(bytes); nonce }

/// A record's kind, for what is said of it: what follows is somebody's (a repository's name, a token).
fn shown(name: &str) -> &str { name.split(':').next().unwrap_or_default() }

/// The kinds of records that are kept as they are, to be read without the key: none of them opens anything, and they are
/// what is worth most should the key be lost. Jobs and what they came to, where jobs go (the CI's settings), its people and
/// what there is of their keys (only a hash of each), its computers (the same), and whether the CI moved away.
/// Whatever is not here is sealed, a kind that comes one day too.
const OPEN: [&str; 24] = ["job:", "live:", "recent:", "repo:", "day:", "qday:", "runjob:", "counted-run:", "history:", "historyjob:", "estimate:", "estimatepair:", "estimateshape:", "estimatemiss:",
    "person:", "pkey:", "pseen:", "phere:", "dkey:", "host:", "hkey:", "change:", "vendor-", "counted-"];
const OPEN_WHOLE: [&str; 11] = ["settings", "access", "moved_to", "standby", "bills", "indexed", "newest", "runs-indexed", "runs-counted", "minutes-counted", "plane_url"];

/// Whether a record is kept as it is. (A run from a computer has its jobs' own token in each job: those are sealed.)
pub fn is_open(key: &str, value: &str) -> bool { (OPEN_WHOLE.contains(&key) || OPEN.iter().any(|k| key.starts_with(k))) && !(key.starts_with("job:") && value.contains("\"local\":")) }

/// Where the key is: in the file that is said, else beside the database.
pub fn at(dir: &Path, said: Option<&Path>) -> PathBuf { said.map_or_else(|| dir.join(FILE), Path::to_path_buf) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_opens_in_its_own_place_with_its_own_key_only() {
        let key = Seal::of(&"k".repeat(32)).unwrap();
        let sealed = key.seals("settings", "NAME", "AcmeCI ✓");
        assert_eq!(key.opens("settings", "NAME", &sealed).unwrap(), "AcmeCI ✓");
        assert!(key.seals("settings", "NAME", "AcmeCI ✓") != sealed, "the same twice says that it is the same");
        // (By a number of its own each time, written before it: with one and the same for all, two values tell of each other.)
        let same = key.seals("settings", "NAME", "AcmeCI ✓");
        assert!(same[1..1 + NONCE] != sealed[1..1 + NONCE] && same[1 + NONCE..] != sealed[1 + NONCE..]);
        let mut numbered = sealed.clone();
        numbered[1] ^= 1;
        assert!(key.opens("settings", "NAME", &numbered).is_err());
        let mut changed = sealed.clone();
        *changed.last_mut().unwrap() ^= 1;
        let other = Seal::of(&"o".repeat(32)).unwrap();
        for (not, why) in [(key.opens("settings", "LABELS", &sealed), "another's place"), (key.opens("records", "NAME", &sealed), "another table"), (other.opens("settings", "NAME", &sealed), "another key"), (key.opens("settings", "NAME", &changed), "changed"),
            (key.opens("settings", "NAME", &sealed[..20]), "cut short"), (key.opens("settings", "NAME", &[]), "nothing"), (key.opens("settings", "NAME", &[&[9], &sealed[1..]].concat()), "another way")] { assert!(not.is_err(), "{why}") }
        // (What is not text is none of ours.)
        let odd = key.0.encrypt(&nonce_of(&[7; NONCE]), Payload { msg: b"\xff", aad: &place("settings", "NAME") }).unwrap();
        assert!(key.opens("settings", "NAME", &[&[BEGINS][..], &[7; NONCE], &odd].concat()).is_err());
        // What is said of one names its kind alone.
        assert_eq!(key.opens("records", "rjob:a-token-of-somebodys", &[]).unwrap_err(), "rjob cannot be opened with this key");
    }

    #[test]
    fn the_key_is_any_text_that_is_long_enough_and_made_once() {
        assert!(Seal::of(&"k".repeat(31)).is_none() && Seal::of(&format!("  {}\n", "k".repeat(31))).is_none());
        let sealed = Seal::of(&"k".repeat(32)).unwrap().seals("a", "b", "c");
        assert_eq!(Seal::of(&format!("{}\n", "k".repeat(32))).unwrap().opens("a", "b", &sealed).unwrap(), "c");
        let f = crate::files::tests::Folder::new();
        let file = at(&f.0, None);
        assert!(file.ends_with("key") && at(&f.0, Some(Path::new("/run/secrets/key"))) == Path::new("/run/secrets/key") && Seal::read(&file).unwrap().is_none());
        let sealed = Seal::make(&file).unwrap().seals("a", "b", "c");
        assert_eq!(Seal::read(&file).unwrap().unwrap().opens("a", "b", &sealed).unwrap(), "c");
        assert!(Seal::make(&file).is_err(), "a key in use was written over");
        std::fs::write(&file, "short").unwrap();
        assert!(Seal::read(&file).err().unwrap().contains("is too short"));
        assert!(Seal::read(&f.0).err().unwrap().contains("cannot be read"));
    }

    #[test]
    fn whatever_is_not_known_to_open_nothing_is_sealed() {
        for (key, value) in [("job:12", r#"{"job_id":12}"#), ("day:020000", "{}"), ("person:gh:1", "{}"), ("settings", "{}"), ("host:abc", "{}"), ("moved_to", "x")] { assert!(is_open(key, value), "{key}") }
        for (key, value) in [("job:12", r#"{"job_id":12,"local":"a-token"}"#), ("identity", "{}"), ("run:12", "{}"), ("rjob:a", "{}"), ("hwork:a:b", "{}"), ("carrier:1", "{}"), ("pjoin:AB", "{}"), ("hjoin:AB", "{}"), ("settings2", "{}"), ("something:new", "{}"), ("pcode:x", "1")] { assert!(!is_open(key, value), "{key}") }
    }
}
