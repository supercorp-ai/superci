//! What the dashboard shows, gathered fresh on each page load from your signed-in clouds and your control planes.
use serde_json::Value;

use crate::cloudflare::{self, health};
use crate::host::{thread, time};
use crate::plane::Plane;

#[derive(Clone)]
pub struct PlaneView {
    pub plane: Plane,
    pub online: bool,
    pub github: bool,
    pub installed: bool,
    pub aws: bool,
    /// At least one cloud is connected to run jobs.
    pub runners: bool,
    /// GitLab connected (jobs from its projects' webhooks).
    pub gitlab: bool,
    /// Gitea connected, the same way.
    pub gitea: bool,
    /// Where it moved to, once another control plane took over from it; and whether it is taking over (a move to it
    /// under way: not in use yet).
    pub moved_to: Option<String>,
    pub standby: bool,
    /// Its SuperCI version (one from before versions began, at 0.2.0, is 0.1.0).
    pub version: Option<String>,
    /// The control plane's own view (App, installations, AWS connection, jobs), when this session's key reached it.
    pub status: Option<Value>,
}

impl PlaneView {
    /// Whether its version is changed on its server alone: one on a server of somebody's own that does not bring itself to
    /// another (an older one, or one that is told not to).
    pub fn is_updated_there(&self) -> bool { matches!(self.plane, Plane::Server { .. }) && self.status.as_ref().is_none_or(|s| s["updates"]["can"] != true) }

