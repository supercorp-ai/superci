//! Files that are their owner's alone, and never written over another.
use std::io::Write;
use std::path::Path;

use crate::Result;

/// A new file, readable by nobody else from its first byte, where there is none yet.
pub fn new(at: &Path) -> Result<std::fs::File> {
    let mut how = std::fs::OpenOptions::new();
    how.create_new(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
    how.open(at).map_err(|e| format!("{} could not be written: {e}", at.display()))
}

/// The same with this in it, on the disk once this returns.
pub fn write_new(at: &Path, what: &[u8]) -> Result<()> {
    fills(new(at)?, at, what)
}

/// (One that takes only a part of it, its disk full, is not left behind.)
fn fills(mut f: std::fs::File, at: &Path, what: &[u8]) -> Result<()> {
    f.write_all(what).and_then(|()| f.sync_all()).map_err(|e| { let _ = std::fs::remove_file(at); format!("{} could not be written: {e}", at.display()) })
}

#[cfg(test)]
pub mod tests {
    use std::path::PathBuf;

    /// A folder of a test's own, gone with it.
    pub struct Folder(pub PathBuf);
    impl Folder { pub fn new() -> Folder { let at = std::env::temp_dir().join(format!("superci-plane-{}", superci_core::crypto::random_id(12))); std::fs::create_dir_all(&at).unwrap(); Folder(at) } }
    impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    #[test]
    fn a_new_file_is_its_owners_alone_and_never_over_another() {
        let f = Folder::new();
        let at = f.0.join("a");
        super::write_new(&at, b"one").unwrap();
        assert!(super::write_new(&at, b"two").unwrap_err().contains("could not be written"));
        assert_eq!(std::fs::read(&at).unwrap(), b"one");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&at).unwrap().permissions()) & 0o777, 0o600);
        // One that takes nothing is taken away.
        assert!(super::fills(std::fs::File::open(&at).unwrap(), &at, b"two").unwrap_err().contains("could not be written") && !at.exists());
    }
}
