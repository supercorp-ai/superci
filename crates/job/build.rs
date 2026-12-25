//! Finds `mkfs.erofs`, which the Linux build carries for a cloud's machines (`scripts/mkfs-erofs/build.sh`). Without it the
//! program is built all the same, and keeps no image it makes there; `./build.sh` has it be there. For tests, that of
//! the machine they run on (`SUPERCI_MKFS_EROFS`).
use std::path::Path;

fn main() {
    println!("cargo:rustc-check-cfg=cfg(carries_erofs)");
    println!("cargo:rerun-if-env-changed=SUPERCI_NEEDS_EROFS");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") { return }
    let (here, arch) = (std::env::var("CARGO_MANIFEST_DIR").unwrap(), std::env::var("CARGO_CFG_TARGET_ARCH").unwrap());
    let at = Path::new(&here).join("../../target/mkfs-erofs").join(arch).join("mkfs.erofs");
    println!("cargo:rerun-if-changed={}", at.display());
    println!("cargo:rerun-if-env-changed=SUPERCI_MKFS_EROFS");
    if at.exists() {
        println!("cargo:rustc-cfg=carries_erofs");
        println!("cargo:rustc-env=MKFS_EROFS={}", at.display());
    } else if let Some(its) = std::env::var_os("SUPERCI_MKFS_EROFS").filter(|_| std::env::var("PROFILE").as_deref() == Ok("debug")) {
        let copy = Path::new(&std::env::var("OUT_DIR").unwrap()).join("mkfs.erofs");
        std::fs::copy(&its, &copy).unwrap_or_else(|e| panic!("{}: {e}", Path::new(&its).display()));
        std::fs::write(copy.with_extension("erofs.LICENSES"), "mkfs.erofs: this machine's own\n").unwrap();
        println!("cargo:rustc-cfg=carries_erofs");
        println!("cargo:rustc-env=MKFS_EROFS={}", copy.display());
    } else if std::env::var_os("SUPERCI_NEEDS_EROFS").is_some() { panic!("{} is not built: run scripts/mkfs-erofs/build.sh first", at.display()) }
}
