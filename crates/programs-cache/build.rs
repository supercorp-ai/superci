//! Finds what this crate carries, built by `./build.sh`: in this repository where the build leaves it; in the crate
//! published to crates.io in `embedded/`, already built; in a copy of the repository built elsewhere (a coverage
//! tool's isolated copy), in the one `SUPERCI_BUILT` names.
use std::path::Path;

fn main() {
    let here = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let here = Path::new(&here);
    for (name, built, packed) in [
        ("CACHE_X86_64", "../../target/x86_64-unknown-linux-musl/release/superci-cache", "cache-x86_64"),
        ("CACHE_AARCH64", "../../target/aarch64-unknown-linux-musl/release/superci-cache", "cache-aarch64"),
        ("CACHE_WINDOWS", "../../target/x86_64-pc-windows-gnu/release/superci-cache.exe", "cache-windows.exe"),
        ("JOB_X86_64", "../../target/x86_64-unknown-linux-musl/release/superci-job", "job-x86_64"),
        ("JOB_AARCH64", "../../target/aarch64-unknown-linux-musl/release/superci-job", "job-aarch64"),
        ("JOB_WINDOWS", "../../target/x86_64-pc-windows-gnu/release/superci-job.exe", "job-windows.exe"),
        ("PLANE_MODAL", "../plane-modal/build/superci-plane", "plane-modal"),
    ] {
        let own = if name.starts_with("JOB") { "../job" } else if name == "PLANE_MODAL" { "../plane-modal" } else { "../cache" };
        let elsewhere = std::env::var("SUPERCI_BUILT").ok().map(|root| Path::new(&root).join("crates/programs-cache").join(built));
        let (built, packed) = (here.join(built), here.join("embedded").join(packed));
        println!("cargo:rerun-if-changed={}", built.display());
        println!("cargo:rerun-if-changed={}", packed.display());
        println!("cargo:rerun-if-env-changed=SUPERCI_BUILT");
        println!("cargo:rerun-if-env-changed=SUPERCI_STALE_OK");
        if built.exists() { fresh(&built, &["../core", "../providers", own, "../../providers", "../../Cargo.lock"], here) }
        let found = if built.exists() { built } else if packed.exists() { packed } else if let Some(e) = elsewhere.filter(|e| e.exists()) { e } else {
            panic!("{} is not built: run ./build.sh in the repository first (it builds what the program carries inside it)", built.display())
        };
        println!("cargo:rustc-env={name}={}", found.display());
    }
}

/// The newest change to what a carried program is built from (its source folders and files; their build output,
/// `target` and `node_modules` aside).
fn newest(p: &Path) -> Option<std::time::SystemTime> {
    let m = std::fs::metadata(p).ok()?;
    if !m.is_dir() { return m.modified().ok() }
    std::fs::read_dir(p).ok()?.flatten().filter(|e| !["build", "target", "node_modules", "embedded", ".git"].contains(&e.file_name().to_str().unwrap_or("")))
        .filter_map(|e| newest(&e.path())).max()
}

/// A program built here before what it is built from last changed is not carried by a release build (it would ship
/// old code, as a Cloudflare launcher once went to a control plane from an hour before); a debug build says so.
fn fresh(built: &Path, from: &[&str], here: &Path) {
    for s in from { println!("cargo:rerun-if-changed={}", here.join(s).display()); }
    let (Some(made), Some(changed)) = (std::fs::metadata(built).and_then(|m| m.modified()).ok(), from.iter().filter_map(|s| newest(&here.join(s))).max()) else { return };
    if changed <= made { return }
    let said = format!("{} is older than what it is built from: run ./build.sh again", built.display());
    if std::env::var("PROFILE").as_deref() == Ok("release") && std::env::var("SUPERCI_STALE_OK").is_err() { panic!("{said} (SUPERCI_STALE_OK=1 builds it anyway)") }
    println!("cargo:warning={said}");
}
