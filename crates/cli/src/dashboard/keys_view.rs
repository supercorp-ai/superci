//! Providers reached with an API key of theirs (Daytona, E2B, Freestyle): connecting one, a new key for one, and what
//! its page says. The key goes from the form to the control plane's secrets, once the provider has taken it, and is
//! never shown again.
use super::*;
use superci_core::sandboxes::{e2b_template, e2b_template_ready};

/// Where a provider makes its keys, and what to pick there.
fn makes_keys(s: Sandboxes) -> (&'static str, &'static str) {
    match s {
        Sandboxes::Daytona => ("https://app.daytona.io/dashboard/keys", " It needs two permissions: write:sandboxes and delete:sandboxes."),
        Sandboxes::E2b => ("https://console.e2b.dev/?tab=keys", ""),
        _ => ("https://dash.freestyle.sh", ""),
    }
}

/// It in a line, as its rows say it.
pub(super) fn machines_said(s: Sandboxes) -> String { format!("With your API key · up to {} CPU · Linux", s.capacity_on(None).max_cpu) }

/// Why this control plane takes no provider's key, with its one step; None: it does.
pub(super) fn keys_refused(v: &PlaneView) -> Option<(&'static str, &'static str, &'static str)> {
    if matches!(v.plane, Plane::Modal { .. }) {
        // (Its settings are a Dict in the workspace: every member reads it.)
        return Some(("Not on a Modal control plane", "Everyone in your Modal workspace can read what a control plane there keeps, so it takes no API keys. One in AWS or Cloudflare does.", r#"<a class="button secondary sm" href="/?p=planes">Control plane</a>"#))
    }
    (!v.takes_keys()).then_some(("Update the control plane first", "Keeping a provider's API key needs a newer control plane.", r#"<a class="button primary sm" href="/?p=planes">Control plane</a>"#))
}

/// The form a key is given in: made there, pasted here.
fn key_form(s: Sandboxes, again: bool) -> String {
    let (at, picks) = makes_keys(s);
    let name = s.name();
    let more = if s == Sandboxes::E2b && !again { " The first time makes a template there: about two minutes." } else { "" };
    format!(r#"<form method="post" action="/runners/key" class="key-steps"><input type="hidden" name="provider" value="{}">
<div class="set-row"><span><strong>Make an API key</strong><small>Best in an account for SuperCI alone: a key reaches everything in its account.{picks}</small></span><span class="pick-end"><a class="button secondary sm" href="{at}" target="_blank" rel="noopener">Open {name}</a></span></div>
<div class="set-row"><span><strong>Paste it here</strong><small>Kept in your control plane's secrets. Never shown again, never given to a job.{more}</small></span><span class="pick-end"><input type="password" name="token" required placeholder="{name} API key" autocomplete="off" spellcheck="false" aria-label="{name} API key"><button class="button primary sm">{}</button></span></div></form>"#,
        s.word(), if again { "Replace" } else { "Connect" })
}

/// The page of a provider not connected yet: what it is, and its key.
pub(super) fn connect_page(v: &PlaneView, s: Sandboxes, back: &str) -> String {
    let body = match keys_refused(v) {
        Some((title, why, step)) => format!(r#"<div class="cards"><section class="card">{}</section></div>"#, empty_state(&icon("lock"), title, why, step)),
        None => format!(r#"<section class="prov-acct"><div class="set-rows">{}</div></section>"#, key_form(s, false)),
    };
    format!(r#"<div class="bar crumbs">{back}</div><div class="bar q-bar prov-bar">{}<h1 class="page-title">{}</h1></div><p class="note" style="margin-bottom:22px">A fresh sandbox for every job, up to {} CPU and {} GB{}. Ubuntu 24.04, with fewer tools on it than GitHub's runners have.</p>{body}"#,
        logo(s.word(), 28), esc(s.name()), s.capacity_on(None).max_cpu, s.capacity_on(None).max_ram_gb, if s == Sandboxes::Freestyle { " (32 and 64 on its Pro plan)" } else { "" })
}

/// A connected one's key, a line opened in place: replaced, never shown.
pub(super) fn key_setting(s: Sandboxes) -> String {
    format!(r#"<details class="qsec"><summary><span class="qsec-main"><strong>API key</strong><small>Kept in your control plane's secrets</small></span><span class="qsec-open">Replace</span></summary><div class="qsec-body">{}</div></details>"#, key_form(s, true))
}

/// Whether the provider takes the key: its machines listed with it. E2B's template is made (or made anew) in the key's
/// account too: its machines start from it.
fn checked(s: Sandboxes, key: &str) -> Result<()> {
    let http = aws::Blocking::new();
    futures::executor::block_on(s.machines(&http, key))?;
    if s != Sandboxes::E2b { return Ok(()) }
    let c = s.capacity();
    let (template, build) = futures::executor::block_on(e2b_template(&http, key, c.max_cpu, c.max_ram_gb))?;
    // (Asked for five minutes: it installs a few packages.)
    tries(100, 3000, || match futures::executor::block_on(e2b_template_ready(&http, key, &template, &build)) { Ok(false) => None, Ok(true) => Some(Ok(())), Err(e) => Some(Err(e)) })
        .unwrap_or_else(|| Err("E2B: its template was not ready in five minutes. Try again in a few.".into()))
}

impl Dashboard {
    /// A provider's key, given or replaced: taken by the provider first, then kept in the control plane's secrets, and
    /// the provider put in the order (one that was there before and removed too).
    pub(super) fn keep_key(&mut self, word: &str, key: &str) -> Result<Response> {
        let plane = self.plane()?;
        let Some(s) = Sandboxes::of(word) else { return Ok(message(400, "Unknown provider", "")) };
        let key = key.trim();
        let v = view::plane_view(&plane, Some(&self.status_key));
        let Some(status) = v.status.clone() else { return Ok(message(503, "The control plane did not answer yet", "It is starting with a new setting. Try again in a few seconds.")) };
        if let Some((title, why, _)) = keys_refused(&v) { return Ok(message(409, title, why)) }
        if key.is_empty() || key.len() > 500 || !key.bytes().all(|b| b.is_ascii_graphic()) { return Ok(message(400, "That is not an API key", &format!("Copy it again from {}.", s.name()))) }
        if let Err(e) = checked(s, key) { return Ok(message(400, &format!("{} did not accept the key", s.name()), &esc(&e))) }
        self.put_secret(&plane, &s.secret(), key)?;
        let w = word.to_string();
        self.shown(&plane, move |st| provider_connected(st, &w))?;
        let was: Routing = serde_json::from_value(status["routing"].clone()).unwrap_or_default();
        // (Connected before: known to the order, which then leaves it out unless it is put in.)
        if !provider_connected(&status, word) && was.known.iter().any(|k| k == word) && was.pool(word).is_none() {
            let mut routing = was.clone();
            routing.order.push(Pool::of(word));
            self.put_as_said(&plane, &status, settings_doc(Some(&was), None), settings_doc(Some(&routing), None))?;
        }
        self.views = None;
        Ok(Response::redirect(&format!("/?p=provider&id={word}")))
    }

    /// A provider's key forgotten: out of the order first, so no job goes there, then this control plane's machines there
    /// deleted while its key still can, then the key.
    pub(super) fn forget_key(&mut self, plane: &Plane, status: &serde_json::Value, s: Sandboxes, stop: bool) -> Result<Response> {
        let word = s.word();
        let running = running_on(status, word);
        if running > 0 && !stop { return Ok(message(409, &format!("{running} job{} running on {}", if running == 1 { " is" } else { "s are" }, s.name()), "Remove it when they finish, or stop them as you remove it.")) }
        let was: Routing = serde_json::from_value(status["routing"].clone()).unwrap_or_default();
        let mut routing = was.clone();
        routing.order.retain(|p| p.cloud != word);
        self.put_as_said(plane, status, settings_doc(Some(&was), None), settings_doc(Some(&routing), None))?;
        // (Once no instance of the control plane still sends it a job.)
        aws::pause(superci_core::plane::SETTINGS_READ_MS);
        let left = match cloudflare::plane_post(plane.url(), &self.status_key, "/sandboxes/stop", &serde_json::json!({ "provider": word })) {
            Ok(v) => match v["left"].as_u64().unwrap_or(0) { 0 => String::new(), n => format!(" {n} of its machines could not be deleted: each ends by its time.") },
            Err(e) => format!(" Its machines could not be deleted ({e}): each ends by its time."),
        };
        self.drop_secret(plane, &s.secret())?;
        wait_for(plane.url(), &self.status_key, |st| !provider_connected(st, word));
        self.views = None;
        self.flash = Some(format!("Removed {}.{left} Delete its key at {} too.", s.name(), s.name()));
        Ok(Response::redirect("/?p=routing"))
    }
}
