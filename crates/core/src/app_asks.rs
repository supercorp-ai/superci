//! What an App asks an account for anew. GitHub gives it only once an owner there accepts, and until then all the App
//! had goes on. An Admin may say not now, which the pages keep to; and once it is accepted, what it is for is used at
//! once, not when what was asked before has run out.
//! (A submodule of `plane`: it uses the control plane's own.)

use super::*;

/// What an Admin said not now to, by GitHub's names (`app-later:<installation>`): until it is accepted.
const LATER: &str = "app-later:";
/// As many permissions as are kept of one answer. (An App has a handful.)
const LATER_MOST: usize = 50;

impl<'a> ControlPlane<'a> {
    /// Not now. (Whatever the App asks for beside it later is said again.)
    pub(super) async fn accept_later(&self, body: &[u8]) -> Result<Response> {
        let body: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
        let Some(id) = body["installation"].as_u64() else { return Ok(Response::text(400, "which installation?")) };
        let what: Vec<&str> = body["what"].as_array().into_iter().flatten().filter_map(|w| w.as_str())
            .filter(|w| w.len() <= 64 && w.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')).take(LATER_MOST).collect();
        put_json(self.store, &format!("{LATER}{id}"), &what).await?;
        Ok(Response::json(&serde_json::json!({ "ok": true })))
    }

    /// What was said not now to, on an installation.
    pub(super) async fn put_off(&self, installation_id: u64) -> Result<Vec<String>> {
        Ok(get_json(self.store, &format!("{LATER}{installation_id}")).await?.unwrap_or_default())
    }

    /// GitHub's word that an account accepted what an App asks for. A token is good for what was accepted when it was
    /// made, so another is asked for; and what can now be read of the organization is read here, not within the hour.
    pub(super) async fn accepted(&self, app: &App, body: &[u8]) -> Result<Response> {
        let said: serde_json::Value = serde_json::from_slice(body).map_err(|e| e.to_string())?;
        if said["action"] != "new_permissions_accepted" { return Ok(Response::text(202, "ignored")) }
        let id = said["installation"]["id"].as_u64().unwrap_or_default();
        self.cache.tokens.borrow_mut().remove(&id);
        self.cache.app_permissions.borrow_mut().remove(&app.id);
        self.store.delete(&format!("{LATER}{id}")).await?;
        self.read_owner_again(&app.owner).await?;
        // (GitHub not answering: the sweep reads it.)
        let _ = self.refresh_label_rows().await;
        Ok(Response::text(202, "ok"))
    }
}