    /// Online, but older than this dashboard: an update brings it to this dashboard's version.
    /// (One known by its address is updated where it is looked after.)
    pub fn outdated(&self) -> bool { !matches!(self.plane, Plane::Given { .. }) && self.online && older(self.version.as_deref(), DASHBOARD_VERSION) }
    /// From before that version, as it said itself. (One that does not answer said none: it is not taken for an old one.)
    pub fn is_before(&self, version: &str) -> bool { self.online && older(self.version.as_deref(), version) }
    pub fn version_name(&self) -> String { self.version.clone().unwrap_or_default() }
    /// Jobs can come (GitHub's App installed, or GitLab connected) and run (a runner provider).
    pub fn ready(&self) -> bool { self.online && self.has_code_host() && self.runners }
    /// Whether jobs can come from somewhere: GitHub with its App installed, a GitLab or a Gitea.
    pub fn has_code_host(&self) -> bool { (self.github && self.installed) || self.gitlab || self.gitea }
    /// Where GitLab is, when connected.
    pub fn gitlab_url(&self) -> Option<String> { self.status.as_ref().and_then(|s| s["gitlab"]["url"].as_str().map(str::to_string)) }
    /// Every GitLab connection, the first first: its name (nothing for the first), where it is, its token's scopes
    /// (not read yet: none). A control plane from before there could be several: its one.
    pub fn gitlabs(&self) -> Vec<(String, String, Option<Vec<String>>)> {
        let Some(st) = &self.status else { return vec![] };
        let scopes = |v: &Value| v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect::<Vec<_>>());
        match st["gitlabs"].as_array() {
            Some(list) => list.iter().filter_map(|g| Some((g["id"].as_str().unwrap_or_default().to_string(), g["url"].as_str()?.to_string(), scopes(&g["scopes"])))).collect(),
            None => self.gitlab_url().map(|u| vec![(String::new(), u, scopes(&st["permissions"]["gitlab_scopes"]))]).unwrap_or_default(),
        }
    }
    /// Every Gitea connection, the first first: its name (nothing for the first) and where it is. (None: a control plane
    /// from before there could be one.)
    pub fn giteas(&self) -> Option<Vec<(String, String)>> {
        Some(self.status.as_ref()?["giteas"].as_array()?.iter().filter_map(|g| Some((g["id"].as_str()?.to_string(), g["url"].as_str()?.to_string()))).collect())
    }
    /// What the control plane says of a GitLab connection's token (by the connection's name; see `TokenChain::said`).
    pub fn gitlab_token(&self, id: &str) -> Value {
        self.status.as_ref().and_then(|st| st["gitlabs"].as_array()?.iter().find(|g| g["id"].as_str().unwrap_or_default() == id).map(|g| g["token"].clone())).unwrap_or_default()
    }
    /// Every label it answers to, the one workflows are shown first (a control plane from before it could have several: its one).
    pub fn labels(&self) -> Vec<String> {
        let said: Vec<String> = self.status.as_ref().and_then(|s| s["labels"].as_array().cloned()).unwrap_or_default().iter().filter_map(|l| l.as_str().map(str::to_string)).collect();
        if said.is_empty() { vec![self.plane.label().to_string()] } else { said }
    }
    /// The label shown in examples: the first of them (there is always one).
    pub fn label(&self) -> String { self.labels().swap_remove(0) }
    /// What it is called (SuperCI, unless named; one from before it could be named: SuperCI).
    pub fn name(&self) -> String { self.status.as_ref().and_then(|s| s["name"].as_str()).filter(|n| !n.is_empty()).unwrap_or("SuperCI").to_string() }
    /// The latest jobs, each a machine's row. A machine that took another job's work than the one it was started
    /// for (GitHub gives a waiting job to any runner with its label, so jobs queued together run on each other's
    /// machines) is listed as the job it ran: that job's name, its page and how it ended, as GitHub shows them.
    pub fn jobs(&self) -> Vec<Value> { as_ran(self.status.as_ref().and_then(|s| s["jobs"].as_array().cloned()).unwrap_or_default()) }
    pub fn app_slug(&self) -> Option<String> { self.status.as_ref().and_then(|s| s["app"]["slug"].as_str().map(str::to_string)) }
    /// Where the first App's GitHub is, when not github.com.
    pub fn app_host(&self) -> Option<String> { self.status.as_ref().and_then(|s| s["app"]["host"].as_str().map(str::to_string)) }
    pub fn app_owner(&self) -> Option<String> { self.status.as_ref().and_then(|s| s["app"]["owner"].as_str().map(str::to_string)) }
    pub fn launchers(&self) -> Vec<superci_core::plane::Launcher> {
        self.status.as_ref().and_then(|s| serde_json::from_value(s["launchers"].clone()).ok()).unwrap_or_default()
    }
    pub fn routing(&self) -> superci_core::plane::Routing {
        self.status.as_ref().and_then(|s| serde_json::from_value(s["routing"].clone()).ok()).unwrap_or_default()
    }
    /// The further accounts and runners.
    pub fn records(&self) -> superci_core::plane::Records { records_in(self.status.as_ref().unwrap_or(&Value::Null)) }
    /// The default machine (for `runs-on: superci` alone), as set in the dashboard.
    pub fn machine(&self) -> superci_core::spec::Spec {
        self.status.as_ref().and_then(|s| serde_json::from_value(s["machine"].clone()).ok()).unwrap_or_default()
    }
    /// This month's estimated machine spend by cloud.
    pub fn spend(&self, cloud: &str) -> f64 { self.status.as_ref().and_then(|s| s["spend"][cloud].as_f64()).unwrap_or(0.0) }
    /// This month's estimated machine spend in all clouds together, and in one cloud account (its providers together).
    pub fn spend_total(&self) -> f64 { self.status.as_ref().and_then(|s| s["spend"].as_object().map(|m| m.values().filter_map(|v| v.as_f64()).sum::<f64>() + 0.0)).unwrap_or(0.0) }
    pub fn spend_account(&self, account: &str) -> f64 {
        self.status.as_ref().and_then(|s| s["spend"].as_object().map(|m| self.records().account_spend(m.iter().filter_map(|(c, v)| Some((c.as_str(), v.as_f64()?))), account))).unwrap_or(0.0)
    }
    /// A runner service as the control plane counts it, for each account at GitHub that has it in an order.
    pub fn vendor_owners(&self, word: &str) -> Vec<(String, Value)> {
        self.status.as_ref().and_then(|s| s["label_rows"]["owners"].as_array()).into_iter().flatten()
            .filter_map(|o| o["vendors"].as_array().and_then(|x| x.iter().find(|x| x["vendor"] == word)).map(|x| (o["owner"].as_str().unwrap_or_default().to_string(), x.clone()))).collect()
    }
    /// Today's (UTC), likewise.
    pub fn spend_today_total(&self) -> f64 { self.status.as_ref().and_then(|s| s["spend_today"].as_object().map(|m| m.values().filter_map(|v| v.as_f64()).sum::<f64>() + 0.0)).unwrap_or(0.0) }
    pub fn spend_today_account(&self, account: &str) -> f64 {
        self.status.as_ref().and_then(|s| s["spend_today"].as_object().map(|m| self.records().account_spend(m.iter().filter_map(|(c, v)| Some((c.as_str(), v.as_f64()?))), account))).unwrap_or(0.0)
    }
    /// Whether this control plane keeps limits for a day and what the AWS account's own budget does.
    pub fn daily_limits(&self) -> bool { self.status.as_ref().is_some_and(|s| s["daily_limits"] == true) }
    /// What a cloud said beside its answers, as the control plane kept it (a client release it will stop taking): each
    /// cloud's name, and what it said.
    pub fn cloud_says(&self) -> Vec<(String, String)> {
        self.status.as_ref().and_then(|s| s["cloud_says"].as_array().cloned()).unwrap_or_default().iter()
            .filter_map(|c| Some((superci_core::plane::cloud_name(c["cloud"].as_str()?).to_string(), c["said"].as_str()?.to_string()))).collect()
    }
    /// The kinds of image whose build this version pins its maker has deleted, with the build jobs boot instead (the
    /// oldest newer one): `ubuntu26-full-x64`, `20261120081426`.
    pub fn images_left(&self) -> Vec<(String, String)> {
        self.status.as_ref().and_then(|s| s["images_left"].as_array().cloned()).unwrap_or_default().iter()
            .filter_map(|i| Some((i["kind"].as_str()?.to_string(), i["used"].as_str()?.to_string()))).collect()
    }
    /// Kinds of runner image jobs asked for where an AWS account's region had none (see `ImageAsked`): the account's
    /// id, the region, the kind, and when last.
    pub fn images_asked(&self) -> Vec<(String, String, String, u64)> {
        let Some(s) = self.status.as_ref() else { return vec![] };
        let id_of = |word: &str| if word == "aws" { s["aws"]["account_id"].as_str().map(str::to_string) }
            else { s["aws_further"].as_array().and_then(|f| f.iter().find(|a| a["name"] == word)).and_then(|a| a["account_id"].as_str().map(str::to_string)) };
        s["images_asked"].as_array().into_iter().flatten().filter_map(|a| Some((id_of(a["account"].as_str()?)?, a["region"].as_str()?.to_string(), a["kind"].as_str()?.to_string(), a["last_ms"].as_u64()?))).collect()
    }
    /// What an AWS account's spot machines are kept off for now, for those AWS took back lately (`spot_passed_over`
    /// in the status): spot everywhere (a control plane's notes from before pools were noted), the account's regions,
    /// and its pools ("c8a.xlarge in us-east-2a").
    pub fn spot_passed_over(&self, account: &str) -> (bool, Vec<String>, Vec<String>) {
        let s = self.status.as_ref().map(|s| &s["spot_passed_over"]);
        let of = |key: &str, said: &dyn Fn(&serde_json::Value) -> Option<String>| s.and_then(|s| s[key].as_array().cloned()).unwrap_or_default().iter().filter(|p| p["account"] == account).filter_map(said).collect::<Vec<String>>();
        (s.is_some_and(|s| s["everywhere"] == true), of("regions", &|r| r["region"].as_str().map(str::to_string)), of("pools", &|p| Some(format!("{} in {}", p["type"].as_str()?, p["zone"].as_str()?))))
    }
    /// When AWS last refused a machine by its budget's rule, if it has.
    pub fn budget_stopped_ms(&self) -> Option<u64> { self.status.as_ref().and_then(|s| s["aws_budget_stopped_ms"].as_u64()) }
    /// Whether this control plane keeps a limit for the whole CI and for a cloud account (one from before does not).
    /// How many jobs a runner (by its word) runs at once when none is set for it: as many as its account allows on a
    /// control plane that keeps queues (0.21.1 on: Cloudflare's 20 alone), 20 for each on one from before.
    pub fn default_jobs_at_once(&self, runner: &str) -> Option<u32> {
        if self.status.as_ref().is_some_and(|s| s["queues"].is_array()) { superci_core::plane::jobs_at_once(self.records().provider_of(runner), self.routing().account_plan.get(self.records().account_of(runner)).map(String::as_str)) } else { Some(superci_core::plane::CLOUDFLARE_JOBS_AT_ONCE) }
    }
    pub fn account_limits(&self) -> bool { self.status.as_ref().is_some_and(|s| s["account_limits"] == true) }
    /// Whether the control plane keeps free only for a runner and an account (an older one drops it unsaid).
    pub fn spend_choices(&self) -> bool { self.status.as_ref().is_some_and(|s| s["spend_choices"] == true) }
    /// Whether what costs nothing still starts at a limit of the whole CI's or a queue's, and one of 0 is free only (on
    /// an older one nothing starts then).
    pub fn free_at_limit(&self) -> bool { self.status.as_ref().is_some_and(|s| s["free_at_limit"] == true) }
    /// Whether the control plane keeps a machine held to one AWS region (`region=`): an older one drops it unsaid.
    pub fn region_label(&self) -> bool { self.status.as_ref().is_some_and(|s| s["region_label"] == true) }
    /// Whether this control plane starts Cloudflare containers itself.
    pub fn own_containers(&self) -> bool { self.status.as_ref().is_some_and(|s| s["containers"] == true) }
    /// The sandbox providers whose keys the control plane keeps.
    pub fn sandboxes(&self) -> Vec<superci_core::sandboxes::Sandboxes> {
        self.status.as_ref().and_then(|s| s["sandboxes"].as_array()).into_iter().flatten().filter_map(|w| superci_core::sandboxes::Sandboxes::of(w.as_str().unwrap_or_default())).collect()
    }
    /// The address a sandbox provider's key was given with, where it is not the usual one.
    pub fn sandbox_address(&self, of: superci_core::sandboxes::Sandboxes) -> Option<&str> { self.status.as_ref().and_then(|s| s["sandbox_addresses"][of.word()].as_str()) }
    /// Whether the control plane can keep a sandbox provider's key (an older one does not say).
    pub fn takes_keys(&self) -> bool { self.status.as_ref().is_some_and(|s| s["sandboxes"].is_array()) }
    /// The clouds connected for jobs, AWS first.
    pub fn clouds(&self) -> Vec<String> {
        let own = self.status.as_ref().and_then(|s| s["own_cloud"].as_str().map(str::to_string)).unwrap_or_else(|| "cloudflare".into());
        let mut c: Vec<String> = self.aws.then(|| "aws".to_string()).into_iter().chain(self.own_containers().then_some(own)).chain(self.launchers().into_iter().map(|a| a.cloud)).collect();
        // (A further AWS account by its word; its on-demand machines come with the order, as AWS's first's.)
        c.extend(self.status.as_ref().and_then(|s| s["aws_further"].as_array().cloned()).unwrap_or_default().iter().filter(|a| a["connected"] == true).filter_map(|a| a["name"].as_str().map(str::to_string)));
        // (A provider whose key it keeps: see `superci_core::sandboxes`.)
        c.extend(self.sandboxes().into_iter().map(|s| s.word().to_string()));
        // (Runners of your own computers: there as they are added, their computers on or not.)
        let records = self.records();
        c.extend(records.runners.iter().filter(|r| !r.gone && records.provider_of(&r.name) == superci_core::hosts::PROVIDER).map(|r| r.name.clone()));
        c.dedup();
        c
    }
    /// The places jobs go, in order: as set, then any connected since that it never had (the control plane writes them
    /// into it). AWS is two places: its spot machines (`aws`)
    /// and its on-demand ones (right after, unless the order has them elsewhere).
    pub fn order(&self) -> Vec<superci_core::plane::Pool> {
        use superci_core::plane::{Pool, AWS_ON_DEMAND};
        let routing = self.routing();
        let mut places = self.clouds();
        if let Some(at) = places.iter().position(|c| c == "aws") { places.insert(at + 1, AWS_ON_DEMAND.to_string()) }
        let records = self.records();
        let further: Vec<String> = places.iter().filter(|c| records.provider_of(c) == "aws" && *c != "aws" && *c != AWS_ON_DEMAND).cloned().collect();
        for word in further { let at = places.iter().position(|c| *c == word).map_or(places.len(), |at| at + 1); places.insert(at, format!("{word}-on-demand")) }
        // (Modal's Functions, a row of each Modal runner's: taken out until someone puts them in.)
        if self.status.as_ref().is_some_and(|s| s["function_mode"] == true) {
            let sandboxes: Vec<String> = places.iter().filter(|c| records.provider_of(c) == "modal").cloned().collect();
            for word in sandboxes { let at = places.iter().position(|c| *c == word).map_or(places.len(), |at| at + 1); places.insert(at, format!("{word}-functions")) }
        }
        // (A vendor's row is in the order without being connected: its machines are reached by their labels.)
        let mut order: Vec<_> = routing.order.into_iter().filter(|p| places.contains(&p.cloud) || superci_core::vendors::vendor(&p.cloud).is_some()).collect();
        for c in places {
            // (One the order had and that is not in it now is out, as the control plane has it: said so, and it can be put
            // back.)
            if order.iter().any(|p| p.cloud == c) { continue }
            let new = Pool { regions: vec![], off: records.modal_function(&c) || routing.known.contains(&c), cloud: c.clone(), max_jobs: None, monthly_usd: None, free: None };
            match c.strip_suffix("-on-demand").or(c.strip_suffix("-functions")).and_then(|first| order.iter().position(|p| p.cloud == first)) { Some(at) => order.insert(at + 1, new), None => order.push(new) }
        }
        order
    }
    /// The regions a place of AWS's starts its machines in, in order: its own, of those the control plane is set up
    /// in; else all of those.
    pub fn pool_regions(&self, pool: &superci_core::plane::Pool) -> Vec<String> {
        // (A further account's, as its connection has them.)
        let account = self.records().account_of(&pool.cloud).to_string();
        let further = self.status.as_ref().and_then(|s| s["aws_further"].as_array().cloned()).unwrap_or_default().into_iter().find(|a| a["name"] == account.as_str()).map(|a| a["regions"].as_array().cloned().unwrap_or_default().iter().filter_map(|r| r.as_str().map(str::to_string)).collect::<Vec<String>>());
        let all = further.unwrap_or_else(|| self.aws_regions());
        let own: Vec<String> = pool.regions.iter().filter(|r| all.contains(r)).cloned().collect();
        if own.is_empty() { all } else { own }
    }
    /// The regions AWS machines go to, in order (older control planes: the connection's one).
    pub fn aws_regions(&self) -> Vec<String> {
        let listed: Vec<String> = self.status.as_ref().and_then(|s| s["aws_regions"].as_array().cloned()).unwrap_or_default().iter().filter_map(|r| r.as_str().map(str::to_string)).collect();
        if listed.is_empty() { self.aws_account().map(|(_, r)| vec![r]).unwrap_or_default() } else { listed }
    }
    pub fn aws_account(&self) -> Option<(String, String)> {
        let a = &self.status.as_ref()?["aws"];
        Some((a["account_id"].as_str()?.to_string(), a["region"].as_str()?.to_string()))
    }
}

