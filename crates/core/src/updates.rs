//! Newer versions: which of two is, whether a release's file is SuperCI's own, and a control plane that brings itself to
//! one when an Admin says so (on a server of somebody's own, where no cloud's sign-in does it from outside).
use std::cmp::Ordering;

use serde_json::{json, Value};

use crate::io::{Response, Result};
use crate::people::error;
use crate::plane::Config;

/// Where the releases' files are, each under `/v<version>/<file>`, with its signature beside it (`.sig`).
pub const RELEASES: &str = "https://github.com/supercorp-ai/superci/releases/download";
/// The public half of the key SuperCI signs those of its programs with that take newer ones themselves (P-256, SEC1), as the
/// release workflow does (`openssl dgst -sha256 -sign`, in base64).
pub const SIGNED_BY: &str = "04905a809256d497a477fa82a4bf3e3364a5dacded3e7e04518d6948d9858ebe9d51ef5eb06b058b4a0b0e830ca434c8861129de73c2458e0ce3ca371bf1f15ad1";

/// Whether `body` is signed with that key (`by`: its public half): `sig`, a DER signature in base64.
pub fn signed(by: &str, body: &[u8], sig: &[u8]) -> bool {
    use base64::Engine;
    use p256::ecdsa::signature::Verifier;
    let key: Vec<u8> = (0..by.len() / 2).filter_map(|i| u8::from_str_radix(by.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let (Ok(key), Ok(sig)) = (p256::ecdsa::VerifyingKey::from_sec1_bytes(&key), base64::engine::general_purpose::STANDARD.decode(String::from_utf8_lossy(sig).trim())) else { return false };
    // (OpenSSL's signatures as they are, or their low-S twin: the same signature.)
    p256::ecdsa::Signature::from_der(&sig).is_ok_and(|sig| key.verify(body, &sig.normalize_s().unwrap_or(sig)).is_ok())
}

/// Whether that is a version, and nothing else that could be part of an address or a file's name.
pub fn is_version(v: &str) -> bool { !v.is_empty() && v.len() <= 40 && v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || ".+-".contains(c)) && !v.contains("..") }

/// Which of two versions comes first: by their numbers, a release after its candidates (`0.22.0-rc.1` before `0.22.0`),
/// `-rc.1` before `-rc.2`.
pub fn compare(a: &str, b: &str) -> Ordering {
    let numbers = |v: &str| v.split('.').map(|n| n.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let key = |v: &str| { let (release, candidate) = v.split_once('-').unwrap_or((v, "")); (numbers(release), candidate.is_empty(), numbers(candidate)) };
    key(a).cmp(&key(b))
}

/// A control plane whose program takes newer versions itself.
pub trait Updates: Send + Sync {
    /// How it stands: `{ can, why, to, step, failed: { version, why, at_ms } }`. `can`: whether it takes one (else `why`
    /// not); `to` and `step` (`taking`, `starting`) while it does; `failed`: what became of the last one, where it did not
    /// work. What is added to this later is added beside these.
    fn stands(&self) -> Value;
    /// Begins to, and says so at once: the rest goes on by itself.
    fn begins(&self, version: &str) -> Result<()>;
}

/// `GET /update`: how it stands. One that is updated from outside says that it is not done here.
pub fn stands(c: &Config) -> Value { c.updates.as_ref().map_or_else(|| json!({ "can": false }), |u| u.stands()) }

/// `POST /update`: `{ version }`. Only ever to a newer one.
pub fn begins(c: &Config, raw: &[u8]) -> Response {
    let v: Value = serde_json::from_slice(raw).unwrap_or_default();
    let to = v["version"].as_str().unwrap_or_default();
    let Some(u) = &c.updates else { return error(409, "This control plane is updated in its cloud, by superci planes update") };
    if !is_version(to) { return error(400, "Say which version, as 1.2.3") }
    if compare(&c.version, to) != Ordering::Less { return error(409, &format!("It runs {} already, and goes to newer versions only", c.version)) }
    match u.begins(to) { Ok(()) => Response::json(&json!({ "ok": true, "to": to })), Err(why) => error(409, why.trim_end_matches('.')) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_told_from_other_text_and_from_each_other() {
        for v in ["0.37.0", "1.2.3-rc.1", "10.0.0+b"] { assert!(is_version(v), "{v}") }
        for v in ["", "v1.0.0", "latest", "1/../2", "1..2", "1.0 0", "1.0\n", &"1".repeat(41)] { assert!(!is_version(v), "{v}") }
        for (a, b) in [("0.9.9", "0.10.0"), ("0.22.0-rc.1", "0.22.0"), ("0.22.0-rc.1", "0.22.0-rc.2"), ("0.21.9", "0.22.0-rc.1"), ("0.36.0", "1.0.0")] { assert_eq!((compare(a, b), compare(b, a), compare(a, a)), (Ordering::Less, Ordering::Greater, Ordering::Equal), "{a} {b}") }
    }

    /// One that is updated from outside says so; one that does it itself is told only of newer versions, and its own no is
    /// passed on.
    #[test]
    fn only_one_that_updates_itself_is_told_to_and_only_to_a_newer() {
        struct Its;
        impl Updates for Its {
            fn stands(&self) -> Value { json!({ "can": true }) }
            fn begins(&self, version: &str) -> Result<()> { if version == "9.9.9" { Err("It is going to 9.9.8 already.".into()) } else { Ok(()) } }
        }
        let mut c = Config::new("p1".into());
        let told = |c: &Config, v: &str| { let r = begins(c, json!({ "version": v }).to_string().as_bytes()); (r.status, serde_json::from_slice::<Value>(&r.body).unwrap()) };
        assert_eq!((stands(&c)["can"].clone(), told(&c, "9.0.0").0), (json!(false), 409));
        c.version = "1.0.0".into();
        c.updates = Some(std::sync::Arc::new(Its));
        assert_eq!((stands(&c)["can"].clone(), told(&c, "9.0.0")), (json!(true), (200, json!({ "ok": true, "to": "9.0.0" }))));
        assert_eq!((told(&c, "newest").0, told(&c, "1.0.0").0, told(&c, "1.0.0-rc.1").0, begins(&c, b"no json").status), (400, 409, 409, 400));
        let (status, said) = told(&c, "9.9.9");
        assert!(status == 409 && said["error"].as_str().unwrap().contains("It is going to 9.9.8 already"), "{said}");
    }

    #[test]
    fn a_file_is_ours_by_its_signature_alone() {
        use p256::ecdsa::{signature::Signer, Signature, SigningKey};
        let (ours, another) = (SigningKey::from_slice(&[7; 32]).unwrap(), SigningKey::from_slice(&[8; 32]).unwrap());
        let by = |k: &SigningKey| crate::crypto::hex(k.verifying_key().to_encoded_point(false).as_bytes());
        let sign = |k: &SigningKey, body: &[u8]| { let s: Signature = k.sign(body); crate::crypto::b64(s.to_der().as_bytes()) };
        let sig = sign(&ours, b"a program");
        assert!(signed(&by(&ours), b"a program", format!("{sig}\n").as_bytes()));
        for (key, body, sig) in [(by(&another), &b"a program"[..], sig.clone()), (by(&ours), b"another program", sig.clone()), (by(&ours), b"a program", sign(&another, b"a program")), (by(&ours), b"a program", "no base64!".into()), (by(&ours), b"a program", String::new()), ("04".into(), b"a program", sig.clone()), ("zz".into(), b"a program", sig.clone()), (SIGNED_BY.into(), b"a program", sig)] {
            assert!(!signed(&key, body, sig.as_bytes()));
        }
    }
}
