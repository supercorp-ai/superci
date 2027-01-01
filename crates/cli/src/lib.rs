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
#[cfg(feature = "computer")]
pub mod plane_here;
/// Where no server runs, no control plane is in one.
#[cfg(not(feature = "computer"))]
pub mod plane_here {
    use crate::{plane::Plane, Result};
    pub struct Serves { pub at: String, pub listens: String }
    const NONE: &str = "There is no control plane on this server.";
    pub fn put(_: &str, _: &str, _: Option<&str>) -> Result<()> { Err(NONE.into()) }
    pub fn names(_: &str) -> Vec<String> { vec![] }
    pub fn forgets<I: Iterator<Item = String>>(_: &str, _: impl FnOnce(Vec<String>) -> I) {}
    pub fn backup(_: &str, _: &std::path::Path) -> Result<()> { Err(NONE.into()) }
    pub fn serves(_: &std::path::Path) -> Option<Serves> { None }
    pub fn makes(_: &std::path::Path, _: &dyn Fn(usize)) -> Result<Plane> { Err(NONE.into()) }
    pub fn takes_away(_: &str) -> Result<()> { Err(NONE.into()) }
}
#[cfg(debug_assertions)]
mod runner_local;
pub mod store;
pub mod view;
#[cfg(feature = "computer")]
pub mod team;
mod used;
mod wire;

pub type Result<T> = std::result::Result<T, String>;