/// This dashboard's version: what an update brings a control plane to.
pub const DASHBOARD_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether a control plane is a CI's, by what it says of itself to anyone: a code host sends it jobs, or did before it
/// moved away; not while it stands by for a move, whatever it was given. One not answering is taken as one.
pub fn a_ci(health: &serde_json::Value) -> bool {
    health.is_null() || (health["standby"] != true && (["github", "gitlab", "gitea"].iter().any(|host| health[host] == true) || health["moved_to"].is_string()))
}

impl PlaneView {
    /// A CI of its own: GitHub, GitLab or Gitea sends jobs to it, it has not moved away, and it is not standing by for a
    /// move. Another such control plane beside the one in use is another team's: never a place to move to, never
    /// deleted from beside it.
    pub fn serves_its_own(&self) -> bool { (self.github || self.gitlab || self.gitea) && self.moved_to.is_none() && !self.standby }

    /// Whether the control plane at `from` may move here: only onto one that serves nothing yet, or back onto the
    /// one it moved from (a move replaces the target's GitHub App and settings).
    pub fn takes_a_move_from(&self, from: &str) -> bool { !(self.github || self.gitlab || self.gitea) || self.standby || self.moved_to.as_deref() == Some(from) }

    /// Whether stopping the control plane `used` deletes this other one too (true), leaves it without a word
    /// (false), or leaves it and says why. One that `used` moved from always goes with it. With another CI still
    /// running here (`another_ci`), nothing else goes: the ones that serve nothing may be that CI's places to move to.
    /// With none, SuperCI is stopped altogether and the ones that serve nothing go too. One that does not answer
    /// cannot say what it serves: left, with the command that deletes it.
    pub fn goes_with(&self, used: &Plane, another_ci: bool) -> std::result::Result<bool, String> {
        let (place, id) = (self.plane.place(), self.plane.plane_id());
        if self.moved_to.as_deref() == Some(used.url()) { return Ok(true) }
        if self.serves_its_own() { return Err(format!("{place} serves a code host of its own and goes on as before (`superci leave --plane={id} --confirm` stops that one)")) }
        if !self.online { return Err(format!("{place} did not answer and was left as it is (`superci planes delete {id} --confirm` deletes it)")) }
        Ok(!another_ci)
    }
}

