//! Superci-layers, built for AWS machines by architecture, and the control plane SuperCI puts in Modal, for the superci
//! program to carry.

/// `superci-layers` by architecture (`x86_64`, `aarch64`).
pub const LAYERS: [(&str, &[u8]); 2] = [("x86_64", include_bytes!(env!("LAYERS_X86_64"))), ("aarch64", include_bytes!(env!("LAYERS_AARCH64")))];

/// Modal's control plane (here for its size: with the other control planes, or with superci-cache and superci-job, it is
/// more than crates.io takes in one).
pub const PLANE_MODAL: &[u8] = include_bytes!(env!("PLANE_MODAL"));
