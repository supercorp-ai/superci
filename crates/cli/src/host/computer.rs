//! A computer's own (see `host`).
pub use std::{thread, time};
pub use tonic::transport;
pub use ureq as net;

/// The programs SuperCI puts in a cloud, which it carries.
pub mod programs {
    pub use superci_programs_cache::*;
    pub use superci_programs_layers::*;
    pub use superci_programs_planes::*;
}

/// Asks by the certificate authorities this computer goes by, a company's own among them, in place of the public ones.
pub fn trusted_here(c: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    c.tls_config(ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build())
}

/// Does something beside what is being answered, and after it.
pub fn aside(what: impl FnOnce() + Send + 'static) { std::thread::spawn(what); }

/// The person's browser, opened on a page. (A debug build, as the tests run it, never does: see `dashboard::open_link`.)
#[cfg(not(debug_assertions))]
pub fn open(link: &str) { let _ = open::that(link); }

/// What somebody types, not shown as they do.
pub fn typed_hidden(prompt: &str) -> std::io::Result<String> { rpassword::prompt_password(prompt) }