/// Whether version `a` (none: from before versions) is older than `b`.
/// The first version that can move to another control plane.
pub const MOVE_VERSION: &str = "0.9.3";

thread_local! {
    /// The control plane this request or command names (its id, or its address): a page opened for one, `--plane=ID`,
    /// `SUPERCI_PLANE`. Each request and each command runs on a thread of its own.
    static NAMED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Names the control plane for what this thread does next (none: the only one, see `in_use` and `several`).
pub fn name(named: Option<&str>) { NAMED.with(|n| *n.borrow_mut() = named.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)) }

pub fn named() -> Option<String> { NAMED.with(|n| n.borrow().clone()) }

/// Whether a control plane is the one a name says: by its id, or by its address.
pub fn is(plane: &Plane, named: &str) -> bool { plane.plane_id() == named || plane.url().trim_end_matches('/') == named.trim_end_matches('/') }

/// The control planes that serve a code host of their own, when there are several and none is named: nothing picks
/// among them (no "first that answers", no last used); whoever asked has to say which.
pub fn several(views: &[PlaneView]) -> Option<Vec<&PlaneView>> {
    if named().is_some_and(|n| views.iter().any(|v| is(&v.plane, &n))) { return None }
    let live: Vec<&PlaneView> = views.iter().filter(|v| v.serves_its_own()).collect();
    (live.len() > 1).then_some(live)
}

