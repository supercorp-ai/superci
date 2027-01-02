//! A control plane on a server of somebody's own (`Plane::Server`): connecting to it with the code its program printed,
//! this computer's key there and its renewal, and the pages about it: where it is connected, and how it is updated.
use super::*;
use crate::server_plane;

/// This computer's key, named with when it ends.
fn key_name(days: u64) -> String { format!("DEVICE_KEY_{}_{}", now_ms() / 1000 + days * 86_400, superci_core::crypto::random_id(6).to_uppercase()) }

/// A command to copy, in a page.
fn command(text: &str) -> String {
    format!(r#"<div class="swap"><pre class="snippet">{0}</pre><button type="button" class="button secondary sm" data-copy="{0}" onclick="var b=this;navigator.clipboard.writeText(b.dataset.copy).then(function(){{b.textContent='Copied'}},function(){{}})">Copy</button></div>"#, esc(text))
}

/// The address of a control plane as somebody typed it. (Its key and the providers' go to it: only over HTTPS, but on
/// this computer itself.)
pub(crate) fn address(typed: &str) -> Result<String> {
    let at = joined::address(typed).map_err(|_| format!("{} is not an address: it is as its server's SUPERCI_ADDRESS says, https://ci.acme.dev.", typed.trim()))?;
    let here = url::Url::parse(&at).ok().and_then(|u| u.host_str().map(|h| ["localhost", "127.0.0.1", "[::1]"].contains(&h))).unwrap_or(false);
    if at.starts_with("http://") && !here { return Err(format!("{at} is not HTTPS, and keys are sent to it. Say it as its server's SUPERCI_ADDRESS does: https://…")) }
    Ok(at)
}

/// Under what moves away from a server: the token that server printed (sent with the page's form that moves).
pub(super) fn leaves_its_server() -> String {
    format!(r#"<section class="server-leave"><h2 class="list-title">Let it go on its server</h2><p class="note">Everything it keeps is handed over, keys too. There, this prints a token, good once, for an hour:</p>{}<div class="secret-form"><label>Token<input name="token" form="move" required spellcheck="false" autocomplete="off"></label></div></section>"#, command(server_plane::LEAVE))
}

impl Dashboard {
    fn servers(&self) -> Vec<Plane> { self.planes.iter().filter(|p| matches!(p, Plane::Server { .. })).cloned().collect() }

    /// Lets this computer in at the control plane there, with the code its server printed, and has this workspace look
    /// after it: in use where the workspace has none, else beside the one in use, to move to.
    pub(crate) fn lets_in(&mut self, at: &str, code: &str) -> Result<Plane> {
        if let Some(j) = &self.joined { return Err(j.elsewhere()) }
        if code.trim().is_empty() { return Err(format!("Its code is missing. Its log shows one as it first starts; `{}` prints another.", server_plane::CODE)) }
        let plane = self.may_take(at, " --code=CODE")?;
        // (A key not handed to anyone yet may last as long as one does there; one in use elsewhere goes on, and is renewed.)
        if self.keyed.iter().all(|id| self.planes.iter().any(|p| p.plane_id() == id && self.person_at(p.url()).is_some())) { self.status_secret = key_name(server_plane::KEY_DAYS) }
        if !self.status_key.folder.starts_with(cloudflare::FOLDER_KEY) { self.status_key.becomes(folder_key()); self.keyed.clear(); self.status_secret = key_name(server_plane::KEY_DAYS) }
        server_plane::lets_in(at, code, &self.status_secret, &self.status_key.folder)?;
        say_device(at, &self.status_key.folder);
        // (Somebody who was signed in to it looks after it now, with this computer's own key.)
        if self.person_at(at).is_some() { self.leaves_person(); }
        self.takes(&plane);
        self.keep();
        Ok(plane)
    }

    /// Whether the control plane at that address can be this workspace's, before anything is asked of it. `with`: what the
    /// command that connects it has after its address.
    pub(super) fn may_take(&self, at: &str, with: &str) -> Result<Plane> {
        if let Some(j) = &self.joined { return Err(j.elsewhere()) }
        let plane = server_plane::at(at)?;
        let known = self.planes.iter().any(|p| p.plane_id() == plane.plane_id());
        // (A workspace looks after one CI, and this one may be another.)
        if !known && !self.planes.is_empty() && view::plane_view(&plane, None).serves_its_own() {
            return Err(format!("The control plane at {at} is another CI's: a code host sends it jobs. It goes in a workspace of its own: `superci join {at}{with} --workspace=NAME`. Nothing was done."))
        }
        Ok(plane)
    }

    /// It takes this computer: this workspace looks after it, in use where it has none.
    pub(super) fn takes(&mut self, plane: &Plane) {
        self.hello_sent.insert(plane.plane_id().to_string());
        self.keyed.insert(plane.plane_id().to_string());
        self.deleted.remove(plane.plane_id());
        match self.planes.iter().position(|p| p.plane_id() == plane.plane_id()) { Some(i) => self.planes[i] = plane.clone(), None => self.planes.push(plane.clone()) }
        if self.planes.len() == 1 { (self.selected, self.show_setup, self.kept_plane) = (0, None, Some(plane.clone())) }
        self.first_asked.remove(plane.plane_id());
        self.views = None;
    }

    /// The servers this computer was let in at with a code: its own key is theirs to take, and to be renewed there.
    fn by_code(&self) -> Vec<Plane> { self.servers().into_iter().filter(|p| self.person_at(p.url()).is_none()).collect() }

    /// This computer's key at a control plane on a server is replaced well before it ends, with itself: there is no
    /// cloud's sign-in to hand it another with. Every control plane of the workspace is asked with the same: while one of
    /// them does not answer the old one stays in use everywhere, and nothing is written. Once it is about to end, whichever
    /// answer go on with a new one (one gone for good keeps nobody out of the others).
    pub(super) fn renews_at_servers(&mut self) {
        let now = now_ms() / 1000;
        let due = |d: &Dashboard, days: u64| key_until(&d.status_secret) < now + days * 86_400;
        // (A server that did not answer a moment ago is one of them still: left out, it would never take this computer again.)
        let has = |d: &Dashboard| d.joined.is_none() && d.status_key.folder.starts_with(cloudflare::FOLDER_KEY) && !d.by_code().is_empty();
        if !has(self) || !due(self, server_plane::RENEWED_DAYS) { return }
        // (By one SuperCI at a time on this computer; what another did meanwhile is taken.)
        let _held = self.store.clone().and_then(|s| s.renewing());
        self.take_in();
        if !has(self) || !due(self, server_plane::RENEWED_DAYS) { return }
        let (ends, old) = (due(self, 5), self.status_key.folder.clone());
        let asked: Vec<(Plane, Option<bool>)> = thread::scope(|s| {
            let hs: Vec<_> = self.by_code().into_iter().map(|p| { let old = &old; s.spawn(move || { let takes = server_plane::takes(p.url(), old); (p, takes) }) }).collect();
            hs.into_iter().filter_map(|h| h.join().ok()).collect()
        });
        if !ends && asked.iter().any(|(_, takes)| takes.is_none()) { return }
        // (One that takes this computer no more is let in to with a code, see `lets_in`.)
        let servers: Vec<Plane> = asked.into_iter().filter(|(_, takes)| *takes == Some(true)).map(|(p, _)| p).collect();
        // (Those in a cloud that have the old one: as noted here, or, where a command is finding them all again, each that
        // does not say it takes it no more. Left out, one of them would be handed the new one alone, or none at all.)
        let others: Vec<Plane> = thread::scope(|s| {
            let clouds = self.planes.iter().filter(|p| !matches!(p, Plane::Seen { .. } | Plane::Server { .. }));
            let hs: Vec<_> = clouds.map(|p| { let (old, noted) = (&old, self.keyed.contains(p.plane_id())); s.spawn(move || (noted || cloudflare::refused(p.url(), old).is_none()).then(|| p.clone())) }).collect();
            hs.into_iter().filter_map(|h| h.join().ok().flatten()).collect()
        });
        if servers.is_empty() || (!ends && !others.iter().all(|p| self.signed_in_at(p))) { return }
        let (new, name) = (folder_key(), key_name(server_plane::KEY_DAYS));
        let writer = self.writer();
        let hands = |p: &Plane| { let key = cloudflare::plane_key(&new, p.url()); match p { Plane::Server { url, .. } => server_plane::set(url, &old, &name, Some(&key)), p => writer.put(p, &name, &key) }.is_ok() };
        let all = servers.len() + others.len();
        let taken: Vec<Plane> = servers.into_iter().chain(others).filter(|p| hands(p)).collect();
        if taken.is_empty() || (taken.len() < all && !ends) {
            for p in &taken { let _ = match p { Plane::Server { url, .. } => server_plane::set(url, &old, &name, None), p => writer.drop(p, &name) }; }
            return
        }
        taken.iter().for_each(|p| say_device(p.url(), &new));
        self.status_secret = name;
        self.status_key.becomes(new);
        self.keyed = taken.iter().map(|p| p.plane_id().to_string()).collect();
        self.person_is_keyed();
        self.keep();
    }

    /// Where a control plane on a server of one's own is connected: started there, and let in from here.
    pub(super) fn server_page(&self, views: &[PlaneView]) -> String {
        let back = if self.planes.is_empty() { ("/", "Overview") } else { (DEPLOYMENTS, "Deployments") };
        // (One known here that takes this computer no more: its address is there already.)
        let at = self.servers().into_iter().find(|p| !self.keyed.contains(p.plane_id()) || views.iter().any(|v| v.plane.plane_id() == p.plane_id() && v.online && v.status.is_none())).map(|p| p.url().to_string()).unwrap_or_default();
        format!(r#"<div class="bar crumbs"><a class="crumb" href="{}">{}{}</a></div><div class="bar"><h1 class="page-title">Your own server</h1></div>
<div class="server-steps"><section><h2>1. Start the control plane there</h2><p class="note">It runs in Docker, from one Compose file, and needs an address with HTTPS.</p><a class="button secondary sm" href="https://superci.dev/docs/your-own-server" target="_blank" rel="noopener">Open the guide ↗</a></section>
<section><h2>2. Connect it here</h2><p class="note">The first computer takes the code in its log: <code>docker compose logs control-plane</code>. Once sign-in is set up there, leave the code out and sign in.</p><form method="post" action="/plane/server" class="secret-form" onsubmit="var b=this.querySelector('button');b.disabled=true;b.textContent='Connecting…'"><label>Address<input name="at" value="{}" placeholder="https://ci.acme.dev" required spellcheck="false" autocomplete="off"></label><label>Code, if you have one<input name="code" spellcheck="false" autocomplete="off"></label><button class="button primary">Connect</button></form></section>
<section><h2>No code?</h2><p class="note">Each works once, for an hour. This prints another on the server:</p>{}</section></div>"#,
            back.0, superci_core::icons::icon("ArrowLeft", false), back.1, esc(&at), command(server_plane::CODE))
    }

    /// How a control plane on a server is updated: it brings itself to this version, or its program is changed there by
    /// whoever runs it; then, from here, what it has with providers.
    pub(super) fn server_update_page(&self, v: &PlaneView) -> String {
        let crumb = format!(r#"<div class="bar crumbs"><a class="crumb" href="/?p=planes">{}Control plane</a></div>"#, superci_core::icons::icon("ArrowLeft", false));
        let (behind, runs, id) = (v.outdated(), esc(&v.version_name()), esc(v.plane.plane_id()));
        let button = |says: &str| format!(r#"<form method="post" action="/plane/update"><input type="hidden" name="plane" value="{id}"><input type="hidden" name="next" value="?p=update"><button class="button primary" data-busy="Updating…">{says}</button></form>"#);
        // (Under way, from here: how far it is, and how it ended.)
        let now = lock(&self.updating).as_ref().filter(|u| u.plane == v.plane.plane_id() && !matches!(u.result, Some(Ok(_)))).map(|u| (u.result.is_none(), update_progress(u)));
        let (title, says, then) = match (now, behind) {
            (Some((true, how)), _) => (format!("Updating to {DASHBOARD_VERSION}"), "It is away for some seconds while the new version is tried. No job is lost.".to_string(), format!(r#"<div class="server-steps"><section>{how}</section></div><div data-refresh="2"></div>"#)),
            (Some((false, how)), _) => (format!("Update to {DASHBOARD_VERSION}"), format!("It runs {runs}."), format!(r#"<div class="server-steps"><section>{how}</section></div>{}"#, there("Or on its server, beside its Compose file:"))),
            (None, false) => ("Up to date".to_string(), format!("The control plane runs {runs}."), String::new()),
            (None, true) if v.is_updated_there() => (format!("Update to {DASHBOARD_VERSION}"), format!("It runs {runs}. On its server, beside its Compose file:"), format!(r#"<div class="server-steps"><section>{}<p class="note" style="margin-top:12px">It is back in a few seconds, and no job is lost. This page sees it by itself.</p></section></div><div data-refresh="5"></div>"#, command(server_plane::UPDATE))),
            (None, true) => {
                // (What became of the last one, whoever asked for it.)
                let last = v.status.as_ref().map(|s| &s["updates"]["failed"]).filter(|f| f.is_object()).map(|f| format!(r#"<p class="bad-text">{} did not work: {}. It went on with {runs}.</p>"#, esc(f["version"].as_str().unwrap_or_default()), esc(f["why"].as_str().unwrap_or_default().trim_end_matches('.')))).unwrap_or_default();
                (format!("Update to {DASHBOARD_VERSION}"), format!("It runs {runs}. The new version is tried first: if it does not work, this one goes on."), format!(r#"<div class="server-steps"><section>{last}{}</section></div>{}"#, button(if last.is_empty() { "Update" } else { "Try again" }), there("Or on its server, beside its Compose file:")))
            }
        };
        let has = !v.launchers().is_empty() || v.aws;
        let rest = if has && !behind { format!(r#"<div class="mv-rows"><div class="mv-row"><span><strong>Its parts with providers</strong><small>What starts its jobs in AWS, Cloudflare and Modal came along with the update, where you were signed in there. This brings the rest.</small></span><span class="pick-end"><form method="post" action="/plane/update"><input type="hidden" name="plane" value="{id}"><button class="button secondary sm" data-busy="Updating…">Update</button></form></span></div></div>"#) } else { String::new() };
        format!(r#"{crumb}<div class="bar"><h1 class="page-title">{title}</h1></div><p class="lede">{says}</p>{then}{rest}"#)
    }
}

/// How it is done on its server, where it may be done from here too.
fn there(says: &str) -> String { format!(r#"<div class="server-steps"><section><p class="note">{says}</p>{}</section></div>"#, command(server_plane::UPDATE)) }

#[cfg(test)]
mod tests {
    use super::*;
    use super::rest_tests::{seen_as, NOWHERE};

    fn on_a_server(id: &str) -> Plane { Plane::Server { url: format!("{NOWHERE}/{id}"), plane_id: id.into(), label: "superci".into() } }

    /// Before a key is renewed, what another SuperCI on this computer did meanwhile is taken: the key it renewed, or a
    /// team's CI joined here instead. And a workspace joined in a team's CI renews none.
    #[test]
    fn a_key_another_superci_renewed_meanwhile_is_taken_and_none_made() {
        let root = std::env::temp_dir().join(format!("superci-renewed-{}", std::process::id()));
        let store = crate::store::Store::under(&root, "acme");
        let dir = root.join("workspaces/acme");
        std::fs::create_dir_all(&dir).unwrap();
        let name = |days: u64, of: &str| format!("DEVICE_KEY_{}_{of}", now_ms() / 1000 + days * 86_400);
        let (old, new) = (name(40, "OLDER"), name(89, "NEWER"));
        let keeps = |name: &str, joined: bool| {
            let mut k = serde_json::json!({ "key": { "name": name, "value": format!("{}{name}", cloudflare::FOLDER_KEY), "planes": ["p1"] }, "plane": { "Server": { "url": format!("{NOWHERE}/p1"), "plane_id": "p1", "label": "superci" } } });
            if joined { k["joined"] = serde_json::json!({ "at": "https://team.acme.dev", "id": "gh:1", "name": "Ann", "key": "k", "until_ms": u64::MAX }) }
            std::fs::write(dir.join("sign-ins.json"), k.to_string()).unwrap();
        };
        let begun = |joined: bool| { keeps(&old, joined); Dashboard::signed_in(Some(store.clone())) };
        let mut d = begun(false);
        keeps(&new, false);
        d.renews_at_servers();
        assert_eq!((d.status_secret.as_str(), d.status_key.folder.ends_with(&new)), (new.as_str(), true));
        let mut d = begun(false);
        keeps(&old, true);
        d.renews_at_servers();
        assert!(d.joined.is_some());
        let mut d = begun(true);
        d.renews_at_servers();
        assert!(d.joined.is_some() && std::fs::read_to_string(dir.join("sign-ins.json")).unwrap().contains(&old));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// The page that connects one has an address in it already only where one known here takes this computer no more: it
    /// said so itself, or its key was never renewed there. One that is well, or does not answer now, is not asked for again.
    #[test]
    fn the_address_of_one_that_takes_this_computer_no_more_is_filled_in() {
        let mut d = Dashboard::new();
        d.planes = vec![on_a_server("p1"), on_a_server("p2")];
        d.keyed = ["p1", "p2"].map(String::from).into();
        let well = |id: &str| seen_as(on_a_server(id), serde_json::json!({}));
        let filled = |d: &Dashboard, views: &[PlaneView]| { let html = d.server_page(views); ["p1", "p2"].into_iter().find(|id| html.contains(&format!(r#"value="{NOWHERE}/{id}""#))) };
        assert_eq!(filled(&d, &[well("p1"), well("p2")]), None);
        assert_eq!(filled(&d, &[well("p1"), PlaneView { online: false, status: None, ..well("p2") }]), None);
        assert_eq!(filled(&d, &[well("p1"), PlaneView { status: None, ..well("p2") }]), Some("p2"));
        d.keyed.remove("p1");
        assert_eq!(filled(&d, &[]), Some("p1"));
    }

    /// Up to date, what it has with providers is brought along from here, where it has any; behind, its program comes first.
    #[test]
    fn what_it_has_with_providers_is_updated_from_here_once_its_program_is() {
        let d = Dashboard::new();
        let v = || seen_as(on_a_server("p1"), serde_json::json!({}));
        let offers = |v: PlaneView| d.server_update_page(&v).contains("Its parts with providers");
        let launcher = serde_json::json!({ "launchers": [{ "cloud": "modal", "url": "https://acme--superci-runners.modal.run" }] });
        assert!(!offers(v()) && offers(PlaneView { aws: true, ..v() }) && offers(seen_as(on_a_server("p1"), launcher)));
        assert!(!offers(PlaneView { aws: true, version: Some("0.1.0".into()), ..v() }));
    }
}
