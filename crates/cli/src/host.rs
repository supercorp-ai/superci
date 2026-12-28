//! What SuperCI's dashboard and commands run on. A person's computer, or a team's server, has threads, a clock, a network
//! and somebody at its keyboard: `computer.rs`, and nothing here is but their own names for them. A page drawn where there
//! are none of these (in a Worker) is given others in their place: `given.rs`, for a build without the feature `computer`.
#[cfg(feature = "computer")]
mod computer;
#[cfg(feature = "computer")]
pub use computer::*;
// (Its own tests run on a computer.)
#[cfg(any(test, not(feature = "computer")))]
#[cfg_attr(feature = "computer", allow(dead_code))]
mod given;
#[cfg(not(feature = "computer"))]
pub use given::*;
