//! A step of the program that can fail, failing in a test: each outcome the system or another program gives that is
//! passed on (`?`) goes through `step`, named by where it is (`crates/host/src/image.rs:97:52`). With
//! `SUPERCI_HOST_FAULTS=FILE` each step's name is added to FILE the first time it passes, so that a test knows the steps
//! there are; with `SUPERCI_HOST_FAULT=NAME` the step so named fails the first time it passes, as its own error would
//! (`failed NAME` added to FILE then).
//! In a debug build only: a release build passes all.

/// An error a step fails with, said in its own type.
#[cfg_attr(not(debug_assertions), allow(dead_code))]
pub trait Fault { fn fault(said: String) -> Self; }
impl Fault for String { fn fault(said: String) -> Self { said } }
impl Fault for std::io::Error { fn fault(said: String) -> Self { std::io::Error::other(said) } }
impl Fault for crate::Fail { fn fault(said: String) -> Self { crate::Fail::Failed(said) } }
impl Fault for superci_core::listener::Stop { fn fault(said: String) -> Self { superci_core::listener::Stop::new(said) } }
impl Fault for ureq::Error { fn fault(said: String) -> Self { ureq::Error::Io(std::io::Error::other(said)) } }

pub trait Step { fn step(self) -> Self; }

impl<T, E: Fault> Step for Result<T, E> {
    /// What passed, passed on; or, in a test, this step asked to fail, failing.
    #[track_caller]
    fn step(self) -> Self {
        #[cfg(debug_assertions)]
        if self.is_ok() {
            let at = std::panic::Location::caller();
            let name = format!("{}:{}:{}", at.file(), at.line(), at.column());
            if failing(&name) { return Err(E::fault(format!("{name} failed, as the test asked"))) }
        }
        self
    }
}

/// Whether the step so named fails now (its first time, when it is the one asked), having listed it.
#[cfg(debug_assertions)]
fn failing(name: &str) -> bool {
    use std::sync::Mutex;
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if seen.iter().any(|s| s == name) { return false }
    seen.push(name.to_string());
    let fails = std::env::var("SUPERCI_HOST_FAULT").is_ok_and(|f| f == name);
    if let Some(file) = std::env::var_os("SUPERCI_HOST_FAULTS") {
        use std::io::Write;
        let line = if fails { format!("failed {name}\n") } else { format!("{name}\n") };
        let _ = std::fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut f| f.write_all(line.as_bytes()));
    }
    fails
}
