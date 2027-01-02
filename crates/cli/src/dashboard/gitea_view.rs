//! Gitea in the dashboard: connecting one (its address, a token made there), its repositories each switched on or off,
//! and the connection itself. (GitLab's pages are the model: `gitlab_page`, `gitlab_dialog`.)
use super::*;

/// What a token is asked to be for, as Gitea's own page names it.
const TOKEN: &str = "An access token of an administrator of the repositories. Under permissions choose Read and Write for repository, and Read for user; the rest stays as it is.";

/// What a code host's row says of it.
pub(super) const IS: &str = "Your own Gitea or Gitea Cloud: jobs from the repositories you turn on";

fn host(url: &str) -> &str { url.trim_start_matches("https://") }

/// Connecting a Gitea: where it is, a token made there, pasted here.
pub(super) fn dialog(another: bool) -> String {
    // (The link to where tokens are made follows the address as it is typed.)
    let body = format!(r#"<form method="post" action="/gitea/connect">
<section class="prompt-modal-step prompt-modal-step-first"><div class="prompt-modal-step-head"><span>1</span><h2>Where is your Gitea?</h2></div><div class="perm-field"><input type="text" name="url" required placeholder="https://git.example.com" autocomplete="off" spellcheck="false" aria-label="Your Gitea's address" oninput="var a=this.form.querySelector('[data-make]'),u=this.value.trim().replace(/\/+$/,''),ok=/^https:\/\/[^\/\s]+/.test(u);a.parentNode.hidden=!ok;if(ok)a.href=u+'/user/settings/applications'"><small>Gitea {}.{}.{} or newer, which your control plane can reach.</small></div></section>
<section class="prompt-modal-step"><div class="prompt-modal-step-head"><span>2</span><h2>Make a token</h2></div><p class="prompt-modal-instruction">{TOKEN}</p><div class="perm-action" hidden><a class="prompt-modal-copy is-quiet" data-make href="https://about.gitea.com" target="_blank" rel="noopener">Tokens on your Gitea ↗</a></div></section>
<section class="prompt-modal-step"><div class="prompt-modal-step-head"><span>3</span><h2>Paste it here</h2></div><div class="perm-field"><input type="password" name="token" required autocomplete="off" aria-label="Gitea token"><small>Kept in your control plane's secrets. Nothing changes in Gitea until you turn repositories on.</small></div><div class="perm-action"><button class="prompt-modal-copy">Connect Gitea</button></div></section>
</form>"#, superci_core::gitea::LOWEST.0, superci_core::gitea::LOWEST.1, superci_core::gitea::LOWEST.2);
    step_dialog("gt-add", if another { "Add a Gitea" } else { "Connect Gitea" }, &body)
}

/// A new token for a Gitea that is connected.
fn token_dialog(url: &str) -> String {
    let body = format!(r#"<form method="post" action="/gitea/connect"><input type="hidden" name="url" value="{}">
<section class="prompt-modal-step prompt-modal-step-first"><div class="prompt-modal-step-head"><span>1</span><h2>Make a token</h2></div><p class="prompt-modal-instruction">{TOKEN}</p><div class="perm-action"><a class="prompt-modal-copy is-quiet" href="{}/user/settings/applications" target="_blank" rel="noopener">Tokens on your Gitea ↗</a></div></section>
<section class="prompt-modal-step"><div class="prompt-modal-step-head"><span>2</span><h2>Paste it here</h2></div><div class="perm-field"><input type="password" name="token" required autocomplete="off" aria-label="Gitea token"><small>It replaces the one kept in your control plane's secrets; the repositories turned on stay on.</small></div><div class="perm-action"><button class="prompt-modal-copy">Save token</button></div></section>
</form>"#, esc(url), esc(url));
    step_dialog("gt-token", "A new Gitea token", &body)
}

/// A connected Gitea's name among the code hosts: with where it is, when there are several.
pub(super) fn title(url: &str, several: bool) -> String { if several { format!("Gitea · {}", host(url)) } else { "Gitea".into() } }

/// What its row says.
pub(super) fn what(url: &str) -> String { format!("{} · jobs from the repositories you turn on", esc(host(url))) }

/// A Gitea's settings (`which`: its connection's name): the repositories whose jobs run here, each turned on or off, and
/// the connection.
pub(super) fn page(v: Option<&PlaneView>, which: &str, key: &str) -> String {
    let back = format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=repos&manage=1">{}Code hosts</a></div>"#, superci_core::icons::icon("ArrowLeft", false));
    let Some((v, all, url)) = v.and_then(|v| { let all = v.giteas()?; let url = all.iter().find(|(id, _)| id == which)?.1.clone(); Some((v, all, url)) }) else {
        return format!(r#"{back}<div class="bar"><h1 class="page-title">Gitea</h1></div><div class="cards"><section class="card">{}</section></div>"#,
            empty_state(&logo("gitea", 40), "Gitea is not connected", "Connect it under Code hosts.", r#"<a class="button primary" href="/?p=repos&manage=1">Code hosts</a>"#))
    };
    let hidden = format!(r#"<input type="hidden" name="gitea" value="{}">"#, esc(which));
    let answer = cloudflare::plane_get(v.plane.url(), key, &format!("/gitea/repos?g={which}"));
    let heard = match answer.as_ref().ok().and_then(|a| a["last_event_ms"].as_u64()) { Some(t) => format!("Last event from Gitea {}", ago(t)), None => "No events from Gitea yet: they come once a turned-on repository runs a workflow".to_string() };
    let list = answer.map(|a| a["repos"].as_array().cloned().unwrap_or_default());
    let on = list.as_ref().map(|l| l.iter().filter(|r| r["enabled"] == true).count()).unwrap_or(0);
    let body = match list {
        Err(e) => empty_state(&logo("gitea", 40), "Gitea did not answer", &esc(&e), r#"<a class="button" href="">Try again</a>"#),
        Ok(l) if l.is_empty() => empty_state(&logo("gitea", 40), "No repositories you administer", "Turning a repository on adds a webhook to it, which needs its administrator.", ""),
        Ok(l) => format!(r#"<div class="rows">{}</div>"#, l.iter().map(|r| {
            let (enabled, path) = (r["enabled"] == true, esc(r["path"].as_str().unwrap_or_default()));
            let (dot, sub) = if enabled { ("good", "Its jobs with your label run here") } else if r["unread"] == true { ("open", "Gitea did not say whether its jobs come here") } else { ("", "") };
            row(dot, &path, sub, &format!(r#"<form method="post" action="/gitea/repo">{hidden}<input type="hidden" name="repo" value="{path}"><input type="hidden" name="enabled" value="{}"><button class="button {} sm" aria-label="{} {path}">{}</button></form>"#,
                !enabled, if enabled { "secondary" } else { "primary" }, if enabled { "Turn off" } else { "Turn on" }, if enabled { "Turn off" } else { "Turn on" }))
        }).collect::<String>()),
    };
    let label = esc(&v.label());
    format!(r#"{back}<div class="bar"><h1 class="page-title">{}</h1></div><div class="cards"><section class="card"><div class="card-head"><h2>Repositories</h2></div><p class="note">Turning a repository on adds a webhook for its job events; nothing else in it changes. Its jobs with <code>runs-on: {label}</code> then run on your Linux machines, in Docker.</p>{body}<div class="card-foot"><span class="note">{on} on · {heard}</span></div></section><section class="card"><div class="card-head"><h2>Connection</h2></div><div class="picks"><div class="pick act">{}<span><strong>{}</strong><small>Permissions repository (read and write) and user (read). Disconnecting removes its webhooks, then the token.</small></span><span class="pick-end"><button type="button" class="button secondary sm" onclick="document.getElementById('gt-token').showModal()">New token</button><form method="post" action="/gitea/disconnect">{hidden}<button class="button danger sm">Disconnect</button></form></span></div></div>{}</section></div>"#,
        esc(&title(&url, all.len() > 1)), logo("gitea", 36), esc(host(&url)), token_dialog(&url))
}
