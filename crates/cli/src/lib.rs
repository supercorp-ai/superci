//! SuperCI's dashboard and its commands: as the `superci` program has them (`main.rs`), and for whoever serves the dashboard
//! from elsewhere. (What is public here is for SuperCI's own programs: it changes with them.)
//!
//! What the dashboard runs on is `host`; what of it goes by where it is served is `place`; who asks for a page is `asking`.
mod agents;
pub mod asking;
pub mod aws;
mod aws_budget;
mod aws_plane;
pub mod cloudflare;
pub mod commands;
pub mod dashboard;
pub mod host;
mod image;
mod images;
mod live;
mod local_run;
pub mod logos;
mod log_view;
mod test_results;
pub mod modal;
pub mod people;
pub mod place;
pub mod plane;
mod server_plane;
#[cfg(debug_assertions)]
mod runner_local;
pub mod store;
pub mod view;
#[cfg(feature = "computer")]
pub mod team;
mod used;

pub type Result<T> = std::result::Result<T, String>;