/// What is said to a command when several control planes are live and it named none.
pub fn name_one(live: &[&PlaneView]) -> String {
    let rows: Vec<String> = live.iter().map(|v| format!("  {}  {}", v.plane.plane_id(), v.plane.place())).collect();
    format!("{} control planes are live here. Name one: --plane=ID (or SUPERCI_PLANE=ID). Nothing was done.\n{}", live.len(), rows.join("\n"))
}

/// The control plane in use: of those that have not moved away, the one GitHub or GitLab sends jobs to (else the
/// first). Only one is in use at a time; the others are places to move to.
pub fn in_use(views: &[PlaneView]) -> usize {
    // The one named for this request or command (see `name`), when it is among them.
    if let Some(named) = named() {
        if let Some(i) = views.iter().position(|v| is(&v.plane, &named)) { return i }
    }
    let staying: Vec<usize> = (0..views.len()).filter(|i| views[*i].moved_to.is_none()).collect();
    let active: Vec<usize> = staying.iter().copied().filter(|i| !views[*i].standby).collect();
    active.iter().copied().find(|i| views[*i].online && (views[*i].github || views[*i].gitlab || views[*i].gitea))
        .or_else(|| active.first().copied()).or_else(|| staying.first().copied()).unwrap_or(0)
}

/// Whether version `a` (none: unknown) comes before `b`: by their numbers, a release after its candidates
/// (`0.22.0-rc.1` before `0.22.0`), `-rc.1` before `-rc.2`.
pub fn older(a: Option<&str>, b: &str) -> bool { a.is_none_or(|a| superci_core::updates::compare(a, b).is_lt()) }

/// In how many seconds a page is asked for again where several people change one CI (`place::Place::look_again`): soon
/// while something of it is under way, and not at all where nothing changes by itself.
pub fn look_again(page: &str, v: &PlaneView) -> Option<u32> {
    if v.github && !v.installed { return Some(5) }
    let jobs = v.jobs();
    let going = jobs.is_empty() || jobs.iter().any(|j| j["state"] != "done");
    match page {
        "" | "overview" | "jobs" | "runs" => Some(if going { 5 } else { 15 }),
        "job" | "run" | "usage" | "workflows" | "workflow" | "providers" | "provider" => Some(if going { 15 } else { 60 }),
        _ => None,
    }
}

