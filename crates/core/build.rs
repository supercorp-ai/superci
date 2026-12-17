//! Reads and checks every provider file (`providers/*.json`) and writes them as Rust statics (`$OUT_DIR/providers.rs`,
//! taken in by `catalog`), so the program never reads them while it runs and a broken file fails the build. In this
//! repository they are at its root; in the crate published to crates.io in `embedded/`; in a copy of the repository
//! built elsewhere (a coverage tool's isolated copy), under the root `SUPERCI_BUILT` names.

#[path = "src/providers_file.rs"]
#[allow(dead_code)]
mod providers_file;

use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=SUPERCI_BUILT");
    let elsewhere = std::env::var("SUPERCI_BUILT").ok().map(|root| Path::new(&root).join("providers"));
    let dir = [here.join("../../providers"), here.join("embedded")].into_iter().chain(elsewhere)
        .find(|d| d.join("github.json").exists())
        .unwrap_or_else(|| panic!("no provider files: providers/*.json at the repository's root, or embedded/ in a packed crate"));
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir).unwrap().flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.ends_with(".json") && n != "schema.json")
        .map(|n| { println!("cargo:rerun-if-changed={}", dir.join(&n).display()); let text = std::fs::read_to_string(dir.join(&n)).unwrap(); (n, text) })
        .collect();
    files.sort();
    let all = providers_file::check_all(&files).unwrap_or_else(|e| panic!("providers/{e}"));
    // Given the files as they were (Test, on a pull request: main's), each only added to: its history kept.
    println!("cargo:rerun-if-env-changed=SUPERCI_PROVIDERS_BASE");
    if let Ok(base) = std::env::var("SUPERCI_PROVIDERS_BASE") {
        for e in std::fs::read_dir(&base).unwrap().flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            println!("cargo:rerun-if-changed={}", e.path().display());
            let old = std::fs::read_to_string(e.path()).unwrap();
            let Some((_, new)) = files.iter().find(|(n, _)| *n == name) else { panic!("providers/{name} was taken away: a provider stays, its machines given an until") };
            providers_file::appended_only(&old, new).unwrap_or_else(|e| panic!("providers/{e}"));
        }
    }
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("providers.rs"), providers_file::rust(&all)).unwrap();
}
