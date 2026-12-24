//! Superci-cache, built for AWS machines (Linux by architecture, and Windows), and the control plane SuperCI puts in
//! Modal, for the superci program to carry.

/// `superci-cache` by architecture (`x86_64`, `aarch64`, `x86_64-windows`).
pub const CACHE: [(&str, &[u8]); 3] = [("x86_64", include_bytes!(env!("CACHE_X86_64"))), ("aarch64", include_bytes!(env!("CACHE_AARCH64"))), ("x86_64-windows", include_bytes!(env!("CACHE_WINDOWS")))];
/// Modal's control plane (here for its size: with the other control planes it is more than crates.io takes in one).
pub const PLANE_MODAL: &[u8] = include_bytes!(env!("PLANE_MODAL"));