pub fn plane_view(plane: &Plane, key: Option<&str>) -> PlaneView {
    // Its public yes/no and (with a key) what it says of itself, asked at once.
    let t = time::Instant::now();
    let (h, health_ms, said) = thread::scope(|scope| {
        let said = key.map(|k| scope.spawn(move || { let t = time::Instant::now(); (cloudflare::status(plane.url(), k), t.elapsed().as_millis()) }));
        let h = health(plane.url());
        let health_ms = t.elapsed().as_millis();
        (h, health_ms, said.and_then(|s| s.join().ok()))
    });
    let flag = |k: &str| h.as_ref().is_some_and(|h| h[k] == true);
    PlaneView { plane: plane.clone(), online: h.is_some(), github: flag("github"), installed: flag("installed"), aws: flag("aws"), runners: flag("runners"), gitlab: flag("gitlab"), gitea: flag("gitea"),
        moved_to: h.as_ref().and_then(|h| h["moved_to"].as_str().map(str::to_string)), standby: flag("standby"),
        version: h.as_ref().map(|h| h["version"].as_str().unwrap_or("0.1.0").to_string()),
        status: said.and_then(|(s, status_ms)| {
            if std::env::var_os("SUPERCI_TIMING").is_some() { eprintln!("  {:>6} ms  {}: health · {:>6} ms status{}", health_ms, plane.place(), status_ms, if s.is_some() { "" } else { " (not read)" }) }
            s
        }) }
}

#[cfg(test)]
mod tests {
    /// Of several, the one in use is the one a code host sends jobs to, whichever host that is.
    #[test]
    fn the_one_in_use_is_the_one_any_code_host_sends_jobs_to() {
        let of = |host: &str| PlaneView { online: true, github: host == "github", gitlab: host == "gitlab", gitea: host == "gitea", standby: false, moved_to: None, ..seen(None) };
        for host in ["github", "gitlab", "gitea"] { assert_eq!(super::in_use(&[of(""), of(host), of("")]), 1, "{host}") }
        assert_eq!(super::in_use(&[of(""), of("")]), 0);
    }

    /// Another's CI is never taken for a place set up and not used, whichever code host sends it jobs.
    #[test]
    fn a_ci_is_known_by_any_of_its_code_hosts() {
        use serde_json::json;
        for host in ["github", "gitlab", "gitea"] {
            assert!(super::a_ci(&json!({ host: true })), "{host}");
            assert!(!super::a_ci(&json!({ host: true, "standby": true })), "{host}");
            assert!(!super::a_ci(&json!({ host: false })), "{host}");
            let of = |host: &str| PlaneView { github: host == "github", gitlab: host == "gitlab", gitea: host == "gitea", ..seen(None) };
            assert!(of(host).serves_its_own() && !PlaneView { standby: true, ..of(host) }.serves_its_own() && !PlaneView { moved_to: Some("https://new.example".into()), ..of(host) }.serves_its_own() && !of("none").serves_its_own());
        }
        assert!(super::a_ci(&serde_json::Value::Null) && super::a_ci(&json!({ "moved_to": "https://new.example" })));
    }

    use super::*;

    fn seen(status: Option<Value>) -> PlaneView {
        PlaneView { plane: Plane::Seen { url: "https://plane.example".into(), plane_id: "aaaaaaaaaaaa".into() }, online: true, github: false, installed: false, aws: false, runners: false, gitlab: false, gitea: false, moved_to: None, standby: false, version: None, status }
    }

    /// Giteas as a control plane says them: none said (from before there could be one), and one said without its address left out.
    #[test]
    fn giteas_are_read_as_they_are_said() {
        let of = |status: Option<Value>| seen(status).giteas();
        assert_eq!((of(None), of(Some(serde_json::json!({ "gitlabs": [] })))), (None, None));
        assert_eq!(of(Some(serde_json::json!({ "giteas": [{ "id": "", "url": "https://git.acme.dev" }, { "id": "gtwo" }, { "url": "https://x.dev" }] }))), Some(vec![(String::new(), "https://git.acme.dev".to_string())]));
        assert_eq!(seen(Some(serde_json::json!({ "gitlabs": [{ "id": "gtwo" }] }))).gitlabs().len(), 0);
    }

