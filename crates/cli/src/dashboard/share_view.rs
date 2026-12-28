//! Sharing the dashboard of a CI looked after from somebody's own computer: where else it can be, so that the whole team
//! has it. Said on that computer alone: a team's server is shared already.
use super::people_view::{command, row};
use super::*;

/// The guide to a server of one's own.
const GUIDE: &str = "https://superci.dev/docs/team";
/// Render's page that makes one from this repository's `render.yaml`.
const RENDER: &str = "https://render.com/deploy?repo=https://github.com/supercorp-ai/superci";

fn away(to: &str, says: &str) -> String { format!(r#"<a class="button secondary sm" href="{to}" target="_blank" rel="noopener">{says}</a>"#) }

/// Settings' Access: the way to sharing it, where it is one person's and no server serves it to a team yet.
pub(super) fn card(keys: Option<&serde_json::Value>) -> String {
    let served = keys.and_then(|k| k["people"].as_array()).is_some_and(|l| l.iter().any(|k| k["kind"] == "server"));
    if !place::here().workspaces() || served { return String::new() }
    format!(r#"<div class="list-head set-head sub"><h2>Your team</h2></div><div class="set-rows">{}</div>"#,
        row(&superci_core::icons::icon("Users", false), "Share with your team", "This dashboard is only yours. On a server, everybody signs in and has a role.", r#"<a class="button secondary sm" href="/?p=share">Share</a>"#))
}

/// The ways, each a row: a server of one's own, its container, or Render.
pub(super) fn page(v: Option<&PlaneView>) -> String {
    let icon = |name: &str| superci_core::icons::icon(name, false);
    let finds = v.map(|v| format!(": sign in to {} there, and it finds this CI", provider_name(v.plane.cloud()))).unwrap_or_default();
    format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=settings&tab=access">{}Access</a></div><div class="bar"><h1 class="page-title">Share with your team</h1></div><div class="cards set-page">
<div class="list-head set-head"><h2>On a server of yours</h2><span class="list-tools">{}</span></div>
<p class="note" style="margin:14px 0">A small computer that is always on, with an address your team can open. The link it prints sets it up{finds}.</p>{}
<div class="set-rows" style="margin-top:8px">{}{}</div></div>"#,
        icon("ArrowLeft"), away(GUIDE, "Read the guide"), command("superci server --url=https://ci.acme.dev"),
        row(&icon("HardDrives"), "Docker", "The image <code>ghcr.io/supercorp-ai/superci</code>, with a proxy in front of it", &away(&format!("{GUIDE}#with-docker"), "Show how")),
        row(&icon("Cloud"), "Render", "Runs the same image for you, with an address of its own", &away(RENDER, "Deploy")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The way to sharing it is on Access until a server serves it, and says each way.
    #[test]
    fn a_dashboard_of_ones_own_says_how_a_team_gets_it() {
        let of = |kind: &str| serde_json::json!({ "people": [{ "kind": kind }] });
        for keys in [None, Some(serde_json::json!({})), Some(of("device"))] { assert!(card(keys.as_ref()).contains(r#"href="/?p=share""#), "{keys:?}") }
        assert_eq!(card(Some(&of("server"))), "");
        let page = page(None);
        for said in ["superci server --url=https://ci.acme.dev", GUIDE, RENDER, "ghcr.io/supercorp-ai/superci"] { assert!(page.contains(said), "{said}") }
        assert!(page.contains("sets it up."));
    }
}
