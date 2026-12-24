//! A job handed from one container to another, over their control plane, which can read none of it: with it go the
//! job's keys. The one that is to have it makes a key pair for this alone and says its public half; the other seals the
//! job to that, and it is left in pieces until it is taken.
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{aead, agreement, hkdf, rand};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::{Duration, Instant};
use superci_core::listener::Taken;

use crate::net::again;
use crate::report::post;

/// What is handed over: the job, and what its log says so far.
#[derive(Serialize, Deserialize)]
pub struct Handed { pub taken: Taken, pub said: String }

/// How much of it one piece holds (a control plane's store takes a few hundred KB at once), and the most in all.
const PIECE: usize = 240_000;
const MOST: usize = 64 << 20;
/// How long one waits for the other.
const WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 120 });
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 300 });

/// Where a job can be left for this container.
pub struct Door { own: agreement::EphemeralPrivateKey, public: Vec<u8> }

const NO: &str = "the job could not be handed over: its seal is not right";

/// The key of one hand-over, known to its two ends alone.
fn key(own: agreement::EphemeralPrivateKey, other: &[u8], from: &[u8], to: &[u8]) -> Result<aead::LessSafeKey, String> {
    agreement::agree_ephemeral(own, &agreement::UnparsedPublicKey::new(&agreement::X25519, other), |secret| {
        let about = [&b"superci: a job handed over"[..], from, to];
        let key = hkdf::Salt::new(hkdf::HKDF_SHA256, &[]).extract(secret);
        let okm = key.expand(&about, &aead::AES_256_GCM).expect("a key of its length");
        aead::LessSafeKey::new(aead::UnboundKey::from(okm))
    }).map_err(|_| NO.to_string())
}
/// (Each key seals once.)
fn nonce() -> aead::Nonce { aead::Nonce::assume_unique_for_key([0; 12]) }

fn pair() -> Result<Door, String> {
    let own = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &rand::SystemRandom::new()).map_err(|_| "no randomness".to_string())?;
    let public = own.compute_public_key().map_err(|_| "no key".to_string())?.as_ref().to_vec();
    Ok(Door { own, public })
}

/// Seals `what` to a door: this end's public half, and what is sealed.
fn seal(to: &[u8], what: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let me = pair()?;
    let mut data = miniz_oxide::deflate::compress_to_vec(what, 6);
    key(me.own, to, &me.public, to)?.seal_in_place_append_tag(nonce(), aead::Aad::empty(), &mut data).map_err(|_| NO.to_string())?;
    Ok((me.public, data))
}

impl Door {
    fn open(self, from: &[u8], mut data: Vec<u8>) -> Result<Vec<u8>, String> {
        let plain = key(self.own, from, from, &self.public)?.open_in_place(nonce(), aead::Aad::empty(), &mut data).map_err(|_| NO.to_string())?;
        miniz_oxide::inflate::decompress_to_vec_with_limit(plain, MOST).map_err(|_| NO.to_string())
    }
}

/// Hands the job to the container that was started for it: once this returns, that one has it. `cancelled`: the job is.
pub fn give(link: &str, job: &Handed, cancelled: &dyn Fn() -> bool) -> Result<(), String> {
    let until = Instant::now() + WAIT;
    let next = || again(3, || post(link, "image-next", &json!({}), Duration::from_secs(20)));
    let to = loop {
        if let Some(k) = next()?["key"].as_str().filter(|k| !k.is_empty()) { break STANDARD.decode(k).map_err(|_| NO.to_string())? }
        if cancelled() { return Err("it was cancelled".into()) }
        if Instant::now() > until { return Err("the container that was started for it did not come up".into()) }
        std::thread::sleep(LOOK);
    };
    let (from, data) = seal(&to, &serde_json::to_vec(job).expect("plain JSON"))?;
    let (from, data) = (STANDARD.encode(from), STANDARD.encode(data));
    let pieces: Vec<&[u8]> = data.as_bytes().chunks(PIECE).collect();
    for (n, p) in pieces.iter().enumerate() {
        again(4, || post(link, "image-give", &json!({ "n": n, "of": pieces.len(), "from": from, "data": std::str::from_utf8(p).expect("base64") }), Duration::from_secs(20)))?;
    }
    while next()?["taken"] != true {
        if Instant::now() > until + WAIT { return Err("the container that was started for it did not take it".into()) }
        std::thread::sleep(LOOK);
    }
    Ok(())
}