    /// The order as shown: as kept, then the places connected that it never had; one taken out of it (known to the
    /// control plane) though still connected is shown as out, so that it can be put back.
    #[test]
    fn the_order_shown_says_a_place_taken_out_of_it_is_out() {
        let words = |status: Value| { let mut v = seen(Some(status)); v.aws = true; v.order().into_iter().map(|p| if p.off { format!("{} out", p.cloud) } else { p.cloud }).collect::<Vec<_>>() };
        let launchers = serde_json::json!([{ "cloud": "modal", "url": "https://modal.example" }]);
        assert_eq!(words(serde_json::json!({ "routing": { "order": [{ "cloud": "modal" }] }, "launchers": launchers })), ["modal", "aws", "aws-on-demand"]);
        assert_eq!(words(serde_json::json!({ "routing": { "order": [{ "cloud": "modal" }], "known": ["modal", "aws", "aws-on-demand"] }, "launchers": launchers })), ["modal", "aws out", "aws-on-demand out"]);
        assert_eq!(words(serde_json::json!({ "routing": { "order": [{ "cloud": "modal" }], "known": ["modal", "aws"] }, "launchers": launchers })), ["modal", "aws out", "aws-on-demand"]);
    }

    /// A release comes after its candidates, a later candidate after an earlier one, and numbers count as numbers.
    #[test]
    fn a_release_candidate_comes_before_its_release() {
        for (a, b) in [("0.22.0-rc.1", "0.22.0"), ("0.22.0-rc.1", "0.22.0-rc.2"), ("0.21.9", "0.22.0-rc.1"), ("0.9.0", "0.10.0")] {
            assert!(older(Some(a), b), "{a} before {b}");
            assert!(!older(Some(b), a), "{b} not before {a}");
        }
        assert!(older(None, "0.22.0") && !older(Some("0.22.0"), "0.22.0"));
        // (One that does not answer said no version: nothing is known of how old it is.)
        let v = |online: bool, version: Option<&str>| PlaneView { online, version: version.map(str::to_string), ..seen(None) };
        assert!(v(true, Some("0.21.9")).is_before("0.22.0") && !v(true, Some("0.22.0")).is_before("0.22.0") && !v(false, None).is_before("0.22.0"));
    }

    /// A GitLab token is said by how it stands: its end, a new one needed (refused, or ending within two weeks), not
    /// asked; and a control plane that says nothing of it, or of that connection.
    #[test]
    fn a_gitlab_tokens_words_say_how_it_stands() {
        let now = superci_core::plane::day_of("2026-12-01").unwrap() * 86_400_000;
        let words = |t: Value| gitlab_token_words(&t, now);
        assert_eq!(words(Value::Null), None);
        assert_eq!(words(serde_json::json!({ "dead": true })), Some(("bad", "GitLab refuses its token: connect a new one".into())));
        assert_eq!(words(serde_json::json!({ "note": "GitLab answered 500 when asked of its token" })), Some(("open", "Its token was not looked at: GitLab answered 500 when asked of its token".into())));
        assert_eq!(words(serde_json::json!({ "ends": "2027-11-30", "dead": false })), Some(("good", "Its token ends 2027-11-30".into())));
        assert_eq!(words(serde_json::json!({ "ends": "2026-12-15", "dead": false })), Some(("good", "Its token ends 2026-12-15".into())), "two weeks to go");
        assert_eq!(words(serde_json::json!({ "ends": "2026-12-14", "dead": false })), Some(("bad", "Its token ends 2026-12-14: connect a new one before then".into())));
        assert_eq!(words(serde_json::json!({ "ends": null, "dead": false })), Some(("good", "Its token never ends".into())));
        let v = seen(Some(serde_json::json!({ "gitlabs": [{ "id": "", "url": "https://gitlab.com", "token": { "ends": "2027-01-30" } }, { "id": "corp", "url": "https://gitlab.corp" }] })));
        assert_eq!((v.gitlab_token("")["ends"].as_str(), v.gitlab_token("corp"), v.gitlab_token("none")), (Some("2027-01-30"), Value::Null, Value::Null));
        assert_eq!((seen(None).gitlab_token(""), seen(Some(serde_json::json!({}))).gitlab_token("")), (Value::Null, Value::Null));
    }

    /// One from before there could be several GitLabs says its one, with its token's scopes; one without GitLab, none.
    #[test]
    fn the_gitlab_of_a_control_plane_from_before_several_is_its_one() {
        let v = seen(Some(serde_json::json!({ "gitlab": { "url": "https://gitlab.com" }, "permissions": { "gitlab_scopes": ["api"] } })));
        assert_eq!(v.gitlabs(), [(String::new(), "https://gitlab.com".to_string(), Some(vec!["api".to_string()]))]);
        assert!(seen(Some(serde_json::json!({}))).gitlabs().is_empty() && seen(None).gitlabs().is_empty());
        // A connection said without where it is: not one.
        assert!(seen(Some(serde_json::json!({ "gitlabs": [{ "id": "x" }] }))).gitlabs().is_empty());
    }

