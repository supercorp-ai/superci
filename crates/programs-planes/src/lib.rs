//! The control planes SuperCI puts in a cloud (AWS, Cloudflare; Modal's is in superci-programs-layers) and its launcher for Cloudflare, built, for the superci program to carry.

/// Cloudflare's control plane (a Worker): its script.
pub const WORKER_JS: &[u8] = include_bytes!(env!("WORKER_JS"));
/// and its WebAssembly.
pub const WORKER_WASM: &[u8] = include_bytes!(env!("WORKER_WASM"));
/// Cloudflare's launcher: its script.
pub const RUNNERS_JS: &[u8] = include_bytes!(env!("RUNNERS_JS"));
/// and its WebAssembly.
pub const RUNNERS_WASM: &[u8] = include_bytes!(env!("RUNNERS_WASM"));
/// AWS's control plane, as Lambda takes it.
pub const PLANE_AWS: &[u8] = include_bytes!(env!("PLANE_AWS"));
