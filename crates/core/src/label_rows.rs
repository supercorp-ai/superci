//! Label rows at the control plane: the labels of this CI's that jobs use, noticed as their jobs come, and the
//! `SUPERCI` variable each job's `runs-on` line reads, written when what it should say changes. A job whose label has
//! a key there runs on the vendor's machine GitHub gives it; one without keeps its `superci/…` label and is SuperCI's.
//! (A submodule of `plane`: it uses the control plane's own.)

use super::*;
use crate::vendors::{self, Cap};

/// A label noticed on a job (`label-seen:<label>`: when first).
pub(super) const LABEL_SEEN: &str = "label-seen:";
/// The map last written for an owner (`label-map:<owner>`), so it is written only when it changes.
pub(super) const LABEL_MAP: &str = "label-map:";
/// The variable's name.
pub const VARIABLE: &str = "SUPERCI";

impl<'a> ControlPlane<'a> {
    /// A job of this CI's queued: its label kept, and the map written again when the label is new. Never holds the
    /// job up: what fails is noted (a permission refused shows on the dashboard) and tried again with the next label.
    pub(super) async fn notice_label(&self, ev: &github::JobEvent, app: &App) {
        if !self.label_rows_on() { return }
        let Ok(true) = self.store.put_if_absent(&format!("{LABEL_SEEN}{}", ev.label), crate::io::json(&self.clock.now_ms())).await else { return };
        let _ = self.write_label_map(app, ev.installation_id).await;
    }

    /// Whether a queue has a label row (a vendor's word) among its runners: until one has, nothing here runs.
    pub(super) fn label_rows_on(&self) -> bool { self.config.queues().iter().any(|q| q.order.iter().any(|w| vendors::vendor(w).is_some())) }

    /// Every owner's map decided and written again when it changed (from the sweep: a vendor taken out of the order,
    /// moved, out of room).
    pub(super) async fn refresh_label_maps(&self) -> Result<()> {
        if !self.label_rows_on() { return Ok(()) }
        for app in self.config.apps() {
            for i in github::installations(self.http, app, self.clock.now_ms()).await? { let _ = self.write_label_map(app, i.id).await; }
        }
        Ok(())
    }

    /// The labels' map, decided anew, and written where the owner's private repositories read it when it changed: as
    /// the organization's variable, or (GitHub Free, a personal account: organization variables never reach private
    /// repositories there) as each private repository's.
    pub(super) async fn write_label_map(&self, app: &App, installation_id: u64) -> Result<()> {
        let token = self.installation_token(app, installation_id).await?;
        let api = app.api();
        let plan = if app.owner_is_org {
            let plan = github::org_plan(self.http, &api, &token, &app.owner).await;
            self.note_permission("github", "organization_administration", &plan).await;
            plan.ok().flatten()
        } else { None };
        let value = vendors::map_value(&self.label_map().await?);
        let key = format!("{LABEL_MAP}{}", app.owner);
        // (Nothing to say, and nothing said before: no variable is made.)
        match self.store.get(&key).await? { Some(was) if was == value => return Ok(()), None if value == "{}" => return Ok(()), _ => {} }
        let written = match plan.as_deref() {
            Some(p) if p != "free" => github::set_variable(self.http, &api, &token, &format!("orgs/{}", app.owner), VARIABLE, &value).await,
            _ => {
                let mut r = Ok(());
                for repo in github::repositories(self.http, &api, &token, true).await? {
                    r = github::set_variable(self.http, &api, &token, &format!("repos/{repo}"), VARIABLE, &value).await;
                    if r.is_err() { break }
                }
                r
            }
        };
        self.note_permission("github", "actions_variables", &written).await;
        written?;
        self.store.put(&key, value).await
    }

    /// Each label noticed to the vendor label it stands for now (see `vendors::decide`): its queue's rows, in order.
    /// A queue with rules (who may use it, pinned repositories) keeps its jobs: a vendor's machine would run any job
    /// with the label. Until minutes are counted, only vendors that stop by themselves are given jobs (none can then
    /// cost anything).
    async fn label_map(&self) -> Result<std::collections::BTreeMap<String, String>> {
        let seen = self.store.list(LABEL_SEEN).await?;
        let room = |v: &vendors::Vendor| v.cap == Cap::StopsItself;
        let mut map = std::collections::BTreeMap::new();
        for (k, _) in seen {
            let label = k.trim_start_matches(LABEL_SEEN).to_string();
            let Some(Ok(spec)) = self.config.parse(&label) else { continue };
            let Ok(queue) = self.config.queue_for(spec.queue.as_deref()) else { continue };
            if queue.allow != Allow::default() || !queue.pins.is_empty() { continue }
            let order: Vec<&str> = queue.order.iter().map(String::as_str).collect();
            map.extend(vendors::decide(&order, &[(label, self.config.machine_for(&spec))], false, &room));
        }
        Ok(map)
    }
}
