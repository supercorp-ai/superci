//! Label rows at the control plane: the labels of this CI's that jobs use, noticed as their jobs come, and the
//! `SUPERCI` variable each job's `runs-on` line reads, written when what it should say changes. A job whose label has
//! a key there runs on the vendor's machine GitHub gives it; one without keeps its `superci/…` label and is SuperCI's.
//! Each vendor's free minutes are counted from GitHub's own job events, per organization (each has its own free
//! amount), and a vendor is given jobs only while what is left covers the jobs it runs now.
//! (A submodule of `plane`: it uses the control plane's own.)

use std::collections::{BTreeMap, HashMap};

use super::*;
use crate::vendors::{self, Vendor};

/// A label noticed on a job (`label-seen:<label>`: when first).
pub(super) const LABEL_SEEN: &str = "label-seen:";
/// The map last written for an owner (`label-map:<owner>`), so it is written only when it changes.
pub(super) const LABEL_MAP: &str = "label-map:";
/// The variable's name.
pub const VARIABLE: &str = "SUPERCI";
/// A vendor's job that ended, in the month it ended (`vendor-used:<owner>:<vendor>:<YYYY-MM>:<job id>`): the vendor's
/// free minutes it used, by its rule. One per job, however often GitHub tells of it.
const VENDOR_USED: &str = "vendor-used:";
/// A vendor's job queued or running (`vendor-live:<owner>:<vendor>:<job id>`): when queued, when begun, its factor.
const VENDOR_LIVE: &str = "vendor-live:";
/// GitHub's own minutes this month as its billing said (`vendor-billed:<owner>:<YYYY-MM>`), read at most hourly.
const VENDOR_BILLED: &str = "vendor-billed:";
/// What each running job is taken to use still, in its minutes (times its factor): no vendor is given a job while
/// what is left would not cover that for every job it runs.
pub const MARGIN_MIN: f64 = 60.0;
/// A vendor whose job waited this long without beginning is out of room (its trial or credit ended, a waitlist): it
/// is passed over until its jobs begin again.
pub const STALL_MS: u64 = 10 * 60_000;
/// An owner's plan as GitHub last said it (`vendor-plan:<owner>`).
const VENDOR_PLAN: &str = "vendor-plan:";
/// The Apps installed on an organization as GitHub last said (`vendor-apps:<owner>`), read at most hourly.
const VENDOR_APPS: &str = "vendor-apps:";
/// How long a live record is kept without news (a job GitHub never told the end of).
const LIVE_KEPT_MS: u64 = 2 * 86_400_000;

/// The month a time is in (UTC), as `YYYY-MM`.
pub fn month_of(ms: u64) -> String { let (y, m, _) = civil((ms / 86_400_000) as i64); format!("{y}-{m:02}") }

#[derive(Serialize, Deserialize, Default)]
struct Live { queued_ms: u64, #[serde(default)] started_ms: Option<u64>, factor: f64 }

/// What a vendor has used this month for an owner, and what its running jobs could still use.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Usage { pub used: f64, pub running: f64, pub stalled: bool }

impl<'a> ControlPlane<'a> {
    /// A job of this CI's queued: its label kept, and the map written again when the label is new. Never holds the
    /// job up: what fails is noted (a permission refused shows on the dashboard) and tried again with the next label.
    pub(super) async fn notice_label(&self, ev: &github::JobEvent, app: &App) {
        if !self.label_rows_on() { return }
        let Ok(true) = self.store.put_if_absent(&format!("{LABEL_SEEN}{}", ev.label), crate::io::json(&self.clock.now_ms())).await else { return };
        let _ = self.write_label_map(app, ev.installation_id).await;
    }