    /// A machine that ran another job's work is listed as that job; a row with no job of its own is listed as it is
    /// and no other job's row is taken for it. An AWS connection said without its region is none, and its label is
    /// the control plane's own when it says none.
    #[test]
    fn a_job_is_listed_as_the_work_it_ran_and_what_is_said_only_in_part_is_not_taken() {
        let v = seen(Some(serde_json::json!({ "jobs": [
            { "job_id": 1, "name": "lint", "ran": 2 },
            { "job_id": 2, "name": "tests", "repo": "o/r", "conclusion": "success" },
            { "name": "no id", "ran": 9 },
        ], "aws": { "account_id": "123456789012" } })));
        let jobs = v.jobs();
        assert_eq!((jobs[0]["name"].as_str(), jobs[0]["job_id"].as_u64(), jobs[0]["started_for"].as_u64(), jobs[0]["conclusion"].as_str()), (Some("tests"), Some(2), Some(1), Some("success")));
        assert_eq!(jobs[2], serde_json::json!({ "name": "no id", "ran": 9 }));
        assert_eq!((v.aws_account(), v.aws_regions()), (None, Vec::<String>::new()));
        assert_eq!(v.label(), "superci");
    }
}

/// The further accounts and runners a control plane's status says (one from before them: none).
pub fn records_in(status: &Value) -> superci_core::plane::Records {
    serde_json::from_value(serde_json::json!({ "accounts": status["accounts"], "runners": status["runners"] })).unwrap_or_default()
}

/// A kind of image as people say it: `ubuntu26-full-x64` is Ubuntu 26.04 (x64), `ubuntu24-gpu-x64` Ubuntu 24.04 with
/// GPUs, `windows25-full-x64` Windows Server 2025.
pub fn image_kind_name(kind: &str) -> String {
    let mut parts = kind.split('-');
    let (os, flavor, arch) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    match os.strip_prefix("ubuntu") {
        Some(v) if v.len() == 2 && flavor == "gpu" => format!("Ubuntu {v}.04 with GPUs"),
        Some(v) if v.len() == 2 => format!("Ubuntu {v}.04 ({arch})"),
        _ if os == "windows25" => "Windows Server 2025".to_string(),
        _ => kind.to_string(),
    }
}

/// A GitLab token as said (`gitlab_token`) at `now_ms`: a dot's kind (bad: it needs a new one, now or within two
/// weeks; open: GitLab could not be asked) and the words. None: a control plane from before it said.
pub fn gitlab_token_words(t: &Value, now_ms: u64) -> Option<(&'static str, String)> {
    if !t.is_object() { return None }
    if t["dead"] == true { return Some(("bad", "GitLab refuses its token: connect a new one".into())) }
    if let Some(note) = t["note"].as_str() { return Some(("open", format!("Its token was not looked at: {note}"))) }
    Some(match t["ends"].as_str() {
        Some(e) if superci_core::plane::day_of(e).is_some_and(|d| d * 86_400_000 < now_ms + 14 * 86_400_000) => ("bad", format!("Its token ends {e}: connect a new one before then")),
        Some(e) => ("good", format!("Its token ends {e}")),
        None => ("good", "Its token never ends".into()),
    })
}

/// The runner services in a queue's order (its runners' words; Blacksmith, GitHub's own, …), each once: a job reaches them only through a
/// route job, never by naming the CI's label in `runs-on` itself (that runs on its clouds and computers only).
pub fn route_services(status: &Value, order: &[String]) -> Vec<&'static superci_core::vendors::Vendor> {
    let records = records_in(status);
    let mut found: Vec<&'static superci_core::vendors::Vendor> = vec![];
    for x in order.iter().filter_map(|w| superci_core::vendors::vendor(records.provider_of(w))) {
        if !found.iter().any(|f| f.word == x.word) { found.push(x) }
    }
    found
}

/// Their names as a sentence says them: "Blacksmith", "Blacksmith and GitHub", "Blacksmith, Namespace and GitHub".
pub fn names_said(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The CI's queues (the default one first) and the default's name, from a control plane's status; one that does not
/// know queues: `standard`, the only queue there is, as such a control plane runs every job (its order, `machine`,
/// its CI's limits, any run).
pub fn queues_in(status: &Value, machine: &superci_core::spec::Spec) -> (Vec<superci_core::plane::Queue>, String) {
    use superci_core::plane::{Queue, Routing, STANDARD};
    let default = status["routing"]["default_queue"].as_str().unwrap_or(STANDARD).to_string();
    let queues = serde_json::from_value::<Vec<Queue>>(status["queues"].clone()).ok().filter(|_| status["queues"].is_array())
        .unwrap_or_else(|| vec![superci_core::plane::standard_queue(&serde_json::from_value::<Routing>(status["routing"].clone()).unwrap_or_default(), machine)]);
    (queues, default)
}

/// Jobs as their machines ran them: a machine that took another job's work than the one it was started for (GitHub
/// gives a waiting job to any runner with its label) is listed as the job it ran, when that job is among them.
pub fn as_ran(mut jobs: Vec<Value>) -> Vec<Value> {
    let own: std::collections::HashMap<u64, Value> = jobs.iter().filter_map(|j| Some((j["job_id"].as_u64()?, j.clone()))).collect();
    for j in jobs.iter_mut() {
        let Some(ran) = j["ran"].as_u64().and_then(|id| own.get(&id)) else { continue };
        j["started_for"] = j["job_id"].clone();
        ["job_id", "name", "workflow", "run_id", "attempt", "repo", "conclusion"].into_iter().for_each(|field| j[field] = ran[field].clone());
    }
    jobs
}
