//! Finds the programs a job's VM starts with, built by `./build.sh` for this computer's architecture (`target/vm/`):
//! superci-init and mke2fs (with its licenses), superci-cache for the job's cache node, and for a Mac the kernel its VMs
//! boot (`scripts/kernel/build.sh target/vm/aarch64`). In the crate published to
//! crates.io they are in `embedded/`; in a copy of the repository built elsewhere (a coverage tool's isolated copy), in
//! the one `SUPERCI_BUILT` names. A build without them carries none (its computer is told so when it would make a VM).
use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=SUPERCI_BUILT");
    println!("cargo::rustc-check-cfg=cfg(carries_cache)");
    let mac = std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos";
    let files = [("VM_INIT", "superci-init"), ("VM_MKE2FS", "mke2fs"), ("VM_MKE2FS_LICENSES", "mke2fs.LICENSES"), ("VM_CACHE", "superci-cache"), ("VM_KERNEL", "vmlinux")];
    for (name, file) in files {
        // (The kernel only on a Mac: Linux gets Cloud Hypervisor's.)
        let file = if file == "vmlinux" && !mac { "none" } else { file };
        let built = here.join("../../target/vm").join(&arch).join(file);
        let packed = here.join("embedded").join(&arch).join(file);
        let elsewhere = std::env::var("SUPERCI_BUILT").ok().map(|root| Path::new(&root).join("target/vm").join(&arch).join(file));
        println!("cargo:rerun-if-changed={}", built.display());
        println!("cargo:rerun-if-changed={}", packed.display());
        let found = [Some(built), Some(packed), elsewhere].into_iter().flatten().find(|p| p.exists()).unwrap_or_else(|| {
            let none = out.join(format!("none-{file}"));
            std::fs::write(&none, b"").unwrap();
            none
        });
        println!("cargo:rustc-env={name}={}", found.display());
        // (Whether the job's cache program is carried, for the node to serve it or say it has none.)
        if name == "VM_CACHE" && std::fs::metadata(&found).is_ok_and(|m| m.len() > 0) { println!("cargo:rustc-cfg=carries_cache") }
    }
}
