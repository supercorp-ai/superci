//! The vhost-user device (Linux); a VM on it is booted by superci-init's tests (`crates/vm-init/tests/vm.rs`).
#![cfg(target_os = "linux")]
use std::path::Path;
use superci_net::{pair, vhost};

#[test]
fn a_socket_where_none_can_be_is_said() {
    let (vm_end, _stack_end) = pair().unwrap();
    assert!(vhost::serve(Path::new("/nonexistent/folder/net.sock"), vm_end).is_err());
}
