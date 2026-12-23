//! Reads and checks every provider (`providers/<id>/provider.json` and its logo, `providers/currencies.json` and
//! `providers/benchmarks.json`) and
//! writes them as Rust statics (`$OUT_DIR/providers.rs`, taken in by `catalog`), so the program never reads them while
//! it runs and a broken file fails the build. In this repository they are at its root; in the crate published to
//! crates.io in `embedded/`; in a copy of the repository built elsewhere (a coverage tool's isolated copy), under the
//! root `SUPERCI_BUILT` names.

use superci_providers as providers_file;

use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=SUPERCI_BUILT");
    let elsewhere = std::env::var("SUPERCI_BUILT").ok().map(|root| Path::new(&root).join("providers"));
    let dir = [here.join("../../providers"), here.join("embedded")].into_iter().chain(elsewhere)
        .find(|d| d.join("github/provider.json").exists())
        .unwrap_or_else(|| panic!("no providers: providers/<id>/provider.json at the repository's root, or embedded/ in a packed crate"));
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rustc-env=SUPERCI_PROVIDERS_DIR={}", dir.display());
    let (folders, currencies) = providers_file::folders(&dir);
    for f in &folders { println!("cargo:rerun-if-changed={}", dir.join(&f.name).display()); println!("cargo:rerun-if-changed={}", dir.join(&f.name).join("provider.json").display()) }
    println!("cargo:rerun-if-changed={}", dir.join("currencies.json").display());
    let (mut all, currencies) = providers_file::check_all(&folders, &currencies).unwrap_or_else(|e| panic!("providers/{e}"));
    // (Checked all the same; built in only for what shows them.)
    if std::env::var_os("CARGO_FEATURE_LOGOS").is_none() { for (_, logo) in &mut all { *logo = None } }
    println!("cargo:rerun-if-changed={}", dir.join("benchmarks.json").display());
    let ids: Vec<&str> = all.iter().map(|(f, _)| f.id.as_str()).collect();
    let speeds = providers_file::benchmarks_rust(&std::fs::read_to_string(dir.join("benchmarks.json")).unwrap_or_default(), &ids).unwrap_or_else(|e| panic!("providers/{e}"));
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("providers.rs"), providers_file::rust(&all, &currencies) + &speeds).unwrap();
}