    /// A `workflow_job` event on a vendor's label (one of GitHub's own on a private repository: public ones are free):
    /// counted as the vendor counts it. The month it ended takes its minutes, rounded up per job.
    pub(super) async fn count_vendor_job(&self, payload: &serde_json::Value) {
        if !self.label_rows_on() { return }
        let job = &payload["workflow_job"];
        let labels: Vec<&str> = job["labels"].as_array().into_iter().flatten().filter_map(|l| l.as_str()).collect();
        let Some((v, m)) = labels.iter().find_map(|l| vendors::of_label(l)) else { return };
        if v.word == "github" && payload["repository"]["private"] != true { return }
        let (Some(id), Some(owner)) = (job["id"].as_u64(), payload["repository"]["full_name"].as_str().and_then(|r| r.split('/').next())) else { return };
        let owner = owner.to_ascii_lowercase();
        let now = self.clock.now_ms();
        let live = format!("{VENDOR_LIVE}{owner}:{}:{id}", v.word);
        let at = |k: &str| job[k].as_str().and_then(crate::aws::parse_iso_ms);
        let _ = match payload["action"].as_str().unwrap_or_default() {
            "queued" => self.store.put_until(&live, crate::io::json(&Live { queued_ms: now, started_ms: None, factor: m.factor }), now + LIVE_KEPT_MS).await,
            "in_progress" => self.store.put_until(&live, crate::io::json(&Live { queued_ms: at("created_at").unwrap_or(now), started_ms: Some(at("started_at").unwrap_or(now)), factor: m.factor }), now + LIVE_KEPT_MS).await,
            "completed" => {
                let _ = self.store.delete(&live).await;
                let (start, end) = (at("started_at").unwrap_or(now), at("completed_at").unwrap_or(now));
                let minutes = v.minutes(m, end.saturating_sub(start) / 1000);
                if minutes > 0.0 { let _ = put_json(self.store, &format!("{VENDOR_USED}{owner}:{}:{}:{id}", v.word, month_of(end)), &minutes).await; }
                Ok(())
            }
            _ => Ok(()),
        };
    }

    /// A vendor's use this month for an owner: its jobs counted here, GitHub's own as its billing said when that is
    /// more (jobs from before label rows, ones not told of), and what its jobs now could still use.
    pub(super) async fn vendor_usage(&self, owner: &str, v: &Vendor) -> Result<Usage> {
        let now = self.clock.now_ms();
        let month = month_of(now);
        let owner = owner.to_ascii_lowercase();
        let counted: f64 = self.store.list(&format!("{VENDOR_USED}{owner}:{}:{month}:", v.word)).await?.iter().filter_map(|(_, m)| m.parse::<f64>().ok()).sum();
        let billed = if v.word == "github" { get_json::<f64>(self.store, &format!("{VENDOR_BILLED}{owner}:{month}")).await?.unwrap_or(0.0) } else { 0.0 };
        let live: Vec<Live> = self.store.list(&format!("{VENDOR_LIVE}{owner}:{}:", v.word)).await?.iter().filter_map(|(_, l)| serde_json::from_str(l).ok()).collect();
        Ok(Usage {
            used: counted.max(billed),
            running: live.iter().map(|l| l.factor * MARGIN_MIN).sum(),
            stalled: live.iter().any(|l| l.started_ms.is_none() && now.saturating_sub(l.queued_ms) > STALL_MS),
        })
    }

    /// Whether a vendor may be given jobs now for an owner: not stalled, and (counted by minutes) with more left than
    /// its running jobs could still use.
    pub(super) async fn has_room(&self, owner: &str, plan: &str, v: &Vendor) -> Result<bool> {
        let u = self.vendor_usage(owner, v).await?;
        Ok(!u.stalled && vendors::minutes_left(v, plan, u.used).is_none_or(|left| left - u.running > 0.0))
    }

    /// Whether a queue has a label row (a vendor's word) among its runners: until one has, nothing here runs.
    pub(super) fn label_rows_on(&self) -> bool { self.config.queues().iter().any(|q| q.order.iter().any(|w| vendors::vendor(w).is_some())) }

    /// Every owner's map decided and written again when it changed (from the sweep: a vendor taken out of the order,
    /// moved, out of room, a new month).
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
        if app.owner_is_org { let _ = self.read_github_billing(&api, &token, &app.owner).await; let _ = self.read_vendor_apps(&api, &token, &app.owner).await; }
        if let Some(p) = &plan { let _ = self.store.put(&format!("{VENDOR_PLAN}{}", app.owner.to_ascii_lowercase()), p.clone()).await; }
        let value = vendors::map_value(&self.label_map(&app.owner, plan.as_deref().unwrap_or("free")).await?);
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

    /// GitHub's own Actions minutes this month as its billing has them (Linux one each, Windows two, macOS ten, as its
    /// included minutes count them), kept for `vendor_usage`: read at most once an hour, only while GitHub's row is in
    /// an order.
    async fn read_github_billing(&self, api: &str, token: &str, owner: &str) -> Result<()> {
        if !self.config.queues().iter().any(|q| q.order.iter().any(|w| w == "github")) { return Ok(()) }
        let now = self.clock.now_ms();
        let hour = format!("vendor-billed-read:{}:{}", owner.to_ascii_lowercase(), now / 3_600_000);
        if !self.store.put_if_absent(&hour, now.to_string()).await? { return Ok(()) }
        let (y, m, _) = civil((now / 86_400_000) as i64);
        let usage = github::billing_minutes(self.http, api, token, owner, y, m).await;
        self.note_permission("github", "organization_administration", &usage).await;
        put_json(self.store, &format!("{VENDOR_BILLED}{}:{}", owner.to_ascii_lowercase(), month_of(now)), &usage?).await
    }

