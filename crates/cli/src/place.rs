//! What of the dashboard goes by where it is served: here, on the computer of a person who signs in to their own
//! accounts. All of it is in this one file, so that a dashboard served from elsewhere (a team's own server, say, where
//! what an AWS account needs is made by a stack its owner runs) changes this file and nothing else.
use crate::aws::{self, Blocking};
use crate::aws_budget::Budgets;
use crate::dashboard::{github_dialog, now_ms, opens};
use crate::Result;
use superci_core::aws::Credentials;

/// What the control plane's role and its trust in an AWS account are made with, and taken away with.
pub use crate::aws::{connect_runners, disconnect_runners};

/// The programs its machines need, put in a region's cache bucket.
pub fn put_programs(http: &Blocking, region: &str, creds: &Credentials, plane_id: &str) -> Result<()> { aws::put_programs(http, region, creds, plane_id) }

/// A region's cache bucket deleted, with all it keeps.
pub fn delete_bucket(http: &Blocking, region: &str, creds: &Credentials, plane_id: &str) -> Result<()> {
    futures::executor::block_on(superci_core::aws::delete_bucket(http, region, creds, plane_id, &now_ms))
}

/// The rule a budget puts on the control plane's role at its limit, and the role AWS Budgets does it with: made, and
/// taken away.
pub fn make_rule(b: &Budgets) -> Result<()> { b.make_rule() }
pub fn delete_rule(b: &Budgets) -> Result<()> { b.delete_rule() }

/// What GitHub is connected by, what connects it, and its dialog (`another`: beside one connected already).
pub const GITHUB_IS: &str = "A private App in your organization: it registers runners and reads job events, never your code";
pub fn github_connect() -> String { opens("gh-add", "Connect") }
pub fn github_connected_by(another: bool, place: &str) -> String { github_dialog(another, place) }
