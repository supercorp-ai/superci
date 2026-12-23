//! Finds the programs a job's VM starts with, built by `./build.sh` for this computer's architecture (`target/vm/`):
//! superci-init and mke2fs (with its licenses), superci-cache for the job's cache node, superci-job for jobs with an image
//! of their own, and for a Mac macOS jobs' of both (`superci-cache-macos`, `superci-job-macos`, built for the Mac), and for Windows OpenVMM (`openvmm.exe`, built by the publish
//! workflow from its pinned source; not in the crate: crates.io takes no file its size). In the crate published to
//! crates.io they are in `embedded/`; in a copy of the repository built elsewhere (a coverage tool's isolated copy), in
//! the one `SUPERCI_BUILT` names. A build without them carries none (its computer is told so when it would make a VM).
use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    println!("cargo:rerun-if-env-changed=SUPERCI_BUILT");
    println!("cargo::rustc-check-cfg=cfg(carries_cache)");
    println!("cargo::rustc-check-cfg=cfg(carries_macos_cache)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    println!("cargo::rustc-check-cfg=cfg(carries_job)");
    println!("cargo::rustc-check-cfg=cfg(carries_macos_job)");
    let files = [("VM_JOB", "superci-job"), ("VM_JOB_MACOS", "superci-job-macos"), ("VM_INIT", "superci-init"), ("VM_MKE2FS", "mke2fs"), ("VM_MKE2FS_LICENSES", "mke2fs.LICENSES"), ("VM_CACHE", "superci-cache"), ("VM_CACHE_MACOS", "superci-cache-macos"), ("VM_OPENVMM", "openvmm.exe")];
    for (name, file) in files {
        // (macOS jobs' superci-cache only on a Mac; OpenVMM, which runs a Windows computer's VMs, only on Windows.)
        let file = match file { "superci-cache-macos" | "superci-job-macos" if os != "macos" => "none", "openvmm.exe" if os != "windows" => "none", f => f };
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
        let carried = std::fs::metadata(&found).is_ok_and(|m| m.len() > 0);
        if name == "VM_CACHE" && carried { println!("cargo:rustc-cfg=carries_cache") }
        if name == "VM_CACHE_MACOS" && carried { println!("cargo:rustc-cfg=carries_macos_cache") }
        if name == "VM_JOB" && carried { println!("cargo:rustc-cfg=carries_job") }
        if name == "VM_JOB_MACOS" && carried { println!("cargo:rustc-cfg=carries_macos_job") }
    }
}