    /// Which vendors' Apps the organization has installed, kept for the setup check: read at most once an hour.
    async fn read_vendor_apps(&self, api: &str, token: &str, owner: &str) -> Result<()> {
        let now = self.clock.now_ms();
        let owner = owner.to_ascii_lowercase();
        if !self.store.put_if_absent(&format!("vendor-apps-read:{owner}:{}", now / 3_600_000), now.to_string()).await? { return Ok(()) }
        let apps = github::org_apps(self.http, api, token, &owner).await;
        self.note_permission("github", "organization_administration", &apps).await;
        put_json(self.store, &format!("{VENDOR_APPS}{owner}"), &apps?).await
    }

    /// How label rows stand, for the dashboard and `superci runners list`: per owner, its plan, where the variable is
    /// and what it says, and each vendor in an order with its minutes (used, left, running), whether its App is
    /// installed (None: not known, a personal account or no permission) and whether its jobs stall. None: no label row.
    pub(super) async fn label_rows_status(&self) -> serde_json::Value {
        if !self.label_rows_on() { return serde_json::Value::Null }
        let mut owners = vec![];
        for app in self.config.apps() {
            let owner = app.owner.to_ascii_lowercase();
            let plan = self.store.get(&format!("{VENDOR_PLAN}{owner}")).await.ok().flatten();
            let apps: Option<Vec<String>> = get_json(self.store, &format!("{VENDOR_APPS}{owner}")).await.ok().flatten();
            let mut each = vec![];
            for v in vendors::VENDORS.iter().filter(|v| self.config.queues().iter().any(|q| q.order.iter().any(|w| w == v.word))) {
                let u = self.vendor_usage(&owner, v).await.unwrap_or_default();
                let left = vendors::minutes_left(v, plan.as_deref().unwrap_or("free"), u.used);
                let installed = match v.app { None => Some(true), Some((slug, _)) => apps.as_ref().map(|a| a.iter().any(|s| s == slug)) };
                each.push(serde_json::json!({ "vendor": v.word, "name": v.name, "used": u.used, "left": left, "running": u.running, "stalled": u.stalled, "installed": installed,
                    "app": v.app.map(|(slug, _)| format!("{}/apps/{slug}", github::web_base(app.host.as_deref()))), "free": v.free_words() }));
            }
            owners.push(serde_json::json!({ "owner": app.owner, "plan": plan, "variable": if plan.as_deref().is_some_and(|p| p != "free") { "organization" } else { "repositories" },
                "map": self.store.get(&format!("{LABEL_MAP}{}", app.owner)).await.ok().flatten().and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok()), "vendors": each, "month": month_of(self.clock.now_ms()) }));
        }
        serde_json::json!({ "owners": owners })
    }

    /// Each label noticed to the vendor label it stands for now for an owner (see `vendors::decide`): its queue's
    /// rows, in order, each vendor while it has room. A queue with rules (who may use it, pinned repositories) keeps
    /// its jobs: a vendor's machine would run any job with the label.
    async fn label_map(&self, owner: &str, plan: &str) -> Result<BTreeMap<String, String>> {
        let mut seen: Vec<String> = self.store.list(LABEL_SEEN).await?.into_iter().map(|(k, _)| k.trim_start_matches(LABEL_SEEN).to_string()).collect();
        seen.extend(self.config.routing.route_labels.iter().cloned());
        seen.sort();
        seen.dedup();
        let mut room: HashMap<&str, bool> = HashMap::new();
        for v in vendors::VENDORS {
            if self.config.queues().iter().any(|q| q.order.iter().any(|w| w == v.word)) { room.insert(v.word, self.has_room(owner, plan, v).await?); }
        }
        // (Blacksmith and GitHub bill past their free amount and are kept to it by the count above; the others stop
        // by themselves, or once their jobs stall.)
        let has = |v: &Vendor| room.get(v.word).copied().unwrap_or(false);
        let mut map = BTreeMap::new();
        for label in seen {
            let Some(Ok(spec)) = self.config.parse(&label) else { continue };
            let Ok(queue) = self.config.queue_for(spec.queue.as_deref()) else { continue };
            if queue.allow != Allow::default() || !queue.pins.is_empty() { continue }
            let order: Vec<&str> = queue.order.iter().map(String::as_str).collect();
            map.extend(vendors::decide(&order, &[(label, self.config.machine_for(&spec))], false, &has));
        }
        Ok(map)
    }
}
