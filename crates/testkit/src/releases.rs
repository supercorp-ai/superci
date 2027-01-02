//! A release's page with programs for a control plane that brings itself to newer versions, signed by a key of the test's.
//! A program is "of a version" by what is written at its end (see `version` in `crates/plane-server`).
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::{Arc, Mutex};

use p256::ecdsa::{signature::Signer, Signature, SigningKey};
use superci_core::crypto::{b64, hex};

pub struct Releases { pub url: String, files: Arc<Mutex<HashMap<String, Vec<u8>>>>, key: SigningKey }

impl Releases {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Releases {
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let (url, files) = (format!("http://{}", door.local_addr().unwrap()), Arc::<Mutex<HashMap<String, Vec<u8>>>>::default());
        let has = files.clone();
        std::thread::spawn(move || loop {
            let (has, client) = (has.clone(), door.accept().unwrap().0);
            std::thread::spawn(move || {
                let mut lines = BufReader::new(client.try_clone().unwrap()).lines().map_while(Result::ok);
                let path = lines.next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
                lines.take_while(|l| !l.is_empty()).for_each(drop);
                // (Held while the test holds them: see `held`.)
                let file = has.lock().unwrap().get(&path).cloned();
                let head = format!("HTTP/1.1 {}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", if file.is_some() { "200 OK" } else { "404 Not Found" }, file.as_ref().map_or(0, Vec::len));
                let mut to = client;
                let _ = to.write_all(&[head.into_bytes(), file.unwrap_or_default()].concat());
            });
        });
        Releases { url, files, key: SigningKey::from_slice(&[7; 32]).unwrap() }
    }

    /// What a control plane is started with to take these, and to believe them.
    pub fn envs(&self) -> [(&'static str, String); 2] { [("SUPERCI_RELEASES", self.url.clone()), ("SUPERCI_SIGNED_BY", hex(self.key.verifying_key().to_encoded_point(false).as_bytes()))] }

    /// A version is out: this is its program, for either processor, and its signature.
    pub fn has(&self, version: &str, program: &[u8]) { self.has_signed(version, program, program) }
    /// The same, with the signature of something else.
    pub fn has_signed(&self, version: &str, program: &[u8], signed: &[u8]) {
        for (ending, file) in [(".sig", self.signature(signed)), ("", program.to_vec())] { self.has_instead(version, ending, Some(&file)) }
    }
    /// What its key says of that.
    pub fn signature(&self, of: &[u8]) -> Vec<u8> { let sig: Signature = self.key.sign(of); b64(sig.to_der().as_bytes()).into_bytes() }
    /// A version's program (an empty ending) or its signature (`.sig`) is this, or is not there.
    pub fn has_instead(&self, version: &str, ending: &str, file: Option<&[u8]>) {
        for cpu in ["x64", "arm64"] {
            let (mut files, at) = (self.files.lock().unwrap(), format!("/v{version}/superci-control-plane-linux-{cpu}{ending}"));
            files.remove(&at);
            files.extend(file.map(|f| (at, f.to_vec())));
        }
    }
    /// Nobody gets an answer while this is kept.
    pub fn held(&self) -> impl Drop + '_ { self.files.lock().unwrap() }

    /// That program, as another version of it.
    pub fn of_version(program: &Path, version: &str) -> Vec<u8> { [&std::fs::read(program).unwrap()[..], format!("\nsuperci-is:{version}").as_bytes()].concat() }
    /// One that says it is that version, and then does this (in sh).
    pub fn that_does(version: &str, does: &str) -> Vec<u8> { format!("#!/bin/sh\n[ \"$1\" = version ] && {{ echo superci-control-plane {version}; exit 0; }}\n{does}\n").into_bytes() }
}
