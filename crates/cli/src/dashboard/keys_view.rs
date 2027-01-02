//! Providers reached with an API key of theirs (Daytona, E2B, Freestyle, Blaxel, Gaara's sandboxes): connecting one, a new key for one, and what
//! its page says. The key goes from the form to the control plane's secrets, once the provider has taken it, and is
//! never shown again.
use super::*;
use superci_core::sandboxes::{e2b_template_ready, e2b_templates, gaara_kept, GaaraKept, DAYTONA_API};

/// Where a provider makes its keys, and what to pick there.
fn makes_keys(s: Sandboxes) -> (&'static str, &'static str) {
    match s {
        Sandboxes::Daytona => ("https://app.daytona.io/dashboard/keys", " It needs two permissions: write:sandboxes and delete:sandboxes."),
        Sandboxes::E2b => ("https://console.e2b.dev/?tab=keys", ""),
        Sandboxes::Blaxel => ("https://app.blaxel.ai/profile/security", " Make a personal API key: a workspace's may be refused inside its sandboxes."),
        Sandboxes::Gaara => ("https://app.gaara.sh/keys", " Pick Full access, and no end date. With Sandboxes alone it works too, but each job starts some 5 seconds later."),
        _ => ("https://dash.freestyle.sh", ""),
    }
}

/// It in a line, as its rows say it.
pub(super) fn machines_said(s: Sandboxes) -> String {
    // (Its plan's: said whole, as most have one of its paid ones.)
    if s == Sandboxes::Gaara { return "With your API key · 2 to 8 CPU by its plan · Linux, no Docker".into() }
    format!("With your API key · up to {} CPU · Linux", s.capacity_on(None).max_cpu)
}

