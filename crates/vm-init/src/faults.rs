//! A step that can fail, failing in a test: each outcome the system or a program gives that is passed on (`?`) goes
//! through `step`, named by where it is (`crates/vm-init/src/main.rs:198:24`). With `SUPERCI_INIT_FAULTS` set (the
//! kernel's command line gives init what it does not know as its environment) each step is said on the console the
//! first time it passes (`superci-init step NAME`), so that a test knows the steps there are; with
//! `SUPERCI_INIT_FAULT=NAME` the step so named fails the first time it passes, as its own error would.
//! In a debug build only: a release build passes all.

/// An error a step fails with, said in its own type.
#[cfg_attr(not(debug_assertions), allow(dead_code))]
pub trait Fault { fn fault(said: String) -> Self; }
impl Fault for String { fn fault(said: String) -> Self { said } }
impl Fault for std::io::Error { fn fault(said: String) -> Self { std::io::Error::other(said) } }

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

/// Whether the step so named fails now (its first time, when it is the one asked), having said it.
#[cfg(debug_assertions)]
fn failing(name: &str) -> bool {
    use std::sync::Mutex;
    static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if seen.iter().any(|s| s == name) { return false }
    seen.push(name.to_string());
    if std::env::var_os("SUPERCI_INIT_FAULTS").is_some() { println!("superci-init step {name}") }
    std::env::var("SUPERCI_INIT_FAULT").is_ok_and(|f| f == name)
}

/// In a debug build, what a measured run wrote so far is on the VM's disk before another program takes this one's
/// place: a test's stand-in for systemd ends at once, the VM starts again, and what only its memory held was lost.
pub fn kept() {
    #[cfg(debug_assertions)]
    // SAFETY: sync(2) takes nothing and always succeeds.
    unsafe { libc::sync() };
}