/// Waits for the job that this container was started for. `has`: called as soon as it is here, before the other is told.
pub fn take(link: &str, has: &mut dyn FnMut(&Handed)) -> Result<Handed, String> {
    let (door, until) = (pair()?, Instant::now() + WAIT);
    again(4, || post(link, "image-door", &json!({ "key": STANDARD.encode(&door.public) }), Duration::from_secs(20)))?;
    let (mut data, mut from, mut n, mut of) = (String::new(), String::new(), 0, 1);
    while n < of {
        let v = again(4, || post(link, "image-take", &json!({ "n": n }), Duration::from_secs(20)))?;
        let piece = &v["piece"];
        let Some(text) = piece["data"].as_str() else {
            if Instant::now() > until { return Err("the job this container was started for did not come".into()) }
            std::thread::sleep(LOOK);
            continue
        };
        data.push_str(text);
        from = piece["from"].as_str().unwrap_or_default().into();
        (n, of) = (n + 1, piece["of"].as_u64().unwrap_or(1).min(64));
    }
    let bad = |_| NO.to_string();
    let job: Handed = serde_json::from_slice(&door.open(&STANDARD.decode(from).map_err(bad)?, STANDARD.decode(data).map_err(bad)?)?).map_err(|e| format!("the job that was handed over is not understood: {e}"))?;
    has(&job);
    // (Its start may not be written down yet: said again. Unheard, this one goes on all the same.)
    for _ in 0..20 {
        if post(link, "image-taken", &json!({ "of": of }), Duration::from_secs(20)).is_ok_and(|v| v["ok"] == true) { break }
        std::thread::sleep(2 * LOOK);
    }
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_one_it_is_sealed_to_reads_it() {
        let what = "the job's keys ".repeat(50_000);
        let (door, other) = (pair().unwrap(), pair().unwrap());
        let (from, data) = seal(&door.public, what.as_bytes()).unwrap();
        assert!(data.len() < what.len() / 20 && !data.windows(8).any(|w| w == b"the job'"));
        assert_eq!(other.open(&from, data.clone()), Err(NO.to_string()));
        let mut changed = data.clone();
        changed[9] ^= 1;
        assert_eq!(pair().unwrap().open(&from, changed), Err(NO.to_string()));
        assert_eq!(door.open(&from, data).unwrap(), what.as_bytes());
    }

    /// A control plane that answers one thing after another as `says` has it (a status, and what), as long as it is asked.
    fn plane(says: impl Fn(&str, serde_json::Value) -> (u16, serde_json::Value) + Send + 'static) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}/cache/word", l.local_addr().unwrap());
        std::thread::spawn(move || for c in l.incoming() {
            let mut c = c.unwrap();
            let (mut all, mut b) = (vec![], [0; 65_536]);
            let (what, body) = loop {
                let n = c.read(&mut b).unwrap();
                all.extend_from_slice(&b[..n]);
                let Some(at) = all.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                let head = String::from_utf8_lossy(&all[..at]).to_ascii_lowercase();
                let long: usize = head.split("content-length: ").nth(1).unwrap().lines().next().unwrap().parse().unwrap();
                if all.len() >= at + 4 + long { break (head.lines().next().unwrap().split(' ').nth(1).unwrap().rsplit('/').next().unwrap().to_string(), serde_json::from_slice(&all[at + 4..]).unwrap()) }
            };
            let (status, said) = says(&what, body);
            let said = said.to_string();
            write!(c, "HTTP/1.1 {status} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}", said.len()).unwrap();
        });
        at
    }
    fn job(said: &str) -> Handed { Handed { taken: Taken::GitLab(Box::new(superci_core::gitlab_job::Held { url: "https://gitlab.example".into(), at: 1, job: json!({ "id": 5, "token": "t" }), cache: None })), said: said.into() } }

    #[test]
    fn a_job_goes_from_one_to_the_other_in_pieces_once_both_are_there() {
        // (Words that do not press together, so that it takes more than one piece.)
        let long: String = (0..60_000u32).map(|n| superci_core::crypto::sha256_hex(&n.to_be_bytes())[..8].to_string()).collect();
        #[derive(Default)]
        struct There { key: Option<String>, pieces: Vec<serde_json::Value>, told: usize, looked: usize }
        let there = std::sync::Mutex::new(There::default());
        let at = plane(move |what, body| {
            let mut t = there.lock().unwrap();
            (200, match what {
                "image-door" => { t.key = body["key"].as_str().map(String::from); json!({ "ok": true }) }
                "image-next" => { t.looked += 1; json!({ "key": t.key, "taken": t.told > 2 }) }
                "image-give" => { assert_eq!((body["n"].as_u64().unwrap() as usize, body["data"].as_str().unwrap().len() <= PIECE), (t.pieces.len(), true)); t.pieces.push(body); json!({}) }
                "image-take" => json!({ "piece": t.pieces.get(body["n"].as_u64().unwrap() as usize) }),
                // (Its start is not written down yet, the first two times.)
                "image-taken" => { assert!(t.pieces.len() > 1 && body["of"] == t.pieces.len()); t.told += 1; json!({ "ok": t.told > 2 }) }
                _ => unreachable!("{what}"),
            })
        });
        let (a, l) = (at.clone(), long.clone());
        let gives = std::thread::spawn(move || give(&a, &job(&l), &|| false));
        std::thread::sleep(8 * LOOK);
        let mut heard = 0;
        let got = take(&at, &mut |j| heard += j.said.len()).unwrap();
        assert_eq!((got.said == long, heard, got.taken == job("").taken, gives.join().unwrap()), (true, long.len(), true, Ok(())));
    }

    #[test]
    fn one_that_waits_for_nobody_says_so_and_never_waits_on() {
        let gives = |said: serde_json::Value, cancelled: bool| give(&plane(move |_, _| (200, said.clone())), &job(""), &|| cancelled).unwrap_err();
        assert_eq!(gives(json!({}), true), "it was cancelled");
        assert_eq!(gives(json!({ "key": "" }), false), "the container that was started for it did not come up");
        assert_eq!(gives(json!({ "key": STANDARD.encode(pair().unwrap().public) }), false), "the container that was started for it did not take it");
        // (No key, or none that anything can be sealed to.)
        for key in ["?".into(), STANDARD.encode("short"), STANDARD.encode([0; 32])] { assert_eq!(gives(json!({ "key": key }), false), NO, "{key}") }
        assert_eq!(take(&plane(|_, _| (200, json!({ "piece": null }))), &mut |_| panic!("nothing came")).err().unwrap(), "the job this container was started for did not come");
    }

    #[test]
    fn what_is_not_the_job_is_refused_and_one_nobody_hears_of_goes_on() {
        // What is left at this container's door, by `what`: of the key it says, what is put there.
        let takes = |what: fn(&[u8]) -> (String, String), told: serde_json::Value| {
            let key = std::sync::Mutex::new(vec![]);
            let tells = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let t = tells.clone();
            let at = plane(move |asked, body| (200, match asked {
                "image-door" => { *key.lock().unwrap() = STANDARD.decode(body["key"].as_str().unwrap()).unwrap(); json!({}) }
                "image-take" => { let (from, data) = what(&key.lock().unwrap()); json!({ "piece": { "from": from, "data": data, "of": 1 } }) }
                _ => { t.fetch_add(1, std::sync::atomic::Ordering::Relaxed); told.clone() }
            }));
            (take(&at, &mut |_| {}).map(|j| j.said), tells.load(std::sync::atomic::Ordering::Relaxed))
        };
        fn put(to: &[u8], what: &[u8]) -> (String, String) { let (from, data) = seal(to, what).unwrap(); (STANDARD.encode(from), STANDARD.encode(data)) }
        for what in [(|_| ("?".into(), String::new())) as fn(&[u8]) -> (String, String), |to| (put(to, b"{}").0, "?".into()), |to| (put(to, b"{}").0, STANDARD.encode("nothing")), |to| (String::new(), put(to, b"{}").1), |_| put(&pair().unwrap().public, b"{}")] {
            assert_eq!(takes(what, json!({})), (Err(NO.to_string()), 0));
        }
        let (odd, told) = takes(|to| put(to, b"{}"), json!({}));
        assert!(odd.unwrap_err().starts_with("the job that was handed over is not understood: ") && told == 0);
        // It has the job: said until it is heard, and gone on with though it never is.
        let whole: fn(&[u8]) -> (String, String) = |to| put(to, &serde_json::to_vec(&job("so far")).unwrap());
        assert_eq!((takes(whole, json!({ "ok": true })), takes(whole, json!({ "ok": false }))), ((Ok("so far".into()), 1), (Ok("so far".into()), 20)));
    }
}