/// Why this control plane takes no provider's key, with its one step; None: it does.
pub(super) fn keys_refused(v: &PlaneView) -> Option<(&'static str, &'static str, &'static str)> {
    (!v.takes_keys()).then_some(("Update the control plane first", "Keeping a provider's API key needs a newer control plane.", r#"<a class="button primary sm" href="/?p=planes">Control plane</a>"#))
}

/// Who else can read a key kept in this control plane, where its cloud has no place for secrets alone: a Modal one's
/// settings are a Dict in its workspace, the GitHub App's key among them, and every member reads it.
pub(crate) fn read_by(plane: &Plane) -> Option<&'static str> { matches!(plane, Plane::Modal { .. }).then_some("Everyone in your Modal workspace") }

/// The form a key is given in: made there, pasted here (Daytona's with the address shown beside it: `at`, or the usual).
fn key_form(plane: &Plane, s: Sandboxes, again: bool, at_api: Option<&str>) -> String {
    let read_by = read_by(plane).map(|who| format!(" {who} can read it.")).unwrap_or_default();
    let (at, picks) = makes_keys(s);
    let name = s.provider_name();
    let more = if s == Sandboxes::E2b && !again { " The first time makes its templates there: about two minutes." } else if s == Sandboxes::Gaara { " Connecting makes a snapshot there that jobs start from: about 15 seconds." } else { "" };
    let address = if s == Sandboxes::Daytona { format!(r#"
<div class="set-row"><span><strong>API address</strong><small>Daytona shows it with the key. Usually this one.</small></span><span class="pick-end"><input type="text" inputmode="url" style="width:260px" name="address" required value="{}" autocomplete="off" spellcheck="false" aria-label="Daytona API address"></span></div>"#, esc(at_api.unwrap_or(DAYTONA_API))) } else { String::new() };
    format!(r#"<form method="post" action="/runners/key" class="key-steps"><input type="hidden" name="provider" value="{}">
<div class="set-row"><span><strong>Make an API key</strong><small>Best in an account for SuperCI alone: a key reaches everything in its account.{picks}</small></span><span class="pick-end"><a class="button secondary sm" href="{at}" target="_blank" rel="noopener">Open {name}</a></span></div>{address}
<div class="set-row"><span><strong>Paste the key</strong><small>{}, never given to a job.{read_by}{more}</small></span><span class="pick-end"><input type="password" name="token" required placeholder="{name} API key" autocomplete="off" spellcheck="false" aria-label="{name} API key"><button class="button primary sm">{}</button></span></div></form>"#,
        s.word(), place::here().words().key_typed, if again { "Replace" } else { "Connect" })
}

/// The page of a provider not connected yet: what it is, and its key.
pub(super) fn connect_page(v: &PlaneView, s: Sandboxes, back: &str) -> String {
    let body = match keys_refused(v) {
        Some((title, why, step)) => format!(r#"<div class="cards"><section class="card">{}</section></div>"#, empty_state(&icon("lock"), title, why, step)),
        None => format!(r#"<section class="prov-acct"><div class="set-rows">{}</div></section>"#, key_form(&v.plane, s, false, None)),
    };
    format!(r#"<div class="bar crumbs">{back}</div><div class="bar q-bar prov-bar">{}<h1 class="page-title">{}</h1></div><p class="note" style="margin-bottom:22px">A fresh sandbox for every job, up to {} CPU and {} GB{}. Ubuntu 24.04, with fewer tools on it than GitHub's runners have.{}</p>{body}"#,
        logo(s.word(), 28), esc(s.name()), s.capacity_on(None).max_cpu, s.capacity_on(None).max_ram_gb, match s { Sandboxes::Freestyle => " (32 and 64 on its Pro plan)", Sandboxes::Blaxel => " (4 and 8 from its Tier 1)", Sandboxes::Gaara => " (4 and 8 on its Starter plan, 8 and 16 on Pro)", _ => "" },
        // (Its docs, 2026-12-24, and tried: package registries, GitHub and the like, and little else.)
        if s == Sandboxes::Daytona { r#" Below its Tier 3, a job there reaches only <a href="https://www.daytona.io/docs/en/network-limits" target="_blank" rel="noopener">the sites Daytona allows</a>."# }
        // (Its kernel has none of what Docker's networks need, tried 2027-01-02.)
        else if s == Sandboxes::Gaara { " No Docker: a job that uses it, a service or a container fails there, so keep those in a queue without it." } else { "" })
}

/// A connected one's key, a line opened in place: replaced, never shown.
pub(super) fn key_setting(v: &PlaneView, s: Sandboxes) -> String {
    format!(r#"<details class="qsec"><summary><span class="qsec-main"><strong>API key</strong><small>{}</small></span><span class="qsec-open">Replace</span></summary><div class="qsec-body">{}</div></details>"#, place::here().words().key_kept, key_form(&v.plane, s, true, v.sandbox_address(s)))
}

/// Makes E2B's templates (or makes them anew) in the key's account: its machines start from them.
fn e2b_templates_made(key: &str) -> Result<()> {
    let http = aws::Blocking::new();
    let made = futures::executor::block_on(e2b_templates(&http, key))?;
    let ready = |(template, build): &(String, String)| futures::executor::block_on(e2b_template_ready(&http, key, template, build));
    // (Asked for five minutes: each installs a few packages, side by side. The first not ready, or not made, says it.)
    tries(100, 3000, || made.iter().map(ready).find(|r| *r != Ok(true)).map_or(Some(Ok(())), |r| r.err().map(Err)))
        .unwrap_or_else(|| Err("E2B: its templates were not ready in five minutes. Try again in a few.".into()))
}

impl Dashboard {
    /// A provider's key, given or replaced: taken by the provider first, then kept in the control plane's secrets
    /// (and the provider put in the order: see `back_in_order`).
    pub(super) fn keep_key(&mut self, word: &str, key: &str, address: &str) -> Result<Response> {
        let plane = self.plane()?;
        let Some(s) = Sandboxes::of(word) else { return Ok(message(400, "Unknown provider", "")) };
        let key = key.trim();
        let v = view::plane_view(&plane, Some(&self.status_key));
        if v.status.is_none() { return Ok(message(503, "The control plane did not answer yet", "It is starting with a new setting. Try again in a few seconds.")) }
        if let Some((title, why, _)) = keys_refused(&v) { return Ok(message(409, title, why)) }
        if key.is_empty() || key.len() > 500 || !key.bytes().all(|b| b.is_ascii_graphic()) { return Ok(message(400, "That is not an API key", &format!("Copy it again from {}.", s.name()))) }
        let Some(kept) = s.kept(key, address) else { return Ok(message(400, "That is not an API address", &format!("Copy it again from {}: it starts with https://.", s.name()))) };
        let key = kept.as_str();
        // (Its machines listed with it: whether it takes the key.)
        if let Err(e) = futures::executor::block_on(s.machines(&aws::Blocking::new(), key)) { return Ok(message(400, &format!("{} did not accept the key", s.name()), &esc(&e))) }
        if s == Sandboxes::E2b { if let Err(e) = e2b_templates_made(key) { return Ok(message(400, "E2B took the key, but did not make SuperCI's templates", &format!("{}. The key is not kept.", esc(e.trim_end_matches('.'))))) } }
        let gaara = if s == Sandboxes::Gaara {
            match futures::executor::block_on(gaara_kept(&aws::Blocking::new(), key, async |ms| aws::pause(ms))) {
                Ok(k) => Some(k),
                Err(e) => return Ok(message(400, "Gaara took the key, but started no machine for SuperCI", &format!("{}. The key is not kept.", esc(e.trim_end_matches('.'))))),
            }
        } else { None };
        self.put_secret(&plane, &s.secret(), key)?;
        let w = word.to_string();
        self.shown(&plane, move |st| provider_connected(st, &w))?;
        if let Some(k) = gaara { self.gaara_said(&plane, k) }
        self.views = None;
        Ok(Response::redirect(&format!("/?p=provider&id={word}")))
    }

    /// What Gaara's answer said of the account: its plan, kept with the account (its machines' sizes and its month's bill
    /// go by it), and that a job's start is slower where the key may keep nothing. (The key is kept by now: what goes
    /// wrong here is said beside that.)
    fn gaara_said(&mut self, plane: &Plane, k: GaaraKept) {
        let word = Sandboxes::Gaara.word();
        if !k.kept { self.flash = Some("Gaara Sandboxes is connected. Its key cannot use snapshots, so each job starts some 5 seconds later: a key with Full access starts them at once.".into()) }
        let (Some(plan), Some(status)) = (k.plan.filter(|p| superci_core::catalog::plan(word, p).is_some()), status_soon(plane.url(), &self.status_key)) else { return };
        let was: Routing = serde_json::from_value(status["routing"].clone()).unwrap_or_default();
        if was.account_plan.get(word) == Some(&plan) { return }
        let mut routing = was.clone();
        routing.account_plan.insert(word.into(), plan);
        if let Err(e) = self.put_as_said(plane, &status, settings_doc(Some(&was), None), settings_doc(Some(&routing), None)) {
            self.flash = Some(format!("Gaara Sandboxes is connected, but its plan could not be kept ({}). Until you choose it here, its jobs get 2 CPU, as on Gaara's Free plan.", e.trim_end_matches('.')));
        }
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
        self.flash = Some(format!("Removed {}.{left} Delete its key at {} too.", s.name(), s.provider_name()));
        Ok(Response::redirect("/?p=routing"))
    }
}
